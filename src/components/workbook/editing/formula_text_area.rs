//! In-cell `<textarea>` overlay for formula / value editing.
//!
//! Mounts only while `WorkbookState.editing_cell` is `Some`. Owns:
//!
//! - the `<Show>` mount gate,
//! - the positioned `<textarea>` element (style computed from the selected
//!   cell rect),
//! - a sibling [`FormulaOverlay`] that renders colored ref tokens behind
//!   the transparent textarea text,
//! - the auto-focus effect that runs only on `EditFocus::Cell` transitions
//!   (clicks or printable keys) — the formula bar owns its own focus.
//!
//! State-sync (on_input, on_keydown) is delegated to
//! [`crate::input::formula`] so this component stays a thin DOM wrapper.
//! Point mode reads `edit.cursor` after every keystroke, so we must update
//! it atomically with `text` — which is exactly what `sync_edit` guarantees.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::components::workbook::editing::formula_overlay::FormulaOverlay;
use crate::input::formula::{read_value_and_cursor, suppress_navigation_defaults, sync_edit};
use crate::input::mouse::{CanvasHandle, with_canvas};
use crate::model::SheetRoster;
use crate::model::frontend_model::DefinedNameManager;
use crate::scene::SceneHandle;
use crate::state::{EditFocus, ModelStore, WorkbookState};
use iron_canvas_core::{CellCoord, PixelRect, scene_geometry::GridRange};

/// Pixel rectangle the in-cell editor must cover for the cell at
/// `(row, column)`.
///
/// The editor covers the **logical** cell, not the physical slot: a merged
/// anchor paints across the whole merged range, so boxing the editor around the
/// anchor's own cell would leave the merge's text outside it. Two paths, both
/// reading committed geometry so the box matches the pixels on screen:
///
/// 1. the cell's own slot is visible — `displayCellAt` at its centre answers
///    with the logical cell's visible fragment, exact for merged and unmerged
///    cells alike;
/// 2. it is scrolled out of view (a merge taller than the viewport) — the
///    engine's merged list gives the logical range, and the range's first
///    visible fragment is the part still on screen, which is where the editor
///    belongs.
fn editor_rect(
    handle: &SceneHandle,
    model: &ModelStore,
    sheet: u32,
    row: i32,
    column: i32,
) -> Option<PixelRect> {
    if let Some(own) = handle.cell_rect(row, column) {
        let centre = own.center();
        if let Some(cell) = handle.display_cell_at(centre)
            && cell.physical == (CellCoord { row, col: column })
        {
            return Some(cell.fragment.rect);
        }
    }
    handle
        .visible_fragments(logical_range(model, sheet, row, column))
        .into_iter()
        .map(|fragment| fragment.rect)
        .next()
}

/// The merged range containing `(row, column)`, or the single cell when the
/// cell is not merged. Read from the engine's own merge list, so an editor whose
/// anchor is scrolled out of view still resolves.
fn logical_range(model: &ModelStore, sheet: u32, row: i32, column: i32) -> GridRange {
    model.with_value(|m| {
        m.get_merged_cells(sheet)
            .ok()
            .and_then(|merges| {
                merges.into_iter().find(|mc| {
                    row >= mc.row
                        && row < mc.row + mc.height
                        && column >= mc.column
                        && column < mc.column + mc.width
                })
            })
            .map(|mc| GridRange {
                first: CellCoord {
                    row: mc.row,
                    col: mc.column,
                },
                last: CellCoord {
                    row: mc.row + mc.height - 1,
                    col: mc.column + mc.width - 1,
                },
            })
            .unwrap_or(GridRange {
                first: CellCoord { row, col: column },
                last: CellCoord { row, col: column },
            })
    })
}

