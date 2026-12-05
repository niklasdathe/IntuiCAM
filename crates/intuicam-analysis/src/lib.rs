//! # intuicam-analysis
//!
//! Everything IntuiCAM learns from the part's geometry before planning, from a triangle
//! mesh alone (so it works the same for STEP bodies, STL files and meshes handed over by
//! a host application such as SolidCraft):
//!
//! 1. [`axis`]: find the axis of rotational symmetry (the spindle axis),
//! 2. [`setup`]: orient the part on the lathe (which end faces the chuck, work zero),
//! 3. [`profile`]: extract the outer and inner turning profiles in the (z, r) half-plane,
//! 4. [`features`]: recognise turning features (ISO 14649-12 vocabulary),
//! 5. [`stock`]: choose bar stock.
//!
//! [`analyze`] runs the whole chain.

pub mod axis;
pub mod features;
mod math;
pub mod profile;
pub mod setup;
pub mod stock;

use intuicam_geom::TriMesh;
use serde::{Deserialize, Serialize};

pub use axis::{detect_axis, AxisFit};
pub use features::{recognize_features, Feature, FeatureKind};
pub use profile::{extract_profile, TurnProfile};
pub use setup::{LatheSetup, Orientation};
pub use stock::{size_stock, StockOptions, StockSpec};

/// Errors of the analysis.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AnalysisError {
    /// The mesh has no triangles.
    #[error("the part has no geometry")]
    Empty,
    /// No axis of rotational symmetry was found.
    #[error("no turning axis found: the part does not look rotationally symmetric (best score {0:.0} %)")]
    NoAxis(f64),
    /// The part does not fit the machine.
    #[error("{0}")]
    DoesNotFit(String),
}

/// User choices that override the automatic analysis.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalysisOptions {
    /// Force this axis direction (world coordinates) instead of detecting it.
    pub axis_direction: Option<intuicam_geom::DVec3>,
    /// Flip the automatic chuck/tailstock orientation.
    pub flip: bool,
    /// Stock choices.
    pub stock: StockOptions,
}

/// The complete geometric understanding of a part for turning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartAnalysis {
    /// The detected (or forced) spindle axis.
    pub axis: AxisFit,
    /// Placement of the part on the lathe.
    pub setup: LatheSetup,
    /// Turning profiles in setup coordinates.
    pub profile: TurnProfile,
    /// Recognised features, front to back.
    pub features: Vec<Feature>,
    /// Bar stock.
    pub stock: StockSpec,
    /// Things the user should know (non-axisymmetric details, second setups, ...).
    pub warnings: Vec<String>,
}

/// Runs axis detection, orientation, profile extraction, feature recognition and stock
/// sizing on a part mesh given in world (model) coordinates.
///
/// # Errors
///
/// [`AnalysisError`] when the mesh is empty or not a turned part.
pub fn analyze(
    mesh: &TriMesh,
    chuck: &intuicam_tooling::machine::Chuck,
    options: &AnalysisOptions,
) -> Result<PartAnalysis, AnalysisError> {
    if mesh.is_empty() {
        return Err(AnalysisError::Empty);
    }
    let axis = match options.axis_direction {
        Some(d) => axis::fit_axis_with_direction(mesh, d),
        None => detect_axis(mesh)?,
    };
    let (mut setup, basis) = setup::orient_with_basis(mesh, &axis, options.flip);
    let mut profile = extract_profile(&mesh.to_local(&setup.frame));
    if basis == setup::Basis::Shape {
        // shoulders must face the tailstock, where a tool cutting towards the chuck
        // reaches them: turn the part round when that hides less of it
        let here = setup::undercut_area(&profile.outer, profile.length);
        let back = setup::reversed_profile(&profile.outer, profile.length);
        let there = setup::undercut_area(&back, profile.length);
        // the areas are sampled: below 1 % apart the ends are alike, and the size rule stands
        let margin = 0.01 * here.max(there) + 1e-6;
        let reason =
            "the diameters grow towards the chuck this way round, so every shoulder faces the \
                      tailstock, where a tool cutting towards the chuck reaches it";
        if there < here - margin {
            setup = setup.reversed(reason.into());
            profile = extract_profile(&mesh.to_local(&setup.frame));
        } else if here < there - margin {
            setup.reason = reason.into();
        }
    }
    let features = recognize_features(&profile);
    let stock = size_stock(&profile, chuck, &options.stock);
    let mut warnings = profile.warnings.clone();
    if axis.symmetry < 0.97 {
        warnings.push(format!(
            "{:.0} % of the surface is not rotationally symmetric (flats, cross holes, keyways): \
             those details need milling and are left out of the turning plan",
            (1.0 - axis.symmetry) * 100.0
        ));
    }
    Ok(PartAnalysis {
        axis,
        setup,
        profile,
        features,
        stock,
        warnings,
    })
}
