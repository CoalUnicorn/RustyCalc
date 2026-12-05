//! Sheet-level actions: select, add, delete, hide, unhide, rename, set color.
//!
//! Called directly from components — not routed through the keyboard
//! `classify_key`/`execute` pipeline. Persistence is handled centrally
//! by the EventBus-driven auto-save in `app.rs`.
//!
//! Follows the `WorkbookAction` pattern in `workbook.rs`.

use ironcalc_base::types::Color;
use leptos::prelude::{GetValue, UpdateValue, WithValue};

use crate::events::{FormatEvent, NavigationEvent, SpreadsheetEvent, StructureEvent};
use crate::input::error::SheetError;
use crate::model::{EvaluationMode, SheetRoster, try_mutate};
use crate::state::{DragState, ModelStore, StatusMessage, WorkbookState};

/// Sheet-level operations on the current workbook.
///
/// Separate from `StructAction` because these involve state coordination
/// beyond what the keyboard action pipeline handles.
/// Callers are responsible for confirmation dialogs before `Delete`.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum SheetAction {
    /// Switch to a sheet by index.
    Select(u32),
    /// Add a new sheet at the end.
    Add,
    /// Delete a sheet (caller confirms first).
    Delete(u32),
    /// Hide a visible sheet.
    Hide(u32),
    /// Unhide a hidden sheet and select it.
    Unhide(u32),
    /// Rename a sheet.
    Rename { sheet: u32, name: String },
    /// Set or clear the tab color.
    SetColor { sheet: u32, color: Option<String> },
    /// Duplicate a sheet within the same workbook.
    Duplicate(u32),
    /// Reorder a sheet tab to a new position.
    Move { sheet: u32, to_index: u32 },
}

pub(crate) fn select_sheet(
    sheet: u32,
    model: ModelStore,
    state: &WorkbookState,
) -> Result<(), SheetError> {
    let previous = model.with_value(|m| m.get_selected_sheet());
    if previous == sheet {
        return Ok(());
    }

    model
        .try_update_value(|m| m.set_selected_sheet(sheet))
        .ok_or_else(|| SheetError::Engine("worksheet model is unavailable".into()))??;
    // Keep formula pointing across sheets because the next click can add a
    // qualified reference. Other gestures belong to the outgoing worksheet.
    state.autoscroll.cancel();
    if !matches!(
        state.drag.get_untracked(),
        DragState::Idle | DragState::Pointing { .. }
    ) {
        state.drag.set(DragState::Idle);
    }
    state.emit_event(SpreadsheetEvent::Navigation(
        NavigationEvent::ActiveSheetChanged {
            from_sheet: previous,
            to_sheet: sheet,
        },
    ));
    Ok(())
}

/// Execute a [`SheetAction`] against the model and emit the appropriate events.
pub fn execute_sheet(action: &SheetAction, model: ModelStore, state: &WorkbookState) {
    match action {
        SheetAction::Select(sheet_idx) => {
            if let Err(error) = select_sheet(*sheet_idx, model, state) {
                state
                    .status
                    .set(Some(StatusMessage::Error(error.to_string())));
            }
        }

        SheetAction::Add => {
            let sheet_idx = model.with_value(|m| m.get_worksheets_properties().len() as u32);

            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.new_sheet().map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            let name = model.with_value(|m| m.get_sheet_name(sheet_idx as usize));

            state.emit_event(SpreadsheetEvent::Structure(
                StructureEvent::WorksheetAdded {
                    sheet: sheet_idx,
                    name,
                },
            ));
        }

        SheetAction::Delete(sheet_idx) => {
            let sheet_id = model.with_value(|m| {
                m.get_model()
                    .workbook
                    .worksheet(*sheet_idx)
                    .ok()
                    .map(|sheet| iron_canvas_ironcalc::SheetId::new(sheet.sheet_id))
            });
            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.delete_sheet(*sheet_idx).map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            if let Some(sheet_id) = sheet_id {
                let workbook_id = state.workbook_generation.get_value();
                state
                    .grid_navigation
                    .update_value(|nav| nav.remove_sheet(workbook_id, sheet_id));
            }
            state.autoscroll.cancel();
            state.emit_event(SpreadsheetEvent::Structure(
                StructureEvent::WorksheetDeleted { sheet: *sheet_idx },
            ));
        }

        SheetAction::Hide(sheet_idx) => {
            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.hide_sheet(*sheet_idx).map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            state.emit_event(SpreadsheetEvent::Structure(
                StructureEvent::WorksheetHidden { sheet: *sheet_idx },
            ));
        }

        SheetAction::Unhide(sheet_idx) => {
            let name = model.with_value(|m| m.get_sheet_name(*sheet_idx as usize));
            let previous = model.with_value(|m| m.get_selected_view().sheet);

            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.unhide_sheet(*sheet_idx).map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.set_selected_sheet(*sheet_idx).map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            state.emit_events([
                SpreadsheetEvent::Structure(StructureEvent::WorksheetUnhidden {
                    sheet: *sheet_idx,
                    name,
                }),
                SpreadsheetEvent::Navigation(NavigationEvent::ActiveSheetChanged {
                    from_sheet: previous,
                    to_sheet: *sheet_idx,
                }),
            ]);
        }

        SheetAction::Rename { sheet, name } => {
            let old_name = model.with_value(|m| m.get_sheet_name(*sheet as usize));

            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.rename_sheet(*sheet, name).map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            state.emit_event(SpreadsheetEvent::Structure(
                StructureEvent::WorksheetRenamed {
                    sheet: *sheet,
                    old_name,
                    new_name: name.clone(),
                },
            ));
        }

        SheetAction::SetColor { sheet, color } => {
            let hex = color.as_deref().unwrap_or("");
            let sheet_color = if hex.is_empty() {
                Color::None
            } else {
                Color::from_rgb(hex).unwrap_or(Color::None)
            };
            if let Err(e) = try_mutate(model, EvaluationMode::Deferred, |m| {
                m.set_sheet_color(*sheet, &sheet_color)
                    .map_err(SheetError::Engine)
            }) {
                state.status.set(Some(StatusMessage::Error(e.to_string())));
                return;
            }

            if !hex.is_empty() {
                state.add_recent_color(hex);
            }
            state.emit_event(SpreadsheetEvent::Format(FormatEvent::LayoutChanged {
                sheet: *sheet,
                col: None,
                row: None,
            }));
        }

        SheetAction::Duplicate(_) => {
            state.status.set(Some(StatusMessage::Error(
                "Duplicate sheet is not yet implemented".into(),
            )));
        }
        SheetAction::Move { .. } => {
            state.status.set(Some(StatusMessage::Error(
                "Move sheet is not yet implemented".into(),
            )));
        }
    }
}
