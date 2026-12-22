//! The page's side of the kernel worker (`web/kernel-worker.js`, the crate
//! `intuicam-kernel-web`): asks it to read a model or make solids, and holds the answer
//! until the app takes it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;

use intuicam_kernel_web::Request;
use wasm_bindgen::prelude::*;

/// An answer to come.
pub struct Reply<T> {
    slot: Slot,
    of: PhantomData<T>,
}

type Slot = Rc<RefCell<Option<Result<String, String>>>>;

impl<T: serde::de::DeserializeOwned> Reply<T> {
    /// The answer, once, when it is there.
    pub fn take(&self) -> Option<Result<T, String>> {
        let answer = self.slot.borrow_mut().take()?;
        Some(answer.and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string())))
    }
}

#[derive(Default)]
struct Kernel {
    worker: Option<web_sys::Worker>,
    waiting: HashMap<u32, (Slot, egui::Context)>,
    last: u32,
}

thread_local! {
    static KERNEL: RefCell<Kernel> = RefCell::default();
}

fn field(v: &JsValue, name: &str) -> JsValue {
    js_sys::Reflect::get(v, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn answer(id: u32, result: Result<String, String>) {
    let waiting = KERNEL.with_borrow_mut(|k| k.waiting.remove(&id));
    if let Some((slot, ctx)) = waiting {
        *slot.borrow_mut() = Some(result);
        ctx.request_repaint();
    }
}

/// The worker is gone (its code did not load, or the kernel stopped on a panic): everyone
/// waiting is told, and the next request starts a new one.
fn lost(why: &str) {
    let waiting = KERNEL.with_borrow_mut(|k| {
        if let Some(w) = k.worker.take() {
            w.terminate();
        }
        std::mem::take(&mut k.waiting)
    });
    for (slot, ctx) in waiting.into_values() {
        *slot.borrow_mut() = Some(Err(why.to_string()));
        ctx.request_repaint();
    }
}

fn spawn() -> Result<web_sys::Worker, JsValue> {
    let worker = web_sys::Worker::new(&crate::web::versioned("kernel-worker.js"))?;
    let on_message = Closure::<dyn Fn(web_sys::MessageEvent)>::new(|e: web_sys::MessageEvent| {
        let data = e.data();
        if let Some(why) = field(&data, "lost").as_string() {
            lost(&why);
            return;
        }
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let id = field(&data, "id").as_f64().unwrap_or(0.0) as u32;
        answer(
            id,
            field(&data, "ok")
                .as_string()
                .ok_or_else(|| field(&data, "error").as_string().unwrap_or_default()),
        );
    });
    worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
    let on_error = Closure::<dyn Fn()>::new(|| lost("the CAD kernel could not be loaded"));
    worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    on_error.forget();
    Ok(worker)
}

/// Starts the worker, so its code is there when it is first asked.
pub fn warm_up() {
    KERNEL.with_borrow_mut(|k| {
        if k.worker.is_none() {
            k.worker = spawn().ok();
        }
    });
}

/// Asks for `request`; `ctx` is repainted when the answer is there.
pub fn ask<T>(ctx: &egui::Context, request: &Request, bytes: &[u8]) -> Reply<T> {
    let slot = Slot::default();
    let sent = KERNEL.with_borrow_mut(|k| {
        let worker = match k.worker.take() {
            Some(w) => w,
            None => spawn()?,
        };
        k.last += 1;
        let json = serde_json::to_string(request).map_err(|e| e.to_string())?;
        let message = js_sys::Array::of3(
            &k.last.into(),
            &json.into(),
            &js_sys::Uint8Array::from(bytes).into(),
        );
        worker.post_message(&message)?;
        k.waiting.insert(k.last, (slot.clone(), ctx.clone()));
        k.worker = Some(worker);
        Ok::<(), JsValue>(())
    });
    if let Err(e) = sent {
        *slot.borrow_mut() = Some(Err(format!("the CAD kernel could not be started: {e:?}")));
    }
    Reply {
        slot,
        of: PhantomData,
    }
}
