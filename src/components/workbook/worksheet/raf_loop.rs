//! Per-frame render loop — fires on demand via `use_one_shot_raf`'s
//! `poke`, coalesced to at most one paint per animation frame.
//!
//! Owns the lazy `SceneHandle` construction: runs every frame until the
//! `<canvas>` ref is mounted AND the container has nonzero dimensions, then
//! becomes demand-driven. Build each request from the accepted pixel position
//! and the live overlays.
//!
//! Every accepted request prepares a complete frame from the live workbook.
//! The revision token records the source document identity for committed-frame
//! queries; there is no per-category dirty routing here.

use std::cell::RefCell;
use std::rc::Rc;

use leptos::html;
use leptos::prelude::*;

use crate::components::workbook::one_shot_raf::use_one_shot_raf;
use crate::input::mouse::{CanvasHandle, update_scrolled_drag};
use crate::input::nav::{frame_view, selection_snapshot};
use crate::scene::{SceneHandle, clipboard_range_on_sheet, request_for};
use crate::state::{ModelStore, WorkbookState};
use iron_canvas::RevisionToken;
use iron_canvas_core::{CanvasSize, CanvasTheme};

use super::ClipboardDraw;

/// Current size the request must be built at. `CanvasSize` is `f64`-exact:
/// `client_width`/`client_height` are integer logical pixels, so equality is
/// stable across frames.
fn default_size() -> CanvasSize {
    CanvasSize { w: 0.0, h: 0.0 }
}

pub(super) fn install_raf_loop(
    grid_ref: NodeRef<html::Canvas>,
    canvas_handle: CanvasHandle,
    model: ModelStore,
    state: WorkbookState,
    clipboard_draw: ClipboardDraw,
    theme_dirty: StoredValue<bool>,
) -> impl Fn() + Clone {
    let theme_cache: Rc<RefCell<Option<CanvasTheme>>> = Rc::new(RefCell::new(None));

    let paint = move || -> bool {
        // 1. Ensure a session exists at the canvas's current size/scale. A
        //    DPR change (another monitor) does not fire the resize observer,
        //    so it is detected here too.
        let mut ready = false;
        canvas_handle.update_value(|slot| {
            let Some(grid_el) = grid_ref.get_untracked() else {
                return;
            };
            let w = grid_el.client_width() as f64;
            let h = grid_el.client_height() as f64;
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let dpr = window().device_pixel_ratio();
            let size = CanvasSize { w, h };
            match slot {
                Some(handle) if handle.size() != size || handle.scale() != dpr => {
                    if let Err(e) = handle.resize(grid_el, size, dpr) {
                        web_sys::console::error_1(&format!("[rustycalc scene] resize: {e}").into());
                    }
                    ready = true;
                }
                Some(_) => ready = true,
                None => match SceneHandle::new(grid_el, size, dpr) {
                    Ok(handle) => {
                        *slot = Some(handle);
                        ready = true;
                    }
                    Err(e) => {
                        web_sys::console::error_1(&format!("[rustycalc scene] create: {e}").into());
                    }
                },
            }
        });
        if !ready {
            return true; // keep polling until refs mount and layout has measured
        }

        let (sheet, scroll) = match frame_view(model, &state) {
            Ok(view) => view,
            Err(error) => {
                web_sys::console::error_1(&format!("[rustycalc nav] prepare view: {error}").into());
                return false;
            }
        };
        let workbook_id = state.workbook_generation.get_value();

        // Resolve the theme from CSS custom properties. Cached because
        //    `getComputedStyle` is expensive and the palette changes only when
        //    the theme event fires.
        let theme = {
            let mut cache = theme_cache.borrow_mut();
            if cache.is_none() || theme_dirty.get_value() {
                theme_dirty.set_value(false);
                let computed = window()
                    .document()
                    .and_then(|d| d.document_element())
                    .map(|el| iron_canvas_canvas2d::theme_from_element::from_element(&el))
                    .unwrap_or_else(CanvasTheme::light);
                *cache = Some(computed);
            }
            cache.as_ref().expect("theme cache set above").clone()
        };

        // Build the frame request from the live selection/overlay state.
        let mut overlays = state.overlays.get_untracked();
        // Read after attaching the active sheet so a tab switch paints its
        // saved areas on the first frame.
        overlays.selection_snapshot = selection_snapshot(model, &state);
        overlays.clipboard = clipboard_draw.with_value(|opt| {
            opt.as_ref().and_then(|clipboard| {
                clipboard_range_on_sheet(clipboard.sheet, clipboard.range, sheet)
            })
        });
        let size = canvas_handle
            .with_value(|slot| slot.as_ref().map(|h| h.size()))
            .unwrap_or_else(default_size);
        let mut request = request_for(
            sheet,
            scroll.first_cell,
            size,
            theme,
            overlays,
            RevisionToken {
                workbook_id,
                revision: state.render_revision.get_untracked(),
            },
        );

        request.viewport.scroll = scroll;
        let result = model.with_value(|m| {
            canvas_handle
                .try_update_value(|slot| match slot.as_mut() {
                    Some(handle) => handle.render(m, &request).map(|_| ()),
                    None => Err("scene handle disappeared mid-frame".to_string()),
                })
                .unwrap_or_else(|| Err("scene handle unavailable".to_string()))
        });
        match result {
            Ok(()) => {
                // A commit just changed what is on screen: publish it so hover
                // state derived from committed link data is revalidated.
                state.committed_frame.update(|n| *n = n.wrapping_add(1));
                update_scrolled_drag(model, state, canvas_handle);
            }
            Err(e) => {
                web_sys::console::error_1(&format!("[rustycalc scene] render: {e}").into());
            }
        }

        false
    };

    let poke = use_one_shot_raf(paint);

    // Webfont finished loading: the committed frame was laid out with the old
    // font metrics. A fresh frame re-measures with the loaded font; wake the
    // demand-driven loop so it repaints.
    let poke_for_fonts = poke.clone();
    let _ = leptos_use::use_event_listener(
        web_sys::EventTarget::from(document().fonts()),
        leptos::ev::Custom::<web_sys::Event>::new("loadingdone"),
        move |_| {
            canvas_handle.update_value(|slot| {
                if let Some(scene) = slot {
                    scene.fonts_changed();
                }
            });
            poke_for_fonts();
        },
    );

    poke
}
