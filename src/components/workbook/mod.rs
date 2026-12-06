pub mod editing;
pub(crate) mod one_shot_raf;
pub mod worksheet;

use leptos::prelude::*;

use crate::components::workbook::worksheet::Worksheet;
use crate::components::{
    chrome::{
        formula_bar::FormulaBar, sheet_tab_bar::SheetTabBar, status_bar::StatusBar,
        toolbar::Toolbar,
    },
    panels::header_context_menu::HeaderContextMenuOverlay,
};
use crate::coord::SheetRange;
use crate::events::{ContentEvent, SpreadsheetEvent};
use crate::input::{
    edit::EditAction,
    error::EditError,
    formula::*,
    keyboard::{KeyMod, SpreadsheetAction, classify_key, execute},
    nav::discard_external_selection,
};
use crate::model::{AppClipboard, EvaluationMode, FormulaAnalyzer, PasteMode, mutate, try_mutate};
use crate::state::{DragState, EditMode, ModelStore, StatusMessage, WorkbookState};

/// Top-level keyboard router. Clipboard ops and point-mode arrow handling
/// live here (need async OS APIs / DOM cursor position); everything else
/// delegates to `classify_key` + `execute`.
#[component]
pub fn Workbook() -> impl IntoView {
    let state = expect_context::<WorkbookState>();
    let model = expect_context::<ModelStore>();
    let clipboard_store = expect_context::<StoredValue<Option<AppClipboard>, LocalStorage>>();

    let on_keydown = move |ev: web_sys::KeyboardEvent| {
        if ev.is_composing()
            || ev.get_modifier_state("AltGraph")
            || (ev.key() == "Escape" && state.active_drawer.get_untracked().is_some())
        {
            return;
        }
        // The workbook textareas suppress browser defaults and still send
        // their edit keys here. Drawer form controls own their keys.
        let mut workbook_editor = false;
        if let Some(target) = ev.target() {
            use wasm_bindgen::JsCast;
            if let Ok(el) = target.dyn_into::<web_sys::HtmlElement>() {
                // Drawer controls own their keys even while a grid edit exists.
                if el.closest(".drawer").ok().flatten().is_some() {
                    return;
                }
                let tag = el.tag_name().to_ascii_lowercase();
                // A focused button or link owns Enter, Space and Tab. Let the
                // browser activate it or move focus instead of routing the key
                // to the grid.
                if matches!(tag.as_str(), "button" | "a")
                    && matches!(ev.key().as_str(), "Enter" | " " | "Tab")
                {
                    return;
                }
                workbook_editor = state.editing_cell.get_untracked().is_some()
                    && [state.formula_input_ref, state.cell_editor_ref]
                        .into_iter()
                        .any(|node| {
                            node.get_untracked()
                                .is_some_and(|editor| el.is_same_node(Some(&editor)))
                        });
                if matches!(tag.as_str(), "select" | "input" | "textarea") && !workbook_editor {
                    return;
                }
            }
        }

        if ev.default_prevented() && !workbook_editor {
            return;
        }

        let key = ev.key();
        let is_ctrl = ev.ctrl_key() || ev.meta_key();
        let is_shift = ev.shift_key();
        let is_alt = ev.alt_key();

        if let Some(ref edit) = state.editing_cell.get_untracked() {
            let already_pointing = matches!(state.drag.get_untracked(), DragState::Pointing { .. });
            let may_point =
                key == "F4" || edit.mode == EditMode::Accept || edit.text_dirty || already_pointing;

            if may_point && !is_ctrl && !is_alt {
                let caret_hit = if !already_pointing {
                    edit.formula_analysis
                        .refs_at_cursor(edit.cursor)
                        .next()
                        .cloned()
                } else {
                    None
                };

                let (current_ref, prev_span) = match caret_hit {
                    Some(hit) => (hit.ref_node, Some(hit.span)),
                    None => (
                        state.effective_point_ref(model),
                        if let DragState::Pointing { ref_text, .. } = state.drag.get_untracked() {
                            Some(ref_text)
                        } else {
                            None
                        },
                    ),
                };

                // Formula refs are encoded relative to the cell being edited,
                // which can differ from the live selection during point mode.
                let editing = edit.address;

                // F4 cycles the `$`-flags of the ref under the caret (or the
                // live point-mode ref). It reuses the same current_ref/prev_span
                // the arrow path resolves; prev_span.is_some() means there is a
                // real ref to toggle (caret-on-ref or already pointing).
                if key == "F4" {
                    if let Some(span) = prev_span {
                        let cycled = current_ref.cycle_absolute(&editing);
                        let ref_str = cycled.to_localized(&editing.as_stringify_ctx());
                        let (new_text, new_span) = splice_ref(&edit.text, span, &ref_str);
                        let analysis = model.with_value(|m| m.analyze_at(&new_text, edit.address));
                        state.editing_cell.update(|c| {
                            if let Some(e) = c {
                                e.text = new_text;
                                e.cursor = new_span.end;
                                e.formula_analysis = analysis;
                                e.text_dirty = false;
                            }
                        });
                        state.drag.set(DragState::Pointing {
                            ref_node: cycled,
                            ref_text: new_span,
                        });
                    }
                    ev.prevent_default();
                    return;
                }

                let ctx = PointMoveCtx {
                    text: &edit.text,
                    cursor: edit.cursor,
                    already_pointing,
                    current_ref,
                    prev_span,
                    editing,
                };
                // web_sys::console::log_1(
                //     &format!(
                //         "key: {} ,already_pointing: {}, may_point: {}, edit.cursor: {}, edit.text: {}",
                //         &key, already_pointing, may_point, edit.cursor, edit.text,
                //     )
                //     .into(),
                // );
                match try_point_move(&ctx, &key, is_shift) {
                    PointMoveOutcome::NoAction => {}
                    PointMoveOutcome::ExitPointing => {
                        if already_pointing {
                            state.drag.set(DragState::Idle);
                        }
                    }
                    PointMoveOutcome::Move(result) => {
                        state.editing_cell.update(|c| {
                            if let Some(e) = c {
                                e.text = result.text;
                                e.text_dirty = false;
                            }
                        });
                        state.drag.set(DragState::Pointing {
                            ref_node: result.ref_node,
                            ref_text: result.span,
                        });
                        ev.prevent_default();
                        return;
                    }
                }
            }
        }

        // Alt+Enter inserts a literal newline at the caret. Browsers don't do
        // this natively for Alt+Enter (only plain / Shift+Enter), so splice it
        // in here, where we hold the event target + DOM caret. Must run before
        // classify, which would otherwise route Enter to a commit.
        if key == "Enter" && is_alt && !is_ctrl && state.editing_cell.get_untracked().is_some() {
            if let Some(target) = ev.target() {
                insert_newline_at_caret(state.editing_cell, model, &target);
            }
            ev.prevent_default();
            return;
        }

        // Classify key -> action
        let edit_ref = state.editing_cell.get_untracked();
        let Some(action) = classify_key(
            &key,
            KeyMod {
                ctrl: is_ctrl,
                shift: is_shift,
                alt: is_alt,
            },
            edit_ref.as_ref(),
        ) else {
            return;
        };

        // Dispatch
        match &action {
            // Clipboard: needs AppClipboard store + async OS clipboard APIs.
            SpreadsheetAction::Copy => {
                copy_to_app_clipboard(model, state, clipboard_store);
                ev.prevent_default();
            }
            SpreadsheetAction::Cut => {
                ev.prevent_default();
                if !crate::input::nav::require_single_area(model, &state) {
                    return;
                }
                copy_to_app_clipboard(model, state, clipboard_store);
                // Clear the selected range.
                // Pause evaluation so each set_user_input doesn't trigger a
                // full recalc; evaluate once at the end.
                if let Err(e) = try_mutate(
                    model,
                    EvaluationMode::Immediate,
                    |m| -> Result<(), EditError> {
                        let sheet_area = SheetRange::from_view(m);
                        sheet_area.area.cells().try_for_each(|(row, col)| {
                            m.set_user_input(sheet_area.sheet, row, col, "")
                                .map_err(EditError::Engine)
                        })
                    },
                ) {
                    state.status.set(Some(StatusMessage::Error(e.to_string())));
                }
                let sheet_area = model.with_value(SheetRange::from_view);
                state.emit_events([
                    SpreadsheetEvent::Content(ContentEvent::RangeChanged { sheet_area }),
                    SpreadsheetEvent::Content(ContentEvent::CalculationUpdated {
                        affected_sheets: vec![sheet_area.sheet],
                    }),
                ]);
            }
            SpreadsheetAction::Paste => {
                if paste_from_clipboard(model, state, clipboard_store) {
                    ev.prevent_default();
                }
            }

            // Escape cancels the marching-ants clipboard selection before
            // delegating the cancel action itself to execute().
            SpreadsheetAction::Edit(EditAction::Cancel) => {
                clipboard_store.update_value(|c| *c = None);
                state.autoscroll.cancel();
                if edit_ref.is_none() {
                    let cancel = SpreadsheetAction::Nav(crate::input::nav::NavAction::Grid(
                        iron_canvas_core::navigation::NavigationIntent::Cancel,
                    ));
                    execute(&cancel, model, &state);
                }
                execute(&action, model, &state);
                ev.prevent_default();
            }

            // Everything else is handled by the centralised execute().
            SpreadsheetAction::Nav(_)
            | SpreadsheetAction::Edit(_)
            | SpreadsheetAction::Format(_)
            | SpreadsheetAction::Structure(_) => {
                execute(&action, model, &state);
                ev.prevent_default();
            }
        }
    };

    view! {
        <div
            id="workbook"
            class="workbook"
            style="position:relative;"
            tabindex="0"
            on:keydown=on_keydown
        >
            <Toolbar />
            <FormulaBar />
            <Worksheet />
            <HeaderContextMenuOverlay />
            <SheetTabBar />
            <StatusBar />
        </div>
    }
}

