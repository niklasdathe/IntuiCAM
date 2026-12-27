//! Dimensional verification of simulated cut parts against ISO tolerance zones.
//!
//! Reads the remaining in-process material ([`geo::MultiPolygon`] from
//! [`Plan::remaining_material`](crate::Plan::remaining_material)) using exact 2D
//! scan-line slicing in the `(z, r)` half-plane, compares measured extrema against
//! ISO 286-1/2 (explicit [`FitRequest`](crate::fit::FitRequest) classes) or
//! ISO 2768-1 (general tolerances from [`Quality`]), and classifies conformance per
//! **ISO 14253-1:2017** (5.2–5.4) with expanded measurement uncertainty `U`.
//!
//! Core crate rules apply: pure Rust, no threads, clocks, or I/O (`wasm32`-clean).

use geo::MultiPolygon;
use intuicam_analysis::features::Side;
use intuicam_analysis::{Feature, FeatureKind};
use intuicam_tooling::fits::ToleranceClass;
use intuicam_tooling::{
    drilled_hole_range, DrillMaterial, GeneralTolerance, Quality, ToolKind, ToolLibrary,
};
use serde::{Deserialize, Serialize};

use crate::finding::Finding;
use crate::fit::{FitRequest, MATCH};
use crate::plan::{Operation, OperationKind, Plan};
use crate::workpiece::Workpiece;

/// Distance below which a radius or gap counts as zero (mm).
const AXIS_EPS: f64 = 1e-6;
/// Minimum span (mm) required to place a gauge band safely away from corner radii.
const MIN_GAUGE_SPAN: f64 = 0.05;

/// ISO 14253-1:2017 decision outcome for one dimensional specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Decision {
    /// Entire measured interval plus expanded uncertainty `U` lies inside `[LSL + U, USL - U]`.
    Conform,
    /// Measured values lie inside `[LSL, USL]` (or extend no further than `U`), but
    /// uncertainty prevents a proof of conformance or non-conformance.
    Indeterminate,
    /// Measured values lie outside `[LSL - U, USL + U]`: proved non-conforming.
    NonConform,
    /// Feature could not be measured (e.g. part still attached to bar stock, or span too short).
    Unmeasured,
}

/// Standard authority supplying the tolerance zone.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToleranceSource {
    /// Specific ISO 286 fit class (e.g. `h6`, `H7`).
    Iso286(ToleranceClass),
    /// Limit deviations given on the drawing (e.g. `Ø20 ±0.02`), ISO 14405-1 ± tolerancing.
    Explicit,
    /// ISO 2768-1 general linear tolerance class (`f`, `m`, `c`, `v`).
    Iso2768(GeneralTolerance),
    /// Tighter per-job general tolerance (`Quality::tolerance_mm`).
    TighterGeneral,
}

impl std::fmt::Display for ToleranceSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Iso286(c) => write!(f, "ISO 286 {c}"),
            Self::Explicit => f.write_str("drawing limits"),
            Self::Iso2768(g) => write!(f, "ISO 2768-{}", g.letter()),
            Self::TighterGeneral => f.write_str("general tolerance"),
        }
    }
}

/// Kind of turned dimension checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DimensionKind {
    /// External cylindrical diameter (mm).
    OuterDiameter,
    /// Internal cylindrical bore diameter (mm).
    InnerDiameter,
    /// Cylindrical groove bottom diameter (mm).
    GrooveDiameter,
    /// End-to-end part length between front face and back face (mm).
    OverallLength,
    /// Axial position of a shoulder measured from the front face (`z = 0`, positive distance).
    ShoulderPosition,
}

impl std::fmt::Display for DimensionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::OuterDiameter => "outer diameter",
            Self::InnerDiameter => "bore diameter",
            Self::GrooveDiameter => "groove diameter",
            Self::OverallLength => "overall length",
            Self::ShoulderPosition => "shoulder position",
        })
    }
}

/// Lower and upper specification limits around a nominal dimension (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToleranceZone {
    /// Nominal drawing dimension (mm).
    pub nominal_mm: f64,
    /// Lower limit deviation relative to nominal (mm; negative means below nominal).
    pub lower_dev_mm: f64,
    /// Upper limit deviation relative to nominal (mm; positive means above nominal).
    pub upper_dev_mm: f64,
    /// Standard or setting supplying these limits.
    pub source: ToleranceSource,
}

impl ToleranceZone {
    /// Lower specification limit `LSL` (mm).
    #[must_use]
    pub fn lower_limit(&self) -> f64 {
        self.nominal_mm + self.lower_dev_mm
    }

    /// Upper specification limit `USL` (mm).
    #[must_use]
    pub fn upper_limit(&self) -> f64 {
        self.nominal_mm + self.upper_dev_mm
    }

    /// Evaluates `[min_measured, max_measured]` against `[LSL, USL]` with expanded
    /// measurement uncertainty `U` (`uncertainty.max(0.0)`), per ISO 14253-1:2017 §5.2–5.4:
    ///
    /// - Conformance zone: `[LSL + U, USL - U]`
    /// - Non-conformance zone: `(-∞, LSL - U) ∪ (USL + U, +∞)`
    /// - Uncertainty zone (indeterminate): everywhere else (including whenever `2·U > USL − LSL`).
    #[must_use]
    pub fn evaluate(&self, min_measured: f64, max_measured: f64, uncertainty: f64) -> Decision {
        if !min_measured.is_finite() || !max_measured.is_finite() || min_measured > max_measured {
            return Decision::Unmeasured;
        }
        let u = uncertainty.max(0.0);
        let lsl = self.lower_limit();
        let usl = self.upper_limit();
        if min_measured < lsl - u || max_measured > usl + u {
            Decision::NonConform
        } else if min_measured >= lsl + u && max_measured <= usl - u {
            Decision::Conform
        } else {
            Decision::Indeterminate
        }
    }
}

/// Verification result for one geometric dimension.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionCheck {
    /// Human-readable label (e.g. `Ø20.000 h6`, `overall length 60.000`).
    pub label: String,
    /// Kind of dimension.
    pub kind: DimensionKind,
    /// Tolerance specification evaluated.
    pub zone: ToleranceZone,
    /// Minimum measured value across all sampled/vertex stations (mm).
    pub measured_min_mm: Option<f64>,
    /// Maximum measured value across all sampled/vertex stations (mm).
    pub measured_max_mm: Option<f64>,
    /// Arithmetic mean across the uniform gauge stations (mm).
    pub measured_mean_mm: Option<f64>,
    /// ISO 14253-1 decision outcome.
    pub decision: Decision,
    /// Process-capability remark when the decision was limited by the achievable
    /// tolerance of the process rather than by a measurement (drilled bores, see
    /// [`apply_drilling_capability`]).
    #[serde(default)]
    pub process_note: Option<String>,
}

