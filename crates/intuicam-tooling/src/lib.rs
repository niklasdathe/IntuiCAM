//! # intuicam-tooling
//!
//! The resources a turning job is planned against, as plain serialisable data:
//!
//! - [`material`]: workpiece materials with their ISO 513 group and cutting-force data,
//! - [`iso`]: ISO 1832 insert and ISO 5608 holder designations, decoded into geometry,
//! - [`tool`]: turning, grooving, threading, parting tools and drills, and their 2D cutting
//!   outline and reach in the lathe half-plane,
//! - [`library`]: a ready-to-use default tool library,
//! - [`machine`]: lathe profiles (spindle, power, travel, chuck),
//! - [`cutting`]: speeds, feeds and depths of cut from material, tool and quality targets,
//! - [`wall`]: the thinnest wall a cut and a chuck leave undamaged,
//! - [`thread`]: ISO metric threads (ISO 68-1 profile, ISO 261 pitches, ISO 965-1 classes).
//!
//! Nothing here performs I/O or depends on a geometry kernel, so it compiles for every
//! target, including sandboxed WebAssembly plugins.

pub mod assembly;
pub mod centre;
pub mod cutting;
pub mod drill_holder;
pub mod drilling;
pub mod fits;
pub mod holder;
pub mod iso;
pub mod library;
pub mod linuxcnc;
pub mod machine;
pub mod material;
pub mod slenderness;
pub mod solidcraft;
pub mod station;
pub mod tailstock;
pub mod thread;
pub mod tolerance;
pub mod tool;
pub mod wall;
pub mod workholding;

pub use assembly::{
    workpiece_stock_mesh, AssemblyComponentKind, ClearancePair, ClearanceReport, MachineAssembly,
    MachinePose, TailstockConfig, TurretStation3d,
};
pub use centre::{centre_mesh, CentreHole, LiveCentre};
pub use cutting::{recommend, CuttingData, CuttingRequest, OperationClass, Quality};
pub use drill_holder::{
    AdapterKind, AxialSegment, DrillHolder, DrillHolderKind, ErColletSize, ErColletSpec, ErNutType,
    MorseTaper, MorseTaperSpec, StationMountKind,
};
pub use drilling::{drill_diameter_tolerance, drilled_hole_range, DrillMaterial, DrilledHoleRange};
pub use fits::ToleranceClass;
pub use holder::HolderBody;
pub use library::{MissingTool, ToolLibrary};
pub use linuxcnc::{
    default_sim_limits, generate_sim_ini, parse_tool_table, IniError, LinuxCncIni,
    LinuxCncToolEntry, SimIniOptions, ToolTableError,
};
pub use machine::{
    AxisLimits, BarStop, Chuck, IndexAxis, MachineDynamics, MachineProfile, SlidePart, SlideSlab,
    SpindleEnvelope, ToolChanger, ToolIndexing, Travel, TurretEnvelope, TurretGeometry,
};
pub use material::{
    builtin_material, builtin_materials, material_designated, material_from_file, material_group,
    IsoGroup, Material, MaterialFromFile, MaterialGroup, StatedMaterial, MATERIAL_GROUPS,
};
pub use station::{
    DerivedStations, HandChange, StationAssignment, StationIssue, StationKind, StationLayout,
    ToolStationMap,
};
pub use tailstock::{Tailstock, TailstockPlace, TailstockUse};
pub use thread::MetricThread;
pub use tolerance::GeneralTolerance;
pub use tool::{CuttingGeometry, Tool, ToolKind};
pub use workholding::{
    evaluate_clamping, material_friction_factor, required_clamping, soft_jaw_profile,
    ClampingEvaluation, ClampingLoad, ClampingMode, GrippedSurface, JawFriction, JawType,
    RequiredClamping, StockForm, WorkholdingSpec,
};
