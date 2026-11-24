use iron_canvas_canvas2d::WorkerRasterizer;
use js_sys::Array;
use wasm_bindgen::prelude::*;

fn main() {}

#[wasm_bindgen]
pub struct WorksheetRasterizer(WorkerRasterizer);

#[wasm_bindgen]
impl WorksheetRasterizer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<Self, JsValue> {
        WorkerRasterizer::new().map(Self)
    }

    pub fn draw(&mut self, bytes: &[u8]) -> Result<Array, JsValue> {
        let (attempt, bitmap) = self.0.render(bytes)?;
        Ok(Array::of2(&JsValue::from(attempt), bitmap.as_ref()))
    }
}
