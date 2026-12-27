//! The example part the tips are planned on: a short shaft with a shoulder, a collar
//! and a groove, small enough to plan in a few milliseconds and with something on it for
//! every turning setting. Fixed, so a tip's drawing does not change between sessions.

use intuicam_analysis::{analyze, AnalysisOptions, PartAnalysis};
use intuicam_cam::{plan_setup, Plan, PlanError, PlanOverrides, PlanRequest, SetupPlanOptions};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{MachineProfile, Material, Quality, ToolLibrary};

/// The finished section, `(z, r)` with the front face at `z = 0` (ISO 841): Ø18 × 20
/// spigot, Ø30 × 12 collar, Ø22 × 18 shaft with a 3 mm groove to Ø18.
pub const SECTION: [(f64, f64); 12] = [
    (0.0, 0.0),
    (0.0, 9.0),
    (-20.0, 9.0),
    (-20.0, 15.0),
    (-32.0, 15.0),
    (-32.0, 11.0),
    (-40.0, 11.0),
    (-40.0, 9.0),
    (-43.0, 9.0),
    (-43.0, 11.0),
    (-50.0, 11.0),
    (-50.0, 0.0),
];

/// A flange, for what differs between long and short parts (roughing strategy): Ø20 × 6
/// spigot, Ø60 × 10 flange, Ø24 × 8 hub.
pub const FLANGE: [(f64, f64); 8] = [
    (0.0, 0.0),
    (0.0, 10.0),
    (-6.0, 10.0),
    (-6.0, 30.0),
    (-16.0, 30.0),
    (-16.0, 12.0),
    (-24.0, 12.0),
    (-24.0, 0.0),
];

/// A slender shaft, for the tailstock: Ø20 × 140 with a Ø16 × 40 front end, 7 diameters
/// long.
pub const PIN: [(f64, f64); 6] = [
    (0.0, 0.0),
    (0.0, 8.0),
    (-40.0, 8.0),
    (-40.0, 10.0),
    (-140.0, 10.0),
    (-140.0, 0.0),
];

/// The section as points.
#[must_use]
pub fn section() -> Vec<Zr> {
    SECTION.iter().map(|&(z, r)| Zr::new(z, r)).collect()
}

/// The example part analysed like a loaded part (axis, profile, features, bar).
///
/// # Panics
///
/// Never for the fixed section (checked by the tests).
#[must_use]
pub fn analysis(machine: &MachineProfile) -> PartAnalysis {
    analysis_of(&SECTION, machine)
}

/// The flange analysed like a loaded part.
///
/// # Panics
///
/// Never for the fixed section (checked by the tests).
#[must_use]
pub fn flange(machine: &MachineProfile) -> PartAnalysis {
    analysis_of(&FLANGE, machine)
}

/// The slender pin analysed like a loaded part.
///
/// # Panics
///
/// Never for the fixed section (checked by the tests).
#[must_use]
pub fn pin(machine: &MachineProfile) -> PartAnalysis {
    analysis_of(&PIN, machine)
}

/// The example part analysed with `options` (turned end for end, a bar given).
///
/// # Panics
///
/// Never for the fixed section with the options the tips use (checked by the tests).
#[must_use]
pub fn analysis_with(machine: &MachineProfile, options: &AnalysisOptions) -> PartAnalysis {
    analysis_of_with(&SECTION, machine, options)
}

fn analysis_of(section: &[(f64, f64)], machine: &MachineProfile) -> PartAnalysis {
    analysis_of_with(section, machine, &AnalysisOptions::default())
}

fn analysis_of_with(
    section: &[(f64, f64)],
    machine: &MachineProfile,
    options: &AnalysisOptions,
) -> PartAnalysis {
    let mut s: Vec<Zr> = section.iter().map(|&(z, r)| Zr::new(z, r)).collect();
    // counter-clockwise, as a section is revolved
    s.reverse();
    let mesh = revolve(&s, 96, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    analyze(&mesh, &machine.chuck, options).expect("example part")
}

/// What the example is planned with: the user's material, machine and tools where the
/// front end has them, the defaults otherwise.
#[derive(Debug, Clone)]
pub struct Inputs {
    /// Workpiece material.
    pub material: Material,
    /// Machine.
    pub machine: MachineProfile,
    /// Tools.
    pub tools: ToolLibrary,
    /// Surface and tolerance targets.
    pub quality: Quality,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            material: intuicam_tooling::builtin_material("c45").expect("built in"),
            machine: MachineProfile::generic_fanuc(),
            tools: ToolLibrary::default_lathe(),
            quality: Quality::default(),
        }
    }
}

/// Plans the example part with `overrides`, exactly as the app plans a part.
///
/// # Errors
///
/// The planner's.
pub fn plan(
    a: &PartAnalysis,
    inputs: &Inputs,
    overrides: PlanOverrides,
) -> Result<Plan, PlanError> {
    plan_setup(
        &PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &inputs.material,
            machine: &inputs.machine,
            tools: &inputs.tools,
            quality: inputs.quality,
            threads: &[],
            fits: &[],
        },
        &SetupPlanOptions {
            overrides,
            ..SetupPlanOptions::default()
        },
    )
}

/// Plans `a` with the tailstock used as `tailstock`, otherwise as [`plan`].
///
/// # Errors
///
/// The planner's.
pub fn plan_with(
    a: &PartAnalysis,
    inputs: &Inputs,
    tailstock: intuicam_tooling::TailstockUse,
) -> Result<Plan, PlanError> {
    plan_setup(
        &PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &inputs.material,
            machine: &inputs.machine,
            tools: &inputs.tools,
            quality: inputs.quality,
            threads: &[],
            fits: &[],
        },
        &SetupPlanOptions {
            tailstock,
            ..SetupPlanOptions::default()
        },
    )
}
