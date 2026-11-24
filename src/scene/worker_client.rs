//! Track one render attempt and the grid it confirms.

use iron_canvas::{FrameCandidate, FrameChange};
use iron_canvas_core::{
    CanvasSize,
    scene::worker::{WorkerFrame, WorkerLayers},
};
use wasm_bindgen::{JsValue, closure::Closure, prelude::wasm_bindgen};
use web_sys::ImageBitmap;

#[wasm_bindgen(module = "/src/scene/worker_client.js")]
extern "C" {
    type WorksheetPort;
    #[wasm_bindgen(constructor, catch)]
    fn new(wake: &Closure<dyn Fn()>) -> Result<WorksheetPort, JsValue>;
    #[wasm_bindgen(method)]
    fn status(this: &WorksheetPort) -> String;
    #[wasm_bindgen(method, catch)]
    fn send(this: &WorksheetPort, bytes: &[u8]) -> Result<(), JsValue>;
    #[wasm_bindgen(method, js_name = takeReply)]
    fn take_reply(this: &WorksheetPort) -> Option<WorkerReply>;
    #[wasm_bindgen(method)]
    fn dispose(this: &WorksheetPort);

    type WorkerReply;
    #[wasm_bindgen(method, getter)]
    fn attempt(this: &WorkerReply) -> u32;
    #[wasm_bindgen(method, getter)]
    fn bitmap(this: &WorkerReply) -> ImageBitmap;
}

pub(crate) struct WorkerRender {
    port: WorksheetPort,
    _wake: Closure<dyn Fn()>,
    pending: Option<PendingFrame>,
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
    pub(crate) fn start(wake: impl Fn() + 'static) -> Result<Self, JsValue> {
        let wake = Closure::new(wake);
        Ok(Self {
            port: WorksheetPort::new(&wake)?,
            _wake: wake,
            pending: None,
            confirmed_grid: None,
            next_attempt: 1,
        })
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.port.status() == "ready"
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.port.status() == "busy"
    }

    pub(crate) fn failed(&self) -> bool {
        self.port.status() == "failed"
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
            self.port.dispose();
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
            .and_then(|bytes| self.port.send(&bytes));
        if let Err(error) = result {
            web_sys::console::warn_1(&error);
            self.port.dispose();
            return Some(candidate);
        }
        self.next_attempt = next_attempt;
        self.pending = Some(PendingFrame {
            candidate,
            size,
            dpr,
            font_epoch,
            attempt,
            grid_id,
        });
        None
    }

    pub(crate) fn take_frame(&mut self) -> Option<(PendingFrame, WorkerBitmap)> {
        let reply = self.port.take_reply()?;
        let bitmap = WorkerBitmap(reply.bitmap());
        let pending = self.pending.take()?;
        if pending.attempt != reply.attempt() {
            self.port.dispose();
            return None;
        }
        Some((pending, bitmap))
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
        self.port.dispose();
    }
}