fn copy_to_app_clipboard(
    model: ModelStore,
    state: WorkbookState,
    clipboard_store: StoredValue<Option<AppClipboard>, LocalStorage>,
) {
    if !crate::input::nav::require_single_area(model, &state) {
        return;
    }
    model.with_value(|m| {
        if let Ok(cb) = m.copy_to_clipboard() {
            let app_cb = match AppClipboard::capture(&cb) {
                Ok(cb) => cb,
                Err(e) => {
                    state.status.set(Some(StatusMessage::Error(e)));
                    return;
                }
            };
            let csv = app_cb.csv.clone();
            let sheet_area = SheetRange {
                sheet: app_cb.sheet,
                area: app_cb.range,
            };
            clipboard_store.update_value(|c| *c = Some(app_cb));
            // Wake the subscribe Effect so the clipboard overlay repaints the
            // marching-ants border. The copied range isn't mutated, so this
            // reuses the content event purely as a redraw trigger.
            state.emit_event(SpreadsheetEvent::Content(ContentEvent::RangeChanged {
                sheet_area,
            }));
            // Fire-and-forget: write tab-separated text to the OS clipboard.
            wasm_bindgen_futures::spawn_local(async move {
                let clip = leptos::prelude::window().navigator().clipboard();
                let _ = wasm_bindgen_futures::JsFuture::from(clip.write_text(&csv)).await;
            });
        }
    });
}

