//! A `tracing` subscriber that adds up the wall time of every span by its path.
//!
//! Spans nest: a span entered while `plan` is open is recorded as `plan/<name>`, and
//! its time is also part of `plan` (inclusive times). Spans are assumed to be entered
//! and left on one thread, as the pipeline is single-threaded.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// Time and count of one span path.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpanTotal {
    /// Summed wall time.
    pub time: Duration,
    /// Times the span was entered.
    pub count: u32,
}

#[derive(Default)]
struct State {
    names: Vec<&'static str>,
    stack: Vec<(String, Instant)>,
    totals: BTreeMap<String, SpanTotal>,
    order: Vec<String>,
}

/// The subscriber; clone the handle before installing it to read the totals.
#[derive(Clone, Default)]
pub struct Recorder {
    state: Arc<Mutex<State>>,
}

impl Recorder {
    /// A recorder with nothing recorded.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `f` with this recorder as the thread's subscriber and returns its result.
    pub fn record<T>(&self, f: impl FnOnce() -> T) -> T {
        tracing::subscriber::with_default(self.clone(), f)
    }

    /// The totals so far, by span path.
    #[must_use]
    pub fn totals(&self) -> BTreeMap<String, SpanTotal> {
        self.state.lock().expect("recorder lock").totals.clone()
    }

    /// The totals in the order their spans were first entered (a parent before its
    /// children).
    #[must_use]
    pub fn ordered(&self) -> Vec<(String, SpanTotal)> {
        let s = self.state.lock().expect("recorder lock");
        s.order.iter().map(|p| (p.clone(), s.totals[p])).collect()
    }

    /// Forgets everything recorded.
    pub fn reset(&self) {
        let mut s = self.state.lock().expect("recorder lock");
        s.names.clear();
        s.stack.clear();
        s.totals.clear();
        s.order.clear();
    }
}

impl Subscriber for Recorder {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let mut s = self.state.lock().expect("recorder lock");
        s.names.push(span.metadata().name());
        Id::from_u64(s.names.len() as u64)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, span: &Id) {
        let index = usize::try_from(span.into_u64()).expect("span id") - 1;
        let mut s = self.state.lock().expect("recorder lock");
        let name = s.names[index];
        let path = match s.stack.last() {
            Some((parent, _)) => format!("{parent}/{name}"),
            None => name.to_string(),
        };
        if !s.totals.contains_key(&path) {
            s.totals.insert(path.clone(), SpanTotal::default());
            s.order.push(path.clone());
        }
        s.stack.push((path, Instant::now()));
    }

    fn exit(&self, _: &Id) {
        let now = Instant::now();
        let mut s = self.state.lock().expect("recorder lock");
        let Some((path, start)) = s.stack.pop() else {
            return;
        };
        let t = s.totals.entry(path).or_default();
        t.time += now - start;
        t.count += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: none outside the code (a timer); regression test of the nesting and
    // of inclusive times, checked against a sleep the OS guarantees as a lower bound.
    #[test]
    fn nested_spans_are_inclusive() {
        let r = Recorder::new();
        r.record(|| {
            let _outer = tracing::info_span!("outer").entered();
            for _ in 0..2 {
                let _inner = tracing::info_span!("inner").entered();
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let t = r.totals();
        assert_eq!(t["outer"].count, 1);
        assert_eq!(t["outer/inner"].count, 2);
        assert!(t["outer/inner"].time >= Duration::from_millis(10));
        assert!(t["outer"].time >= t["outer/inner"].time);
        assert!(!t.contains_key("inner"));
        let order: Vec<String> = r.ordered().into_iter().map(|(p, _)| p).collect();
        assert_eq!(order, ["outer", "outer/inner"]);
    }
}
