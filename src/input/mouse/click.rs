//! Hit-test-resolved click helpers.
//!
//! Called from `mousedown` once `IronCanvas::hit_test` classifies the
//! click. These four are also exposed at the module facade because the
//! header context menu (right-click -> "Select column") synthesises
//! header-click events without going through `mousedown`.

use leptos::prelude::*;

use crate::coord::{CellAddress, LAST_COLUMN, LAST_ROW, RefNode, SheetRange, TextRef};
use crate::input::formula::{is_in_reference_mode, splice_ref};
use crate::input::nav::{run_grid_command, select_cells, selection_snapshot};
use crate::model::{FormulaAnalyzer, SheetRoster};
use crate::state::{DragState, EditMode, ModelStore, StatusMessage, WorkbookState};
use iron_canvas::SelectionKind;
use iron_canvas_core::{CellCoord, scene_geometry::GridRange};
use iron_canvas_navigation::{GridCommand, SelectionMode, SelectionReveal};

fn select_header(model: ModelStore, state: WorkbookState, command: GridCommand) {
    state.editing_cell.set(None);
    if let Err(error) = run_grid_command(model, &state, command, true) {
        state
            .status
            .set(Some(StatusMessage::Error(error.to_string())));
    }
}

/// Click the corner to select the entire sheet.
pub fn handle_corner_click(model: ModelStore, state: WorkbookState) {
    let first = CellCoord { row: 1, col: 1 };
    select_header(
        model,
        state,
        GridCommand::SelectRange {
            active: first,
            range: GridRange {
                first,
                last: CellCoord {
                    row: LAST_ROW,
                    col: LAST_COLUMN,
                },
            },
            reveal: SelectionReveal::PreserveViewport,
        },
    );
}

/// Resolve column-header input to a full-column selection.
pub fn handle_col_header_click(
    ev: &web_sys::MouseEvent,
    col: i32,
    model: ModelStore,
    state: WorkbookState,
) {
    let first = CellCoord { row: 1, col };
    let last = CellCoord { row: LAST_ROW, col };
    select_header_strip(ev, model, state, first, last, SelectionKind::Columns);
}

/// Resolve row-header input to a full-row selection.
pub fn handle_row_header_click(
    ev: &web_sys::MouseEvent,
    row: i32,
    model: ModelStore,
    state: WorkbookState,
) {
    let first = CellCoord { row, col: 1 };
    let last = CellCoord {
        row,
        col: LAST_COLUMN,
    };
    select_header_strip(ev, model, state, first, last, SelectionKind::Rows);
}

fn select_header_strip(
    ev: &web_sys::MouseEvent,
    model: ModelStore,
    state: WorkbookState,
    first: CellCoord,
    last: CellCoord,
    kind: SelectionKind,
) {
    let snapshot = selection_snapshot(model, &state);
    let mode = snapshot
        .as_ref()
        .map_or(SelectionMode::Normal, |s| s.mode());
    let extend = ev.shift_key() || mode == SelectionMode::Extend;
    let command = if extend
        && snapshot
            .as_ref()
            .is_some_and(|s| s.active_target().kind() == kind)
    {
        GridCommand::ExtendArea { focus: first }
    } else if !ev.shift_key() && (ev.ctrl_key() || ev.meta_key() || mode == SelectionMode::Add) {
        GridCommand::AddArea {
            anchor: first,
            focus: last,
        }
    } else {
        // Shift from a cell to a header selects full rows or columns.
        let range = GridRange { first, last };
        let active = if ev.shift_key() {
            let view = model.with_value(CellAddress::from_view);
            CellCoord {
                row: view.row,
                col: view.column,
            }
        } else {
            first
        };
        GridCommand::SelectRange {
            active,
            range: GridRange {
                first: CellCoord {
                    row: range.first.row.min(active.row),
                    col: range.first.col.min(active.col),
                },
                last: CellCoord {
                    row: range.last.row.max(active.row),
                    col: range.last.col.max(active.col),
                },
            },
            reveal: SelectionReveal::PreserveViewport,
        }
    };
    select_header(model, state, command);
}

