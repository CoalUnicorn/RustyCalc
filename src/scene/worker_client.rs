//! Track one render attempt and the grid it confirms.

use iron_canvas::{FrameCandidate, FrameChange};
use iron_canvas_core::{
    CanvasSize,
    scene::worker::{WorkerFrame, WorkerLayers},
};
use js_sys::{Array, Reflect, Uint8Array};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
    ErrorEvent, Event, ImageBitmap, MessageEvent, Url, Window, Worker, WorkerOptions, WorkerType,
};

enum State {
    Starting,
    Ready,
    Pending(PendingFrame),
    Received(PendingFrame, WorkerBitmap),
    Failed,
}

struct Connection {
    state: RefCell<State>,
    timer: Cell<Option<i32>>,
    window: Window,
    wake: Box<dyn Fn()>,
}

impl Connection {
    fn cancel_timer(&self) {
        if let Some(id) = self.timer.take() {
            self.window.clear_timeout_with_handle(id);
        }
    }

    fn fail(&self, reason: &JsValue) {
        self.cancel_timer();
        if !matches!(*self.state.borrow(), State::Failed) {
            web_sys::console::warn_2(&"Worksheet worker fallback".into(), reason);
            self.state.replace(State::Failed);
            (self.wake)();
        }
    }

    fn receive(&self, data: JsValue) -> Result<(), JsValue> {
        let field = |name: &str| Reflect::get(&data, &name.into());
        match field("type")?.as_string().as_deref() {
            Some("ready") if matches!(*self.state.borrow(), State::Starting) => {
                self.state.replace(State::Ready);
            }
            Some("frame") => {
                let bitmap = WorkerBitmap(field("bitmap")?.dyn_into()?);
                let attempt = field("attempt")?.as_f64();
                match self.state.replace(State::Ready) {
                    State::Pending(frame) if attempt == Some(f64::from(frame.attempt)) => {
                        self.state.replace(State::Received(frame, bitmap));
                    }
                    _ => return Err("Unexpected worksheet frame".into()),
                }
            }
            Some("error") => return Err(field("message")?),
            _ => return Err("Unexpected worksheet worker message".into()),
        }
        self.cancel_timer();
        (self.wake)();
        Ok(())
    }
}

pub(crate) struct WorkerRender {
    worker: Worker,
    connection: Rc<Connection>,
    timeout: Closure<dyn Fn()>,
    _message: Closure<dyn Fn(MessageEvent)>,
    _error: Closure<dyn Fn(Event)>,
    confirmed_grid: Option<u32>,
    next_attempt: u32,
}

pub(crate) struct PendingFrame {
    pub candidate: FrameCandidate,
    pub size: CanvasSize,
    pub dpr: f64,
    pub font_epoch: u64,
    attempt: u32,
    pub grid_id: u32,
}

pub(crate) struct WorkerBitmap(pub ImageBitmap);