/// Settings controlling dimensional inspection of the simulated workpiece.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DimensionOptions {
    /// Expanded measurement uncertainty `U` (mm, ISO 14253-1). Default `0.002` (2 µm,
    /// matching IntuiCAM's 2 µm mesh chord tolerance).
    pub uncertainty_mm: f64,
    /// End inset (mm) staying clear of corner radii / chamfers at feature ends.
    pub corner_inset_mm: f64,
    /// Minimum number of uniform gauge stations per feature (≥ 2).
    pub sample_count: usize,
}

impl Default for DimensionOptions {
    fn default() -> Self {
        Self {
            uncertainty_mm: 0.002,
            corner_inset_mm: 0.8,
            sample_count: 9,
        }
    }
}

/// Dimensional verification report across all checkable features of a part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DimensionalReport {
    /// Uncertainty `U` (mm) used for ISO 14253-1 decisions.
    pub uncertainty_mm: f64,
    /// Individual dimension checks in feature order, followed by overall length.
    pub checks: Vec<DimensionCheck>,
}

impl DimensionalReport {
    /// `true` when at least one dimension was checked and every check is [`Decision::Conform`].
    #[must_use]
    pub fn all_conform(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.decision == Decision::Conform)
    }

    /// Checks proved non-conforming.
    pub fn non_conforming(&self) -> impl Iterator<Item = &DimensionCheck> {
        self.checks
            .iter()
            .filter(|c| c.decision == Decision::NonConform)
    }

    /// Checks in the ISO 14253-1 uncertainty (indeterminate) zone.
    pub fn indeterminate(&self) -> impl Iterator<Item = &DimensionCheck> {
        self.checks
            .iter()
            .filter(|c| c.decision == Decision::Indeterminate)
    }

    /// Findings suitable for reporting alongside CAM/readback diagnostics.
    #[must_use]
    pub fn findings(&self) -> Vec<Finding> {
        let mut out = Vec::new();
        for c in &self.checks {
            match c.decision {
                Decision::Conform => {}
                Decision::NonConform => {
                    let (min, max) = (
                        c.measured_min_mm.unwrap_or(f64::NAN),
                        c.measured_max_mm.unwrap_or(f64::NAN),
                    );
                    out.push(Finding::quality(format!(
                        "{} is out of tolerance ({}): measured [{min:.4}, {max:.4}] mm vs [{:.4}, {:.4}] mm (±U={:.4})",
                        c.label,
                        c.zone.source,
                        c.zone.lower_limit(),
                        c.zone.upper_limit(),
                        self.uncertainty_mm,
                    )));
                }
                Decision::Indeterminate => {
                    let (min, max) = (
                        c.measured_min_mm.unwrap_or(f64::NAN),
                        c.measured_max_mm.unwrap_or(f64::NAN),
                    );
                    let note = c
                        .process_note
                        .as_ref()
                        .map_or_else(String::new, |n| format!("; {n}"));
                    out.push(Finding::quality(format!(
                        "{} cannot be proved within {} (indeterminate): measured [{min:.4}, {max:.4}] mm vs [{:.4}, {:.4}] mm (±U={:.4}){note}",
                        c.label,
                        c.zone.source,
                        c.zone.lower_limit(),
                        c.zone.upper_limit(),
                        self.uncertainty_mm,
                    )));
                }
                Decision::Unmeasured => {
                    out.push(Finding::info(format!(
                        "{} could not be measured against {}",
                        c.label, c.zone.source
                    )));
                }
            }
        }
        out
    }
}

/// A bore diameter produced by drilling alone (no boring or reaming follows).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrilledBore {
    /// Nominal drill diameter (mm).
    pub diameter_mm: f64,
    /// Drill material, which decides the achievable hole tolerance.
    #[serde(default)]
    pub material: DrillMaterial,
}

/// The bores a plan leaves as drilled: every drilling operation whose tool is a drill
/// in `library` and after which the plan has no boring operation, each with its drill's
/// material. Conservative: one
/// boring pass anywhere after the drill makes every drilled diameter count as possibly
/// finished by it (stepped bores are matched per diameter by
/// [`apply_drilling_capability`] on the measured bore).
#[must_use]
pub fn drilled_bores(plan: &Plan, library: &ToolLibrary) -> Vec<DrilledBore> {
    let mut out = Vec::new();
    for (i, op) in plan.operations.iter().enumerate() {
        if op.kind != OperationKind::Drilling {
            continue;
        }
        let bored_after = plan.operations[i + 1..].iter().any(|o| {
            matches!(
                o.kind,
                OperationKind::RoughBoring
                    | OperationKind::FinishBoring
                    | OperationKind::RestBoring
            )
        });
        if bored_after {
            continue;
        }
        if let Some(ToolKind::Drill {
            diameter, material, ..
        }) = library
            .get(&op.tool_id)
            .map(|t| &t.kind)
            .filter(|k| !k.is_spotting_drill())
        {
            out.push(DrilledBore {
                diameter_mm: *diameter,
                material: *material,
            });
        }
    }
    out
}

/// Judges each toleranced cylinder (an ISO 286 class or drawing limits) by the surface
/// finishing leaves on it, not by the tool path alone: the feed marks stand between the
/// path (their valleys) and their crests, [`crate::plan::feed_mark_height`] further out on
/// a shaft and further in in a bore, where a gauge touches (ISO 14405-1 two-point size).
/// The measured range is widened by them and judged again; the mean moves to the middle
/// (#448). The marks are those of the finishing moves `operations` plan inside the zone (the
/// measured size may lie far off it, as with a wrong work offset); without one the check
/// stays as it is.
pub fn apply_feed_marks(report: &mut DimensionalReport, operations: &[Operation]) {
    let u = report.uncertainty_mm;
    for c in &mut report.checks {
        let (kind, side) = match c.kind {
            DimensionKind::OuterDiameter => (OperationKind::FinishTurning, 1.0),
            DimensionKind::InnerDiameter => (OperationKind::FinishBoring, -1.0),
            _ => continue,
        };
        if !matches!(
            c.zone.source,
            ToleranceSource::Iso286(_) | ToleranceSource::Explicit
        ) {
            continue;
        }
        let (Some(lo), Some(hi), Some(mean)) =
            (c.measured_min_mm, c.measured_max_mm, c.measured_mean_mm)
        else {
            continue;
        };
        let height = operations
            .iter()
            .filter(|o| o.kind == kind)
            .flat_map(|o| o.path.segments().map(move |(a, m)| (o.nose_radius, a, m)))
            .filter(|(nose, a, m)| {
                (a.r - m.to.r).abs() < 1e-6
                    && (a.z - m.to.z).abs() > MIN_GAUGE_SPAN
                    && (c.zone.lower_limit() - 1e-3..=c.zone.upper_limit() + 1e-3)
                        .contains(&(2.0 * (m.to.r.abs() - side * nose)))
            })
            .filter_map(|(nose, _, m)| Some(crate::plan::feed_mark_height(m.kind.per_rev()?, nose)))
            .fold(0.0, f64::max);
        let (lo, hi) = if side > 0.0 {
            (lo, hi + 2.0 * height)
        } else {
            (lo - 2.0 * height, hi)
        };
        c.measured_min_mm = Some(lo);
        c.measured_max_mm = Some(hi);
        c.measured_mean_mm = Some(mean + side * height);
        if c.process_note.is_none() {
            c.decision = c.zone.evaluate(lo, hi, u);
        }
    }
}

