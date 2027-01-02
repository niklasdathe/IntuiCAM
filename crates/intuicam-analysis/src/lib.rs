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
//! 5. [`stock`]: choose bar stock,
//! 6. [`surfaces`]: the surfaces of the part, for its record.
//!
//! [`edges`] finishes the profile's edges (chamfers, ISO 13715 edge breaks) before it
//! goes to planning.
//!
//! [`analyze`] runs the whole chain.

pub mod axis;
pub mod detail;
pub mod edges;
pub mod exact;
pub mod features;
pub mod identity;
mod math;
pub mod profile;
pub mod setup;
pub mod stock;
pub mod surfaces;

use intuicam_geom::exact::{ExactFace, ExactSection};
use intuicam_geom::TriMesh;
use serde::{Deserialize, Serialize};

pub use axis::{detect_axis, AxisFit};
pub use edges::{
    finish_edges, finish_outer_edges, ChamferRequest, EdgeFinish, FinishedProfile, RoundRequest,
};
pub use features::{back_bore_features, recognize_features, Feature, FeatureKind};
pub use identity::{add_drawing, add_scan, settle, Recognised, Says};
pub use profile::{extract_profile, TurnProfile, BACK_BORE_WARNING};
pub use setup::{LatheSetup, Orientation};
pub use stock::{size_stock, StockForm, StockOptions, StockSpec};
pub use surfaces::{surfaces, surfaces_of_outline, Found, FoundSurface};

/// Errors of the analysis.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
pub enum AnalysisError {
    /// The mesh has no triangles.
    #[error("the part has no geometry")]
    Empty,
    /// No axis of rotational symmetry was found.
    #[error("no turning axis found: the part does not look rotationally symmetric (best score {0:.0} %)")]
    NoAxis(f64),
    /// The mesh holds coordinates that are not finite numbers.
    #[error(
        "the part's geometry is broken: {0} of its points are not finite numbers (NaN or infinite)"
    )]
    NotFinite(usize),
    /// The surface has holes where the axis passes through it.
    #[error("the part's surface is not closed ({0} mesh edges border only one triangle) and its axis passes through a gap, so inside and outside cannot be told apart: export the part as a closed solid")]
    Open(usize),
    /// The part is larger than any lathe.
    #[error("the part is {0:.3e} mm across, larger than any lathe: check the model's units")]
    TooLarge(f64),
    /// The part does not fit the machine.
    #[error("{0}")]
    DoesNotFit(String),
    /// The model holds bodies that do not touch, one behind the other along the axis.
    #[error(
        "the model has {count} separate bodies along the axis, up to {gap:.3} mm apart: \
         plan them one at a time"
    )]
    Separate {
        /// How many bodies.
        count: usize,
        /// The widest gap between two of them (mm).
        gap: f64,
    },
    /// A setting is not a usable value (NaN, infinite, zero or negative where a size
    /// must be positive).
    #[error("{0}")]
    Setting(String),
}

/// Thinnest fin (mm across its base) the analysis keeps: a thinner one breaks off at
/// the first touch of a tool, and is what a sliver face of an export looks like (#304).
/// Regression value, no outside reference.
const MIN_FIN_WIDTH: f64 = 0.1;

/// Removes from the outer profile every spike narrower than `min_width` across its base
/// and taller than that: a vertex above both neighbours, which lie less than `min_width`
/// apart along z. Returns one warning per fin.
fn drop_fins(outer: &mut Vec<intuicam_geom::lathe::Zr>, min_width: f64) -> Vec<String> {
    let mut out = Vec::new();
    let mut i: usize = 1;
    while i + 1 < outer.len() {
        let (a, b, c) = (outer[i - 1], outer[i], outer[i + 1]);
        let base = a.r.max(c.r);
        let width = (c.z - a.z).abs();
        if b.r > base + min_width && width < min_width {
            out.push(format!(
                "a fin {width:.3} mm thick and {:.2} mm high at z {:.2} cannot be turned (it \
                 breaks off at the first cut): it is left out of the turning plan",
                b.r - base,
                b.z
            ));
            outer.remove(i);
            i = (i - 1).max(1);
        } else {
            i += 1;
        }
    }
    out
}

