//! Patch complete imported inputs using changes to the editor controls.
use ironcalc_base::{
    cf_types::{CfRuleInput, Cfvo, ColorScaleThreshold, IconThreshold},
    types::{Color, Dxf},
};

pub(super) fn threshold(kind: &str, raw: &str) -> Result<Option<Cfvo>, String> {
    let value = || -> Result<f64, String> {
        let n: f64 = raw
            .trim()
            .parse()
            .map_err(|_| "Enter a complete number".to_string())?;
        if !n.is_finite() {
            return Err("Enter a finite number".into());
        }
        Ok(n)
    };
    Ok(match kind {
        "auto" => None,
        "min" => Some(Cfvo::Min),
        "max" => Some(Cfvo::Max),
        "number" => Some(Cfvo::Number(value()?)),
        "percent" | "percentile" => {
            let n = value()?;
            if !(0.0..=100.0).contains(&n) {
                return Err("Enter a percentage from 0 to 100".into());
            }
            Some(if kind == "percent" {
                Cfvo::Percent(n)
            } else {
                Cfvo::Percentile(n)
            })
        }
        "formula" if !raw.trim().is_empty() => Some(Cfvo::Formula(raw.into())),
        _ => return Err("Enter a supported threshold".into()),
    })
}

fn patch_format(original: &Dxf, baseline: &Dxf, current: &Dxf) -> Dxf {
    let mut result = original.clone();
    if current.fill != baseline.fill {
        result.fill = current.fill.clone();
    }
    let bold = |d: &Dxf| d.font.as_ref().and_then(|f| f.b).unwrap_or(false);
    let color = |d: &Dxf| {
        d.font
            .as_ref()
            .map(|f| f.color.clone())
            .unwrap_or(Color::None)
    };
    if bold(current) != bold(baseline) {
        result.font.get_or_insert_default().b = Some(bold(current));
    }
    if color(current) != color(baseline) {
        result.font.get_or_insert_default().color = color(current);
    }
    result
}

fn changed<T: Clone + PartialEq>(original: &T, baseline: &T, current: &T) -> T {
    if current == baseline {
        original.clone()
    } else {
        current.clone()
    }
}

fn patch_icons(
    original: &[IconThreshold],
    baseline: &[IconThreshold],
    current: &[IconThreshold],
) -> Vec<IconThreshold> {
    if original.len() != baseline.len() || baseline.len() != current.len() {
        return current.to_vec();
    }
    original
        .iter()
        .zip(baseline)
        .zip(current)
        .map(|((original, baseline), current)| patch_icon(original, baseline, current))
        .collect()
}

pub(super) fn patch_icon(
    original: &IconThreshold,
    baseline: &IconThreshold,
    current: &IconThreshold,
) -> IconThreshold {
    IconThreshold {
        icon: changed(&original.icon, &baseline.icon, &current.icon),
        cfvo: changed(&original.cfvo, &baseline.cfvo, &current.cfvo),
        color: changed(&original.color, &baseline.color, &current.color),
        is_strict: changed(&original.is_strict, &baseline.is_strict, &current.is_strict),
    }
}

fn patch_scale(
    original: &[ColorScaleThreshold],
    baseline: &[ColorScaleThreshold],
    current: &[ColorScaleThreshold],
) -> Vec<ColorScaleThreshold> {
    if baseline == current {
        return original.to_vec();
    }
    current
        .iter()
        .enumerate()
        .map(|(index, stop)| {
            let source_index = if index == 0 {
                Some(0)
            } else if index + 1 == current.len() {
                baseline.len().checked_sub(1)
            } else if current.len() == baseline.len() {
                Some(index)
            } else {
                None
            };
            match source_index.and_then(|index| original.get(index).zip(baseline.get(index))) {
                Some((original, baseline)) => ColorScaleThreshold {
                    cfvo: changed(&original.cfvo, &baseline.cfvo, &stop.cfvo),
                    color: changed(&original.color, &baseline.color, &stop.color),
                },
                None => stop.clone(),
            }
        })
        .collect()
}

