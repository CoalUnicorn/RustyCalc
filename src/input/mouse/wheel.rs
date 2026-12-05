//! Convert browser wheel units before sending a viewport-only command.

use iron_canvas_navigation::GridCommand;
use leptos::prelude::*;

use crate::input::nav::run_grid_command;
use crate::state::{ModelStore, StatusMessage, WorkbookState};

pub fn handle_wheel(ev: web_sys::WheelEvent, model: ModelStore, state: WorkbookState) {
    // Ctrl-wheel is also how a browser reports a trackpad zoom gesture.
    if ev.ctrl_key() || ev.meta_key() {
        return;
    }
    ev.prevent_default();
    let (scale_x, scale_y) = match ev.delta_mode() {
        web_sys::WheelEvent::DOM_DELTA_LINE => (24.0, 24.0),
        web_sys::WheelEvent::DOM_DELTA_PAGE => state.canvas_handle.with_value(|slot| {
            slot.as_ref()
                .map_or((1.0, 1.0), |scene| (scene.size().w, scene.size().h))
        }),
        _ => (1.0, 1.0),
    };
    let mut dx = ev.delta_x();
    let mut dy = ev.delta_y();
    if ev.shift_key() {
        if dx == 0.0 {
            dx = dy;
        }
        dy = 0.0;
    }
    let command = GridCommand::Scroll {
        dx: dx * scale_x,
        dy: dy * scale_y,
    };
    if let Err(error) = run_grid_command(model, &state, command, false) {
        state
            .status
            .set(Some(StatusMessage::Error(error.to_string())));
    }
}