/// Narrowest stretch of the axis (mm) with no surface that makes two bodies separate:
/// far above a mesh's rounding, far below any real part's gap.
const SEPARATE_GAP: f64 = 0.01;

/// The stretches of `z` no triangle of `mesh` spans, wider than `min_gap`: the number of
/// bodies they separate and the widest, if any.
fn axial_gaps(mesh: &TriMesh, min_gap: f64) -> Option<(usize, f64)> {
    let mut spans: Vec<(f64, f64)> = mesh
        .triangles
        .iter()
        .map(|t| {
            let z = t.map(|i| mesh.positions[i as usize].z);
            (z[0].min(z[1]).min(z[2]), z[0].max(z[1]).max(z[2]))
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reach = f64::NEG_INFINITY;
    let (mut count, mut widest) = (1, 0.0_f64);
    for (lo, hi) in spans {
        if reach.is_finite() && lo - reach > min_gap {
            count += 1;
            widest = widest.max(lo - reach);
        }
        reach = reach.max(hi);
    }
    (count > 1).then_some((count, widest))
}

/// Largest part (mm) the analysis takes: 100 m, beyond the largest lathes built, and
/// far below where the planner's fixed-point polygon arithmetic runs out of range.
const MAX_EXTENT: f64 = 1e5;

/// Length over diameter beyond which a part held only in the chuck needs support: US
/// Army TC 9-524 (1996) page 7-30, see `intuicam_tooling::slenderness`. The planner's
/// guard (`intuicam_cam::slenderness_findings`) checks the deflection as well.
const MAX_UNSUPPORTED_SLENDERNESS: f64 = intuicam_tooling::slenderness::MAX_UNSUPPORTED_SLENDERNESS;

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
    /// Recognised features, front to back: those of this setup (without a bore that opens
    /// at the back, see [`Self::all_features`]).
    pub features: Vec<Feature>,
    /// Bar stock.
    pub stock: StockSpec,
    /// Things the user should know (non-axisymmetric details, second setups, ...).
    pub warnings: Vec<String>,
    /// The exact section the profile was built from (pieces in setup coordinates, with the
    /// B-rep face each came from); `None` when the profile is the mesh slice.
    pub exact: Option<ExactSection>,
}

impl PartAnalysis {
    /// Every feature of the finished part: [`Self::features`] and those of a bore that
    /// opens at the back, which a second setup makes.
    #[must_use]
    pub fn all_features(&self) -> Vec<Feature> {
        let mut all = self.features.clone();
        all.extend(back_bore_features(&self.profile));
        all
    }
}

/// How the part lies on the lathe, without the rest of the analysis: what
/// [`analyze_with_faces`] finds for the same axis and flip. Opening a saved part compares it with
/// the frame that was saved.
///
/// # Errors
///
/// As [`analyze`].
pub fn placement(
    mesh: &TriMesh,
    axis_direction: Option<intuicam_geom::DVec3>,
    flip: bool,
) -> Result<LatheSetup, AnalysisError> {
    placed(mesh, axis_direction, flip).map(|(_, setup, _)| setup)
}

/// The axis, the placement and the profile of the mesh in it.
fn placed(
    mesh: &TriMesh,
    axis_direction: Option<intuicam_geom::DVec3>,
    flip: bool,
) -> Result<(AxisFit, LatheSetup, TurnProfile), AnalysisError> {
    if mesh.is_empty() {
        return Err(AnalysisError::Empty);
    }
    let not_finite = mesh.positions.iter().filter(|p| !p.is_finite()).count();
    if not_finite > 0 {
        return Err(AnalysisError::NotFinite(not_finite));
    }
    let extent = mesh.bounds().size().max_element();
    if extent > MAX_EXTENT {
        return Err(AnalysisError::TooLarge(extent));
    }
    let axis = match axis_direction {
        Some(d) => axis::fit_axis_with_direction(mesh, d),
        None => detect_axis(mesh)?,
    };
    // the automatic choice first, all of its rules; the user's flip turns that round
    // (#298: flipping an intermediate rule's choice was undone by the next rule)
    let (mut setup, basis) = setup::orient_with_basis(mesh, &axis, false);
    let mut profile = extract_profile(&mesh.to_local(&setup.frame));
    if matches!(basis, setup::Basis::Shape | setup::Basis::Alike) {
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
        } else if basis == setup::Basis::Alike {
            // alike in size and undercut: the finer profile decides, never the sign of
            // the fitted axis, which a rigid motion of the model can flip (#257)
            match setup::front_first(&profile.outer, profile.length) {
                Some(false) => {
                    setup = setup.reversed(FINER_REASON.into());
                    profile = extract_profile(&mesh.to_local(&setup.frame));
                }
                Some(true) => setup.reason = FINER_REASON.into(),
                None => {}
            }
        }
    }
    if flip {
        setup = setup.reversed("turned end for end".into());
        profile = extract_profile(&mesh.to_local(&setup.frame));
    }
    Ok((axis, setup, profile))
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
    analyze_with_faces(mesh, &[], chuck, options)
}

