//! # intui-model
//!
//! The record of a part: its drawings, its surfaces and what is wanted of them, the steps and
//! program lines that make them, what was run and what was measured (issue #735). STEP, STEP-NC,
//! G-code and `.intui` files read and write this model; none of them is it.
//!
//! - Every thing has a lasting [`Id`], given once. The IDs of different kinds are different
//!   types, and each kind of [`Link`] joins only what it may join.
//! - [`Facts`] cannot be worked out again; [`Results`] can. They are different types: a job
//!   becomes a fact only when it is [started](Part::start).
//! - What is wanted ([`Requirement`]), expected ([`Expected`]) and measured ([`Measurement`]) has
//!   three places, and each value says where it comes from.
//! - A [`View`] answers: what makes a surface, which line cuts it, what it became, what is out of
//!   date. There is none of a part that does not hold together ([`Part::problems`]).
//! - The saved form is described in `docs/format` and has types of its own ([`saved`]), written
//!   out of its schemas. A change in here does not change a file.
//!
//! The words follow ISO 14649 and ISO 10303-238 (step, setup, operation), ISO 23952
//! (measurement), ISO 1101 and ISO 286; `docs/format/why.md` says which were checked. The links
//! have no standard. No files, clocks, chance or screens; it builds for
//! `wasm32-unknown-unknown`.

mod canonical;
mod convert;
mod editable;
mod facts;
mod id;
mod job;
mod part;
mod profile;
#[rustfmt::skip]
pub mod saved;
pub mod schema;
mod shape;
mod template;
mod touch;
mod view;
mod words;

pub use canonical::{canonical, Digest};
pub use facts::*;
pub use id::{Id, Thing};
pub use job::*;
pub use part::{Part, Results, Written, DRAFT};
pub use profile::{Profile, Segment, SegmentKind, Size, SizedBy, Stretch};
pub use saved::Extensions;
pub use schema::Schema;
pub use shape::{Bulge, Frame, Point, Shape, Side, Towards};
pub use template::{Chamfer, Collar, Corner, Groove, Seat, Step as ShaftStep, Template, Use};
pub use view::{Event, ExpectedAt, MadeBy, MeasuredAt, Origin, StepAt, View, Wanted};

/// One thing that is wrong, as a sentence.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Problem(pub String);

/// Something was not read, written or answered, with every reason.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", .0.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join("; "))]
pub struct Refused(pub Vec<Problem>);
