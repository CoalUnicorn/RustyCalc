//! Route worksheet input through the shared controller and publish its changes.

use iron_canvas_core::{
    CellCoord, ScrollPosition,
    navigation::{Direction, NavigationIntent},
};
use iron_canvas_navigation::{
    DispatchOutcome, GridCommand, GridInput, NavigationController, Pane, SelectionMode,
    SelectionReveal, SelectionSnapshot, SheetId, ViewIdentity,
};
use ironcalc_base::UserModel;
use leptos::prelude::*;

use crate::coord::{CellAddress, CellArea, SheetRange};
use crate::events::{NavigationEvent, SpreadsheetEvent};
use crate::input::error::NavError;
use crate::input::sheet::select_sheet;
use crate::model::{ArrowKey, SheetRoster};
use crate::state::{ModelStore, WorkbookState};

#[derive(Default)]
pub(crate) struct GridNavigation {
    controller: NavigationController,
    active: Option<(ViewIdentity, Pane, u64)>,
}

impl GridNavigation {
    pub(crate) fn reset(&mut self) {
        self.controller.reset();
        self.active = None;
    }

    pub(crate) fn remove_sheet(&mut self, workbook_id: u64, sheet_id: SheetId) {
        self.controller.remove_sheet(workbook_id, sheet_id);
        if self.active.is_some_and(|(view, _, _)| {
            view.workbook_id == workbook_id && view.sheet_id == sheet_id
        }) {
            self.active = None;
        }
    }

    pub(crate) fn discard_selections(&mut self) {
        if let Some((identity, _, _)) = self.active {
            self.controller
                .discard_workbook_selections(identity.workbook_id);
        }
    }

    pub(crate) fn discard_active_selection(&mut self) {
        if let Some((identity, _, _)) = self.active {
            self.controller.discard_selection(identity);
        }
    }

    fn prepare(
        &mut self,
        model: &mut UserModel<'_>,
        state: &WorkbookState,
    ) -> Result<(u32, ViewIdentity, Pane), NavError> {
        let sheet = model.get_selected_sheet();
        let sheet_id = model.get_model().workbook.worksheet(sheet)?.sheet_id;
        let identity = ViewIdentity {
            workbook_id: state.workbook_generation.get_value(),
            view_id: 0,
            sheet_id: SheetId::new(sheet_id),
        };
        let pane = state
            .canvas_handle
            .try_update_value(|canvas| {
                canvas
                    .as_mut()
                    .map(|scene| scene.input_pane(model, sheet))
                    .transpose()
            })
            .ok_or_else(|| NavError::Engine("worksheet canvas is unavailable".into()))??;
        // Model-only callers can change selection before a canvas is mounted.
        // The first real layout normalizes the position before it is drawn.
        let pane = match pane {
            Some(pane) => pane,
            None => Pane {
                width: 0,
                height: 0,
                frozen_rows: model.get_frozen_rows_count(sheet)?,
                frozen_columns: model.get_frozen_columns_count(sheet)?,
            },
        };
        let revision = state.render_revision.get_untracked();
        let context = (identity, pane, revision);
        if self.active.map(|(view, _, _)| view) != Some(identity) {
            self.controller
                .attach_primary(model, identity, pane)
                .map_err(grid_error)?;
        } else if self.active != Some(context) {
            // A dimension edit can invalidate an offset even when the pane's
            // visible dimensions stay the same.
            self.controller
                .resize(model, identity, pane)
                .map_err(grid_error)?;
        }
        if pane.width > 0 && pane.height > 0 && self.active != Some(context) {
            model.set_window_width(f64::from(pane.width));
            model.set_window_height(f64::from(pane.height));
        }
        self.active = Some(context);
        Ok((sheet, identity, pane))
    }
}

fn grid_error(error: iron_canvas_navigation::GridError) -> NavError {
    NavError::Engine(error.to_string())
}

