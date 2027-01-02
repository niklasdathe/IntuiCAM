//! # intuicam-cam
//!
//! Lathe toolpath generation, operation planning and material-removal simulation.
//!
//! All geometry lives in the (z, r) half-plane of the setup (ISO 841 axes, work zero on
//! the front face). Tools are planned in their configuration space ([`config`]), so no
//! toolpath can gouge the part, whatever the tool's shape.

pub mod back;
mod bar_stop;
pub mod bore;
mod centre;
pub mod config;
pub mod deviation;
pub mod dimension;
pub mod finding;
pub mod fit;
pub mod grid;
pub mod load;
pub mod multi_setup;
mod neck;
pub mod neighbours;
pub mod ops;
pub mod overrides;
pub mod path;
pub mod plan;
pub mod render;
mod rework;
pub mod samples;
mod sections;
mod sequence;
pub mod shape;
pub mod simulate;
mod slender;
pub mod standing;
pub mod stations;
pub mod stepnc;
pub mod thread;
pub mod workpiece;

pub use bar_stop::{BarStopUse, PlannedShape};
pub use bore::{
    bar_section_conflict, bar_wall_conflict, bore_sections, drill_point_height, drill_reach_z,
    BarConflict, BoreSection,
};
pub use deviation::{
    face_deviations, polygon_section, DeviationOptions, DeviationReport, FaceDeviation,
};
pub use dimension::{
    apply_drilling_capability, apply_feed_marks, dimension_characteristics, drilled_bores,
    outside_diameter_zone, verify_dimensions, verify_plan_dimensions, Characteristic, Decision,
    DimensionCheck, DimensionKind, DimensionOptions, DimensionalReport, DrilledBore,
    ToleranceSource, ToleranceZone,
};
pub use finding::{Finding, Severity};
pub use fit::FitRequest;
pub use multi_setup::{
    needs_second_setup, plan_multi_setup, plan_multi_setup_finished, plan_multi_setup_with,
    AxialDatum, ClampingVerdict, DatumTransfer, MultiSetupOptions, MultiSetupPlan, SetupPlan,
    SetupStrategy, WorkOffset,
};
pub use overrides::{OperationOverride, PlanOverrides, RoughingStrategy};
pub use path::{Move, MoveKind, Spindle, Toolpath};
pub use plan::{
    axis_findings, plan, plan_setup, slenderness_findings, workholding_findings, FitZone,
    Operation, OperationKind, Plan, PlanError, PlanRequest, SetupPlanOptions, AXIS_OVERRUN,
};
pub use stepnc::{
    StepNcFeature, StepNcHoleBottom, StepNcPart, StepNcProject, StepNcRawpiece, StepNcSetup,
    StepNcShape, StepNcSize, StepNcTechnology, StepNcTolerance, StepNcWorkingstep,
};
pub use thread::{ThreadCycle, ThreadRequest};
