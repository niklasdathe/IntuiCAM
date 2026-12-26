//! Reading files off the window's thread on the desktop, as [`crate::kernel`] does in the
//! browser: the work runs on a thread of its own, and the app takes the answer on the first
//! frame after it is there.

use std::sync::mpsc::{channel, Receiver, TryRecvError};

use crate::planning::Repaint;

/// An answer to come. Dropping it gives the work up: a thread cannot be stopped, so it ends
/// on its own and nobody takes what it read.
pub struct Reply<T>(Receiver<Result<T, String>>);

impl<T> Reply<T> {
    /// The answer, once, when it is there.
    pub fn take(&self) -> Option<Result<T, String>> {
        match self.0.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the reader stopped on it".into())),
        }
    }
}

/// Runs `work` on a thread; `ctx` is repainted when it has ended, also by a panic.
pub fn start<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Reply<T> {
    let (tx, answer) = channel();
    // dropped last: the frame it asks for finds the answer, or the sender gone
    let repaint = Repaint(ctx.clone());
    std::thread::spawn(move || {
        let _repaint = repaint;
        let tx = tx;
        // an error here: the user gave the file up
        let _ = tx.send(work());
    });
    Reply(answer)
}
