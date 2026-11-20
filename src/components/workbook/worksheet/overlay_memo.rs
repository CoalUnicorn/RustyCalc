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
    AreaId, FormulaOverlay, FormulaRefColor, OverlayState, SelectionArea, SelectionKind,
    SelectionMode, SelectionSnapshot, SelectionTarget, SheetIndex, SheetRef,
};
use iron_canvas_core::CellCoord;
use iron_canvas_core::scene_geometry::GridRange;
use iron_canvas_core::theme::FORMULA_REF_COLORS;
use leptos::prelude::*;

use crate::coord::{CellArea, LAST_COLUMN, LAST_ROW};
use crate::input::mouse::{preview_fill_extension, resolved_fill_target};
use crate::state::{DragState, ModelStore, WorkbookState};

pub(super) fn reactive_overlay(state: WorkbookState, model: ModelStore) -> Memo<OverlayState> {
    Memo::new(move |_| {
        // Subscribe to the navigation bus so a selection/sheet move re-derives
        // the selection overlay; the model store itself is not reactive.
        let _ = state.events.navigation.get();
        // Sheet hide/delete can change the selected view without a navigation
        // event. Model replacement also needs a fresh selection snapshot.
        let _ = state.events.structure.get();
        let _ = state.current_uuid.get();

        let mut overlays = OverlayState::default();
        let view = model.with_value(|m| m.get_selected_view());
        let source = CellArea::from(view.range).normalized();
        let active = CellCoord {
            row: view.row,
            col: view.column,
        };
        let mut areas = vec![selection_area(AreaId(1), source, active, active)];
        if let DragState::Extending { to_row, to_col } = state.drag.get() {
            let target = resolved_fill_target(model, to_row, to_col);
            if let Some(extension) = preview_fill_extension(source, target) {
                let range: GridRange = extension.into();
                areas.push(selection_area(AreaId(2), extension, range.last, range.last));
            }
        }
        // The frontend derives the selection from the engine view on every
        // paint, so it has no selection revision of its own. The renderer
        // validates workbook and sheet identity; the revision is unused.
        match SelectionSnapshot::new(
            SheetRef::new(
                state.workbook_generation.get_value(),
                SheetIndex::new(view.sheet),
            ),
            0,
            areas,
            AreaId(1),
            active,
            SelectionMode::Normal,
        ) {
            Ok(snapshot) => overlays.selection_snapshot = Some(snapshot),
            Err(error) => web_sys::console::warn_1(
                &format!("[rustycalc overlay] selection snapshot: {error}").into(),
            ),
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

/// Build one checked selection area. The renderer chooses header highlights
/// and the autofill handle from the kind, so a full row, a full column and the
/// whole sheet must not degrade to a finite cell block.
fn selection_area(
    id: AreaId,
    range: CellArea,
    anchor: CellCoord,
    focus: CellCoord,
) -> SelectionArea {
    let range: GridRange = range.into();
    let full_rows = range.first.col == 1 && range.last.col == LAST_COLUMN;
    let full_columns = range.first.row == 1 && range.last.row == LAST_ROW;
    let kind = match (full_rows, full_columns) {
        (true, true) => SelectionKind::Sheet,
        (true, false) => SelectionKind::Rows,
        (false, true) => SelectionKind::Columns,
        (false, false) => SelectionKind::Cells,
    };
    let target = SelectionTarget::new(kind, anchor, focus, range)
        .expect("engine selection view is a valid checked range");
    SelectionArea::new(id, target)
}
