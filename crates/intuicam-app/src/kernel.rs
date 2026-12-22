//! The page's side of the kernel worker (`web/kernel-worker.js`, the crate
//! `intuicam-kernel-web`): asks it to read a model or make solids, and holds the answer
//! until the app takes it.

use std::cell::RefCell;
use std::marker::PhantomData;

use intuicam_kernel_web::Request;

use crate::worker::{self, Remote, Slot};

/// An answer to come.
pub struct Reply<T> {
    slot: Slot,
    of: PhantomData<T>,
}

impl<T: serde::de::DeserializeOwned> Reply<T> {
    /// The answer, once, when it is there.
    pub fn take(&self) -> Option<Result<T, String>> {
        let answer = self.slot.borrow_mut().take()?;
        Some(
            answer
                .map_err(|e| format!("the CAD kernel: {e}"))
                .and_then(|json| serde_json::from_str(&json).map_err(|e| e.to_string())),
        )
    }
}

thread_local! {
    static KERNEL: RefCell<Remote> = RefCell::new(Remote::new(|| {
        web_sys::Worker::new(&crate::web::versioned("kernel-worker.js"))
    }));
}

/// Starts the worker, so its code is there when it is first asked.
pub fn warm_up() {
    worker::warm_up(&KERNEL);
}

/// Asks for `request`; `ctx` is repainted when the answer is there.
pub fn ask<T>(ctx: &egui::Context, request: &Request, bytes: &[u8]) -> Reply<T> {
    let json = serde_json::to_string(request).expect("a request serialises");
    Reply {
        slot: worker::ask(&KERNEL, ctx, &json, bytes),
        of: PhantomData,
    }
}