/// Judges bores finished by drilling alone against the hole size the drill can be
/// expected to cut ([`drilled_hole_range`]) instead of the simulated ideal diameter.
///
/// A bore check counts as drilled when its measured mean equals a drill's nominal
/// diameter within [`MATCH`] (the simulation cuts the nominal diameter). The achievable
/// range is then evaluated against the zone like a measurement (ISO 14253-1:2017
/// §5.2–5.4, same `U`):
///
/// - range inside the conformance zone: the decision stays as measured;
/// - otherwise a [`Decision::Conform`] or [`Decision::Indeterminate`] check becomes
///   [`Decision::Indeterminate`] with a [`DimensionCheck::process_note`].
///
/// It never becomes [`Decision::NonConform`]: the range is a prediction of the process,
/// not a measurement, so ISO 14253-1 cannot prove non-conformance from it, but the
/// tolerance is not proved either. The finding is the module's existing
/// [`Severity::Quality`](crate::Severity) one for the indeterminate zone ("a tolerance
/// may not be held"); a hole is made, so it is not an incomplete (unmachined) feature.
/// Bore, ream or measure the hole to release the part as conforming.
pub fn apply_drilling_capability(report: &mut DimensionalReport, drilled: &[DrilledBore]) {
    let u = report.uncertainty_mm;
    for c in &mut report.checks {
        if c.kind != DimensionKind::InnerDiameter
            || !matches!(c.decision, Decision::Conform | Decision::Indeterminate)
        {
            continue;
        }
        let Some(mean) = c.measured_mean_mm else {
            continue;
        };
        let Some(bore) = drilled
            .iter()
            .find(|d| (d.diameter_mm - mean).abs() <= MATCH)
        else {
            continue;
        };
        let Some(range) = drilled_hole_range(bore.material, bore.diameter_mm) else {
            continue;
        };
        if c.zone.evaluate(range.min_mm, range.max_mm, u) == Decision::Conform {
            continue;
        }
        c.decision = Decision::Indeterminate;
        c.process_note = Some(format!(
            "drilled only: Ø{:.3} {:?} drill is expected to cut Ø[{:.3}, {:.3}] mm (IT{} band, \
             unverified) which is not inside the zone; bore or ream it, or measure the hole",
            bore.diameter_mm, bore.material, range.min_mm, range.max_mm, range.it_grade
        ));
    }
}

/// Verifies every smooth diameter, groove, shoulder position, and overall length of a
/// planned part from its simulated [`Plan::remaining_material`].
#[must_use]
pub fn verify_plan_dimensions(
    plan: &Plan,
    features: &[Feature],
    fits: &[FitRequest],
    quality: Quality,
    options: DimensionOptions,
) -> DimensionalReport {
    let remaining = plan.remaining_material();
    let mut report = verify_dimensions(
        &remaining,
        &plan.workpiece,
        features,
        fits,
        &plan.thread_zones,
        quality,
        options,
    );
    apply_drilling_capability(&mut report, &plan.drilled_bores);
    apply_feed_marks(&mut report, &plan.operations);
    report
}

