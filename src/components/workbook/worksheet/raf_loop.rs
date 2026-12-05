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
use crate::scene::{SceneHandle, WorkerRender, clipboard_range_on_sheet, request_for};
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

    let worker = StoredValue::new_local(None::<WorkerRender>);
    let font_epoch = StoredValue::new(0_u64);
    let frame_published = move || {
        state.committed_frame.update(|n| *n = n.wrapping_add(1));
        update_scrolled_drag(model, state, canvas_handle);
    };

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
                    match handle.resize(grid_el, size, dpr) {
                        Ok(()) => ready = true,
                        Err(e) => web_sys::console::error_1(
                            &format!("[rustycalc scene] resize: {e}").into(),
                        ),
                    }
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

        let mut published = false;
        let mut repaint_locally = false;
        let waiting = worker
            .try_update_value(|slot| {
                let Some(renderer) = slot.as_mut() else {
                    return false;
                };
                if renderer.failed() {
                    *slot = None;
                    repaint_locally = true;
                    return false;
                }
                if let Some((pending, bitmap)) = renderer.take_frame() {
                    let frame = pending.candidate.frame();
                    let current_sheet = model.with_value(|workbook| {
                        workbook
                            .get_model()
                            .workbook
                            .worksheet(sheet)
                            .ok()
                            .map(|s| s.sheet_id)
                    });
                    let same_source = frame.revision.workbook_id == workbook_id
                        && frame.sheet.get() == sheet
                        && current_sheet == Some(frame.sheet_id.get())
                        && pending.font_epoch == font_epoch.get_value();
                    let result = canvas_handle
                        .try_update_value(|slot| {
                            let scene = slot.as_mut()?;
                            if !same_source
                                || scene.size() != pending.size
                                || scene.scale() != pending.dpr
                            {
                                return None;
                            }
                            Some(scene.present(pending.candidate, &bitmap.0))
                        })
                        .flatten();
                    match result {
                        Some(Ok(())) => {
                            renderer.confirm_grid(pending.grid_id);
                            published = true;
                        }
                        Some(Err(iron_canvas::RenderError::StaleCandidate)) => {
                            renderer.invalidate_grid()
                        }
                        Some(Err(error)) => {
                            web_sys::console::warn_1(&format!("{error:?}").into());
                            *slot = None;
                            repaint_locally = true;
                        }
                        None => renderer.invalidate_grid(),
                    }
                    return false;
                }
                renderer.is_busy()
            })
            .unwrap_or(false);
        if published {
            frame_published();
            // Events during a render coalesce. Collect the latest inputs now.
            return true;
        }
        if waiting {
            return false;
        }
        if repaint_locally {
            canvas_handle.update_value(|slot| {
                if let Some(scene) = slot {
                    scene.repaint_locally();
                }
            });
        }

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
                .try_update_value(|slot| {
                    let handle = slot
                        .as_mut()
                        .ok_or_else(|| "scene handle unavailable".to_string())?;
                    if worker.with_value(|slot| slot.as_ref().is_some_and(WorkerRender::is_ready)) {
                        let candidate = handle.prepare(m, &request)?;
                        let mut candidate = Some(candidate);
                        worker.update_value(|slot| {
                            if let Some(renderer) = slot.as_mut()
                                && let Some(frame) = candidate.take()
                            {
                                candidate = renderer.submit(
                                    frame,
                                    handle.size(),
                                    handle.scale(),
                                    font_epoch.get_value(),
                                );
                            }
                        });
                        match candidate {
                            Some(candidate) => handle.render_candidate(candidate).map(|()| true),
                            None => Ok(false),
                        }
                    } else {
                        handle.render(m, &request).map(|_| true)
                    }
                })
                .unwrap_or_else(|| Err("scene handle unavailable".to_string()))
        });
        match result {
            Ok(true) => frame_published(),
            Ok(false) => {}
            Err(e) => {
                web_sys::console::error_1(&format!("[rustycalc scene] render: {e}").into());
            }
        }

        false
    };

    let poke = use_one_shot_raf(paint);
    let wake = poke.clone();
    match WorkerRender::start(wake) {
        Ok(renderer) => worker.set_value(renderer),
        Err(error) => web_sys::console::warn_1(&error),
    }
    on_cleanup(move || {
        worker.try_update_value(|slot| *slot = None);
    });

    // The worksheet can be idle when the browser restores its canvas.
    let poke_on_restore = poke.clone();
    let _ = leptos_use::use_event_listener(
        grid_ref,
        leptos::ev::Custom::<web_sys::Event>::new("contextrestored"),
        move |_| poke_on_restore(),
    );

    // Webfont finished loading: the committed frame was laid out with the old
    // font metrics. A fresh frame re-measures with the loaded font; wake the
    // demand-driven loop so it repaints.
    let poke_for_fonts = poke.clone();
    let _ = leptos_use::use_event_listener(
        web_sys::EventTarget::from(document().fonts()),
        leptos::ev::Custom::<web_sys::Event>::new("loadingdone"),
        move |_| {
            font_epoch.update_value(|epoch| *epoch = epoch.wrapping_add(1));
            worker.update_value(|slot| {
                // Page-only font faces require local drawing until the
                // worker can load the same fonts.
                if document().fonts().size() > 0 {
                    *slot = None;
                } else if let Some(renderer) = slot.as_mut() {
                    renderer.invalidate_grid();
                }
            });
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
