//! `handle_mousemove`: drag continuation + hover hint.
//!
//! Two top-level match blocks: the first applies resize deltas
//! (ResizingCol/ResizingRow); the second runs the autoscroll edge
//! check and dispatches the remaining drag modes (Selecting,
//! Extending, Pointing). Idle mousemove only updates `state.cursor_hint`.

use leptos::prelude::*;
use wasm_bindgen::{JsCast, closure::Closure};

use crate::coord::{CellAddress, CellArea, DEFAULT_COL_WIDTH, DEFAULT_ROW_HEIGHT, RefNode};
use crate::events::{FormatEvent, SpreadsheetEvent};
use crate::input::error::StructError;
use crate::input::formula::splice_ref;
use crate::input::nav::{run_grid_command, select_cells};
use crate::model::{EvaluationMode, FormulaAnalyzer, SheetRoster, try_mutate};
use crate::state::{DragState, ModelStore, StatusMessage, WorkbookState};
use iron_canvas_core::scene_geometry::GridHit;
use iron_canvas_core::{PixelRect, Point};
use iron_canvas_navigation::GridCommand;
use ironcalc_base::UserModel;

use super::cursor_hint::{clear_hover, set_hover_probe};
use super::formula_ref::dragged_ref_range;
use super::{CanvasHandle, with_canvas};

/// Pixels from a canvas edge that activate auto-scroll during drag.
const AUTOSCROLL_ZONE: f64 = 40.0;
/// Milliseconds between auto-scroll ticks while the cursor is in the edge zone.
const AUTOSCROLL_MS: i32 = 80;

const AUTOSCROLL_PIXELS_PER_MS: f64 = 0.30;

fn now() -> f64 {
    window()
        .performance()
        .map_or_else(js_sys::Date::now, |clock| clock.now())
}

/// Advance the view now. Re-read the pointer target after the new frame commits.
fn autoscroll_tick(model: ModelStore, state: WorkbookState) {
    if !matches!(
        state.drag.get_untracked(),
        DragState::Selecting | DragState::Extending { .. }
    ) {
        state.autoscroll.cancel();
        return;
    }
    let at = now();
    let elapsed = (at - state.autoscroll.last_tick.get_value()).clamp(0.0, 100.0);
    state.autoscroll.last_tick.set_value(at);
    let distance = elapsed * AUTOSCROLL_PIXELS_PER_MS;
    let (dx, dy) = state.autoscroll.dir.get_value();
    let command = GridCommand::Scroll {
        dx: distance * f64::from(dx),
        dy: distance * f64::from(dy),
    };
    match run_grid_command(model, &state, command, false) {
        Ok(true) => state.autoscroll.pending_hit.set_value(true),
        Ok(false) => {}
        Err(error) => {
            state.autoscroll.cancel();
            state
                .status
                .set(Some(StatusMessage::Error(error.to_string())));
        }
    }
}

pub(crate) fn update_scrolled_drag(model: ModelStore, state: WorkbookState, icv: CanvasHandle) {
    if !state.autoscroll.pending_hit.get_value() {
        return;
    }
    state.autoscroll.pending_hit.set_value(false);
    let (x, y) = state.autoscroll.pos.get_value();
    let hit = with_canvas(icv, model, state, |scene| {
        let pane = scene.scroll_pane_rect()?;
        if pane.width <= 0 || pane.height <= 0 {
            return None;
        }
        scene.hit_test(Point {
            x: (x as i32).clamp(pane.top_left.x, pane.right() - 1),
            y: (y as i32).clamp(pane.top_left.y, pane.bottom() - 1),
        })
    })
    .flatten();
    let Some(GridHit::Cell(cell)) = hit else {
        return;
    };
    match state.drag.get_untracked() {
        DragState::Selecting => select_cells(model, &state, cell, true, false, false),
        DragState::Extending { .. } => state.drag.set(DragState::Extending {
            to_row: cell.row,
            to_col: cell.col,
        }),
        _ => {}
    }
}