impl Drop for WorkerBitmap {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl WorkerRender {
    pub(crate) fn start(wake: impl Fn() + 'static) -> Result<Option<Self>, JsValue> {
        let window = leptos::prelude::window();
        let document = leptos::prelude::document();
        let url = Url::new(&window.location().href()?)?;
        if document.fonts().size() > 0
            || url.search_params().get("worksheet-renderer").as_deref() == Some("page")
        {
            return Ok(None);
        }
        let base = document.base_uri()?.ok_or("Missing document base URL")?;
        let loader = Url::new_with_base("worksheet-rasterizer_loader.js", &base)?;
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(&loader.href(), &options)?;
        let connection = Rc::new(Connection {
            state: RefCell::new(State::Starting),
            timer: Cell::new(None),
            window,
            wake: Box::new(wake),
        });
        let port = Rc::clone(&connection);
        let message = Closure::new(move |event: MessageEvent| {
            if let Err(error) = port.receive(event.data()) {
                port.fail(&error);
            }
        });
        let port = Rc::clone(&connection);
        let error = Closure::new(move |event: Event| {
            let reason = event
                .dyn_ref::<ErrorEvent>()
                .map(ErrorEvent::message)
                .unwrap_or_else(|| event.type_());
            port.fail(&reason.into());
        });
        let port = Rc::clone(&connection);
        let timeout = Closure::new(move || port.fail(&"Worksheet worker timed out".into()));
        worker.set_onmessage(Some(message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(error.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(error.as_ref().unchecked_ref()));
        let renderer = Self {
            worker,
            connection,
            timeout,
            _message: message,
            _error: error,
            confirmed_grid: None,
            next_attempt: 1,
        };
        renderer.arm_timeout()?;
        Ok(Some(renderer))
    }

    fn arm_timeout(&self) -> Result<(), JsValue> {
        let id = self
            .connection
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                self.timeout.as_ref().unchecked_ref(),
                3000,
            )?;
        self.connection.timer.set(Some(id));
        Ok(())
    }

    pub(crate) fn is_ready(&self) -> bool {
        matches!(*self.connection.state.borrow(), State::Ready)
    }

    pub(crate) fn is_busy(&self) -> bool {
        matches!(*self.connection.state.borrow(), State::Pending(_))
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(*self.connection.state.borrow(), State::Failed)
    }

    /// Return the candidate for local rendering if it cannot go to the worker.
    pub(crate) fn submit(
        &mut self,
        candidate: FrameCandidate,
        size: CanvasSize,
        dpr: f64,
        font_epoch: u64,
    ) -> Option<FrameCandidate> {
        if !self.is_ready() {
            return Some(candidate);
        }
        let Some((frame, change)) = candidate.layers() else {
            return Some(candidate);
        };
        let attempt = self.next_attempt;
        let Some(next_attempt) = attempt.checked_add(1) else {
            self.connection
                .fail(&"Worksheet attempt counter exhausted".into());
            return Some(candidate);
        };
        let (grid_id, layers) = match (change, self.confirmed_grid) {
            (FrameChange::OverlayOnly, Some(grid_id)) => (
                grid_id,
                WorkerLayers::Overlay {
                    overlay: frame.overlay.clone(),
                },
            ),
            _ => (
                attempt,
                WorkerLayers::Full {
                    grid: frame.grid.clone(),
                    overlay: frame.overlay.clone(),
                },
            ),
        };
        let packet = WorkerFrame {
            attempt,
            grid_id,
            size,
            dpr,
            layers,
        };
        let result = packet
            .encode()
            .map_err(|error| JsValue::from_str(&error.to_string()))
            .and_then(|bytes| {
                // The worker takes ownership of this buffer. Wasm memory stays on the page.
                let buffer = Uint8Array::from(bytes.as_slice()).buffer();
                self.worker
                    .post_message_with_transfer(&buffer, &Array::of1(&buffer))?;
                self.arm_timeout()
            });
        if let Err(error) = result {
            self.connection.fail(&error);
            return Some(candidate);
        }
        self.next_attempt = next_attempt;
        self.connection.state.replace(State::Pending(PendingFrame {
            candidate,
            size,
            dpr,
            font_epoch,
            attempt,
            grid_id,
        }));
        None
    }

    pub(crate) fn take_frame(&mut self) -> Option<(PendingFrame, WorkerBitmap)> {
        match self.connection.state.replace(State::Ready) {
            State::Received(frame, bitmap) => Some((frame, bitmap)),
            other => {
                self.connection.state.replace(other);
                None
            }
        }
    }

    pub(crate) fn confirm_grid(&mut self, grid_id: u32) {
        self.confirmed_grid = Some(grid_id);
    }

    pub(crate) fn invalidate_grid(&mut self) {
        self.confirmed_grid = None;
    }
}

impl Drop for WorkerRender {
    fn drop(&mut self) {
        self.connection.cancel_timer();
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.set_onmessageerror(None);
        self.worker.terminate();
    }
}
