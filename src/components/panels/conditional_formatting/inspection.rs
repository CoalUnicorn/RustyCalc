//! Owned projections for passive paint. The editor remains the draft authority.

use iron_canvas::{RangeMark, RangeMarkStyle};
use ironcalc_base::UserModel;
use leptos::prelude::*;

use crate::coord::CellArea;

use super::{commands::SourceSnapshot, lifecycle::DraftOwner, ranges::parse_ranges};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CfInspection {
    pub owner: DraftOwner,
    pub source: SourceSnapshot,
    pub index: u32,
    pub areas: Vec<CellArea>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CfDraftInspection {
    pub owner: DraftOwner,
    pub areas: Result<Vec<CellArea>, String>,
}

pub(crate) fn marks(owner: DraftOwner, areas: &[CellArea]) -> Vec<RangeMark> {
    areas
        .iter()
        .enumerate()
        .map(|(color_index, area)| RangeMark {
            sheet: owner.sheet,
            range: (*area).into(),
            style: RangeMarkStyle::InspectionTint,
            color_index,
        })
        .collect()
}

impl CfInspection {
    pub fn validate(&self, model: &UserModel<'_>, workbook: u64, structure: u64) -> bool {
        self.owner.validate(workbook, structure).is_ok()
            && self.source.check_source(model, Some(self.index)).is_ok()
    }
}

pub(super) fn draft_projection(owner: DraftOwner, text: &str) -> CfDraftInspection {
    CfDraftInspection {
        owner,
        areas: parse_ranges(text),
    }
}

#[component]
pub(super) fn CfAreaLabels(text: Signal<String>) -> impl IntoView {
    let areas = Memo::new(move |_| {
        let text = text.get();
        if parse_ranges(&text).is_err() {
            return Vec::new();
        }
        text.split_whitespace()
            .enumerate()
            .map(|(index, area)| (index, area.to_string()))
            .collect::<Vec<_>>()
    });
    view! {
        <span class="cfm-area-labels" aria-label="Inspection areas">
            <For each=move || areas.get() key=|(index, area)| (*index, area.clone()) children=move |(index, area)| {
                let slot = index % iron_canvas_core::theme::INSPECTION_PALETTE_SIZE + 1;
                view! {
                    <span class="cfm-area-label" style=format!("--cf-area-color:var(--palette-inspection-{slot});--cf-area-tint:var(--palette-inspection-tint-{slot})")>
                        <span class="cfm-area-swatch" aria-hidden="true"></span>
                        {format!("Area {}: {area}", index + 1)}
                    </span>
                }
            } />
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironcalc_base::{cf_types::CfRuleInput, types::Dxf};

    #[test]
    fn all_areas_keep_their_order_without_changing_the_workbook() -> Result<(), String> {
        let mut model = UserModel::new_empty("inspection", "en", "UTC", "en")?;
        model.add_conditional_formatting(
            0,
            "A20:E65 D20:D65",
            CfRuleInput::Blanks {
                format: Dxf::default(),
                stop_if_true: false,
            },
        )?;
        let before = model.to_bytes();
        let owner = DraftOwner {
            workbook: 2,
            structure: 4,
            sheet: 0,
        };
        let inspected = CfInspection {
            owner,
            source: SourceSnapshot::capture(&model, 0)?,
            index: 0,
            areas: parse_ranges("A20:E65 D20:D65")?,
        };
        assert!(inspected.validate(&model, 2, 4));
        assert!(!inspected.validate(&model, 3, 4));
        assert!(!inspected.validate(&model, 2, 5));
        let marks = marks(owner, &inspected.areas);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].color_index, 0);
        assert_eq!(marks[1].color_index, 1);
        assert_eq!(marks[1].range.first.row, 20);
        assert_eq!(marks[1].range.first.col, 4);
        assert_eq!(model.to_bytes(), before);
        model.delete_conditional_formatting(0, 0)?;
        assert!(!inspected.validate(&model, 2, 4));
        Ok(())
    }

    #[test]
    fn invalid_draft_ranges_never_leave_partial_marks() {
        let owner = DraftOwner {
            workbook: 1,
            structure: 1,
            sheet: 0,
        };
        assert!(draft_projection(owner, "A1:B2 INVALID").areas.is_err());
        assert_eq!(
            draft_projection(owner, "D8:B2 F4")
                .areas
                .expect("valid areas")
                .len(),
            2
        );
    }
}