/// Compute the scroll direction from the cursor position and the *scrollable
/// pane's* bounds, then start or stop the auto-scroll timer accordingly.
///
/// `pane` is the region past the frozen bands — never the whole canvas. With
/// panes frozen, the pane's near edges sit a frozen band's worth in from the
/// canvas origin, and a zone measured off the canvas would fire deep inside
/// the frozen band, which doesn't scroll.
///
/// If the cursor has moved back into the safe zone, the running timer is cancelled.
/// If a timer is already running and the direction changed, the new direction is
/// stored and the existing timer picks it up on the next tick — no restart needed.
fn update_autoscroll(
    x: f64,
    y: f64,
    pane: Option<PixelRect>,
    model: ModelStore,
    state: WorkbookState,
) {
    let Some(pane) = pane else {
        state.autoscroll.cancel();
        return;
    };
    // An axis whose frozen band fills the canvas has no scrollable extent, so
    // its near and far edge zones would overlap and latch a direction.
    let dx = if pane.width <= 0 {
        0
    } else if x > f64::from(pane.right()) - AUTOSCROLL_ZONE {
        1
    } else if x < f64::from(pane.top_left.x) + AUTOSCROLL_ZONE {
        -1
    } else {
        0
    };
    let dy = if pane.height <= 0 {
        0
    } else if y > f64::from(pane.bottom()) - AUTOSCROLL_ZONE {
        1
    } else if y < f64::from(pane.top_left.y) + AUTOSCROLL_ZONE {
        -1
    } else {
        0
    };
    state.autoscroll.pos.set_value((x, y));
    state.autoscroll.dir.set_value((dx, dy));
    if dx == 0 && dy == 0 {
        state.autoscroll.cancel();
        return;
    }
    if state.autoscroll.id.get_value().is_some() {
        return; // timer already running; direction update above is enough
    }
    // `cb.forget()` hands ownership to the JS GC for the lifetime of the interval.
    state.autoscroll.last_tick.set_value(now());
    let cb = Closure::<dyn FnMut()>::new(move || autoscroll_tick(model, state));
    let id = leptos::prelude::window()
        .set_interval_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref::<web_sys::js_sys::Function>(),
            AUTOSCROLL_MS,
        )
        .unwrap_or(-1);
    cb.forget();
    state.autoscroll.id.set_value(Some(id));
}