pub(super) fn validate_order<'a>(values: impl IntoIterator<Item = &'a Cfvo>) -> Result<(), String> {
    let mut previous = [None; 3];
    for value in values {
        let comparable = match value {
            Cfvo::Number(value) => Some((0, *value)),
            Cfvo::Percent(value) => Some((1, *value)),
            Cfvo::Percentile(value) => Some((2, *value)),
            Cfvo::Min | Cfvo::Max | Cfvo::Formula(_) => None,
        };
        if let Some((kind, value)) = comparable {
            if !value.is_finite() || (kind > 0 && !(0.0..=100.0).contains(&value)) {
                return Err("Enter finite thresholds and percentages from 0 to 100".into());
            }
            if previous[kind].is_some_and(|previous| previous > value) {
                return Err("Thresholds must increase from low to high".into());
            }
            previous[kind] = Some(value);
        }
    }
    Ok(())
}

/// The baseline is the loaded control projection, not a reconstructed source rule.
pub(super) fn patch(
    original: &CfRuleInput,
    baseline: &CfRuleInput,
    current: &CfRuleInput,
) -> CfRuleInput {
    match (original, baseline, current) {
        (
            CfRuleInput::ColorScale {
                thresholds: o_thresholds,
            },
            CfRuleInput::ColorScale {
                thresholds: b_thresholds,
            },
            CfRuleInput::ColorScale {
                thresholds: c_thresholds,
            },
        ) => CfRuleInput::ColorScale {
            thresholds: patch_scale(o_thresholds, b_thresholds, c_thresholds),
        },
        (
            CfRuleInput::CellIs {
                operator: o_operator,
                formula: o_formula,
                formula2: o_formula2,
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::CellIs {
                operator: b_operator,
                formula: b_formula,
                formula2: b_formula2,
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::CellIs {
                operator: c_operator,
                formula: c_formula,
                formula2: c_formula2,
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::CellIs {
            operator: changed(o_operator, b_operator, c_operator),
            formula: changed(o_formula, b_formula, c_formula),
            formula2: changed(o_formula2, b_formula2, c_formula2),
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::Text {
                operator: o_operator,
                value: o_value,
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::Text {
                operator: b_operator,
                value: b_value,
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::Text {
                operator: c_operator,
                value: c_value,
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::Text {
            operator: changed(o_operator, b_operator, c_operator),
            value: changed(o_value, b_value, c_value),
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::Formula {
                formula: o_formula,
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::Formula {
                formula: b_formula,
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::Formula {
                formula: c_formula,
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::Formula {
            formula: changed(o_formula, b_formula, c_formula),
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::TimePeriod {
                time_period: o_time_period,
                date1: o_date1,
                date2: o_date2,
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::TimePeriod {
                time_period: b_time_period,
                date1: b_date1,
                date2: b_date2,
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::TimePeriod {
                time_period: c_time_period,
                date1: c_date1,
                date2: c_date2,
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::TimePeriod {
            time_period: changed(o_time_period, b_time_period, c_time_period),
            date1: changed(o_date1, b_date1, c_date1),
            date2: changed(o_date2, b_date2, c_date2),
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::DuplicateValues {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::DuplicateValues {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::DuplicateValues {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::DuplicateValues {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::UniqueValues {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::UniqueValues {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::UniqueValues {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::UniqueValues {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::Blanks {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::Blanks {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::Blanks {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::Blanks {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::NotBlanks {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::NotBlanks {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::NotBlanks {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::NotBlanks {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::Errors {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::Errors {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::Errors {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::Errors {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::NoErrors {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::NoErrors {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::NoErrors {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::NoErrors {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::AboveAverage {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::AboveAverage {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::AboveAverage {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::AboveAverage {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::BelowAverage {
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::BelowAverage {
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::BelowAverage {
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::BelowAverage {
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::Top10 {
                rank: o_rank,
                percent: o_percent,
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::Top10 {
                rank: b_rank,
                percent: b_percent,
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::Top10 {
                rank: c_rank,
                percent: c_percent,
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::Top10 {
            rank: changed(o_rank, b_rank, c_rank),
            percent: changed(o_percent, b_percent, c_percent),
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::Bottom10 {
                rank: o_rank,
                percent: o_percent,
                format: o_format,
                stop_if_true: o_stop_if_true,
            },
            CfRuleInput::Bottom10 {
                rank: b_rank,
                percent: b_percent,
                format: b_format,
                stop_if_true: b_stop_if_true,
            },
            CfRuleInput::Bottom10 {
                rank: c_rank,
                percent: c_percent,
                format: c_format,
                stop_if_true: c_stop_if_true,
            },
        ) => CfRuleInput::Bottom10 {
            rank: changed(o_rank, b_rank, c_rank),
            percent: changed(o_percent, b_percent, c_percent),
            format: patch_format(o_format, b_format, c_format),
            stop_if_true: changed(o_stop_if_true, b_stop_if_true, c_stop_if_true),
        },
        (
            CfRuleInput::DataBar {
                min: o_min,
                max: o_max,
                positive_color: o_positive_color,
                negative_color: o_negative_color,
                is_gradient: o_is_gradient,
                show_value: o_show_value,
            },
            CfRuleInput::DataBar {
                min: b_min,
                max: b_max,
                positive_color: b_positive_color,
                negative_color: b_negative_color,
                is_gradient: b_is_gradient,
                show_value: b_show_value,
            },
            CfRuleInput::DataBar {
                min: c_min,
                max: c_max,
                positive_color: c_positive_color,
                negative_color: c_negative_color,
                is_gradient: c_is_gradient,
                show_value: c_show_value,
            },
        ) => CfRuleInput::DataBar {
            min: changed(o_min, b_min, c_min),
            max: changed(o_max, b_max, c_max),
            positive_color: changed(o_positive_color, b_positive_color, c_positive_color),
            negative_color: changed(o_negative_color, b_negative_color, c_negative_color),
            is_gradient: changed(o_is_gradient, b_is_gradient, c_is_gradient),
            show_value: changed(o_show_value, b_show_value, c_show_value),
        },
        (
            CfRuleInput::IconSet {
                thresholds: o_thresholds,
                show_value: o_show_value,
            },
            CfRuleInput::IconSet {
                thresholds: b_thresholds,
                show_value: b_show_value,
            },
            CfRuleInput::IconSet {
                thresholds: c_thresholds,
                show_value: c_show_value,
            },
        ) => CfRuleInput::IconSet {
            thresholds: patch_icons(o_thresholds, b_thresholds, c_thresholds),
            show_value: changed(o_show_value, b_show_value, c_show_value),
        },
        (
            CfRuleInput::IconRating {
                icon: o_icon,
                color: o_color,
                thresholds: o_thresholds,
                show_value: o_show_value,
            },
            CfRuleInput::IconRating {
                icon: b_icon,
                color: b_color,
                thresholds: b_thresholds,
                show_value: b_show_value,
            },
            CfRuleInput::IconRating {
                icon: c_icon,
                color: c_color,
                thresholds: c_thresholds,
                show_value: c_show_value,
            },
        ) => CfRuleInput::IconRating {
            icon: changed(o_icon, b_icon, c_icon),
            color: changed(o_color, b_color, c_color),
            thresholds: changed(o_thresholds, b_thresholds, c_thresholds),
            show_value: changed(o_show_value, b_show_value, c_show_value),
        },
        _ => current.clone(), // An explicit rule-family change replaces that family.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironcalc_base::types::DxfFont;
    #[test]
    fn format_edit_preserves_hidden_fields_and_explicit_false() {
        let original = Dxf {
            font: Some(DxfFont {
                i: Some(false),
                strike: Some(true),
                sz: Some(18),
                ..Default::default()
            }),
            ..Default::default()
        };
        let baseline = Dxf::default();
        let current = Dxf {
            font: Some(DxfFont {
                b: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let result = patch_format(&original, &baseline, &current);
        let font = result.font.expect("original font remains present");
        assert_eq!(
            (font.b, font.i, font.strike, font.sz),
            (Some(true), Some(false), Some(true), Some(18))
        );
    }
    #[test]
    fn unchanged_projection_preserves_complete_source() {
        let source = CfRuleInput::DataBar {
            min: Some(Cfvo::Number(-5.0)),
            max: Some(Cfvo::Number(10.0)),
            positive_color: Color::Theme(4, 0.0),
            negative_color: Color::None,
            is_gradient: false,
            show_value: false,
        };
        let mut projection = source.clone();
        if let CfRuleInput::DataBar { positive_color, .. } = &mut projection {
            *positive_color = Color::Rgb("#123456".into());
        }
        assert_eq!(patch(&source, &projection, &projection), source);
    }
    #[test]
    fn changing_one_icon_preserves_other_colors_and_strict_bounds() {
        use ironcalc_base::cf_types::Icon;
        let original = vec![IconThreshold {
            icon: Icon::Star,
            cfvo: Cfvo::Number(5.0),
            color: Color::Theme(4, 0.3),
            is_strict: false,
        }];
        let mut baseline = original.clone();
        baseline[0].color = Color::Rgb("#123456".into());
        let mut current = baseline.clone();
        current[0].icon = Icon::Heart;
        let result = patch_icons(&original, &baseline, &current);
        assert_eq!(result[0].color, original[0].color);
        assert_eq!(result[0].cfvo, original[0].cfvo);
        assert!(!result[0].is_strict);
        assert_eq!(result[0].icon, Icon::Heart);
    }
    #[test]
    fn threshold_rejects_invalid_text_without_defaulting() {
        for raw in ["", "2abc", "NaN", "inf", "1e999"] {
            assert!(threshold("number", raw).is_err(), "{raw}");
        }
        for raw in ["-1", "101"] {
            assert!(threshold("percent", raw).is_err());
        }
        assert_eq!(threshold("number", " -5 "), Ok(Some(Cfvo::Number(-5.0))));
    }
    #[test]
    fn scale_edits_and_midpoint_changes_preserve_other_source_fields() {
        let original = vec![
            ColorScaleThreshold {
                cfvo: Cfvo::Number(-5.0),
                color: Color::Theme(4, 0.3),
            },
            ColorScaleThreshold {
                cfvo: Cfvo::Percentile(40.0),
                color: Color::Theme(5, 0.0),
            },
            ColorScaleThreshold {
                cfvo: Cfvo::Formula("=$D$8".into()),
                color: Color::Theme(6, 0.0),
            },
        ];
        let mut baseline = original.clone();
        for stop in &mut baseline {
            stop.color = Color::Rgb("#123456".into());
        }
        let mut current = baseline.clone();
        current[1].cfvo = Cfvo::Percentile(60.0);
        let patched = patch_scale(&original, &baseline, &current);
        assert_eq!(patched[0], original[0]);
        assert_eq!(patched[2], original[2]);
        assert_eq!(patched[1].color, original[1].color);
        let two = patch_scale(
            &original,
            &baseline,
            &[baseline[0].clone(), baseline[2].clone()],
        );
        assert_eq!(two, vec![original[0].clone(), original[2].clone()]);
        let two_baseline = vec![baseline[0].clone(), baseline[2].clone()];
        let inserted = patch_scale(&two, &two_baseline, &current);
        assert_eq!(inserted[0], original[0]);
        assert_eq!(inserted[2], original[2]);
        assert_eq!(inserted[1], current[1]);
    }

    #[test]
    fn threshold_validation_compares_only_matching_units() {
        assert!(validate_order([&Cfvo::Number(10.0), &Cfvo::Number(-5.0)]).is_err());
        assert!(validate_order([&Cfvo::Percent(67.0), &Cfvo::Percent(33.0)]).is_err());
        assert!(validate_order([&Cfvo::Percentile(101.0)]).is_err());
        assert!(validate_order([&Cfvo::Number(f64::NAN)]).is_err());
        assert!(
            validate_order([
                &Cfvo::Number(50.0),
                &Cfvo::Percent(10.0),
                &Cfvo::Formula("=$A$1".into())
            ])
            .is_ok()
        );
        assert!(validate_order([&Cfvo::Number(10.0), &Cfvo::Number(10.0)]).is_ok());
    }
}