/// Click in the cell area: handles point-mode formula entry, autofill handle
/// drag start, Shift-click range extension, and regular single-cell navigation.
///
/// `row` / `col` are the cell under the cursor, resolved upstream by
/// `IronCanvas::hit_test` against the painted frame. `near_handle` is `true`
/// iff the dispatcher classified the hit as `HitTest::AutofillHandle`.
pub fn handle_cell_click(
    ev: &web_sys::MouseEvent,
    row: i32,
    col: i32,
    near_handle: bool,
    model: ModelStore,
    state: WorkbookState,
) {
    // Point mode: intercept click during formula entry.
    // When the cursor is at a syntactically valid reference position inside
    // a formula, clicking a cell inserts/replaces the reference rather than
    // committing the edit and navigating away.
    if let Some(ref edit) = state.editing_cell.get_untracked() {
        let already_pointing = matches!(state.drag.get_untracked(), DragState::Pointing { .. });
        let may_point = edit.mode == EditMode::Accept || edit.text_dirty || already_pointing;
        if may_point {
            let cursor = edit.cursor;
            // Caret-hit: if the cursor sits on an existing resolved ref,
            // the click REPLACES that ref in place — preserving its `$`
            // flags and sheet qualification via `relocate_to`.
            let caret_hit = if !already_pointing {
                edit.formula_analysis.refs_at_cursor(cursor).next().cloned()
            } else {
                None
            };
            if already_pointing || caret_hit.is_some() || is_in_reference_mode(&edit.text, cursor) {
                // Three roles, three sources: the pinned edit origin anchors
                // relative offsets and the stringify ctx (the formula commits
                // there); the clicked cell lives on the *visible* sheet, which
                // qualifies the ref (`Sheet2!B2`) when it differs.
                let editing = edit.address;
                let view_sheet = model.with_value(|m| m.get_selected_view().sheet);
                let sheet_name = if view_sheet == editing.sheet {
                    String::new()
                } else {
                    model.with_value(|m| m.get_sheet_name(view_sheet as usize))
                };
                let (ref_node, prev_span) = if let Some(hit) = caret_hit {
                    (
                        hit.ref_node
                            .relocate_to(row, col, &editing, view_sheet, &sheet_name),
                        Some(hit.span),
                    )
                } else if let DragState::Pointing { ref_text, .. } = state.drag.get_untracked() {
                    (
                        RefNode::from_cell_area(
                            SheetRange::from_cell(view_sheet, row, col),
                            editing,
                            &sheet_name,
                        ),
                        Some(ref_text),
                    )
                } else {
                    (
                        RefNode::from_cell_area(
                            SheetRange::from_cell(view_sheet, row, col),
                            editing,
                            &sheet_name,
                        ),
                        None,
                    )
                };
                let ref_str = ref_node.to_localized(&editing.as_stringify_ctx());
                let text = edit.text.clone();
                let (new_text, ref_text) =
                    splice_ref(&text, prev_span.unwrap_or(TextRef::at(cursor)), &ref_str);
                state.editing_cell.update(|c| {
                    if let Some(e) = c {
                        e.cursor = ref_text.end;
                        e.text = new_text.clone();
                        // Anchor on the pinned origin, not the live view: the
                        // user may be pointing from another sheet.
                        e.formula_analysis =
                            model.with_value(|m| m.analyze_at(&new_text, e.address));
                    }
                });
                state.drag.set(DragState::Pointing { ref_node, ref_text });
                return;
            }
        }
    }

    if near_handle {
        // Begin autofill drag - don't change the selection.
        state.drag.set(DragState::Extending {
            to_row: row,
            to_col: col,
        });
    } else {
        select_cells(
            model,
            &state,
            CellCoord { row, col },
            ev.shift_key(),
            ev.ctrl_key() || ev.meta_key(),
            true,
        );
        state.drag.set(DragState::Selecting);
    }
    state.editing_cell.set(None);
}
