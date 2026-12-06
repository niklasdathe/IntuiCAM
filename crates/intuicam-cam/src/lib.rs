//! # intuicam-cam
//!
//! Lathe toolpath generation, operation planning and material-removal simulation.
//!
//! All geometry lives in the (z, r) half-plane of the setup (ISO 841 axes, work zero on
//! the front face). Tools are planned in their configuration space ([`config`]), so no
//! toolpath can gouge the part, whatever the tool's shape.

pub mod config;
pub mod dimension;
pub mod finding;
pub mod fit;
pub mod ops;
pub mod path;
pub mod plan;
pub mod render;
pub mod samples;
pub mod shape;
pub mod simulate;
pub mod thread;
pub mod workpiece;

pub use dimension::{
    verify_dimensions, verify_plan_dimensions, Decision, DimensionCheck, DimensionKind,
    DimensionOptions, DimensionalReport, ToleranceSource, ToleranceZone,
};
pub use finding::{Finding, Severity};
pub use fit::FitRequest;
pub use path::{Move, MoveKind, Spindle, Toolpath};
pub use plan::{plan, Operation, OperationKind, Plan, PlanError, PlanRequest};
pub use thread::{ThreadCycle, ThreadRequest};
