//! Reactive overlay Memo — derives the renderer-facing `OverlayState` from
//! the model's selected view, drag state and editing state.
//!
//! Lives in a memo, not a direct Effect subscription: if the subscribe
//! Effect read drag/editing state directly, `set_drag(Selecting)` in
//! `on_mousedown` would cause an extra Effect run (and an extra render)
//! before the navigation event fires. The memo's `PartialEq` gate also
//! suppresses spurious renders: `Selecting` and `Idle` both map to the same
//! selection, so switching between them doesn't change the memo output.
//!
//! The clipboard is NOT in this memo because it lives in a `StoredValue`
//! (non-reactive). The rAF loop patches it into the request each frame so it
//! never goes stale (the original marching-ants bug).

use iron_canvas::{
    FormulaOverlay, FormulaRefColor, OverlayState, SelectionSnapshot, SheetIndex, SheetRef,
};
use iron_canvas_core::CellCoord;
use iron_canvas_core::theme::FORMULA_REF_COLORS;
use leptos::prelude::*;

use crate::components::panels::conditional_formatting::{inspection, ranges::parse_ranges};
use crate::coord::CellArea;
use crate::input::mouse::{preview_fill_extension, resolved_fill_target};
use crate::input::nav::selection_snapshot;
use crate::state::{ActiveDrawer, DragState, ModelStore, WorkbookState};

pub(super) fn reactive_overlay(state: WorkbookState, model: ModelStore) -> Memo<OverlayState> {
    Memo::new(move |_| {
        // Subscribe to the navigation bus so a selection/sheet move re-derives
        // the selection overlay; the model store itself is not reactive.
        let _ = state.events.navigation.get();
        // Sheet hide/delete can change the selected view without a navigation
        // event. Model replacement also needs a fresh selection snapshot.
        let _ = state.events.structure.get();
        let _ = state.events.format.get();
        let _ = state.current_uuid.get();

        let mut overlays = OverlayState::default();
        let view = model.with_value(|m| m.get_selected_view());
        let source = CellArea::from(view.range).normalized();
        let active = CellCoord {
            row: view.row,
            col: view.column,
        };
        let sheet_ref = SheetRef::new(
            state.workbook_generation.get_value(),
            SheetIndex::new(view.sheet),
        );
        overlays.selection_snapshot = selection_snapshot(model, &state).or_else(|| {
            SelectionSnapshot::for_single_area(sheet_ref, 0, source.into(), active).ok()
        });
        if let DragState::Extending { to_row, to_col } = state.drag.get()
            && overlays
                .selection_snapshot
                .as_ref()
                .is_some_and(|s| s.autofill_range().is_some())
        {
            let target = resolved_fill_target(model, to_row, to_col);
            overlays.autofill_preview = preview_fill_extension(source, target).map(Into::into);
        }

        let saved = state.cf_inspection.get();
        let draft = state.cf_draft_inspection.get();
        let edit = state.editing_cf_rule.get();
        if state.active_drawer.get() == Some(ActiveDrawer::ConditionalFormatting)
            && state.range_capture.get().is_none()
            && state.cf_conflict.get().is_none()
        {
            let workbook = state.workbook_generation.get_value();
            let structure = state.events.cf_structure_seq.get_value();
            if let Some(edit) = edit {
                let valid = edit.owner.validate(workbook, structure).is_ok()
                    && model
                        .with_value(|model| edit.source.check_source(model, edit.index))
                        .is_ok();
                if valid {
                    let areas = draft
                        .filter(|draft| draft.owner == edit.owner)
                        .map_or_else(|| parse_ranges(&edit.range), |draft| draft.areas);
                    if let Ok(areas) = areas {
                        overlays.range_marks = inspection::marks(edit.owner, &areas);
                    }
                }
            } else if let Some(saved) = saved
                && model.with_value(|model| saved.validate(model, workbook, structure))
            {
                overlays.range_marks = inspection::marks(saved.owner, &saved.areas);
            }
        }

        // Reading editing_cell here subscribes the memo to it. Since the
        // formula analysis derives PartialEq, the memo's PartialEq gate
        // suppresses re-renders when refs don't change (e.g. text changed but
        // no new refs produced).
        let editing_cell = state.editing_cell.get();
        if let Some(edit) = editing_cell.as_ref() {
            let dragged_ref = match state.drag.get() {
                DragState::DraggingFormulaRef {
                    ref_idx, preview, ..
                } => Some((ref_idx, preview)),
                _ => None,
            };
            for (ref_idx, reference) in edit.formula_analysis.refs().iter().enumerate() {
                let area = dragged_ref
                    .filter(|(dragged_idx, _)| *dragged_idx == ref_idx)
                    .map_or(reference.sheet_area, |(_, preview)| preview);
                overlays.formula_references.push(FormulaOverlay {
                    sheet: SheetIndex::new(area.sheet),
                    range: area.area.into(),
                    color: FormulaRefColor::new(reference.color_idx % FORMULA_REF_COLORS.len())
                        .expect("a wrapped palette index is in range"),
                });
            }
        }

        // Point-mode range for overlay painting. RefNode stores relative
        // deltas, so resolution needs the editing cell's address as anchor.
        // Cross-sheet pointing: the canvas only shows the selected sheet, so
        // the rectangle is suppressed when the pointed sheet isn't visible.
        if let (DragState::Pointing { ref_node, .. }, Some(edit)) =
            (state.drag.get(), editing_cell.as_ref())
        {
            let range = ref_node.area(&edit.address);
            if range.sheet == view.sheet {
                let color_index = overlays.formula_references.len();
                overlays.formula_references.push(FormulaOverlay {
                    sheet: SheetIndex::new(range.sheet),
                    range: range.area.into(),
                    color: FormulaRefColor::new(color_index % FORMULA_REF_COLORS.len())
                        .expect("a wrapped palette index is in range"),
                });
            }
        }

        overlays
    })
}