/// Verifies dimensions on a supplied remaining-material polygon (e.g. a post-edit or
/// post-readback simulation result).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn verify_dimensions(
    remaining: &MultiPolygon<f64>,
    workpiece: &Workpiece,
    features: &[Feature],
    fits: &[FitRequest],
    thread_zones: &[[f64; 4]],
    quality: Quality,
    options: DimensionOptions,
) -> DimensionalReport {
    let mut checks = Vec::new();
    let u = options.uncertainty_mm.max(0.0);

    for feat in features {
        match feat.kind {
            FeatureKind::Diameter => {
                if overlaps_thread_zone(feat, thread_zones) {
                    continue;
                }
                let Some(zone) = diameter_zone(feat, fits, quality) else {
                    continue;
                };
                let span = feat.length();
                if span <= MIN_GAUGE_SPAN {
                    continue;
                }
                let inset = options.corner_inset_mm.min(0.25 * span);
                let z_lo = feat.z_back + inset;
                let z_hi = feat.z_front - inset;
                if z_hi - z_lo < MIN_GAUGE_SPAN {
                    continue;
                }
                let measure = |z: f64| -> Option<f64> {
                    let ivs = vertical_intervals(remaining, z);
                    match feat.side {
                        Side::Outer => Some(ivs.last().map_or(0.0, |&(_, hi)| 2.0 * hi)),
                        Side::Inner => match ivs.first() {
                            Some(&(r0, _)) if r0 <= AXIS_EPS => Some(0.0),
                            Some(&(r0, _)) => Some(2.0 * r0),
                            None => None,
                        },
                    }
                };
                let stats =
                    sample_feature(remaining, z_lo, z_hi, options.sample_count, true, measure);
                let (kind, side_prefix) = match feat.side {
                    Side::Outer => (DimensionKind::OuterDiameter, "Ø"),
                    Side::Inner => (DimensionKind::InnerDiameter, "bore Ø"),
                };
                let fit_suffix = match &zone.source {
                    ToleranceSource::Iso286(c) => format!(" {c}"),
                    ToleranceSource::Explicit => {
                        format!(" {:+.3}/{:+.3}", zone.upper_dev_mm, zone.lower_dev_mm)
                    }
                    _ => String::new(),
                };
                let label = format!("{side_prefix}{:.3}{fit_suffix}", feat.d_front);
                checks.push(build_check(label, kind, zone, stats, u));
            }
            FeatureKind::Groove => {
                if overlaps_thread_zone(feat, thread_zones) {
                    continue;
                }
                let d_bottom = groove_bottom(feat);
                let Some(zone) = general_zone(d_bottom, quality) else {
                    continue;
                };
                let span = feat.length();
                if span <= MIN_GAUGE_SPAN {
                    continue;
                }
                let inset = options.corner_inset_mm.min(0.20 * span);
                let z_lo = feat.z_back + inset;
                let z_hi = feat.z_front - inset;
                if z_hi - z_lo < MIN_GAUGE_SPAN {
                    continue;
                }
                let measure = |z: f64| -> Option<f64> {
                    let ivs = vertical_intervals(remaining, z);
                    match feat.side {
                        Side::Outer => Some(ivs.last().map_or(0.0, |&(_, hi)| 2.0 * hi)),
                        Side::Inner => match ivs.first() {
                            Some(&(r0, _)) if r0 <= AXIS_EPS => Some(0.0),
                            Some(&(r0, _)) => Some(2.0 * r0),
                            None => None,
                        },
                    }
                };
                let stats =
                    sample_feature(remaining, z_lo, z_hi, options.sample_count, true, measure);
                let side_prefix = match feat.side {
                    Side::Outer => "groove Ø",
                    Side::Inner => "internal groove Ø",
                };
                let label = format!("{side_prefix}{d_bottom:.3}");
                checks.push(build_check(
                    label,
                    DimensionKind::GrooveDiameter,
                    zone,
                    stats,
                    u,
                ));
            }
            FeatureKind::Shoulder => {
                let z_nom = 0.5 * (feat.z_front + feat.z_back);
                if z_nom.abs() < 0.5 || (z_nom + workpiece.length).abs() < 1e-3 {
                    continue;
                }
                let r_lo = feat.d_front.min(feat.d_back) * 0.5;
                let r_hi = feat.d_front.max(feat.d_back) * 0.5;
                let r_span = r_hi - r_lo;
                if r_span < 0.5 {
                    continue;
                }
                let inset = options.corner_inset_mm.min(0.25 * r_span);
                // a thread that starts at the shoulder is cut wider than the model draws it:
                // the face is gauged beside its groove (#695)
                let (mut r_lo, mut r_hi) = (r_lo, r_hi);
                for zone in thread_zones {
                    let [z0, z1, r0, r1] = *zone;
                    if z_nom > z0 + 1e-3 && z_nom < z1 - 1e-3 && r0 < r_hi && r1 > r_lo {
                        match feat.side {
                            Side::Inner => r_lo = r_lo.max(r1),
                            Side::Outer => r_hi = r_hi.min(r0),
                        }
                    }
                }
                let g_lo = r_lo + inset;
                let g_hi = r_hi - inset;
                if g_hi - g_lo < MIN_GAUGE_SPAN {
                    continue;
                }
                let nominal = -z_nom;
                let Some(zone) = general_zone(nominal, quality) else {
                    continue;
                };
                let faces_front = match feat.side {
                    Side::Outer => feat.d_back > feat.d_front,
                    Side::Inner => feat.d_front > feat.d_back,
                };
                let measure = |r: f64| -> Option<f64> {
                    let ivs = horizontal_intervals(remaining, r);
                    let z_hit = ivs
                        .iter()
                        .map(|&(lo, hi)| if faces_front { hi } else { lo })
                        .min_by(|a, b| (a - z_nom).abs().total_cmp(&(b - z_nom).abs()))?;
                    Some(-z_hit)
                };
                let stats =
                    sample_feature(remaining, g_lo, g_hi, options.sample_count, false, measure);
                let label = format!("shoulder at {nominal:.3} mm");
                checks.push(build_check(
                    label,
                    DimensionKind::ShoulderPosition,
                    zone,
                    stats,
                    u,
                ));
            }
            _ => {}
        }
    }

    if workpiece.length >= 0.5 {
        if let Some(zone) = general_zone(workpiece.length, quality) {
            let length_check = check_overall_length(remaining, workpiece, zone, options, u);
            checks.push(length_check);
        }
    }

    DimensionalReport {
        uncertainty_mm: u,
        checks,
    }
}

fn check_overall_length(
    remaining: &MultiPolygon<f64>,
    workpiece: &Workpiece,
    zone: ToleranceZone,
    options: DimensionOptions,
    u: f64,
) -> DimensionCheck {
    let label = format!("overall length {:.3} mm", workpiece.length);
    let part_threshold = -workpiece.length + (0.5_f64).min(0.25 * workpiece.length);
    let attach_threshold = -workpiece.length - 0.5 * workpiece.parting_width.max(0.5);

    let front_span = workpiece.front_outer_radius - workpiece.front_bore_radius;
    let back_span = workpiece.back_radius - workpiece.back_bore_radius;
    if front_span <= MIN_GAUGE_SPAN || back_span <= MIN_GAUGE_SPAN {
        return unmeasured_check(label, DimensionKind::OverallLength, zone);
    }

    let f_inset = options.corner_inset_mm.min(0.25 * front_span);
    let b_inset = options.corner_inset_mm.min(0.25 * back_span);
    let (f_lo, f_hi) = (
        workpiece.front_bore_radius + f_inset,
        workpiece.front_outer_radius - f_inset,
    );
    let (b_lo, b_hi) = (
        workpiece.back_bore_radius + b_inset,
        workpiece.back_radius - b_inset,
    );
    if f_hi - f_lo < MIN_GAUGE_SPAN || b_hi - b_lo < MIN_GAUGE_SPAN {
        return unmeasured_check(label, DimensionKind::OverallLength, zone);
    }

    let measure_front = |r: f64| -> Option<f64> {
        horizontal_intervals(remaining, r)
            .into_iter()
            .filter(|&(_, hi)| hi > part_threshold)
            .map(|(_, hi)| hi)
            .max_by(f64::total_cmp)
    };
    let mut attached_to_bar = false;
    let measure_back = |r: f64| -> Option<f64> {
        let first_part = horizontal_intervals(remaining, r)
            .into_iter()
            .find(|&(_, hi)| hi > part_threshold)?;
        if first_part.0 < attach_threshold {
            attached_to_bar = true;
            return None;
        }
        Some(first_part.0)
    };

    let front_stats = sample_feature(
        remaining,
        f_lo,
        f_hi,
        options.sample_count,
        false,
        measure_front,
    );
    let back_stats = sample_feature(
        remaining,
        b_lo,
        b_hi,
        options.sample_count,
        false,
        measure_back,
    );

    if attached_to_bar {
        return unmeasured_check(label, DimensionKind::OverallLength, zone);
    }
    match (front_stats, back_stats) {
        (Some(f), Some(b)) => {
            let min_len = f.min - b.max;
            let max_len = f.max - b.min;
            let mean_len = f.mean - b.mean;
            build_check(
                label,
                DimensionKind::OverallLength,
                zone,
                Some(SampleStats {
                    min: min_len,
                    max: max_len,
                    mean: mean_len,
                }),
                u,
            )
        }
        _ => unmeasured_check(label, DimensionKind::OverallLength, zone),
    }
}

fn unmeasured_check(label: String, kind: DimensionKind, zone: ToleranceZone) -> DimensionCheck {
    DimensionCheck {
        label,
        kind,
        zone,
        measured_min_mm: None,
        measured_max_mm: None,
        measured_mean_mm: None,
        decision: Decision::Unmeasured,
        process_note: None,
    }
}