/// Returns `true` if internal paste succeeded (caller should `prevent_default`).
/// Falls back to OS clipboard async read when no internal data is available.
fn paste_from_clipboard(
    model: ModelStore,
    state: WorkbookState,
    clipboard_store: StoredValue<Option<AppClipboard>, LocalStorage>,
) -> bool {
    if !crate::input::nav::require_single_area(model, &state) {
        return true;
    }
    // Internal paste (synchronous) - from within-app Ctrl+C.
    let internal_pasted = {
        let mut pasted = false;
        clipboard_store.with_value(|opt| {
            if let Some(acb) = opt {
                // The engine owns the acceptance rule: a paste whose range
                // only partly overlaps a merged cell is rejected, and the user
                // must see why instead of a sheet that silently did not change.
                let result = try_mutate(model, EvaluationMode::Immediate, |m| {
                    let result = acb.paste(m, PasteMode::Copy);
                    // A tile can change selection before a later tile fails.
                    discard_external_selection(m, &state);
                    result
                });
                if let Err(error) = result {
                    state.status.set(Some(StatusMessage::Error(error)));
                }
                pasted = true;
            }
        });
        pasted
    };

    // OS clipboard paste (async, fire-and-forget) - from Excel / Google Sheets.
    // Only attempted when no internal clipboard data was available; otherwise
    // the async path would race and overwrite the already-completed paste.
    if !internal_pasted {
        const MAX_CLIPBOARD_BYTES: usize = 500_000;
        wasm_bindgen_futures::spawn_local(async move {
            let clip = leptos::prelude::window().navigator().clipboard();
            let Ok(js_text) = wasm_bindgen_futures::JsFuture::from(clip.read_text()).await else {
                return;
            };
            let text = js_text.as_string().unwrap_or_default();
            if text.is_empty() {
                return;
            }
            if text.len() > MAX_CLIPBOARD_BYTES {
                state.status.set(Some(StatusMessage::Error(format!(
                    "Clipboard paste too large: {} bytes (limit {MAX_CLIPBOARD_BYTES})",
                    text.len()
                ))));
                return;
            }
            if !crate::input::nav::require_single_area(model, &state) {
                return;
            }
            mutate(model, EvaluationMode::Immediate, |m| {
                let area = SheetRange::from_view(m).to_ironcalc_area();
                let result = m.paste_csv_string(&area, &text);
                discard_external_selection(m, &state);
                if let Err(e) = result {
                    web_sys::console::warn_1(
                        &format!("[ironcalc] paste_csv_string failed: {e}").into(),
                    );
                }
            });
            let sheet_area = model.with_value(SheetRange::from_view);
            state.emit_events([
                SpreadsheetEvent::Content(ContentEvent::RangeChanged { sheet_area }),
                SpreadsheetEvent::Content(ContentEvent::CalculationUpdated {
                    affected_sheets: vec![sheet_area.sheet],
                }),
            ]);
        });
    }

    if internal_pasted {
        let sheet_area = model.with_value(SheetRange::from_view);
        state.emit_events([
            SpreadsheetEvent::Content(ContentEvent::RangeChanged { sheet_area }),
            SpreadsheetEvent::Content(ContentEvent::CalculationUpdated {
                affected_sheets: vec![sheet_area.sheet],
            }),
        ]);
    }

    internal_pasted
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::input::nav::{run_grid_command, selection_snapshot};
    use iron_canvas_core::{CellCoord, scene_geometry::GridRange};
    use iron_canvas_navigation::{GridCommand, SelectionMode, SelectionReveal};
    use ironcalc_base::{UserModel, expressions::types::Area};
    use wasm_bindgen_test::wasm_bindgen_test;

    #[wasm_bindgen_test]
    fn tiled_paste_discards_saved_selection() -> Result<(), String> {
        Owner::new().with(|| {
            for rejects_second_tile in [false, true] {
                let mut model = UserModel::new_empty("Paste test", "en", "UTC", "en")?;
                model.set_user_input(0, 1, 1, "copied")?;
                model.set_user_input(0, 1, 2, "second cell")?;
                model.set_selected_range(1, 1, 1, 2)?;
                let clipboard = AppClipboard::capture(&model.copy_to_clipboard()?)?;
                let end_col = if rejects_second_tile {
                    model.merge_cells(&Area {
                        sheet: 0,
                        row: 2,
                        column: 5,
                        width: 2,
                        height: 1,
                    })?;
                    7
                } else {
                    5
                };

                let model = StoredValue::new_local(model);
                let state = WorkbookState::new(EventBus::new());
                let clipboard = StoredValue::new_local(Some(clipboard));
                let active = CellCoord { row: 2, col: 2 };
                let range = GridRange {
                    first: active,
                    last: CellCoord {
                        row: 2,
                        col: end_col,
                    },
                };
                for command in [
                    GridCommand::SelectRange {
                        active,
                        range,
                        reveal: SelectionReveal::PreserveViewport,
                    },
                    GridCommand::ToggleSelectionMode(SelectionMode::Add),
                ] {
                    run_grid_command(model, &state, command, false)
                        .map_err(|error| error.to_string())?;
                }
                assert_eq!(
                    selection_snapshot(model, &state).map(|snapshot| snapshot.mode()),
                    Some(SelectionMode::Add)
                );

                assert!(paste_from_clipboard(model, state, clipboard));
                assert_eq!(
                    matches!(state.status.get_untracked(), Some(StatusMessage::Error(_))),
                    rejects_second_tile
                );
                assert_eq!(model.with_value(|m| m.get_cell_content(0, 2, 2))?, "copied");
                if rejects_second_tile {
                    // Restore the former range to check for a stale selection mode.
                    model
                        .try_update_value(|m| -> Result<(), String> {
                            m.set_selected_cell(2, 2)?;
                            m.set_selected_range(2, 2, 2, end_col)
                        })
                        .ok_or("missing test model")??;
                }
                let snapshot = selection_snapshot(model, &state).ok_or("missing selection")?;
                assert_eq!(snapshot.active_cell(), active);
                assert_eq!(snapshot.active_target().range(), range);
                assert_eq!(snapshot.mode(), SelectionMode::Normal);
            }
            Ok(())
        })
    }
}
