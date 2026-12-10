//! Read-only manager data. Coverage compares bounds; it never visits cells.

use ironcalc_base::{
    UserModel,
    cf_types::{
        CfRule, Cfvo, ConditionalFormattingView, Icon, PeriodType, TextOperator, ValueOperator,
    },
    types::{Color, Dxf},
};

use crate::{coord::CellArea, model::style_types::HexColor};

use super::{
    commands::SourceSnapshot, lifecycle::DraftOwner, list::cf_rule_to_input, ranges::parse_ranges,
};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ManagerRules {
    pub owner: DraftOwner,
    pub source: SourceSnapshot,
    pub rows: Vec<RuleRow>,
}

impl ManagerRules {
    pub fn read(model: &UserModel<'_>, owner: DraftOwner) -> Result<Self, String> {
        let source = SourceSnapshot::capture(model, owner.sheet)?;
        let rows = model
            .get_conditional_formatting_list(owner.sheet)?
            .into_iter()
            .enumerate()
            .map(|(position, view)| {
                let format =
                    model.get_dxf_for_conditional_formatting(owner.sheet, view.index as u32)?;
                Ok(RuleRow::new(view, position + 1, format.as_ref(), |color| {
                    model.resolve_color(color)
                }))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            owner,
            source,
            rows,
        })
    }