fn build_check(
    label: String,
    kind: DimensionKind,
    zone: ToleranceZone,
    stats: Option<SampleStats>,
    uncertainty_mm: f64,
) -> DimensionCheck {
    match stats {
        Some(s) => {
            let decision = zone.evaluate(s.min, s.max, uncertainty_mm);
            DimensionCheck {
                label,
                kind,
                zone,
                measured_min_mm: Some(s.min),
                measured_max_mm: Some(s.max),
                measured_mean_mm: Some(s.mean),
                decision,
                process_note: None,
            }
        }
        None => unmeasured_check(label, kind, zone),
    }
}

/// The tolerance zone of an outside cylinder or groove bottom, as [`verify_dimensions`]
/// judges it: its ISO 286 class or drawing limits from `fits`, else the general tolerance
/// of `quality`. `None` for any other feature, a threaded cylinder (its size is not a
/// plain diameter) or a size without a tolerance.
#[must_use]
pub fn outside_diameter_zone(
    feat: &Feature,
    fits: &[FitRequest],
    thread_zones: &[[f64; 4]],
    quality: Quality,
) -> Option<ToleranceZone> {
    if feat.side != Side::Outer || overlaps_thread_zone(feat, thread_zones) {
        return None;
    }
    match feat.kind {
        FeatureKind::Diameter => diameter_zone(feat, fits, quality),
        FeatureKind::Groove => general_zone(groove_bottom(feat), quality),
        _ => None,
    }
}

/// One size of the part to inspect, with its tolerance ([`dimension_characteristics`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Characteristic {
    /// What it is.
    pub kind: DimensionKind,
    /// Outside, or in the bore.
    pub side: Side,
    /// Its nominal size and limits.
    pub zone: ToleranceZone,
    /// Front end on the axis (mm, 0 on the front face); for a length, where it starts.
    pub z_front: f64,
    /// Back end on the axis (mm); for a length, where it ends.
    pub z_back: f64,
}

/// The sizes of the part, whether or not anything measured them: every
/// smooth diameter and groove inside and out, the distance of every shoulder, groove wall and
/// blind bore's end from the front face, and the overall length. Diameters come first, front to back, then the lengths,
/// shortest first. Threaded cylinders are left out: their size is not a plain diameter.
#[must_use]
pub fn dimension_characteristics(
    features: &[Feature],
    length: f64,
    fits: &[FitRequest],
    thread_zones: &[[f64; 4]],
    quality: Quality,
) -> Vec<Characteristic> {
    let mut diameters = Vec::new();
    // distances from the front face: shoulders, groove walls, the depth of a blind bore
    let mut lengths: Vec<Characteristic> = Vec::new();
    let mut length_to = |z: f64, side: Side| {
        // the front and back faces are the overall length's
        let known = lengths.iter().any(|c| (c.z_back - z).abs() < 1e-3);
        if known || z.abs() < 1e-3 || (z + length).abs() < 1e-3 {
            return;
        }
        if let Some(zone) = general_zone(-z, quality) {
            lengths.push(Characteristic {
                kind: DimensionKind::ShoulderPosition,
                side,
                zone,
                z_front: 0.0,
                z_back: z,
            });
        }
    };
    for f in features {
        match f.kind {
            FeatureKind::Shoulder => length_to(0.5 * (f.z_front + f.z_back), f.side),
            FeatureKind::HoleBottom => length_to(f.z_front, f.side),
            FeatureKind::Groove => {
                length_to(f.z_front, f.side);
                length_to(f.z_back, f.side);
            }
            _ => {}
        }
        if f.length() < 1e-9 || overlaps_thread_zone(f, thread_zones) {
            continue;
        }
        let sized = match (f.kind, f.side) {
            (FeatureKind::Diameter, Side::Outer) => {
                diameter_zone(f, fits, quality).map(|z| (DimensionKind::OuterDiameter, z))
            }
            (FeatureKind::Diameter, Side::Inner) => {
                diameter_zone(f, fits, quality).map(|z| (DimensionKind::InnerDiameter, z))
            }
            (FeatureKind::Groove, _) => {
                general_zone(groove_bottom(f), quality).map(|z| (DimensionKind::GrooveDiameter, z))
            }
            _ => None,
        };
        if let Some((kind, zone)) = sized {
            diameters.push(Characteristic {
                kind,
                side: f.side,
                zone,
                z_front: f.z_front,
                z_back: f.z_back,
            });
        }
    }
    diameters.sort_by(|a, b| b.z_front.total_cmp(&a.z_front));
    lengths.sort_by(|a, b| b.z_back.total_cmp(&a.z_back));
    if let Some(zone) = general_zone(length, quality) {
        lengths.push(Characteristic {
            kind: DimensionKind::OverallLength,
            side: Side::Outer,
            zone,
            z_front: 0.0,
            z_back: -length,
        });
    }
    diameters.append(&mut lengths);
    diameters
}

/// Diameter (mm) of a groove's bottom.
fn groove_bottom(feat: &Feature) -> f64 {
    match feat.side {
        Side::Outer => (feat.d_front.min(feat.d_back) - 2.0 * feat.depth).max(0.0),
        Side::Inner => feat.d_front.max(feat.d_back) + 2.0 * feat.depth,
    }
}

fn diameter_zone(feat: &Feature, fits: &[FitRequest], quality: Quality) -> Option<ToleranceZone> {
    if let Some(fit) = fits.iter().find(|f| f.applies_to(feat)) {
        if let Some((lo, hi)) = fit.limits() {
            return Some(ToleranceZone {
                nominal_mm: fit.diameter(),
                lower_dev_mm: lo,
                upper_dev_mm: hi,
                source: fit
                    .class
                    .clone()
                    .map_or(ToleranceSource::Explicit, ToleranceSource::Iso286),
            });
        }
    }
    general_zone(feat.d_front, quality)
}

fn general_zone(nominal_mm: f64, quality: Quality) -> Option<ToleranceZone> {
    let iso_t = quality.general_tolerance.linear(nominal_mm);
    match (iso_t, quality.tolerance_mm) {
        (Some(g), Some(t)) if t < g => Some(ToleranceZone {
            nominal_mm,
            lower_dev_mm: -t.abs(),
            upper_dev_mm: t.abs(),
            source: ToleranceSource::TighterGeneral,
        }),
        (Some(g), _) => Some(ToleranceZone {
            nominal_mm,
            lower_dev_mm: -g,
            upper_dev_mm: g,
            source: ToleranceSource::Iso2768(quality.general_tolerance),
        }),
        (None, Some(t)) => Some(ToleranceZone {
            nominal_mm,
            lower_dev_mm: -t.abs(),
            upper_dev_mm: t.abs(),
            source: ToleranceSource::TighterGeneral,
        }),
        (None, None) => None,
    }
}

