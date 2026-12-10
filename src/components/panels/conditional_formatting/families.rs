//! Editor families and explicit preset payloads. Presets do not write to the model.
use ironcalc_base::cf_types::{Cfvo, ColorScaleThreshold, Icon, IconThreshold};
use ironcalc_base::types::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Family {
    Cells,
    Scales,
    Bars,
    Icons,
}
impl Family {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Cells, "Cell rules"),
        (Self::Scales, "Color scales"),
        (Self::Bars, "Data bars"),
        (Self::Icons, "Icons / ratings"),
    ];
    pub fn of(kind: &str) -> Self {
        match kind {
            "color_scale" => Self::Scales,
            "data_bar" => Self::Bars,
            "icon_set" | "icon_rating" => Self::Icons,
            _ => Self::Cells,
        }
    }
}

pub(super) const SCALE_PRESETS: [(&str, [&str; 3]); 3] = [
    ("Green to red", ["#63be7b", "#ffeb84", "#f8696b"]),
    ("Red to green", ["#f8696b", "#ffeb84", "#63be7b"]),
    ("Blue to red", ["#5a8ac6", "#ffffff", "#f8696b"]),
];
pub(super) fn scale_preset(index: usize, three: bool) -> Vec<ColorScaleThreshold> {
    let colors = SCALE_PRESETS[index].1;
    let mut stops = vec![ColorScaleThreshold {
        cfvo: Cfvo::Min,
        color: Color::Rgb(colors[0].into()),
    }];
    if three {
        stops.push(ColorScaleThreshold {
            cfvo: Cfvo::Percentile(50.0),
            color: Color::Rgb(colors[1].into()),
        });
    }
    stops.push(ColorScaleThreshold {
        cfvo: Cfvo::Max,
        color: Color::Rgb(colors[2].into()),
    });
    stops
}

pub(super) const BAR_PRESETS: [(&str, &str, &str); 3] = [
    ("Blue / red", "#638ec6", "#ff0000"),
    ("Green / red", "#63be7b", "#f8696b"),
    ("Purple / orange", "#8064a2", "#f79646"),
];
pub(super) const ICON_PRESETS: [&str; 3] = ["Arrows", "Traffic lights", "Symbols"];
pub(super) fn icon_preset(index: usize) -> Vec<IconThreshold> {
    let icons = match index {
        1 => [Icon::Circle, Icon::Circle, Icon::Circle],
        2 => [Icon::Cross, Icon::Exclamation, Icon::Check],
        _ => [Icon::ArrowDown, Icon::ArrowRight, Icon::ArrowUp],
    };
    icons
        .into_iter()
        .zip([0.0, 33.0, 67.0])
        .zip(["#e53935", "#fb8c00", "#43a047"])
        .map(|((icon, value), color)| IconThreshold {
            icon,
            cfvo: Cfvo::Percent(value),
            color: Color::Rgb(color.into()),
            is_strict: true,
        })
        .collect()
}

/// Keep storage order intact; the same adapter reverses the presentation order back.
pub(super) fn high_to_low<T: Clone>(rows: &[T]) -> Vec<T> {
    rows.iter().rev().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironcalc_base::{UserModel, cf_types::CfRuleInput};

    #[test]
    fn icon_adapter_is_reversible_and_presets_follow_engine_boundaries() -> Result<(), String> {
        for preset in 0..ICON_PRESETS.len() {
            let thresholds = icon_preset(preset);
            assert_eq!(high_to_low(&high_to_low(&thresholds)), thresholds);
            for inclusive in [false, true] {
                let mut stops = thresholds.clone();
                stops[1].cfvo = Cfvo::Number(10.0);
                stops[1].is_strict = inclusive;
                stops[0].cfvo = Cfvo::Number(0.0);
                stops[2].cfvo = Cfvo::Number(20.0);
                let mut model = UserModel::new_empty("icons", "en", "UTC", "en")?;
                for (row, value) in [(1, "9.99"), (2, "10"), (3, "10.01")] {
                    model.set_user_input(0, row, 1, value)?;
                }
                model.add_conditional_formatting(
                    0,
                    "A1:A3",
                    CfRuleInput::IconSet {
                        thresholds: stops.clone(),
                        show_value: false,
                    },
                )?;
                for (row, index) in [(1, 0), (2, usize::from(inclusive)), (3, 1)] {
                    let icon = model
                        .get_extended_cell_style(0, row, 1)?
                        .icon
                        .expect("numeric cells have icons");
                    assert_eq!(icon.icon, stops[index].icon);
                    assert_eq!(icon.color, stops[index].color);
                    assert!(!icon.show_value);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn scale_presets_keep_both_endpoints_with_an_explicit_midpoint() {
        for index in 0..SCALE_PRESETS.len() {
            let two = scale_preset(index, false);
            let three = scale_preset(index, true);
            assert_eq!(two[0], three[0]);
            assert_eq!(two[1], three[2]);
            assert_eq!(three[1].cfvo, Cfvo::Percentile(50.0));
        }
    }
}
