//! `handle_mouseup`: commit drag -> emit events, reset to Idle.

use leptos::prelude::*;

use super::formula_ref::commit_formula_ref_drag;
use crate::coord::{CellArea, SheetRange};
use crate::events::{ContentEvent, SpreadsheetEvent};
use crate::input::error::StructError;
use crate::model::{EvaluationMode, try_mutate};
use crate::state::{DragState, ModelStore, StatusMessage, WorkbookState};

/// re-runs on release and the overlay refreshes naturally.
pub fn handle_mouseup(_ev: web_sys::MouseEvent, model: ModelStore, state: WorkbookState) {
    state.autoscroll.cancel();
    let was_pointing = matches!(state.drag.get_untracked(), DragState::Pointing { .. });

    if let DragState::DraggingFormulaRef {
        ref_idx, preview, ..
    } = state.drag.get_untracked()
    {
        commit_formula_ref_drag(ref_idx, preview, model, state);
    }

    if let DragState::Extending { to_row, to_col } = state.drag.get_untracked()
        && crate::input::nav::require_single_area(model, &state)
    {
        // The same normalization the ghost used: submitting the raw pointer cell
        // would ask the engine for an extent the preview never showed, and a
        // target inside a merge is rejected outright.
        let target = super::autofill::resolved_fill_target(model, to_row, to_col);
        match try_mutate(
            model,
            EvaluationMode::Immediate,
            |m| -> Result<(), StructError> {
                let norm = CellArea::from_view(m).normalized();
                let area = norm.to_area(m.get_selected_sheet());
                if target.row < norm.r1 || target.row > norm.r2 {
                    m.auto_fill_rows(&area, target.row)
                        .map_err(StructError::Engine)?;
                } else {
                    m.auto_fill_columns(&area, target.col)
                        .map_err(StructError::Engine)?;
                }
                Ok(())
            },
        ) {
            Ok(()) => {
                let sheet_area = model.with_value(SheetRange::from_view);
                state.emit_events([
                    SpreadsheetEvent::Content(ContentEvent::RangeChanged { sheet_area }),
                    SpreadsheetEvent::Content(ContentEvent::CalculationUpdated {
                        affected_sheets: vec![sheet_area.sheet],
                    }),
                ]);
            }
            Err(e) => state.status.set(Some(StatusMessage::Error(e.to_string()))),
        }
    }
    state.drag.set(DragState::Idle);
    // After a point-mode drag, return focus to the formula input so the user
    // can continue typing the formula without clicking again.
    if was_pointing {
        state.refocus_formula_input();
    }
}