/// Why a part with alike ends is turned as it is ([`setup::front_first`]).
const FINER_REASON: &str = "the ends are alike in size; the end that is smaller first, such as \
                            one with a chamfer, faces the tailstock, where this setup's tools reach it";

/// The section pieces of each face that is a surface of revolution of a curve (not an
/// analytic surface), as segments, one list per face.
fn freeform_meridians(
    faces: &[ExactFace],
    sec: &ExactSection,
) -> Vec<Vec<(intuicam_geom::lathe::Zr, intuicam_geom::lathe::Zr)>> {
    use intuicam_geom::exact::{ExactSurface, SectionShape};
    faces
        .iter()
        .filter(|f| matches!(f.surface, ExactSurface::Revolution { .. }))
        .map(|f| {
            sec.pieces
                .iter()
                .filter(|p| p.face_index == f.face_index)
                .filter_map(|p| match p.shape {
                    SectionShape::Line { a, b } => Some((a, b)),
                    SectionShape::Arc { .. } => None,
                })
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .collect()
}

/// [`analyze`] with the part's exact analytic faces (from its B-rep, in the mesh's world
/// frame). When they give a complete turned section that agrees with the mesh profile
/// ([`exact::MESH_AGREEMENT`]), the profile is built from it ([`exact::exact_profile`]);
/// otherwise the mesh profile stands and a warning says why. No faces: same as [`analyze`].
///
/// # Errors
///
/// [`AnalysisError`] when the mesh is empty or not a turned part.
pub fn analyze_with_faces(
    mesh: &TriMesh,
    faces: &[ExactFace],
    chuck: &intuicam_tooling::machine::Chuck,
    options: &AnalysisOptions,
) -> Result<PartAnalysis, AnalysisError> {
    options
        .stock
        .check(MAX_EXTENT)
        .map_err(AnalysisError::Setting)?;
    let (axis, setup, mut profile) = placed(mesh, options.axis_direction, options.flip)?;
    let mut exact_warning = None;
    let mut exact_section = None;
    if !faces.is_empty() {
        match exact::exact_profile(faces, &setup, &profile) {
            Ok(e) => {
                profile = e.profile;
                exact_section = Some(e.section);
            }
            Err(w) => exact_warning = Some(w),
        }
    }
    let fins = drop_fins(&mut profile.outer, MIN_FIN_WIDTH);
    let mut features = recognize_features(&profile);
    if let Some(sec) = &exact_section {
        features = features::join_contours(features, &freeform_meridians(faces, sec));
    }
    let stock = size_stock(&profile, chuck, &options.stock);
    let mut warnings = profile.warnings.clone();
    warnings.extend(fins);
    warnings.extend(exact_warning);
    let local = mesh.to_local(&setup.frame);
    // bodies one behind the other along the axis leave stretches of z no triangle spans:
    // a profile would bridge them with surface the model does not have (#300)
    if let Some((count, gap)) = axial_gaps(&local, SEPARATE_GAP) {
        return Err(AnalysisError::Separate { count, gap });
    }
    let contacts: Vec<_> = exact_section
        .iter()
        .flat_map(|s| &s.contacts)
        .filter_map(|c| match *c {
            intuicam_geom::exact::SectionShape::Line { a, b } => Some((a, b)),
            intuicam_geom::exact::SectionShape::Arc { .. } => None,
        })
        .collect();
    let off = detail::off_profile_except(&local, &profile, &contacts);
    let recesses = off
        .map(|_| detail::face_recesses(&local, &profile))
        .unwrap_or_default();
    // the planner cuts the ones open to the front, and says so where it cannot
    for g in recesses.iter().filter(|g| !g.front) {
        warnings.push(format!(
            "a ring-shaped recess open to the back, Ø{:.2} to Ø{:.2} and {:.2} mm deep, is not \
             in the turning plan: it takes a face grooving tool in a second setup",
            2.0 * g.r_inner,
            2.0 * g.r_outer,
            g.depth
        ));
    }
    profile.face_recesses = recesses
        .iter()
        .filter(|g| g.front)
        .map(|g| g.section.clone())
        .collect();
    // a detail no deeper than the recess is the recess itself
    let deepest = recesses.iter().map(|g| g.depth).fold(0.0, f64::max);
    let off = off.filter(|o| o.depth > deepest + detail::tolerance(&profile));
    if let Some(off) = off {
        warnings.push(format!(
            "surface between z {:.2} and z {:.2} lies up to {:.2} mm inside the turned outline, \
             where a lathe cannot reach it: a flat, cross hole, keyway, eccentric form or closed \
             cavity. It is left out of the turning plan ({:.0} % of the surface fits no axis)",
            off.z_max,
            off.z_min,
            off.depth,
            (1.0 - axis.symmetry) * 100.0
        ));
    } else if recesses.is_empty() && axis.symmetry < 0.97 {
        warnings.push(format!(
            "{:.0} % of the surface is not rotationally symmetric (flats, cross holes, keyways): \
             those details need milling and are left out of the turning plan",
            (1.0 - axis.symmetry) * 100.0
        ));
    }
    let size = profile.length.max(2.0 * profile.max_radius);
    let open = mesh.open_edges((size * 1e-7).max(1e-9));
    // a closed surface is crossed an even number of times by any line; an odd count
    // leaves inside and outside undefined along the axis, so no profile can be trusted
    if open > 0 && profile::axis_crossings(&local).len() % 2 == 1 {
        return Err(AnalysisError::Open(open));
    }
    if open > 0 {
        warnings.push(format!(
            "the surface is not closed: {open} mesh edges border only one triangle (a gap or a \
             missing face), so the profile may be incomplete; export the part as a solid"
        ));
    }
    if size < 1.0 {
        warnings.push(format!(
            "the part is only {size:.3} mm across: if the model was drawn in metres or inches, \
             scale it to millimetres before planning"
        ));
    }
    let slenderness = profile.length / (2.0 * profile.max_radius).max(1e-9);
    if slenderness > MAX_UNSUPPORTED_SLENDERNESS {
        warnings.push(format!(
            "the part is {slenderness:.1} times as long as its diameter: beyond about \
             {MAX_UNSUPPORTED_SLENDERNESS:.0} times it bends away from the tool unless the \
             tailstock (or a steady rest) supports it"
        ));
    }
    if !stock.fits_chuck {
        warnings.push(format!(
            "the Ø{:.1} bar is outside the chuck's gripping range Ø{:.0}–Ø{:.0}",
            stock.diameter, chuck.min_grip_diameter, chuck.max_grip_diameter
        ));
    }
    Ok(PartAnalysis {
        axis,
        setup,
        profile,
        features,
        stock,
        warnings,
        exact: exact_section,
    })
}