fn with_navigation<T>(
    model: ModelStore,
    state: &WorkbookState,
    use_view: impl FnOnce(&mut GridNavigation, &mut UserModel<'_>) -> Result<T, NavError>,
) -> Result<T, NavError> {
    model
        .try_update_value(|model| {
            state
                .grid_navigation
                .try_update_value(|navigation| use_view(navigation, model))
        })
        .flatten()
        .ok_or_else(|| NavError::Engine("worksheet model is unavailable".into()))?
}

pub(crate) fn frame_view(
    model: ModelStore,
    state: &WorkbookState,
) -> Result<(u32, ScrollPosition), NavError> {
    with_navigation(model, state, |navigation, model| {
        let (sheet, identity, _) = navigation.prepare(model, state)?;
        let position = navigation
            .controller
            .view_position(identity)
            .ok_or_else(|| NavError::Engine("worksheet view is unavailable".into()))?;
        Ok((sheet, position))
    })
}

pub(crate) fn selection_snapshot(
    model: ModelStore,
    state: &WorkbookState,
) -> Option<SelectionSnapshot> {
    state.grid_navigation.with_value(|navigation| {
        let (mut identity, _, _) = navigation.active?;
        model.with_value(|model| {
            let sheet = model
                .get_model()
                .workbook
                .worksheet(model.get_selected_sheet())
                .ok()?;
            identity.sheet_id = SheetId::new(sheet.sheet_id);
            navigation.controller.selection_snapshot(model, identity)
        })
    })
}

pub(crate) fn discard_external_selection(model: &UserModel<'_>, state: &WorkbookState) {
    let Ok(worksheet) = model
        .get_model()
        .workbook
        .worksheet(model.get_selected_sheet())
    else {
        return;
    };
    let workbook_id = state.workbook_generation.get_value();
    let sheet_id = SheetId::new(worksheet.sheet_id);
    state.grid_navigation.update_value(|navigation| {
        navigation
            .controller
            .discard_sheet_selections(workbook_id, sheet_id);
    });
}

pub(crate) fn check_single_area(
    model: ModelStore,
    state: &WorkbookState,
) -> Result<(), crate::input::error::SingleAreaRequired> {
    if selection_snapshot(model, state).is_some_and(|snapshot| snapshot.areas().len() > 1) {
        Err(crate::input::error::SingleAreaRequired)
    } else {
        Ok(())
    }
}

pub(crate) fn require_single_area(model: ModelStore, state: &WorkbookState) -> bool {
    if let Err(error) = check_single_area(model, state) {
        state
            .status
            .set(Some(crate::state::StatusMessage::Error(error.to_string())));
        return false;
    }
    true
}

pub(crate) fn collect_grid_events(
    model: ModelStore,
    state: &WorkbookState,
    command: GridCommand,
    capture_click: bool,
    events: &mut Vec<SpreadsheetEvent>,
) -> Result<bool, NavError> {
    let (sheet, update) = with_navigation(model, state, |navigation, model| {
        let (sheet, identity, pane) = navigation.prepare(model, state)?;
        match navigation.controller.dispatch_default(
            model,
            identity,
            pane,
            GridInput::Command(command),
        ) {
            DispatchOutcome::Handled(update) => Ok((sheet, update)),
            DispatchOutcome::Unhandled => {
                Err(NavError::Engine("grid command was not handled".into()))
            }
            DispatchOutcome::Host(action) => match action {},
        }
    })?;

    if let Some(view) = update.view {
        // A new click can supply a range picker even when it hits the current
        // cell. Wheel input and repeated drag samples report actual changes.
        if (update.selection_changed
            || capture_click
                && update.result.is_ok()
                && state.range_capture.get_untracked().is_some())
            && let Some(selection) = view.selection
        {
            let range_command = match command {
                GridCommand::Navigate(
                    NavigationIntent::ExtendStep(_) | NavigationIntent::SelectUsedRange,
                )
                | GridCommand::SelectRange { .. }
                | GridCommand::AddArea { .. }
                | GridCommand::ExtendArea { .. } => true,
                GridCommand::Select { anchor, focus, .. } => anchor != focus,
                _ => false,
            };
            let event = if range_command {
                NavigationEvent::SelectionRangeChanged {
                    sheet_area: SheetRange {
                        sheet,
                        area: CellArea {
                            r1: selection.range.first.row,
                            c1: selection.range.first.col,
                            r2: selection.range.last.row,
                            c2: selection.range.last.col,
                        },
                    },
                }
            } else {
                NavigationEvent::SelectionChanged {
                    address: CellAddress {
                        sheet,
                        row: selection.active_cell.row,
                        column: selection.active_cell.col,
                    },
                }
            };
            events.push(SpreadsheetEvent::Navigation(event));
        }
        if update.viewport_changed {
            events.push(SpreadsheetEvent::Navigation(
                NavigationEvent::ViewportScrolled {
                    sheet,
                    top_row: view.position.first_cell.row,
                    left_col: view.position.first_cell.col,
                },
            ));
        }
    }

    update.result.map_err(grid_error)?;
    Ok(update.viewport_changed)
}

pub(crate) fn run_grid_command(
    model: ModelStore,
    state: &WorkbookState,
    command: GridCommand,
    capture_click: bool,
) -> Result<bool, NavError> {
    let mut events = Vec::new();
    let result = collect_grid_events(model, state, command, capture_click, &mut events);
    if !events.is_empty() {
        state.emit_events(events);
    }
    result
}

pub(crate) fn select_cells(
    model: ModelStore,
    state: &WorkbookState,
    focus: CellCoord,
    extend: bool,
    add: bool,
    capture_click: bool,
) {
    let mode = selection_snapshot(model, state).map_or(SelectionMode::Normal, |s| s.mode());
    let command = if extend {
        GridCommand::ExtendArea { focus }
    } else if add || mode == SelectionMode::Add {
        GridCommand::AddArea {
            anchor: focus,
            focus,
        }
    } else if mode == SelectionMode::Extend {
        GridCommand::ExtendArea { focus }
    } else {
        GridCommand::Select {
            anchor: focus,
            focus,
            reveal: SelectionReveal::PreserveViewport,
        }
    };
    if let Err(error) = run_grid_command(model, state, command, capture_click) {
        state
            .status
            .set(Some(crate::state::StatusMessage::Error(error.to_string())));
    }
}

pub(crate) fn arrow_intent(key: ArrowKey) -> NavigationIntent {
    NavigationIntent::Step(match key {
        ArrowKey::Up => Direction::Up,
        ArrowKey::Down => Direction::Down,
        ArrowKey::Left => Direction::Left,
        ArrowKey::Right => Direction::Right,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum NavAction {
    Grid(NavigationIntent),
    SwitchSheet(i32),
}

pub fn execute_nav(
    action: &NavAction,
    model: ModelStore,
    state: &WorkbookState,
) -> Result<(), NavError> {
    match *action {
        NavAction::Grid(intent) => {
            run_grid_command(model, state, GridCommand::Navigate(intent), false)?;
        }
        NavAction::SwitchSheet(delta) => {
            let next = model.with_value(|model| {
                let current = model.get_selected_sheet();
                let visible: Vec<_> = model
                    .get_sheet_visible()
                    .into_iter()
                    .map(|(_, index)| index)
                    .collect();
                let index = visible.iter().position(|&index| index == current)?;
                let next = (index as i32 + delta).rem_euclid(visible.len() as i32) as usize;
                Some(visible[next])
            });
            if let Some(next) = next {
                select_sheet(next, model, state)
                    .map_err(|error| NavError::Engine(error.to_string()))?;
            }
        }
    }
    Ok(())
}
