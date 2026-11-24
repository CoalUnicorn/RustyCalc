//! Dedicated worker entry point, initialized by Trunk's module loader.
use iron_canvas_canvas2d::WorkerRasterizer;
use js_sys::{Array, ArrayBuffer, Object, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{DedicatedWorkerGlobalScope, MessageEvent};

fn reply(kind: &str) -> Result<Object, JsValue> {
    let message = Object::new();
    Reflect::set(&message, &"type".into(), &kind.into())?;
    Ok(message)
}

fn draw(
    scope: &DedicatedWorkerGlobalScope,
    rasterizer: &mut WorkerRasterizer,
    data: JsValue,
) -> Result<(), JsValue> {
    let buffer = data.dyn_into::<ArrayBuffer>()?;
    let bytes = Uint8Array::new(&buffer).to_vec();
    let message = reply("frame")?;
    let (attempt, bitmap) = rasterizer.render(&bytes)?;
    let send = || {
        Reflect::set(&message, &"attempt".into(), &attempt.into())?;
        Reflect::set(&message, &"bitmap".into(), &bitmap)?;
        scope.post_message_with_transfer(&message, &Array::of1(&bitmap))
    };
    let result = send();
    if result.is_err() {
        bitmap.close();
    }
    result
}

fn start() -> Result<(), JsValue> {
    let scope: DedicatedWorkerGlobalScope = js_sys::global().dyn_into()?;
    let mut rasterizer = WorkerRasterizer::new()?;
    let sender = scope.clone();
    let listener = Closure::<dyn FnMut(MessageEvent) -> Result<(), JsValue>>::new(
        move |event: MessageEvent| {
            if let Err(error) = draw(&sender, &mut rasterizer, event.data()) {
                let message = reply("error")?;
                Reflect::set(&message, &"message".into(), &error)?;
                sender.post_message(&message)?;
            }
            Ok::<(), JsValue>(())
        },
    );
    scope.set_onmessage(Some(listener.into_js_value().unchecked_ref()));
    scope.post_message(&reply("ready")?.into())
}

fn main() {
    if let Err(error) = start() {
        wasm_bindgen::throw_val(error);
    }
}