fn overlaps_thread_zone(feat: &Feature, thread_zones: &[[f64; 4]]) -> bool {
    let r = match feat.kind {
        FeatureKind::Groove => {
            let r_rim = feat.d_front.min(feat.d_back) * 0.5;
            match feat.side {
                Side::Outer => r_rim - feat.depth,
                Side::Inner => feat.d_front.max(feat.d_back) * 0.5 + feat.depth,
            }
        }
        _ => 0.5 * (feat.d_front + feat.d_back) * 0.5,
    };
    thread_zones.iter().any(|z| {
        let (tz0, tz1) = (z[0].min(z[1]), z[0].max(z[1]));
        let (tr0, tr1) = (z[2].min(z[3]), z[2].max(z[3]));
        let z_overlap = feat.z_front > tz0 + 1e-3 && feat.z_back < tz1 - 1e-3;
        let r_near = r >= tr0 - 0.5 && r <= tr1 + 0.5;
        z_overlap && r_near
    })
}

#[derive(Debug, Clone, Copy)]
struct SampleStats {
    min: f64,
    max: f64,
    mean: f64,
}

fn sample_feature(
    mp: &MultiPolygon<f64>,
    lo: f64,
    hi: f64,
    sample_count: usize,
    vertical: bool,
    mut measure: impl FnMut(f64) -> Option<f64>,
) -> Option<SampleStats> {
    let n = sample_count.max(2);
    let mut grid = Vec::with_capacity(n);
    for i in 0..n {
        #[allow(clippy::cast_precision_loss)]
        let t = (i as f64) / ((n - 1) as f64);
        grid.push(lo + t * (hi - lo));
    }

    let mut sum = 0.0;
    let mut mean_count = 0usize;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;

    for &s in &grid {
        let v = measure(s)?;
        sum += v;
        mean_count += 1;
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }

    let mut extra = Vec::new();
    for poly in &mp.0 {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            for c in &ring.0 {
                let coord = if vertical { c.x } else { c.y };
                if coord > lo - 1e-6 && coord < hi + 1e-6 {
                    extra.push((coord - 1e-6).clamp(lo, hi));
                    extra.push(coord.clamp(lo, hi));
                    extra.push((coord + 1e-6).clamp(lo, hi));
                }
            }
        }
    }
    extra.sort_by(f64::total_cmp);
    extra.dedup_by(|a, b| (*a - *b).abs() < 1e-8);

    for s in extra {
        if grid.iter().any(|&g| (g - s).abs() < 1e-8) {
            continue;
        }
        let v = measure(s)?;
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }

    if mean_count == 0 || !min_v.is_finite() || !max_v.is_finite() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let mean = sum / (mean_count as f64);
    Some(SampleStats {
        min: min_v,
        max: max_v,
        mean,
    })
}

/// Exact disjoint `(r_lo, r_hi)` material intervals along `z = slice_z`.
#[must_use]
pub fn vertical_intervals(mp: &MultiPolygon<f64>, slice_z: f64) -> Vec<(f64, f64)> {
    slice_intervals(mp, slice_z, true)
}

/// Exact disjoint `(z_lo, z_hi)` material intervals along `r = slice_r`.
#[must_use]
pub fn horizontal_intervals(mp: &MultiPolygon<f64>, slice_r: f64) -> Vec<(f64, f64)> {
    slice_intervals(mp, slice_r, false)
}

