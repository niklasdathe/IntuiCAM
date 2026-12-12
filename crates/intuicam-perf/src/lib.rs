//! Performance measurement for IntuiCAM (roadmap backlog 8, steps 1–3).
//!
//! The core crates name their stages with `tracing` spans and read no clock; this
//! crate is the native front end that supplies one ([`recorder`]), the pinned corpus
//! of parts ([`corpus`]), one pass of the pipeline ([`pass`]) and the statistics the
//! method in `docs/perf/methodology.md` prescribes ([`stats`]).

pub mod corpus;
pub mod pass;
pub mod recorder;
pub mod stats;