/// the canvas). Reset drag state so the next interaction starts clean.
pub fn handle_mousemove(
    ev: web_sys::MouseEvent,
    model: ModelStore,
    state: WorkbookState,
    icv: CanvasHandle,
) {
    let x = ev.offset_x() as f64;
    let y = ev.offset_y() as f64;
    if ev.buttons() == 0 {
        state.autoscroll.cancel();
        state.drag.set(DragState::Idle);
        set_hover_probe(state, model, icv, x, y);
        return;
    }
    // Any held button means no idle hover: the tooltip must not outlive the
    // gesture that started on the link.
    clear_hover(state);
    let sheet = model.with_value(UserModel::get_selected_sheet);

    match state.drag.get_untracked() {
        DragState::ResizingCol {
            col,
            span,
            x: last_x,
        } => {
            let delta = x - last_x;
            let result = try_mutate(
                model,
                EvaluationMode::Deferred,
                |m| -> Result<(), StructError> {
                    let current_w = m.get_column_width(sheet, col).unwrap_or(DEFAULT_COL_WIDTH);
                    let new_w = (current_w + delta).max(5.0);
                    m.set_columns_width(sheet, span.0, span.1, new_w)
                        .map_err(StructError::Engine)
                },
            );
            state.drag.set(DragState::ResizingCol { col, span, x });
            if let Err(e) = result {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                ev.prevent_default();
                return;
            }
            state.emit_event(SpreadsheetEvent::Format(FormatEvent::LayoutChanged {
                sheet,
                col: Some(col),
                row: None,
            }));
            ev.prevent_default();
            return;
        }
        DragState::ResizingRow {
            row,
            span,
            y: last_y,
        } => {
            let delta = y - last_y;
            let result = try_mutate(
                model,
                EvaluationMode::Deferred,
                |m| -> Result<(), StructError> {
                    let current_h = m.get_row_height(sheet, row).unwrap_or(DEFAULT_ROW_HEIGHT);
                    let new_h = (current_h + delta).max(3.0);
                    m.set_rows_height(sheet, span.0, span.1, new_h)
                        .map_err(StructError::Engine)
                },
            );
            state.drag.set(DragState::ResizingRow { row, span, y });
            if let Err(e) = result {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                ev.prevent_default();
                return;
            }
            state.emit_event(SpreadsheetEvent::Format(FormatEvent::LayoutChanged {
                sheet,
                col: None,
                row: Some(row),
            }));
            ev.prevent_default();
            return;
        }
        DragState::Idle
        | DragState::Selecting
        | DragState::Extending { .. }
        | DragState::Pointing { .. }
        | DragState::DraggingFormulaRef { .. } => {}
    }

    if matches!(
        state.drag.get_untracked(),
        DragState::Selecting | DragState::Extending { .. }
    ) {
        let pane = with_canvas(icv, model, state, |scene| scene.scroll_pane_rect()).flatten();
        update_autoscroll(x, y, pane, model, state);
    }

    // Hit-test against the committed frame. Anything that isn't a Cell (header,
    // corner, autofill handle, off-canvas) means the drag-target sits outside
    // the scrollable grid — bail and let the autoscroll timer (if any)
    // continue to advance the viewport on its own cadence.
    let Some(GridHit::Cell(coord)) = with_canvas(icv, model, state, |h| {
        h.hit_test(iron_canvas_core::Point {
            x: x as i32,
            y: y as i32,
        })
    })
    .flatten() else {
        return;
    };
    let (row, col) = (coord.row, coord.col);

    match state.drag.get_untracked() {
        DragState::Extending { .. } => {
            state.drag.set(DragState::Extending {
                to_row: row,
                to_col: col,
            });
        }
        DragState::Pointing {
            ref_node: pr,
            ref_text: ref_span,
        } => {
            // Pinned edit origin: `pr`'s relative offsets were stored against
            // it, and the stringify ctx must match the offset base. The
            // dragged area itself lives on the visible sheet (`sheet`), which
            // qualifies the ref when it differs from the origin.
            let editing = state
                .editing_cell
                .get_untracked()
                .map(|e| e.address)
                .unwrap_or_else(|| model.with_value(CellAddress::from_view));
            let sheet_name = if sheet == editing.sheet {
                String::new()
            } else {
                model.with_value(|m| m.get_sheet_name(sheet as usize))
            };
            // Anchor corner is (r1, c1) of the currently-pointed range; mouse
            // position supplies the new trailing corner. Normalize so the
            // endpoints stay ordered after drag inversions (e.g. mouse crosses
            // the anchor).
            let anchor = pr.area(&editing).area;
            let dragged = CellArea {
                r1: anchor.r1,
                c1: anchor.c1,
                r2: row,
                c2: col,
            }
            .normalized()
            .with_sheet(sheet);
            let ref_node = RefNode::from_cell_area(dragged, editing, &sheet_name);
            let ref_str = ref_node.to_localized(&editing.as_stringify_ctx());

            if let Some(edit) = state.editing_cell.get_untracked() {
                let (new_text, ref_span) = splice_ref(&edit.text, ref_span, &ref_str);
                state.editing_cell.update(|c| {
                    if let Some(e) = c {
                        e.cursor = ref_span.end;
                        // Pinned origin anchor — drag may extend from a
                        // switched-to sheet.
                        e.formula_analysis =
                            model.with_value(|m| m.analyze_at(&new_text, e.address));
                        e.text = new_text;
                    }
                });

                state.drag.set(DragState::Pointing {
                    ref_node,
                    ref_text: ref_span,
                });
            }
        }
        DragState::Selecting => select_cells(model, &state, coord, true, false, false),
        DragState::DraggingFormulaRef {
            ref_idx,
            zone,
            anchor,
            grab_cell,
            preview,
        } => {
            let cursor = CellAddress {
                sheet: anchor.sheet,
                row,
                column: col,
            };
            let new_preview = dragged_ref_range(anchor, zone, grab_cell, cursor);
            if new_preview != preview {
                state.drag.set(DragState::DraggingFormulaRef {
                    ref_idx,
                    zone,
                    anchor,
                    grab_cell,
                    preview: new_preview,
                });
            }
            ev.prevent_default();
        }
        DragState::Idle | DragState::ResizingCol { .. } | DragState::ResizingRow { .. } => {}
    }
}
