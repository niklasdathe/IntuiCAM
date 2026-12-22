//! A web worker that answers requests: text and bytes in, text back. Each message is
//! `[id, request, bytes]`; the worker's script answers `{id, ok}` or `{id, error}`, and
//! `{lost}` when it is of no more use (its code did not load, or it stopped on a panic).
//! The kernel ([`crate::kernel`]) and the planner ([`crate::planning`]) each have one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::thread::LocalKey;

use wasm_bindgen::prelude::*;

/// An answer to come: taken once, when it is there.
pub type Slot = Rc<RefCell<Option<Result<String, String>>>>;

/// A worker, started when first needed, and those waiting for its answers.
pub struct Remote {
    spawn: fn() -> Result<web_sys::Worker, JsValue>,
    worker: Option<web_sys::Worker>,
    waiting: HashMap<u32, (Slot, egui::Context)>,
    last: u32,
}

/// Where a [`Remote`] lives: its callbacks find it there.
pub type Handle = &'static LocalKey<RefCell<Remote>>;

impl Remote {
    /// No worker yet; `spawn` starts one.
    pub fn new(spawn: fn() -> Result<web_sys::Worker, JsValue>) -> Self {
        Self {
            spawn,
            worker: None,
            waiting: HashMap::new(),
            last: 0,
        }
    }
}

fn field(v: &JsValue, name: &str) -> JsValue {
    js_sys::Reflect::get(v, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

/// Drops the worker, whatever it is doing, and tells everyone waiting `why`. The next
/// request starts a new one.
fn lost(remote: Handle, why: &str) {
    let waiting = remote.with_borrow_mut(|r| {
        if let Some(w) = r.worker.take() {
            w.terminate();
        }
        std::mem::take(&mut r.waiting)
    });
    for (slot, ctx) in waiting.into_values() {
        *slot.borrow_mut() = Some(Err(why.to_string()));
        ctx.request_repaint();
    }
}

fn start(remote: Handle, r: &Remote) -> Result<web_sys::Worker, JsValue> {
    let worker = (r.spawn)()?;
    let on_message =
        Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
            let data = e.data();
            if let Some(why) = field(&data, "lost").as_string() {
                lost(remote, &why);
                return;
            }
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let id = field(&data, "id").as_f64().unwrap_or(0.0) as u32;
            let waiting = remote.with_borrow_mut(|r| r.waiting.remove(&id));
            if let Some((slot, ctx)) = waiting {
                let ok = field(&data, "ok").as_string();
                *slot.borrow_mut() =
                    Some(ok.ok_or_else(|| field(&data, "error").as_string().unwrap_or_default()));
                ctx.request_repaint();
            }
        });
    worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
    let on_error =
        Closure::<dyn Fn()>::new(move || lost(remote, "its code could not be loaded or run"));
    worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    on_error.forget();
    Ok(worker)
}

/// Starts the worker, so its code is there when it is first asked.
pub fn warm_up(remote: Handle) {
    remote.with_borrow_mut(|r| {
        if r.worker.is_none() {
            r.worker = start(remote, r).ok();
        }
    });
}

/// Whether there is a worker: a new one knows nothing of what the one before was told.
pub fn running(remote: Handle) -> bool {
    remote.with_borrow(|r| r.worker.is_some())
}

/// Stops the worker in the middle of what it does; nobody is told.
pub fn stop(remote: Handle) {
    remote.with_borrow_mut(|r| r.waiting.clear());
    lost(remote, "");
}

/// Sends `request` and `bytes`; `ctx` is repainted when the answer is there.
pub fn ask(remote: Handle, ctx: &egui::Context, request: &str, bytes: &[u8]) -> Slot {
    let slot = Slot::default();
    let sent = remote.with_borrow_mut(|r| {
        let worker = match r.worker.take() {
            Some(w) => w,
            None => start(remote, r)?,
        };
        r.last += 1;
        let message = js_sys::Array::of3(
            &r.last.into(),
            &request.into(),
            &js_sys::Uint8Array::from(bytes).into(),
        );
        worker.post_message(&message)?;
        r.waiting.insert(r.last, (slot.clone(), ctx.clone()));
        r.worker = Some(worker);
        Ok::<(), JsValue>(())
    });
    if let Err(e) = sent {
        *slot.borrow_mut() = Some(Err(format!("it could not be started: {e:?}")));
    }
    slot
}