#[component]
pub fn FormulaTextArea() -> impl IntoView {
    let state = expect_context::<WorkbookState>();
    let model = expect_context::<ModelStore>();
    let canvas_handle = expect_context::<CanvasHandle>();
    // Cache the overlay element so on_scroll doesn't query_selector at 60 Hz.
    let overlay_ref: NodeRef<leptos::html::Div> = NodeRef::new();

    // Track only the `EditFocus` variant — not the text buffer — so this
    // memo stays stable while the user types and the auto-focus Effect
    // below fires only on focus *transitions*, not every keystroke.
    let focus_state = Memo::new(move |_| state.editing_cell.get().map(|e| e.focus));

    // Formula-bar-initiated edits already hold focus; stealing it back would
    // break the caret. Only seize focus when the edit was started on the cell
    // itself (click or printable key with `EditFocus::Cell`).
    Effect::new(move |_| {
        let Some(focus) = focus_state.get() else {
            return;
        };
        if focus != EditFocus::Cell {
            return;
        }
        let Some(ta) = state.cell_editor_ref.get() else {
            return;
        };
        ta.focus().ok();
        let len = ta.value().len() as u32;
        ta.set_selection_range(len, len).ok();
    });

    let host_style = move || {
        let _ = state.events.navigation.get();
        let _ = state.committed_frame.get();
        // Use the editing cell's address, not the live cursor. During point-mode
        // navigation the cursor moves to referenced cells, but the textarea must
        // stay anchored to the cell where the edit started.
        let (sheet, row, column) = state
            .editing_cell
            .get()
            .map(|e| (e.address.sheet, e.address.row, e.address.column))
            .unwrap_or_else(|| {
                let view = model.with_value(|m| m.get_selected_view());
                (view.sheet, view.row, view.column)
            });
        let rect = with_canvas(canvas_handle, model, state, |handle| {
            editor_rect(handle, &model, sheet, row, column)
        })
        .flatten()
        .unwrap_or(PixelRect::default());
        format!("{}", rect)
    };

    let is_error = move || {
        state
            .editing_cell
            .get()
            .map(|e| e.formula_analysis.has_any_error())
            .unwrap_or(false)
    };

    let text_value = move || state.editing_cell.get().map(|e| e.text).unwrap_or_default();

    let overlay_text =
        Signal::derive(move || state.editing_cell.get().map(|e| e.text).unwrap_or_default());
    let overlay_refs = Signal::derive(move || {
        state
            .editing_cell
            .get()
            .map(|e| e.formula_analysis.refs().to_vec())
            .unwrap_or_default()
    });

    let on_input = move |ev: web_sys::Event| {
        let Some(target) = ev.target() else { return };
        let Some((value, cursor)) = read_value_and_cursor(&target) else {
            return;
        };
        let sheet_names = model.with_value(|m| m.get_sheet_names());
        let defined_names = model.with_value(|m| m.get_defined_names());
        sync_edit(
            state.editing_cell,
            value,
            cursor,
            &sheet_names,
            &defined_names,
        );
    };

    let on_keydown = move |ev: web_sys::KeyboardEvent| suppress_navigation_defaults(&ev);

    // Keep the overlay's scroll position glued to the textarea's. Scoped to
    // the immediate previous sibling so multiple hosts never cross-fire.
    let on_scroll = move |ev: web_sys::Event| {
        let Some(target) = ev.target() else { return };
        let Some(ta) = target.dyn_ref::<web_sys::HtmlTextAreaElement>() else {
            return;
        };
        if let Some(overlay) = overlay_ref.get() {
            overlay.set_scroll_top(ta.scroll_top());
            overlay.set_scroll_left(ta.scroll_left());
        }
    };

    view! {
        <Show when=move || state.editing_cell.get().is_some()>
            <div
                class="fe-host fe-host--cell"
                class:formula-error=is_error
                style=host_style
            >
                <FormulaOverlay node_ref=overlay_ref text=overlay_text refs=overlay_refs multiline=true />
                <textarea
                    node_ref=state.cell_editor_ref
                    class="ce fe-text"
                    prop:value=text_value
                    on:input=on_input
                    on:keydown=on_keydown
                    on:scroll=on_scroll
                />
            </div>
        </Show>
    }
}
