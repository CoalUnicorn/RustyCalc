//! Checked CF commands. The caller retains its draft until a command succeeds.

use ironcalc_base::{
    UserModel,
    cf_types::{CfRule, CfRuleInput, Cfvo, ConditionalFormattingView},
    types::Dxf,
};

use super::{list::cf_rule_to_input, ranges::parse_ranges};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourceSnapshot {
    sheet: u32,
    rules: Vec<ConditionalFormattingView>,
    formats: Vec<Option<Dxf>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApplyOutcome {
    Unchanged,
    Changed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PriorityMove {
    Raise,
    Lower,
}

impl SourceSnapshot {
    pub(super) fn duplicate(
        &self,
        model: &UserModel<'_>,
        index: u32,
    ) -> Result<(String, CfRuleInput), String> {
        self.check_source(model, Some(index))?;
        let position = self
            .rules
            .iter()
            .position(|rule| rule.index == index as usize)
            .ok_or("The rule no longer exists")?;
        let view = &self.rules[position];
        let rule = cf_rule_to_input(
            &view.cf_rule,
            self.formats[position].clone().unwrap_or_default(),
        )
        .ok_or("This imported rule is read-only")?;
        Ok((view.range.clone(), rule))
    }

    pub(super) fn can_move(&self, index: u32, direction: PriorityMove) -> bool {
        let Some(rule) = self.rules.iter().find(|rule| rule.index == index as usize) else {
            return false;
        };
        self.rules.iter().any(|other| match direction {
            PriorityMove::Raise => other.priority > rule.priority,
            PriorityMove::Lower => other.priority < rule.priority,
        })
    }

    pub(super) fn move_priority(
        &self,
        model: &mut UserModel<'_>,
        index: u32,
        direction: PriorityMove,
    ) -> Result<ApplyOutcome, String> {
        self.check_source(model, Some(index))?;
        if !self.rules.iter().any(|rule| rule.index == index as usize) {
            return Err("The rule no longer exists".into());
        }
        if !self.can_move(index, direction) {
            return Ok(ApplyOutcome::Unchanged);
        }
        match direction {
            PriorityMove::Raise => {
                model.raise_conditional_formatting_priority(self.sheet, index)?
            }
            PriorityMove::Lower => {
                model.lower_conditional_formatting_priority(self.sheet, index)?
            }
        }
        Ok(ApplyOutcome::Changed)
    }

    pub(crate) fn capture(model: &UserModel<'_>, sheet: u32) -> Result<Self, String> {
        let rules = model.get_conditional_formatting_list(sheet)?;
        let formats = rules
            .iter()
            .map(|view| {
                let index = u32::try_from(view.index)
                    .map_err(|_| "Conditional formatting index is too large".to_string())?;
                let format = model.get_dxf_for_conditional_formatting(sheet, index)?;
                let uses_format = !matches!(
                    view.cf_rule,
                    CfRule::ColorScale { .. }
                        | CfRule::DataBar { .. }
                        | CfRule::IconSet { .. }
                        | CfRule::IconRating { .. }
                );
                if uses_format && format.is_none() {
                    return Err("The rule's differential format is unavailable".to_string());
                }
                Ok(format)
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            sheet,
            rules,
            formats,
        })
    }

    pub(crate) fn check_source(
        &self,
        model: &UserModel<'_>,
        index: Option<u32>,
    ) -> Result<(), String> {
        let current = Self::capture(model, self.sheet)?;
        if index.is_some() && current != *self {
            return Err("Conditional formatting rules changed. Discard this draft and choose the rule again.".into());
        }
        Ok(())
    }

    /// Validate without entering the host mutation wrapper, which resumes
    /// evaluation even when its closure makes no change.
    pub(crate) fn prepare(
        &self,
        model: &UserModel<'_>,
        index: Option<u32>,
        range: &str,
        rule: &CfRuleInput,
    ) -> Result<ApplyOutcome, String> {
        parse_ranges(range)?;
        match rule {
            CfRuleInput::ColorScale { thresholds } => {
                super::draft::validate_order(thresholds.iter().map(|stop| &stop.cfvo))?
            }
            CfRuleInput::IconSet { thresholds, .. } => {
                super::draft::validate_order(thresholds.iter().map(|stop| &stop.cfvo))?
            }
            CfRuleInput::IconRating { thresholds, .. } => {
                super::draft::validate_order(thresholds.iter().map(|(value, _)| value))?
            }
            _ => (),
        }
        if let CfRuleInput::DataBar {
            min: Some(min),
            max: Some(max),
            ..
        } = rule
        {
            let comparable = match (min, max) {
                (Cfvo::Number(min), Cfvo::Number(max))
                | (Cfvo::Percent(min), Cfvo::Percent(max))
                | (Cfvo::Percentile(min), Cfvo::Percentile(max)) => Some((min, max)),
                _ => None,
            };
            if comparable.is_some_and(|(min, max)| min > max) {
                return Err("The minimum cannot exceed the maximum".to_string());
            }
        }
        let current = Self::capture(model, self.sheet)?;
        if let Some(index) = index {
            if current != *self {
                return Err(
                    "Conditional formatting rules changed. Reload the rule before saving."
                        .to_string(),
                );
            }
            let position = self
                .rules
                .iter()
                .position(|view| view.index == index as usize)
                .ok_or_else(|| "The conditional formatting rule no longer exists".to_string())?;
            let source = &self.rules[position];
            let original = cf_rule_to_input(
                &source.cf_rule,
                self.formats[position].clone().unwrap_or_default(),
            )
            .ok_or_else(|| "This conditional formatting rule is read-only".to_string())?;
            if source.range == range && original == *rule {
                return Ok(ApplyOutcome::Unchanged);
            }
        }
        Ok(ApplyOutcome::Changed)
    }

    /// Recheck the source immediately before interpreting its storage index.
    /// Workbook and structure generations remain the host's lifecycle checks.
    pub(crate) fn apply(
        &self,
        model: &mut UserModel<'_>,
        index: Option<u32>,
        range: &str,
        rule: CfRuleInput,
    ) -> Result<ApplyOutcome, String> {
        if self.prepare(model, index, range, &rule)? == ApplyOutcome::Unchanged {
            return Ok(ApplyOutcome::Unchanged);
        }
        if let Some(index) = index {
            model.update_conditional_formatting(self.sheet, index, range, rule)?;
        } else {
            model.add_conditional_formatting(self.sheet, range, rule)?;
        }
        Ok(ApplyOutcome::Changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> UserModel<'static> {
        UserModel::new_empty("CF commands", "en", "UTC", "en")
            .expect("The test locale and timezone are valid")
    }

    fn rule() -> CfRuleInput {
        CfRuleInput::Blanks {
            format: Dxf::default(),
            stop_if_true: false,
        }
    }

    #[test]
    fn unchanged_apply_does_not_add_history() -> Result<(), String> {
        let mut model = model();
        model.add_conditional_formatting(0, "A1:B2 D4", rule())?;
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        assert_eq!(
            snapshot.apply(&mut model, Some(0), "A1:B2 D4", rule())?,
            ApplyOutcome::Unchanged
        );
        model.undo()?;
        assert!(model.get_conditional_formatting_list(0)?.is_empty());
        assert!(!model.can_undo());
        Ok(())
    }

    #[test]
    fn engine_error_keeps_source_and_history() -> Result<(), String> {
        let mut model = model();
        model.add_conditional_formatting(0, "A1", rule())?;
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        let invalid = CfRuleInput::Formula {
            formula: "=SUM(".into(),
            format: Dxf::default(),
            stop_if_true: false,
        };
        assert!(snapshot.apply(&mut model, Some(0), "A1", invalid).is_err());
        assert_eq!(SourceSnapshot::capture(&model, 0)?, snapshot);
        model.undo()?;
        assert!(!model.can_undo());
        Ok(())
    }

    #[test]
    fn update_is_one_undo_step_and_redoes() -> Result<(), String> {
        let mut model = model();
        model.add_conditional_formatting(0, "A1", rule())?;
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        snapshot.apply(&mut model, Some(0), "B2", rule())?;
        model.undo()?;
        assert_eq!(model.get_conditional_formatting_list(0)?, snapshot.rules);
        model.redo()?;
        assert_eq!(model.get_conditional_formatting_list(0)?[0].range, "B2");
        model.undo()?;
        model.undo()?;
        assert!(!model.can_undo());
        assert!(model.get_conditional_formatting_list(0)?.is_empty());
        Ok(())
    }

    #[test]
    fn deletion_cannot_redirect_a_stale_index() -> Result<(), String> {
        let mut model = model();
        model.add_conditional_formatting(0, "A1", rule())?;
        model.add_conditional_formatting(0, "B2", rule())?;
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        model.delete_conditional_formatting(0, 0)?;
        let before = model.get_conditional_formatting_list(0)?;
        assert!(snapshot.apply(&mut model, Some(0), "C3", rule()).is_err());
        assert_eq!(model.get_conditional_formatting_list(0)?, before);
        Ok(())
    }

    #[test]
    fn invalid_area_does_not_mutate_or_add_history() -> Result<(), String> {
        let mut model = model();
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        assert!(
            snapshot
                .apply(&mut model, None, "A1 INVALID", rule())
                .is_err()
        );
        assert!(model.get_conditional_formatting_list(0)?.is_empty());
        assert!(!model.can_undo());
        Ok(())
    }

    #[test]
    fn add_is_one_history_step() -> Result<(), String> {
        let mut model = model();
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        assert_eq!(
            snapshot.apply(&mut model, None, "A1 B2", rule())?,
            ApplyOutcome::Changed
        );
        model.undo()?;
        assert!(!model.can_undo());
        assert!(model.get_conditional_formatting_list(0)?.is_empty());
        Ok(())
    }

    #[test]
    fn reversed_bar_bounds_preserve_rule_and_history() -> Result<(), String> {
        let mut model = model();
        model.add_conditional_formatting(0, "A1", rule())?;
        let snapshot = SourceSnapshot::capture(&model, 0)?;
        let bar = CfRuleInput::DataBar {
            min: Some(Cfvo::Number(10.0)),
            max: Some(Cfvo::Number(-5.0)),
            positive_color: ironcalc_base::types::Color::None,
            negative_color: ironcalc_base::types::Color::None,
            is_gradient: false,
            show_value: true,
        };
        assert!(snapshot.apply(&mut model, Some(0), "A1", bar).is_err());
        assert_eq!(model.get_conditional_formatting_list(0)?, snapshot.rules);
        model.undo()?;
        assert!(model.get_conditional_formatting_list(0)?.is_empty());
        assert!(!model.can_undo());
        Ok(())
    }
    #[test]
    fn duplicate_is_read_only_until_apply_and_adds_one_undo_step() -> Result<(), String> {
        let mut model = model();
        let input = CfRuleInput::DataBar {
            min: Some(Cfvo::Number(-5.0)),
            max: Some(Cfvo::Number(10.0)),
            positive_color: ironcalc_base::types::Color::Theme(4, 0.2),
            negative_color: ironcalc_base::types::Color::Rgb("#ff0000".into()),
            is_gradient: false,
            show_value: false,
        };
        model.add_conditional_formatting(0, "A1:A5 D4", input.clone())?;
        let source = SourceSnapshot::capture(&model, 0)?;
        let before = model.to_bytes();
        let (range, duplicate) = source.duplicate(&model, 0)?;
        assert_eq!(duplicate, input);
        assert_eq!(model.to_bytes(), before);
        source.apply(&mut model, None, &range, duplicate)?;
        assert_eq!(model.get_conditional_formatting_list(0)?.len(), 2);
        model.undo()?;
        assert_eq!(model.get_conditional_formatting_list(0)?, source.rules);
        model.redo()?;
        assert_eq!(model.get_conditional_formatting_list(0)?.len(), 2);
        Ok(())
    }

    #[test]
    fn priority_swaps_are_adjacent_and_each_has_one_history_step() -> Result<(), String> {
        let mut model = model();
        for range in ["A1", "B2", "C3"] {
            model.add_conditional_formatting(0, range, rule())?;
        }
        let source = SourceSnapshot::capture(&model, 0)?;
        assert_eq!(
            source.move_priority(&mut model, 2, PriorityMove::Raise)?,
            ApplyOutcome::Unchanged
        );
        assert_eq!(
            source.move_priority(&mut model, 0, PriorityMove::Lower)?,
            ApplyOutcome::Unchanged
        );
        source.move_priority(&mut model, 0, PriorityMove::Raise)?;
        let moved = model.get_conditional_formatting_list(0)?;
        assert_eq!(
            moved.iter().map(|rule| rule.index).collect::<Vec<_>>(),
            vec![2, 0, 1]
        );
        model.undo()?;
        assert_eq!(model.get_conditional_formatting_list(0)?, source.rules);
        model.redo()?;
        assert_eq!(model.get_conditional_formatting_list(0)?, moved);
        SourceSnapshot::capture(&model, 0)?.move_priority(&mut model, 0, PriorityMove::Lower)?;
        assert_eq!(model.get_conditional_formatting_list(0)?, source.rules);
        Ok(())
    }

    #[test]
    fn stale_duplicate_and_move_cannot_target_another_rule() -> Result<(), String> {
        let mut model = model();
        model.add_conditional_formatting(0, "A1", rule())?;
        model.add_conditional_formatting(0, "B2", rule())?;
        let source = SourceSnapshot::capture(&model, 0)?;
        model.delete_conditional_formatting(0, 0)?;
        let before = model.to_bytes();
        assert!(source.duplicate(&model, 0).is_err());
        assert!(
            source
                .move_priority(&mut model, 0, PriorityMove::Raise)
                .is_err()
        );
        assert_eq!(model.to_bytes(), before);
        Ok(())
    }

    #[test]
    fn priority_changes_preserve_overlap_and_stop_if_true_evaluation() -> Result<(), String> {
        use ironcalc_base::types::{Color, DxfFont, Fill};
        for stop in [false, true] {
            let mut model = model();
            model.set_user_input(0, 1, 1, "10")?;
            for (color, stop_if_true) in [("#ff0000", false), ("#0000ff", stop)] {
                model.add_conditional_formatting(
                    0,
                    "A1",
                    CfRuleInput::Formula {
                        formula: "=TRUE".into(),
                        format: Dxf {
                            fill: Some(Fill {
                                color: Color::Rgb(color.into()),
                            }),
                            font: (color == "#ff0000").then(|| DxfFont {
                                b: Some(true),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                        stop_if_true,
                    },
                )?;
            }
            let color = |model: &UserModel<'_>| {
                model
                    .get_extended_cell_style(0, 1, 1)
                    .map(|style| style.style.fill.color)
            };
            assert_eq!(color(&model)?, Color::Rgb("#0000ff".into()));
            assert_eq!(model.get_extended_cell_style(0, 1, 1)?.style.font.b, !stop);
            let source = SourceSnapshot::capture(&model, 0)?;
            source.move_priority(&mut model, 0, PriorityMove::Raise)?;
            assert_eq!(color(&model)?, Color::Rgb("#ff0000".into()));
            assert!(model.get_extended_cell_style(0, 1, 1)?.style.font.b);
            model.undo()?;
            assert_eq!(color(&model)?, Color::Rgb("#0000ff".into()));
            model.redo()?;
            assert_eq!(color(&model)?, Color::Rgb("#ff0000".into()));
        }
        Ok(())
    }
}
