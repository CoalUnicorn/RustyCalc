//! Strict apply-to parsing shared by validation, coverage, and inspection.

use ironcalc_base::expressions::utils::parse_reference_a1;

use crate::coord::{CellArea, LAST_COLUMN, LAST_ROW};

/// Unlike the engine's sqref parser, this rejects the entire input when any
/// area fails. A partially valid input must not silently omit user data.
pub(crate) fn parse_ranges(text: &str) -> Result<Vec<CellArea>, String> {
    let areas: Vec<CellArea> = text
        .split_whitespace()
        .map(|area| parse_area(area).ok_or_else(|| format!("Invalid apply-to area: {area}")))
        .collect::<Result<_, _>>()?;
    if areas.is_empty() {
        Err("Enter a cell or range, such as A1:A10".to_owned())
    } else {
        Ok(areas)
    }
}

fn parse_area(text: &str) -> Option<CellArea> {
    let mut endpoints = text.split(':');
    let first = parse_cell(endpoints.next()?)?;
    let last = match endpoints.next() {
        Some(endpoint) => parse_cell(endpoint)?,
        None => first,
    };
    if endpoints.next().is_some() {
        return None;
    }
    Some(
        CellArea {
            r1: first.r1,
            c1: first.c1,
            r2: last.r1,
            c2: last.c1,
        }
        .normalized(),
    )
}

fn parse_cell(text: &str) -> Option<CellArea> {
    // Check the complete A1 grammar first. The engine parser also accepts
    // repeated leading '$' characters, which are not valid input here.
    let text = text.strip_prefix('$').unwrap_or(text);
    let letters = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        return None;
    }
    let row = text.get(letters..)?;
    let row = row.strip_prefix('$').unwrap_or(row);
    if row.is_empty() || !row.bytes().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let reference = parse_reference_a1(&text.to_ascii_uppercase())?;
    if !(1..=LAST_ROW).contains(&reference.row) || !(1..=LAST_COLUMN).contains(&reference.column) {
        return None;
    }
    Some(CellArea::from_cell(reference.row, reference.column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_every_area_and_normalizes_reversed_endpoints() {
        assert_eq!(
            parse_ranges(" $d$8:b2\tF4\nXFD1048576 "),
            Ok(vec![
                CellArea {
                    r1: 2,
                    c1: 2,
                    r2: 8,
                    c2: 4
                },
                CellArea::from_cell(4, 6),
                CellArea::from_cell(LAST_ROW, LAST_COLUMN),
            ])
        );
    }

    #[test]
    fn rejects_partly_valid_input() {
        for text in ["A1:B2 INVALID", "INVALID A1:B2", "A1 B2:C3:D4"] {
            assert!(parse_ranges(text).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(
            parse_ranges(" \t\n"),
            Err("Enter a cell or range, such as A1:A10".to_owned())
        );
    }

    #[test]
    fn rejects_out_of_bounds_or_overflowing_endpoints() {
        for text in [
            "A0",
            "A1048577",
            "XFE1",
            "A999999999999999999999999",
            "ZZZZZZZZZZZZZZZZ1",
        ] {
            assert!(parse_ranges(text).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn rejects_unsupported_syntax_and_trailing_tokens() {
        for text in [
            "A:A",
            "1:3",
            "Sheet1!A1",
            "A1,B2",
            "A1:",
            ":A1",
            "A1:B2!",
            "A1+1",
            "$$A1",
            "A$$1",
            "$A1$",
            "Å1",
        ] {
            assert!(parse_ranges(text).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn accepts_mixed_absolute_markers_without_changing_bounds() {
        for text in ["a1", "$A1", "A$1", "$a$1"] {
            assert_eq!(parse_ranges(text), Ok(vec![CellArea::from_cell(1, 1)]));
        }
    }
}