    pub fn check(
        &self,
        model: &UserModel<'_>,
        workbook: u64,
        structure: u64,
        index: u32,
    ) -> Result<(), String> {
        self.owner.validate(workbook, structure)?;
        self.source.check_source(model, Some(index))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RuleRow {
    pub view: ConditionalFormattingView,
    pub position: usize,
    pub description: String,
    pub flags: Vec<String>,
    pub areas: Result<Vec<CellArea>, String>,
    pub editable: bool,
    pub sample: FormatSample,
}

impl RuleRow {
    fn new(
        view: ConditionalFormattingView,
        position: usize,
        format: Option<&Dxf>,
        resolve: impl Fn(&Color) -> String,
    ) -> Self {
        let editable =
            cf_rule_to_input(&view.cf_rule, format.cloned().unwrap_or_default()).is_some();
        let mut flags = flags(&view.cf_rule);
        if let Some(format) = format {
            if format.border.is_some() {
                flags.push("Border".into());
            }
            if format.alignment.is_some() {
                flags.push("Alignment".into());
            }
            if let Some(number) = &format.num_fmt {
                flags.push(format!("Number format: {}", number.format_code));
            }
        }
        Self {
            description: description(&view.cf_rule),
            flags,
            areas: parse_ranges(&view.range),
            editable,
            sample: sample(&view.cf_rule, format, resolve),
            view,
            position,
        }
    }

    pub fn covers(&self, selection: &[CellArea]) -> bool {
        self.areas
            .as_ref()
            .is_ok_and(|areas| covers(areas, selection))
    }

    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || format!(
                "{} {} {}",
                self.description,
                self.view.range,
                self.flags.join(" ")
            )
            .to_lowercase()
            .contains(&query)
    }
}

pub(super) fn covers(areas: &[CellArea], selected: &[CellArea]) -> bool {
    selected.iter().any(|selection| {
        let selection = selection.normalized();
        areas.iter().any(|area| {
            area.r1 <= selection.r2
                && area.r2 >= selection.r1
                && area.c1 <= selection.c2
                && area.c2 >= selection.c1
        })
    })
}

fn threshold(value: &Cfvo) -> String {
    match value {
        Cfvo::Min => "Minimum".into(),
        Cfvo::Max => "Maximum".into(),
        Cfvo::Number(value) => value.to_string(),
        Cfvo::Percent(value) => format!("{value}%"),
        Cfvo::Percentile(value) => format!("Percentile {value}"),
        Cfvo::Formula(value) => value.clone(),
    }
}

pub(super) fn description(rule: &CfRule) -> String {
    match rule {
        CfRule::CellIs {
            operator,
            formula,
            formula2,
            ..
        } => {
            let operator = match operator {
                ValueOperator::Equal => "equals",
                ValueOperator::NotEqual => "does not equal",
                ValueOperator::GreaterThan => "is greater than",
                ValueOperator::GreaterThanOrEqual => "is at least",
                ValueOperator::LessThan => "is less than",
                ValueOperator::LessThanOrEqual => "is at most",
                ValueOperator::Between => "is between",
                ValueOperator::NotBetween => "is not between",
            };
            let second = formula2
                .as_ref()
                .map(|value| format!(" and {value}"))
                .unwrap_or_default();
            format!("Cell value {operator} {formula}{second}")
        }
        CfRule::Formula { formula, .. } => format!("Formula: {formula}"),
        CfRule::Text {
            operator, value, ..
        } => {
            let operator = match operator {
                TextOperator::Contains => "contains",
                TextOperator::DoesNotContain => "does not contain",
                TextOperator::BeginsWith => "begins with",
                TextOperator::EndsWith => "ends with",
                TextOperator::Equals => "equals",
            };
            format!("Text {operator} \"{value}\"")
        }
        CfRule::TimePeriod {
            time_period,
            date1,
            date2,
            ..
        } => {
            let period = match time_period {
                PeriodType::Between => "between",
                PeriodType::NotBetween => "not between",
                PeriodType::Yesterday => "yesterday",
                PeriodType::Today => "today",
                PeriodType::Tomorrow => "tomorrow",
                PeriodType::Last7Days => "in the last 7 days",
                PeriodType::Next7Days => "in the next 7 days",
                PeriodType::LastWeek => "last week",
                PeriodType::ThisWeek => "this week",
                PeriodType::NextWeek => "next week",
                PeriodType::LastMonth => "last month",
                PeriodType::ThisMonth => "this month",
                PeriodType::NextMonth => "next month",
                PeriodType::LastYear => "last year",
                PeriodType::ThisYear => "this year",
                PeriodType::NextYear => "next year",
            };
            let dates = [date1.as_deref(), date2.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" and ");
            format!("Date {period} {dates}").trim_end().into()
        }
        CfRule::DuplicateValues { .. } => "Duplicate values".into(),
        CfRule::UniqueValues { .. } => "Unique values".into(),
        CfRule::Blanks { .. } => "Blank cells".into(),
        CfRule::NotBlanks { .. } => "Nonblank cells".into(),
        CfRule::Errors { .. } => "Cells with errors".into(),
        CfRule::NoErrors { .. } => "Cells without errors".into(),
        CfRule::AboveAverage { .. } => "Values above average".into(),
        CfRule::BelowAverage { .. } => "Values below average".into(),
        CfRule::Top10 { rank, percent, .. } => {
            format!("Top {rank}{}", if *percent { "%" } else { " values" })
        }
        CfRule::Bottom10 { rank, percent, .. } => {
            format!("Bottom {rank}{}", if *percent { "%" } else { " values" })
        }
        CfRule::ColorScale { thresholds } => format!(
            "Color scale: {}",
            thresholds
                .iter()
                .map(|stop| threshold(&stop.cfvo))
                .collect::<Vec<_>>()
                .join(" → ")
        ),
        CfRule::DataBar {
            min,
            max,
            is_gradient,
            ..
        } => format!(
            "{} data bar: {} to {}",
            if *is_gradient { "Gradient" } else { "Solid" },
            min.as_ref().map(threshold).unwrap_or("Automatic".into()),
            max.as_ref().map(threshold).unwrap_or("Automatic".into())
        ),
        CfRule::IconSet { thresholds, .. } => format!(
            "Icon set: {}",
            thresholds
                .iter()
                .map(|stop| format!(
                    "{} {} {}",
                    icon_symbol(&stop.icon),
                    if stop.is_strict { "≥" } else { ">" },
                    threshold(&stop.cfvo)
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
        CfRule::IconRating {
            icon, thresholds, ..
        } => format!(
            "{} rating: {}",
            icon_symbol(icon),
            thresholds
                .iter()
                .map(|(value, strict)| format!(
                    "{} {}",
                    if *strict { "≥" } else { ">" },
                    threshold(value)
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    }
}

fn flags(rule: &CfRule) -> Vec<String> {
    match rule {
        CfRule::ColorScale { .. } => vec![],
        CfRule::DataBar { show_value, .. }
        | CfRule::IconSet { show_value, .. }
        | CfRule::IconRating { show_value, .. } => vec![if *show_value {
            "Values shown".into()
        } else {
            "Values hidden".into()
        }],
        CfRule::CellIs { stop_if_true, .. }
        | CfRule::Formula { stop_if_true, .. }
        | CfRule::Text { stop_if_true, .. }
        | CfRule::TimePeriod { stop_if_true, .. }
        | CfRule::DuplicateValues { stop_if_true, .. }
        | CfRule::UniqueValues { stop_if_true, .. }
        | CfRule::Blanks { stop_if_true, .. }
        | CfRule::NotBlanks { stop_if_true, .. }
        | CfRule::Errors { stop_if_true, .. }
        | CfRule::NoErrors { stop_if_true, .. }
        | CfRule::AboveAverage { stop_if_true, .. }
        | CfRule::BelowAverage { stop_if_true, .. }
        | CfRule::Top10 { stop_if_true, .. }
        | CfRule::Bottom10 { stop_if_true, .. } => {
            if *stop_if_true {
                vec!["Stop if true".into()]
            } else {
                vec![]
            }
        }
    }
}

pub(super) fn icon_symbol(icon: &Icon) -> &'static str {
    match icon {
        Icon::ArrowUp => "↑",
        Icon::ArrowRight => "→",
        Icon::ArrowDown => "↓",
        Icon::ArrowAngleUp => "↗",
        Icon::ArrowAngleDown => "↘",
        Icon::Circle => "●",
        Icon::TriangleUp | Icon::TriangleUpFilled => "▲",
        Icon::TriangleDown | Icon::TriangleDownFilled => "▼",
        Icon::FlatRectangle => "▬",
        Icon::Rhombus => "◆",
        Icon::Flag => "⚑",
        Icon::Check => "✓",
        Icon::Cross => "✕",
        Icon::Exclamation => "!",
        Icon::Star => "★",
        Icon::Heart => "♥",
        Icon::ThumbsUp => "👍",
        Icon::ThumbsDown => "👎",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum FormatSample {
    Text { style: String },
    Scale { style: String },
    Bar { style: String },
    Icons(Vec<(String, String)>),
}

fn sample(rule: &CfRule, format: Option<&Dxf>, resolve: impl Fn(&Color) -> String) -> FormatSample {
    let color = |value: &Color| {
        HexColor::new(resolve(value))
            .ok()
            .filter(|value| !value.as_str().is_empty())
            .map(|value| value.to_string())
            .unwrap_or_else(|| "transparent".into())
    };
    match rule {
        CfRule::ColorScale { thresholds } => {
            let colors = thresholds
                .iter()
                .map(|stop| color(&stop.color))
                .collect::<Vec<_>>();
            let background = match colors.as_slice() {
                [] => "transparent".into(),
                [only] => only.clone(),
                _ => format!("linear-gradient(to right, {})", colors.join(", ")),
            };
            FormatSample::Scale {
                style: format!("background:{background}"),
            }
        }
        CfRule::DataBar {
            positive_color,
            negative_color,
            is_gradient,
            ..
        } => {
            let positive = color(positive_color);
            let negative = color(negative_color);
            let stops = if *is_gradient {
                format!("transparent, {negative} 40%, transparent 40%, {positive} 40%, transparent")
            } else {
                format!(
                    "{negative} 0%, {negative} 40%, {positive} 40%, {positive} 85%, transparent 85%"
                )
            };
            FormatSample::Bar {
                style: format!("background:linear-gradient(to right, {stops})"),
            }
        }
        CfRule::IconSet { thresholds, .. } => FormatSample::Icons(
            thresholds
                .iter()
                .map(|stop| (icon_symbol(&stop.icon).into(), color(&stop.color)))
                .collect(),
        ),
        CfRule::IconRating {
            icon,
            color: value,
            thresholds,
            ..
        } => FormatSample::Icons(vec![(
            icon_symbol(icon).repeat(thresholds.len().min(5)),
            color(value),
        )]),
        _ => {
            let mut style = String::new();
            if let Some(format) = format {
                if let Some(fill) = &format.fill {
                    style.push_str(&format!("background-color:{};", color(&fill.color)));
                }
                if let Some(font) = &format.font {
                    if font.color.is_some() {
                        style.push_str(&format!("color:{};", color(&font.color)));
                    }
                    if font.b == Some(true) {
                        style.push_str("font-weight:700;");
                    }
                    if font.i == Some(true) {
                        style.push_str("font-style:italic;");
                    }
                    let mut decorations = vec![];
                    if font.u == Some(true) {
                        decorations.push("underline");
                    }
                    if font.strike == Some(true) {
                        decorations.push("line-through");
                    }
                    if !decorations.is_empty() {
                        style.push_str(&format!("text-decoration:{};", decorations.join(" ")));
                    }
                }
            }
            FormatSample::Text { style }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coord::{LAST_COLUMN, LAST_ROW};

    #[test]
    fn rating_summary_uses_engine_inclusive_flags_and_count() {
        // The pinned engine treats true as inclusive, despite the field name.
        let rule = CfRule::IconRating {
            icon: Icon::Star,
            color: Color::None,
            thresholds: vec![(Cfvo::Number(10.0), true), (Cfvo::Number(20.0), false)],
            show_value: true,
        };
        assert_eq!(description(&rule), "★ rating: ≥ 10; > 20");
        assert_eq!(
            sample(&rule, None, |_| String::new()),
            FormatSample::Icons(vec![("★★".into(), "transparent".into())])
        );
    }

    #[test]
    fn imported_manager_preserves_every_rule_and_workbook_bytes() -> Result<(), String> {
        let workbook = ironcalc::import::load_from_xlsx_bytes(
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/IronCalc/xlsx/tests/conditional_formatting/cf_tests.xlsx"
            )),
            "CF fixture",
            "en",
            "UTC",
        )
        .map_err(|error| error.to_string())?;
        let model = UserModel::from_model(ironcalc_base::Model::from_workbook(workbook, "en")?);
        let before = model.to_bytes();
        let stored = model.get_conditional_formatting_list(0)?;
        let data = ManagerRules::read(
            &model,
            DraftOwner {
                workbook: 0,
                structure: 0,
                sheet: 0,
            },
        )?;
        assert_eq!(data.rows.len(), 18);
        assert_eq!(
            data.rows
                .iter()
                .map(|row| row.view.clone())
                .collect::<Vec<_>>(),
            stored
        );
        assert!(data.rows.iter().all(|row| !row.description.is_empty()));
        assert_eq!(model.to_bytes(), before);
        Ok(())
    }

    #[test]
    fn manager_read_failure_is_distinct_from_an_empty_sheet() -> Result<(), String> {
        let model = UserModel::new_empty("CF", "en", "UTC", "en")?;
        let owner = DraftOwner {
            workbook: 0,
            structure: 0,
            sheet: 0,
        };
        assert!(ManagerRules::read(&model, owner)?.rows.is_empty());
        assert!(ManagerRules::read(&model, DraftOwner { sheet: 9, ..owner }).is_err());
        Ok(())
    }

    #[test]
    fn coverage_uses_all_areas_and_inclusive_bounds() {
        let areas = parse_ranges("A1:B3 D20:D65 XFD1048576").expect("Valid areas");
        assert!(covers(
            &areas,
            &[CellArea::from_cell(1, 3), CellArea::from_cell(37, 4)]
        ));
        assert!(covers(&areas, &[CellArea::from_cell(65, 4)]));
        assert!(!covers(
            &areas,
            &[CellArea::from_cell(66, 4), CellArea::from_cell(19, 4)]
        ));
        assert!(covers(
            &areas,
            &[CellArea {
                r1: LAST_ROW,
                c1: LAST_COLUMN,
                r2: 1,
                c2: 1
            }]
        ));
    }

    #[test]
    fn read_only_dates_remain_searchable_with_full_dates_and_source_position() {
        let row = RuleRow::new(
            ConditionalFormattingView {
                index: 7,
                priority: 12,
                range: "D20:D65".into(),
                cf_rule: CfRule::TimePeriod {
                    time_period: PeriodType::Between,
                    date1: Some("2026-01-01".into()),
                    date2: Some("2026-12-31".into()),
                    dxf_id: 0,
                    stop_if_true: true,
                },
            },
            8,
            Some(&Dxf::default()),
            |_| "".into(),
        );
        assert!(!row.editable);
        assert!(row.matches("2026-12-31"));
        assert!(row.matches("stop IF true"));
        assert_eq!(row.position, 8);
        assert!(row.matches("d20:d65"));
    }

    #[test]
    fn invalid_coverage_does_not_hide_imported_rule() {
        let row = RuleRow::new(
            ConditionalFormattingView {
                index: 0,
                priority: 1,
                range: "A1 INVALID".into(),
                cf_rule: CfRule::Blanks {
                    dxf_id: 0,
                    stop_if_true: false,
                },
            },
            1,
            None,
            |_| "".into(),
        );
        assert!(row.areas.is_err());
        assert!(row.matches("blank"));
        assert!(!row.covers(&[CellArea::from_cell(1, 1)]));
    }

    #[test]
    fn samples_resolve_theme_colors_and_reject_css_injection() {
        let rule = CfRule::DataBar {
            min: Some(Cfvo::Number(-5.0)),
            max: Some(Cfvo::Number(10.0)),
            positive_color: Color::Theme(4, 0.0),
            negative_color: Color::Rgb("red;position:fixed".into()),
            is_gradient: false,
            show_value: false,
        };
        let FormatSample::Bar { style } = sample(&rule, None, |value| match value {
            Color::Theme(..) => "#123456".into(),
            Color::Rgb(value) => value.clone(),
            Color::None => String::new(),
        }) else {
            panic!("Data bars have a bar sample")
        };
        assert!(style.contains("#123456"));
        assert!(!style.contains("position"));
        assert!(description(&rule).contains("-5 to 10"));
    }
}