fn slice_intervals(mp: &MultiPolygon<f64>, coord: f64, vertical: bool) -> Vec<(f64, f64)> {
    let mut intervals = Vec::new();
    for poly in &mp.0 {
        let mut crossings = Vec::new();
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            for seg in ring.0.windows(2) {
                let (ax, ay) = if vertical {
                    (seg[0].x, seg[0].y)
                } else {
                    (seg[0].y, seg[0].x)
                };
                let (bx, by) = if vertical {
                    (seg[1].x, seg[1].y)
                } else {
                    (seg[1].y, seg[1].x)
                };
                // Half-open crossing test avoids double counting shared ring vertices and
                // excludes segments collinear with `x = coord` (`bx != ax` is guaranteed).
                if (ax <= coord && bx > coord) || (bx <= coord && ax > coord) {
                    let t = (coord - ax) / (bx - ax);
                    crossings.push(ay + t * (by - ay));
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        for k in 0..crossings.len() / 2 {
            let lo = crossings[2 * k];
            let hi = crossings[2 * k + 1];
            if hi > lo + 1e-12 {
                intervals.push((lo, hi));
            }
        }
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(intervals.len());
    for (lo, hi) in intervals {
        if let Some(last) = merged.last_mut() {
            if lo <= last.1 + 1e-9 {
                last.1 = last.1.max(hi);
                continue;
            }
        }
        merged.push((lo, hi));
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::rect;
    use geo::BooleanOps;
    use intuicam_analysis::features::recognize_features;
    use intuicam_analysis::{StockSpec, TurnProfile};
    use intuicam_geom::lathe::Zr;

    // Reference: ISO 14253-1:2017 §5.2–5.4 decision rules; DIN EN ISO 286-2:2019-09
    // Table 22 (Ø20 h6: 0 / -13 µm) and Table 6 (Ø12 H7: 0 / +18 µm).
    #[test]
    fn iso_14253_1_decision_zones_and_degenerate_uncertainty() {
        let h6 = ToleranceClass::parse("h6").unwrap();
        let (ei, es) = h6.limit_deviations(20.0).unwrap();
        assert!((ei + 0.013).abs() < 1e-12 && es.abs() < 1e-12);
        let zone = ToleranceZone {
            nominal_mm: 20.0,
            lower_dev_mm: ei,
            upper_dev_mm: es,
            source: ToleranceSource::Iso286(h6),
        };
        let u = 0.002;
        // Strictly within [19.989, 19.998] -> Conforming.
        assert_eq!(zone.evaluate(19.990, 19.997, u), Decision::Conform);
        assert_eq!(zone.evaluate(19.989, 19.998, u), Decision::Conform);
        // Inside spec [19.987, 20.000] but within uncertainty band U -> Indeterminate.
        assert_eq!(zone.evaluate(19.988, 19.997, u), Decision::Indeterminate);
        assert_eq!(zone.evaluate(19.990, 19.999, u), Decision::Indeterminate);
        // Slightly outside spec by <= U -> still Indeterminate per ISO 14253-1 §5.4.
        assert_eq!(zone.evaluate(19.986, 19.994, u), Decision::Indeterminate);
        assert_eq!(zone.evaluate(19.993, 20.001, u), Decision::Indeterminate);
        // Proved outside [LSL - U, USL + U] -> Non-conforming.
        assert_eq!(zone.evaluate(19.984, 19.994, u), Decision::NonConform);
        assert_eq!(zone.evaluate(19.994, 20.003, u), Decision::NonConform);
        // When 2*U > USL - LSL (14 µm > 13 µm), conformance can never be proved.
        assert_eq!(
            zone.evaluate(19.9935, 19.9935, 0.007),
            Decision::Indeterminate
        );
    }

    // Reference: closed-form geometry of a stepped shaft with a groove, bore, shoulder,
    // and parted length, plus an exact narrow 5 µm bump placed between uniform grid lines
    // to verify vertex-station extrema detection.
    #[test]
    fn closed_form_stepped_cylinder_bore_groove_and_spike_detection() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 6.0),
                p(0.0, 9.0),
                p(-1.0, 10.0),
                p(-18.0, 10.0),
                p(-18.0, 8.5),
                p(-21.0, 8.5),
                p(-21.0, 10.0),
                p(-28.0, 10.0),
                p(-28.0, 15.0),
                p(-50.0, 15.0),
                p(-50.0, 0.0),
            ],
            inner: vec![p(0.0, 6.0), p(-10.0, 6.0), p(-12.0, 0.0)],
            length: 50.0,
            max_radius: 15.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: vec![],
        };
        let features = recognize_features(&prof);
        let stock = StockSpec {
            form: intuicam_analysis::StockForm::RoundBar,
            diameter: 32.0,
            length: 80.0,
            front_allowance: 1.0,
            chuck_face_z: -70.0,
            parting_z: -50.0,
            fits_chuck: true,
            reason: String::new(),
        };
        let wp = Workpiece::new(&prof, &stock, 3.0);

        // Construct exact target geometry: Ø20 shifted to Ø19.9935 (h6 mid) and Ø12 to 12.009 (H7 mid).
        let exact_poly = crate::config::polygon(&[
            p(-12.0, 0.0),
            p(-10.0, 6.0045),
            p(0.0, 6.0045),
            p(0.0, 9.0),
            p(-1.0, 9.99675),
            p(-18.0, 9.99675),
            p(-18.0, 8.5),
            p(-21.0, 8.5),
            p(-21.0, 9.99675),
            p(-28.0, 9.99675),
            p(-28.0, 15.0),
            p(-50.0, 15.0),
            p(-50.0, 0.0),
        ]);
        // Remnant bar behind the 3 mm parting kerf.
        let remnant = rect(-70.0, -53.0, 0.0, 16.0);
        let remaining = MultiPolygon(vec![exact_poly, remnant]);

        let fits = vec![
            FitRequest::parse("Ø20 h6").unwrap(),
            FitRequest::parse("Ø12 H7").unwrap(),
        ];
        let report = verify_dimensions(
            &remaining,
            &wp,
            &features,
            &fits,
            &[],
            Quality::default(),
            DimensionOptions::default(),
        );
        assert!(report.all_conform(), "findings: {:?}", report.findings());
        assert!(report
            .checks
            .iter()
            .any(|c| c.kind == DimensionKind::OverallLength && c.decision == Decision::Conform));
        assert!(report
            .checks
            .iter()
            .any(|c| c.kind == DimensionKind::ShoulderPosition && c.decision == Decision::Conform));

        // Add a narrow 0.020 mm radial spike (+40 µm on diameter) strictly between uniform
        // grid stations on the [-18, -1] gauge band: vertex sampling must still catch it.
        let bumped = remaining.union(&MultiPolygon(vec![rect(-9.61, -9.59, 9.99, 10.02)]));
        let bump_report = verify_dimensions(
            &bumped,
            &wp,
            &features,
            &fits,
            &[],
            Quality::default(),
            DimensionOptions::default(),
        );
        let h6_check = bump_report
            .checks
            .iter()
            .find(|c| {
                matches!(&c.zone.source, ToleranceSource::Iso286(t) if t.letter == "h" && t.grade == 6)
                    && c.measured_max_mm.is_some_and(|v| v > 20.01)
            })
            .expect("vertex sampling catches spike between grid stations");
        assert_eq!(h6_check.decision, Decision::NonConform);
    }

    // Reference: ISO 14253-1:2017 and ISO 286-2: an unmachined blind bore (solid stock at
    // r = 0) measures 0.0 mm and fails; an uncut bar still joined across the parting line
    // makes overall length unmeasured.
    #[test]
    fn unmachined_bore_and_unparted_length_report_accurately() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![p(0.0, 6.0), p(0.0, 10.0), p(-30.0, 10.0), p(-30.0, 0.0)],
            inner: vec![p(0.0, 6.0), p(-10.0, 6.0), p(-12.0, 0.0)],
            length: 30.0,
            max_radius: 10.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: vec![],
        };
        let features = recognize_features(&prof);
        let stock = StockSpec {
            form: intuicam_analysis::StockForm::RoundBar,
            diameter: 22.0,
            length: 50.0,
            front_allowance: 0.0,
            chuck_face_z: -45.0,
            parting_z: -30.0,
            fits_chuck: true,
            reason: String::new(),
        };
        let wp = Workpiece::new(&prof, &stock, 3.0);
        // Part left joined to the bar at z = -45..0 and bore not drilled.
        let unparted = MultiPolygon(vec![rect(-45.0, 0.0, 0.0, 10.0)]);
        let report = verify_dimensions(
            &unparted,
            &wp,
            &features,
            &[],
            &[],
            Quality::default(),
            DimensionOptions::default(),
        );
        let bore = report
            .checks
            .iter()
            .find(|c| c.kind == DimensionKind::InnerDiameter)
            .expect("bore check");
        assert_eq!(bore.decision, Decision::NonConform);
        assert_eq!(bore.measured_max_mm, Some(0.0));

        let len = report
            .checks
            .iter()
            .find(|c| c.kind == DimensionKind::OverallLength)
            .expect("length check");
        assert_eq!(len.decision, Decision::Unmeasured);
    }

    fn bore_check(zone: ToleranceZone, d: f64) -> DimensionCheck {
        DimensionCheck {
            label: format!("bore Ø{d:.3}"),
            kind: DimensionKind::InnerDiameter,
            zone,
            measured_min_mm: Some(d),
            measured_max_mm: Some(d),
            measured_mean_mm: Some(d),
            decision: Decision::Conform,
            process_note: None,
        }
    }

    fn report(check: DimensionCheck) -> DimensionalReport {
        DimensionalReport {
            uncertainty_mm: 0.002,
            checks: vec![check],
        }
    }

    fn zone(nominal: f64, lo: f64, hi: f64) -> ToleranceZone {
        ToleranceZone {
            nominal_mm: nominal,
            lower_dev_mm: lo,
            upper_dev_mm: hi,
            source: ToleranceSource::TighterGeneral,
        }
    }

    // Reference: ISO 286-2:2019 Table 6 (Ø12 H7: 0 / +18 µm); a drill's nominal diameter
    // is not proof of the hole (DIN 338:2006-11 h8 drill; IT12 band per Gühring "Drill hole qualities", p. 15); ISO 14253-1:2017.
    #[test]
    fn drilled_only_h7_bore_is_not_conforming() {
        let h7 = ToleranceClass::parse("H7").unwrap();
        let (lo, hi) = h7.limit_deviations(12.0).unwrap();
        let z = ToleranceZone {
            nominal_mm: 12.0,
            lower_dev_mm: lo,
            upper_dev_mm: hi,
            source: ToleranceSource::Iso286(h7),
        };
        let mut r = report(bore_check(z, 12.0));
        assert!(r.all_conform(), "ideal simulated bore alone conforms");
        apply_drilling_capability(
            &mut r,
            &[DrilledBore {
                diameter_mm: 12.0,
                material: DrillMaterial::Hss,
            }],
        );
        assert!(!r.all_conform());
        assert_eq!(r.checks[0].decision, Decision::Indeterminate);
        let f = r.findings();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].severity, crate::Severity::Quality);
        assert!(f[0].message.contains("drilled only"));
        // A carbide drill (IT9 = 43 µm > H7 18 µm) does not prove H7 either.
        let mut r2 = report(bore_check(r.checks[0].zone.clone(), 12.0));
        apply_drilling_capability(
            &mut r2,
            &[DrilledBore {
                diameter_mm: 12.0,
                material: DrillMaterial::SolidCarbide,
            }],
        );
        assert_eq!(r2.checks[0].decision, Decision::Indeterminate);
    }

    // Reference: ISO 2768-1:1989 Table 1, class m, over 6 up to 30 mm: ±0.2 mm; the
    // drilled Ø12 range is [-27 µm, +180 µm] (ISO 286-1 IT8 / IT12).
    #[test]
    fn drilled_bore_inside_general_tolerance_conforms() {
        let t = GeneralTolerance::Medium.linear(12.0).unwrap();
        assert!((t - 0.2).abs() < 1e-12);
        let z = ToleranceZone {
            nominal_mm: 12.0,
            lower_dev_mm: -t,
            upper_dev_mm: t,
            source: ToleranceSource::Iso2768(GeneralTolerance::Medium),
        };
        let mut r = report(bore_check(z, 12.0));
        apply_drilling_capability(
            &mut r,
            &[DrilledBore {
                diameter_mm: 12.0,
                material: DrillMaterial::Hss,
            }],
        );
        assert_eq!(r.checks[0].decision, Decision::Conform);
        assert!(r.all_conform());
        assert!(r.checks[0].process_note.is_none());
    }

    // Reference: ISO 14253-1:2017 §5.4 conformance zone [LSL + U, USL - U]; the band
    // edges are the Ø12 HSS range [11.973, 12.180] with U = 2 µm.
    #[test]
    fn band_edges_decide_at_the_conformance_zone_limit() {
        let drill = [DrilledBore {
            diameter_mm: 12.0,
            material: DrillMaterial::Hss,
        }];
        // Upper edge: USL - U = 12.180 -> USL = 12.182 conforms, 1 µm less does not.
        for (usl_dev, want) in [
            (0.182 + 1e-6, Decision::Conform),
            (0.182 - 1e-6, Decision::Indeterminate),
        ] {
            let mut r = report(bore_check(zone(12.0, -0.5, usl_dev), 12.0));
            apply_drilling_capability(&mut r, &drill);
            assert_eq!(r.checks[0].decision, want, "usl {usl_dev}");
        }
        // Lower edge: LSL + U = 11.973 -> LSL = 11.971 conforms, 1 µm higher does not.
        for (lsl_dev, want) in [
            (-0.029 - 1e-6, Decision::Conform),
            (-0.029 + 1e-6, Decision::Indeterminate),
        ] {
            let mut r = report(bore_check(zone(12.0, lsl_dev, 0.5), 12.0));
            apply_drilling_capability(&mut r, &drill);
            assert_eq!(r.checks[0].decision, want, "lsl {lsl_dev}");
        }
    }

    // Reference: ISO 14253-1:2017: a bore not at a drill's diameter (finished by boring),
    // an already non-conforming bore and a non-bore check keep their decision.
    #[test]
    fn bored_or_nonconforming_checks_are_untouched() {
        let drill = [DrilledBore {
            diameter_mm: 12.0,
            material: DrillMaterial::Hss,
        }];
        let mut r = report(bore_check(zone(12.5, -0.01, 0.01), 12.5));
        apply_drilling_capability(&mut r, &drill);
        assert_eq!(r.checks[0].decision, Decision::Conform);

        let mut nc = bore_check(zone(12.0, 0.0, 0.018), 12.0);
        nc.decision = Decision::NonConform;
        let mut r = report(nc);
        apply_drilling_capability(&mut r, &drill);
        assert_eq!(r.checks[0].decision, Decision::NonConform);

        let mut od = bore_check(zone(12.0, 0.0, 0.018), 12.0);
        od.kind = DimensionKind::OuterDiameter;
        let mut r = report(od);
        apply_drilling_capability(&mut r, &drill);
        assert_eq!(r.checks[0].decision, Decision::Conform);
    }

    // Reference: ISO 14253-1:2017 §5.2 judges a measurement against the specification
    // zone whatever its source: a drawing's explicit limits (ISO 14405-1 ±) equal to Ø20
    // h6 (DIN EN ISO 286-2:2019-09 Table 22: 0/−0.013) give the same zone, labelled as
    // drawing limits, and apply to a bore of that diameter as much as to a shaft.
    #[test]
    fn explicit_limits_give_the_zone_of_the_drawing() {
        let cyl = |side: Side| Feature {
            kind: FeatureKind::Diameter,
            side,
            z_front: -1.0,
            z_back: -18.0,
            d_front: 20.0,
            d_back: 20.0,
            depth: 0.0,
            profile: Vec::new(),
        };
        let fits = [FitRequest::explicit(20.0, -0.013, 0.0).unwrap()];
        let class = [FitRequest::parse("Ø20 h6").unwrap()];
        for side in [Side::Outer, Side::Inner] {
            let z = diameter_zone(&cyl(side), &fits, Quality::default()).unwrap();
            assert_eq!(z.source, ToleranceSource::Explicit);
            assert_eq!(z.source.to_string(), "drawing limits");
            assert!((z.lower_dev_mm + 0.013).abs() < 1e-12 && z.upper_dev_mm.abs() < 1e-12);
        }
        let h6 = diameter_zone(&cyl(Side::Outer), &class, Quality::default()).unwrap();
        let ex = diameter_zone(&cyl(Side::Outer), &fits, Quality::default()).unwrap();
        for (lo, hi) in [(19.988, 19.999), (19.98, 19.99), (19.99, 20.002)] {
            assert_eq!(ex.evaluate(lo, hi, 0.002), h6.evaluate(lo, hi, 0.002));
        }
    }
}
