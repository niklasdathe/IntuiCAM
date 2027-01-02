//! Multi-setup turning planning: parting/chuck flip detection, carried in-process stock,
//! datum transfer (`G54` -> `G55`), soft-jaw clamping selection, and dual-setup verification.
//!
//! Conventions (ISO 841):
//! - Op1 (`G54`) machines from the bar stock side with work zero `z_1 = 0` on the Op1 front face.
//!   Parting leaves `back_face_allowance` behind `z_1 = -L`.
//! - Flipping the parted blank 180° for Op2 (`G55`) maps `(z_1, r) -> (-L - z_1, r)` so
//!   `z_2 = 0` lies on the finished Op2 front face (Op1's back) and the Op1 front face seats
//!   against the Op2 axial backstop at `z_2 = -L`.

use crate::grid::GridOps;
use geo::{CoordsIter, LineString, MultiPolygon, Polygon};
use intuicam_analysis::edges::{
    finish_edges, finish_outer_edges, ChamferRequest, EdgeFinish, FinishedProfile, RoundRequest,
    MATCH_TOL,
};
use intuicam_analysis::features::Side;
use intuicam_analysis::profile::TurnProfile;
use intuicam_analysis::setup::{reversed_profile, undercut_area};
use intuicam_analysis::{recognize_features, Feature, FeatureKind, StockSpec};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::workholding::{
    soft_jaw_profile, ClampingEvaluation, ClampingMode, GrippedSurface, JawType, StockForm,
    WorkholdingSpec,
};
use intuicam_tooling::{Chuck, StationAssignment, TailstockUse};
use serde::{Deserialize, Serialize};

use crate::config::rect;
use crate::finding::{Finding, Severity};
use crate::fit::FitRequest;
use crate::plan::{plan_setup, Plan, PlanError, PlanRequest, SetupPlanOptions};
use crate::thread::{place, run_in_blocked, ThreadRequest};

/// User/automatic setup strategy selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStrategy {
    /// Detect automatically whether a single setup suffices or two setups are required.
    #[default]
    Auto,
    /// Force a single setup (even if rear-facing steps remain as leftover material).
    SingleSetup,
    /// Plan two setups (`G54` then 180° flipped `G55`) with carried in-process stock.
    TwoSetup,
}

/// Controller work-offset frame assigned to a setup (ISO 6983 / LinuxCNC `G54`–`G59`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WorkOffset {
    /// First fixture offset (`G54`).
    #[default]
    G54,
    /// Second fixture offset (`G55`).
    G55,
    /// Third fixture offset (`G56`).
    G56,
    /// Fourth fixture offset (`G57`).
    G57,
    /// Fifth fixture offset (`G58`).
    G58,
    /// Sixth fixture offset (`G59`).
    G59,
}

impl WorkOffset {
    /// G-code modal word (`"G54"` .. `"G59"`).
    #[must_use]
    pub fn g_code(self) -> &'static str {
        match self {
            Self::G54 => "G54",
            Self::G55 => "G55",
            Self::G56 => "G56",
            Self::G57 => "G57",
            Self::G58 => "G58",
            Self::G59 => "G59",
        }
    }
}

impl std::fmt::Display for WorkOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.g_code())
    }
}

/// Method establishing axial `Z = 0` datum on the second setup (`G55`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AxialDatum {
    /// Bored soft-jaw internal step locating a shoulder of the part: the Op1 finished
    /// front face at `z_2 = -L`, or the shoulder at the back end of the gripped cylinder.
    JawStepBackstop {
        /// Axial coordinate of the backstop face in Op2 frame (mm).
        z_back_mm: f64,
    },
    /// Probe touch (`G38.2`) on the parted Op2 front face after clamping.
    ProbedFrontFace {
        /// Expected nominal front face position (`0.0`, mm).
        z_front_mm: f64,
        /// Approach target in `Z` beyond nominal face (mm).
        probe_target_z_mm: f64,
    },
}

/// Datum and workholding handoff between Op1 (`G54`) and Op2 (`G55`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatumTransfer {
    /// Work offset for Setup 1.
    pub op1_work_offset: WorkOffset,
    /// Work offset for Setup 2.
    pub op2_work_offset: WorkOffset,
    /// Op1-finished outer diameter gripped concentric in Op2 (mm).
    pub radial_datum_diameter_mm: f64,
    /// Axial locating method in Op2.
    pub axial_datum: AxialDatum,
    /// Axial engagement depth inside Op2 jaws (mm).
    pub op2_grip_length_mm: f64,
    /// Typical expected concentricity / runout TIR with the selected jaw type (mm).
    pub expected_tir_mm: f64,
    /// Jaw contact specification for Op2.
    pub jaw_type: JawType,
    /// Soft-jaw / collet chuck geometry configured for Op2.
    pub op2_chuck: Chuck,
    /// Why the selected grip does not hold the part (#303): no cylinder of setup 2 can
    /// be gripped without the end behind it entering the jaws or the chuck body.
    /// `None` when it holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grip_problem: Option<String>,
}

/// Options controlling multi-setup planning.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MultiSetupOptions {
    /// Auto-detect or force 1 or 2 setups.
    pub strategy: SetupStrategy,
    /// Extra axial stock left behind `-L` when parting in Op1 for cleanup facing in Op2 (mm).
    pub back_face_allowance_mm: f64,
    /// Optional explicit Op2 clamping engagement depth (mm); `None` auto-sizes from datum length.
    pub op2_grip_length_mm: Option<f64>,
    /// Optional workholding override for Op1.
    pub workholding: Option<WorkholdingSpec>,
    /// Optional workholding override for Op2.
    pub op2_workholding: Option<WorkholdingSpec>,
    /// Stock form on Op1 (default `RoundBar`).
    pub stock_form: StockForm,
    /// Partial parting off on Op1 when the blade is too short ([`SetupPlanOptions::partial_parting`]).
    pub partial_parting: bool,
    /// Tailstock centre in each setup whose work is slender ([`SetupPlanOptions::tailstock`]).
    pub tailstock: TailstockUse,
}

impl Default for MultiSetupOptions {
    fn default() -> Self {
        Self {
            strategy: SetupStrategy::Auto,
            back_face_allowance_mm: 1.0,
            op2_grip_length_mm: None,
            workholding: None,
            op2_workholding: None,
            stock_form: StockForm::RoundBar,
            partial_parting: true,
            tailstock: TailstockUse::Off,
        }
    }
}

/// One complete setup within a [`MultiSetupPlan`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetupPlan {
    /// 1-based setup index (`1` for Op1, `2` for Op2).
    pub setup_number: u8,
    /// Controller coordinate frame (`G54` or `G55`).
    pub work_offset: WorkOffset,
    /// Planned operations and material-removal simulation for this setup.
    pub plan: Plan,
    /// DIN EN 1550 / VDI 3106 clamping safety evaluation for this setup.
    pub clamping: ClampingEvaluation,
    /// Human-readable summary of workholding and operations.
    pub note: String,
}

/// The clamping label of a setup, as its findings grade it (#303).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClampingVerdict {
    /// Every DIN EN 1550 / VDI 3106 check meets its target.
    Ok,
    /// The part is held, but a safety factor or the grip length is below its target
    /// (a quality finding).
    BelowTarget,
    /// The part is not held safely: a critical workholding finding refuses the program.
    Unsafe,
}

impl ClampingVerdict {
    /// The label the CLI prints.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::BelowTarget => "BELOW TARGET",
            Self::Unsafe => "UNSAFE",
        }
    }
}

impl SetupPlan {
    /// The setup's clamping label, from the same findings that gate its release: a
    /// critical workholding finding makes it [`ClampingVerdict::Unsafe`], a target the
    /// evaluation misses [`ClampingVerdict::BelowTarget`].
    #[must_use]
    pub fn clamping_verdict(&self) -> ClampingVerdict {
        let workholding = |w: &&Finding| w.message.starts_with("workholding");
        if self
            .plan
            .warnings
            .iter()
            .filter(workholding)
            .any(Finding::is_critical)
        {
            ClampingVerdict::Unsafe
        } else if !self.clamping.clamping_ok || self.plan.warnings.iter().any(|w| workholding(&w)) {
            ClampingVerdict::BelowTarget
        } else {
            ClampingVerdict::Ok
        }
    }
}

/// Full single- or two-setup process plan with carried in-process stock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MultiSetupPlan {
    /// Setup 1 (`G54`).
    pub op1: SetupPlan,
    /// Setup 2 (`G55`), when a flip / second operation is needed or requested.
    pub op2: Option<SetupPlan>,
    /// Datum transfer specification between Op1 and Op2.
    pub datum_transfer: Option<DatumTransfer>,
    /// Carried in-process blank polygon(s) transferred into Op2 (`z_2, r`) coordinates.
    pub carried_stock_op2: Vec<Vec<Zr>>,
    /// Remaining finished-part + residual sliver polygons after all planned setups.
    pub final_remaining_material: Vec<Vec<Zr>>,
    /// Gouge area (mm²) into finished part across all setups.
    pub final_gouge_area: f64,
    /// Unmachined leftover area (mm²) outside finished part + chuck remnant after final setup.
    pub final_leftover_area: f64,
    /// Total cycle time across setups (s; excludes manual flip/chuck swap unless noted).
    pub total_cycle_time_s: f64,
    /// Combined warnings and advisories across setups.
    pub warnings: Vec<Finding>,
}

/// Returns `Some(reason)` when the part has rear-facing geometry that cannot be finished by
/// standard axial turning tools in a single setup (`Auto` strategy trigger).
///
/// Narrow OD undercut grooves (`FeatureKind::Groove`) remain single-setup since grooving
/// blades plunge them directly in Op1; wider back-facing steps behind a larger OD collar
/// or a blind bore that opens at the back require a second setup (`G55`).
#[must_use]
pub fn needs_second_setup(profile: &TurnProfile, features: &[Feature]) -> Option<String> {
    if let Some(mouth) = profile.back_inner.last() {
        return Some(format!(
            "the bore Ø{:.1} that opens at the back faces the chuck and requires a second setup",
            mouth.diameter()
        ));
    }
    let total_undercut = undercut_area(&profile.outer, profile.length);
    if total_undercut > 1.0 {
        let groove_area: f64 = features
            .iter()
            .filter(|f| f.kind == FeatureKind::Groove && f.side == Side::Outer)
            .map(|f| (f.z_front - f.z_back).max(0.0) * f.depth.max(0.0))
            .sum();
        let ungrooved_undercut = total_undercut - groove_area;
        if ungrooved_undercut > 2.0 {
            let max_r = profile.max_radius;
            let back_r = profile
                .outer
                .iter()
                .filter(|p| p.z <= -profile.length + 1e-3 && p.r > 1e-3)
                .map(|p| p.r)
                .fold(0.0, f64::max);
            return Some(format!(
                "{ungrooved_undercut:.1} mm² of rear OD section (ending at Ø{:.1} behind Ø{:.1}) faces the chuck and requires a second setup",
                2.0 * back_r.min(max_r),
                2.0 * max_r
            ));
        }
    }
    None
}

/// Reverses a `(z, r)` turning profile end-for-end for Setup 2 (`z_2 = -length - z_1`) and
/// orders both outer and inner polylines front-to-back (`z_2 = 0` down to `-length`).
///
/// The inner profile is the bore reachable from the front ([`TurnProfile::inner`]). A
/// through bore stays one after the flip. Blind bores change places: the one Op1 made
/// from its front opens at the back in Op2, out of reach from Op2's front and already
/// open in the carried stock (issue #196), and the one that opened at Op1's back is at
/// Op2's front, where Op2 drills and bores it (issue #436).
#[must_use]
pub fn reverse_turn_profile(profile: &TurnProfile) -> TurnProfile {
    let l = profile.length;
    let outer = reversed_profile(&profile.outer, l);
    let turned = reversed_profile(&profile.inner, l);
    let (inner, back_inner) = if profile.through_bore {
        (turned, Vec::new())
    } else {
        (reversed_profile(&profile.back_inner, l), turned)
    };
    TurnProfile {
        outer,
        inner,
        length: l,
        max_radius: profile.max_radius,
        through_bore: profile.through_bore,
        back_inner,
        // cut in the first setup, from the end that faces the chuck in this one
        face_recesses: Vec::new(),
        warnings: Vec::new(),
    }
}

/// The edge finish the second setup still owes: the same break, and the single-edge
/// requests on the first setup's back face (`z₁ = −L`), which parting off left, and in
/// the bore that opens there, moved to the flipped frame (`z₂ = −L − z₁`).
fn op2_edge_finish(e: &EdgeFinish, profile: &TurnProfile) -> EdgeFinish {
    let part_length = profile.length;
    let on_back = |c: Zr| {
        (c.z + part_length).abs() <= 1e-6
            || profile
                .back_inner
                .iter()
                .any(|q| q.distance(c) <= MATCH_TOL)
    };
    let flip = |c: Zr| Zr::new(-part_length - c.z, c.r);
    EdgeFinish {
        deburr: e.deburr,
        break_size: e.break_size,
        chamfers: e
            .chamfers
            .iter()
            .filter(|c| on_back(c.corner))
            .map(|c| ChamferRequest {
                corner: flip(c.corner),
                ..*c
            })
            .collect(),
        rounds: e
            .rounds
            .iter()
            .filter(|c| on_back(c.corner))
            .map(|c| RoundRequest {
                corner: flip(c.corner),
                ..*c
            })
            .collect(),
    }
}

/// What finishing setup 2's edges did, for its findings.
fn edge_notes(finished: FinishedProfile) -> Vec<String> {
    let mut notes = finished.notes;
    let broken = finished.changes.len();
    if broken > 0 {
        let blind_bore = finished.changes.iter().any(|c| c.side == Side::Inner)
            && !finished.profile.through_bore;
        notes.push(format!(
            "setup 2 finishes {broken} edge(s) of the former back face{}",
            if blind_bore { " and its bore" } else { "" }
        ));
    }
    notes
}

/// Transforms an in-process `(z, r)` material polygon from Op1 (`z_1`) to Op2 (`z_2 = -L - z_1`),
/// reversing ring vertex order to keep exterior boundaries counter-clockwise (`CCW`).
#[must_use]
pub fn flip_material_op1_to_op2(mp: &MultiPolygon<f64>, part_length: f64) -> MultiPolygon<f64> {
    let flip_ring = |ring: &LineString<f64>| -> LineString<f64> {
        let mut pts: Vec<geo::Coord<f64>> = ring
            .coords_iter()
            .map(|c| geo::Coord {
                x: -part_length - c.x,
                y: c.y,
            })
            .collect();
        if pts.len() >= 2 && pts.first() == pts.last() {
            pts.pop();
        }
        pts.reverse();
        if let Some(first) = pts.first().copied() {
            pts.push(first);
        }
        LineString::new(pts)
    };
    let polys: Vec<Polygon<f64>> =
        mp.0.iter()
            .map(|p| {
                let ext = flip_ring(p.exterior());
                let ints = p.interiors().iter().map(flip_ring).collect();
                Polygon::new(ext, ints)
            })
            .collect();
    MultiPolygon(polys)
}

/// Converts a `MultiPolygon<f64>` into simple closed `(z, r)` polylines (outer boundaries).
#[must_use]
pub fn multipolygon_to_rings(mp: &MultiPolygon<f64>) -> Vec<Vec<Zr>> {
    mp.0.iter()
        .filter_map(|p| {
            let mut pts: Vec<Zr> = p
                .exterior()
                .coords_iter()
                .map(|c| Zr::new(c.x, c.y))
                .collect();
            if pts.len() >= 2 && (pts.first().unwrap().distance(*pts.last().unwrap()) < 1e-12) {
                pts.pop();
            }
            (pts.len() >= 3).then_some(pts)
        })
        .collect()
}

/// Radial clearance (mm) the jaw-step bore keeps around the end of the part behind the
/// gripped cylinder (shop estimate, **unverified**: no standard gives one).
const TAIL_RADIAL_CLEARANCE: f64 = 0.5;

/// Smallest radial jaw-step face (mm) that seats a part's shoulder axially (shop
/// estimate, **unverified**).
const MIN_BACKSTOP_STEP: f64 = 0.5;

/// Axial width (mm) of a shoulder's edge break that the jaw step's corner relief takes
/// (ISO 13715 edges of a few tenths of a millimetre; the width is a shop estimate,
/// **unverified**).
const SHOULDER_EDGE: f64 = 0.5;

/// Largest overlap (mm²) of the gripped part with the placed jaws and chuck body that
/// counts as touching only: the polygon arithmetic's noise, not a collision.
const GRIP_OVERLAP_TOL: f64 = 0.01;

/// One way to hold setup 2: soft jaws bored to one cylinder of the part.
struct GripOption {
    score: f64,
    dia: f64,
    /// `z` of the axial datum: the shoulder at the cylinder's back end, or the back face.
    z_seat: f64,
    grip: f64,
    step: f64,
    /// Why this grip does not hold the part, `None` when it does.
    problem: Option<String>,
}

/// The placed soft jaw and chuck body for a grip of `grip` mm at `z_seat` on Ø`dia`.
fn placed_jaws(chuck: &Chuck, dia: f64, z_seat: f64, grip: f64, step: f64) -> MultiPolygon<f64> {
    let z_face = z_seat + grip;
    let jaw = soft_jaw_profile(grip, 22.0, grip + 16.0, step);
    let at = |pts: &[Zr], dr: f64| -> Polygon<f64> {
        crate::config::polygon(
            &pts.iter()
                .map(|p| Zr::new(p.z + z_face, p.r + dr))
                .collect::<Vec<_>>(),
        )
    };
    let mut parts = vec![at(&jaw, 0.5 * dia)];
    parts.extend(chuck.body_with_bore().iter().map(|b| at(b, 0.0)));
    crate::config::union_all(parts)
}

/// How far (mm) the part reaches back from `z_seat` with material at `r > r_free`: the
/// length of the end behind the seat that cannot pass into the chuck's through bore and
/// so must stay in front of the body. `r_free = 0` gives the whole end, `z_seat + L`.
///
/// Reference: closed form, the farthest-back point of the outline `profile.outer` (a
/// polyline in `(z, r)`) above `r_free`, found on each segment by linear interpolation.
fn wide_tail_len(outer: &[Zr], z_seat: f64, r_free: f64) -> f64 {
    let mut z_min = z_seat;
    for w in outer.windows(2) {
        let (mut a, mut b) = (w[0], w[1]);
        // clip the segment to z <= z_seat
        if a.z > z_seat && b.z > z_seat {
            continue;
        }
        let clip = |p: Zr, q: Zr| {
            let t = (z_seat - p.z) / (q.z - p.z);
            Zr::new(z_seat, p.r + t * (q.r - p.r))
        };
        if a.z > z_seat {
            a = clip(a, b);
        } else if b.z > z_seat {
            b = clip(b, a);
        }
        let (ina, inb) = (a.r > r_free, b.r > r_free);
        if !ina && !inb {
            continue;
        }
        let mut z = f64::INFINITY;
        if ina {
            z = z.min(a.z);
        }
        if inb {
            z = z.min(b.z);
        }
        if ina != inb {
            let t = (r_free - a.r) / (b.r - a.r);
            z = z.min(a.z + t * (b.z - a.z));
        }
        z_min = z_min.min(z);
    }
    (z_seat - z_min).max(0.0)
}

/// Builds the grip on Ø`dia` (`z_back..z_front`, setup 2 frame): bored soft jaws over the
/// cylinder from its back end forward, the jaw step seating the shoulder there (or the
/// part's back face when the cylinder reaches it). The end of the part behind the
/// shoulder must pass through the jaw step's bore and stay clear of the chuck body.
///
/// Reference: closed form, a bored soft jaw grips only the surface of its bore's
/// diameter over the grip length (VDI 3106 clamping on the gripped diameter); the
/// clearance values are shop estimates (**unverified**).
#[allow(clippy::too_many_arguments)]
fn grip_option(
    profile: &TurnProfile,
    section: &Polygon<f64>,
    chuck: &Chuck,
    dia: f64,
    z_front: f64,
    z_back: f64,
    grip_wanted: f64,
    explicit: bool,
) -> GripOption {
    use geo::Area;
    let part_l = profile.length;
    let r = 0.5 * dia;
    let touches_back = (z_back + part_l).abs() < 2.0;
    let z_seat = if touches_back { -part_l } else { z_back };
    let seg_len = (z_front - z_seat).max(0.0);
    // the end behind the shoulder: the largest radius the jaw step's bore has to pass
    // (the shoulder's own edge break, within SHOULDER_EDGE of the seat, lies in the
    // jaw step's corner relief)
    let tail_r = profile
        .outer
        .iter()
        .filter(|p| p.z < z_seat - SHOULDER_EDGE)
        .map(|p| p.r)
        .fold(0.0_f64, f64::max);
    let tail_len = (z_seat + part_l).max(0.0);
    let step = if tail_len < 1e-6 {
        2.5
    } else {
        (r - tail_r - TAIL_RADIAL_CLEARANCE).min(2.5)
    };
    // the chuck body stops the jaws' reach: the end behind the seat must fit in front of it
    let body_depth = if chuck.body.len() >= 3 {
        -chuck
            .body
            .iter()
            .map(|p| p.z)
            .fold(f64::NEG_INFINITY, f64::max)
    } else {
        f64::INFINITY
    };
    // an end slim enough for the through bore runs into it (issue #315): only the part
    // of the end wider than the bore has to stay in front of the body
    let blocked_len = match chuck.bore_radius {
        Some(rb) if rb > TAIL_RADIAL_CLEARANCE && tail_len > 1e-6 => {
            wide_tail_len(&profile.outer, z_seat, rb - TAIL_RADIAL_CLEARANCE).min(tail_len)
        }
        _ => tail_len,
    };
    let room = body_depth - blocked_len - 1.0;
    let full = grip_wanted.min(seg_len).max(4.0);
    let fitted = if explicit { full } else { full.min(room) };
    let mut problem = None;
    let mut grip = fitted;
    if fitted < 4.0 {
        grip = full;
        let bore = chuck.bore_radius.map_or(String::new(), |rb| {
            format!(
                " ({blocked_len:.1} mm of it wider than the chuck's Ø{:.2} through bore)",
                2.0 * rb
            )
        });
        problem = Some(format!(
            "the end behind it (z {:.2}…{z_seat:.2}) is {tail_len:.1} mm long{bore}, and the \
             chuck body {body_depth:.1} mm behind the jaws' face leaves no room for it",
            -part_l
        ));
    } else if tail_len > 1e-6 && step < MIN_BACKSTOP_STEP {
        problem = Some(format!(
            "the end behind it (z {:.2}…{:.2}) reaches Ø{:.2}, too close to Ø{dia:.2} for a jaw \
             step to seat the shoulder at z {z_seat:.2}",
            -part_l,
            z_seat,
            2.0 * tail_r
        ));
    } else {
        let relief = MultiPolygon(vec![rect(z_seat - SHOULDER_EDGE, z_seat, 0.0, r)]);
        let overlap = placed_jaws(chuck, dia, z_seat, grip, step.max(0.0))
            .difference(&relief)
            .intersection(&MultiPolygon(vec![section.clone()]))
            .unsigned_area();
        if overlap > GRIP_OVERLAP_TOL {
            problem = Some(format!(
                "the end behind it (z {:.2}…{z_seat:.2}, up to Ø{:.2}) runs {overlap:.1} mm² \
                 into the jaws or the chuck body",
                -part_l,
                2.0 * tail_r
            ));
        }
    }
    let score = if touches_back { 1000.0 } else { 0.0 } + grip.min(25.0) * 10.0 + dia;
    GripOption {
        score,
        dia,
        z_seat,
        grip,
        step: step.max(0.0),
        problem,
    }
}

/// Selects the concentric OD clamping datum and soft-jaw configuration on the Op1-finished
/// half of the part for holding Setup 2 (`G55`).
///
/// The bored soft jaws are placed over the cylinder they are bored to (#303), seated on
/// its shoulder; a cylinder whose end behind does not pass the jaws and the chuck body is
/// passed over. When no cylinder can be held, the best one is still placed where it is,
/// and [`DatumTransfer::grip_problem`] says why it does not hold the part.
#[must_use]
pub fn select_op2_clamping(
    op2_profile: &TurnProfile,
    op2_features: &[Feature],
    chuck: &Chuck,
    explicit_grip_length: Option<f64>,
) -> DatumTransfer {
    let part_l = op2_profile.length;
    let section = crate::config::polygon(&op2_profile.section());
    let default_grip = |dia: f64, seg_len: f64| {
        (0.85 * seg_len)
            .min((0.7 * dia).max(8.0))
            .min((part_l * 0.45).max(6.0))
            .max(5.0)
    };
    let wanted = |dia: f64, seg_len: f64| {
        explicit_grip_length
            .unwrap_or_else(|| default_grip(dia, seg_len))
            .min(part_l - 2.0)
            .max(4.0)
    };
    let mut held: Option<GripOption> = None;
    let mut not_held: Option<GripOption> = None;
    for f in op2_features
        .iter()
        .filter(|f| f.kind == FeatureKind::Diameter && f.side == Side::Outer)
    {
        let dia = f.d_front;
        if dia < chuck.min_grip_diameter || dia > chuck.max_grip_diameter {
            continue;
        }
        let seg_len = (f.z_front - f.z_back).max(0.0);
        if seg_len < 4.0 {
            continue;
        }
        let o = grip_option(
            op2_profile,
            &section,
            chuck,
            dia,
            f.z_front,
            f.z_back,
            wanted(dia, seg_len),
            explicit_grip_length.is_some(),
        );
        let slot = if o.problem.is_none() {
            &mut held
        } else {
            &mut not_held
        };
        if slot.as_ref().is_none_or(|b| o.score > b.score) {
            *slot = Some(o);
        }
    }
    let chosen = held.or(not_held).unwrap_or_else(|| {
        // no cylinder at all: the largest diameter at the back face
        let dia =
            (2.0 * op2_profile.max_radius).clamp(chuck.min_grip_diameter, chuck.max_grip_diameter);
        let seg_len = (part_l * 0.4).min(20.0);
        let mut o = grip_option(
            op2_profile,
            &section,
            chuck,
            dia,
            -part_l + seg_len,
            -part_l,
            wanted(dia, seg_len),
            explicit_grip_length.is_some(),
        );
        o.problem.get_or_insert_with(|| {
            format!("the part has no cylinder of Ø{dia:.2} for the soft jaws to grip")
        });
        o
    });
    let GripOption {
        dia: grip_dia,
        z_seat,
        grip: op2_grip_len,
        step,
        problem,
        ..
    } = chosen;
    let grip_problem = problem.map(|why| {
        format!(
            "workholding: no cylinder of setup 2 can be gripped in bored soft jaws: on \
             Ø{grip_dia:.2} for {op2_grip_len:.1} mm from z {z_seat:.2}, {why}"
        )
    });

    let jaw_type = JawType::SoftBored {
        bore_diameter_mm: grip_dia,
        depth_mm: op2_grip_len,
    };
    let jaw_poly = soft_jaw_profile(op2_grip_len, 22.0, op2_grip_len + 16.0, step);
    let base_wh = chuck.workholding_or_default();
    let op2_chuck = Chuck {
        min_grip_diameter: (grip_dia - 2.0).max(1.0),
        max_grip_diameter: (grip_dia + 2.0).min(chuck.max_grip_diameter),
        grip_length: op2_grip_len,
        jaw_clearance: 1.5,
        body: chuck.body.clone(),
        bore_radius: chuck.bore_radius,
        jaw: jaw_poly,
        jaw_width: chuck.jaw_width,
        workholding: Some(WorkholdingSpec {
            jaw_type,
            clamping_mode: ClampingMode::ExternalOd,
            // the jaws hold the surface setup 1 turned, and a friction measured on the
            // chuck's own jaws is not the soft jaws'
            gripped_surface: GrippedSurface::Turned,
            friction_coeff: None,
            ..base_wh
        }),
    };

    DatumTransfer {
        op1_work_offset: WorkOffset::G54,
        op2_work_offset: WorkOffset::G55,
        radial_datum_diameter_mm: grip_dia,
        axial_datum: AxialDatum::JawStepBackstop { z_back_mm: z_seat },
        op2_grip_length_mm: op2_grip_len,
        expected_tir_mm: 0.008, // bored soft jaws shop estimate (unverified)
        jaw_type,
        op2_chuck,
        grip_problem,
    }
}

/// `z` (setup 2 frame) of the axial datum the jaw step seats.
fn datum_seat(datum: &DatumTransfer, part_l: f64) -> f64 {
    match datum.axial_datum {
        AxialDatum::JawStepBackstop { z_back_mm } => z_back_mm,
        AxialDatum::ProbedFrontFace { .. } => -part_l,
    }
}

impl DatumTransfer {
    /// `z` (setup 2 frame) of the soft jaws' front face for a part `part_l` long: setup 2
    /// cuts only in front of it.
    #[must_use]
    pub fn op2_jaw_face_z(&self, part_l: f64) -> f64 {
        datum_seat(self, part_l) + self.op2_grip_length_mm
    }
}

fn evaluate_plan_clamping(
    plan: &Plan,
    req: &PlanRequest<'_>,
    spec: &WorkholdingSpec,
    grip_dia: f64,
) -> ClampingEvaluation {
    crate::plan::clamping_check(
        &plan.workpiece,
        req.material,
        req.machine,
        req.tools,
        spec,
        &plan.operations,
        grip_dia,
    )
    .evaluation()
}

/// Plans either a single setup or a full two-setup turning process with carried in-process
/// stock and datum transfer (`G54` -> `G55`).
///
/// # Errors
///
/// Returns [`PlanError`] if either setup lacks required tools or has un-traceable contours.
pub fn plan_multi_setup(
    req: &PlanRequest<'_>,
    opts: &MultiSetupOptions,
) -> Result<MultiSetupPlan, PlanError> {
    let none = crate::PlanOverrides::default();
    plan_multi_setup_with(req, opts, &none, &none)
}

/// [`plan_multi_setup`] with the user's edits of each setup's operations: `op1` for the
/// first setup (`G54`, or the only one), `op2` for the flipped second setup (`G55`).
/// Each setup is planned and verified with its own edits only.
///
/// # Errors
///
/// Those of [`plan_multi_setup`].
pub fn plan_multi_setup_with(
    req: &PlanRequest<'_>,
    opts: &MultiSetupOptions,
    op1: &crate::PlanOverrides,
    op2: &crate::PlanOverrides,
) -> Result<MultiSetupPlan, PlanError> {
    plan_multi_setup_finished(req, opts, op1, op2, None)
}

/// [`plan_multi_setup_with`] for a part whose edges are finished (ISO 13715 breaks,
/// chamfers, roundovers; [`intuicam_analysis::edges::finish_edges`]): `req.profile` is
/// the profile finished for the first setup, which leaves the back face's edges to
/// parting off. With `edges`, the second setup finishes what is left on its own
/// profile: the break on every edge still sharp (the old back face's) and the
/// requests on the old back face, moved to the flipped frame `z₂ = −L − z₁`. What the
/// finish could not do as asked is reported among the second setup's findings.
///
/// # Errors
///
/// Those of [`plan_multi_setup`].
pub fn plan_multi_setup_finished(
    req: &PlanRequest<'_>,
    opts: &MultiSetupOptions,
    op1: &crate::PlanOverrides,
    op2: &crate::PlanOverrides,
    edges: Option<&EdgeFinish>,
) -> Result<MultiSetupPlan, PlanError> {
    let single_opts = SetupPlanOptions {
        stock_form: opts.stock_form,
        workholding: opts.workholding,
        overrides: op1.clone(),
        partial_parting: opts.partial_parting,
        tailstock: opts.tailstock,
        ..SetupPlanOptions::default()
    };
    let mut neutral = None;
    let two_setup = match opts.strategy {
        SetupStrategy::Auto => {
            let faces_the_chuck = needs_second_setup(req.profile, req.features).is_some();
            // a chamfer or roundover asked for on the back face is made in a second one
            let back = MATCH_TOL - req.profile.length;
            let edge_behind = edges.is_some_and(|e| {
                e.chamfers.iter().any(|c| c.corner.z <= back)
                    || e.rounds.iter().any(|c| c.corner.z <= back)
            });
            // a neck a neutral tool finishes whole needs no second setup (#558)
            if faces_the_chuck && req.profile.back_inner.is_empty() && !edge_behind {
                neutral = crate::neck::finished_neutral(req, &single_opts, |o| plan_setup(req, o))
                    .filter(crate::neck::whole);
            }
            faces_the_chuck && neutral.is_none()
        }
        SetupStrategy::SingleSetup => false,
        SetupStrategy::TwoSetup => true,
    };

    if !two_setup {
        let plan = neutral.map_or_else(|| plan_setup(req, &single_opts), Ok)?;
        return Ok(in_one_setup(plan, req, opts));
    }
    let two = in_two_setups(req, opts, op1, op2, edges);
    if opts.strategy != SetupStrategy::Auto {
        return two;
    }
    // what stops the second setup stops the whole part: then one setup that can be run, and
    // says what it leaves, is worth more (#590)
    let why = match &two {
        Ok(m) => match m.warnings.iter().find(|w| w.is_critical()) {
            Some(f) => f.message.clone(),
            None => return two,
        },
        Err(e) => e.to_string(),
    };
    match plan_setup(req, &single_opts) {
        Ok(mut plan) if !plan.warnings.iter().any(Finding::is_critical) => {
            plan.warnings.push(Finding::info(format!(
                "made in one setup, as a second one that turns the rest is not possible: {why}"
            )));
            Ok(in_one_setup(plan, req, opts))
        }
        _ => two,
    }
}

/// `plan` as the only setup of a part.
fn in_one_setup(plan: Plan, req: &PlanRequest<'_>, opts: &MultiSetupOptions) -> MultiSetupPlan {
    let wh = opts
        .workholding
        .unwrap_or_else(|| req.machine.chuck.workholding_or_default());
    let clamping = evaluate_plan_clamping(&plan, req, &wh, 2.0 * plan.workpiece.stock_radius);
    MultiSetupPlan {
        datum_transfer: None,
        carried_stock_op2: Vec::new(),
        final_remaining_material: multipolygon_to_rings(&plan.remaining_material()),
        final_gouge_area: plan.verification.gouge_area,
        final_leftover_area: plan.verification.leftover_area,
        total_cycle_time_s: plan.cycle_time_s,
        warnings: plan.warnings.clone(),
        op1: SetupPlan {
            setup_number: 1,
            work_offset: WorkOffset::G54,
            plan,
            clamping,
            note: "Single setup (G54) — full part turned & parted off".to_string(),
        },
        op2: None,
    }
}

/// The part in two setups, the better of both ways where its end would hang on its tip.
fn in_two_setups(
    req: &PlanRequest<'_>,
    opts: &MultiSetupOptions,
    op1: &crate::PlanOverrides,
    op2: &crate::PlanOverrides,
    edges: Option<&EdgeFinish>,
) -> Result<MultiSetupPlan, PlanError> {
    let first = two_setups(req, opts, op1, op2, edges, false)?;
    if !hangs_on_its_tip(req.profile) {
        return Ok(first);
    }
    // setup 2 turns that end anyway: leaving it to it keeps the part held by thick bar
    let worst = |m: &MultiSetupPlan| {
        let of = |s: Severity| m.warnings.iter().filter(|f| f.severity == s).count();
        [of(Severity::Critical), of(Severity::Incomplete)]
    };
    Ok(match two_setups(req, opts, op1, op2, edges, true) {
        Ok(left)
            if worst(&left) < worst(&first)
                || (worst(&left) == worst(&first)
                    && left.total_cycle_time_s < first.total_cycle_time_s) =>
        {
            left
        }
        _ => first,
    })
}

/// Below this share of the diameter in front of it, the end of a part is too thin to hold
/// the part while that is turned. Planning choice, no standard.
const THIN_END: f64 = 0.5;

/// The outside of `p` that falls towards the back face: the front end of its widest place.
fn falling_end(p: &TurnProfile) -> Option<usize> {
    let mut at = p.outer.iter().rposition(|q| q.r > 1e-9)?;
    while at > 0 && p.outer[at - 1].r >= p.outer[at].r - 1e-9 {
        at -= 1;
    }
    Some(at)
}

/// Whether the back end of a solid part narrows so much that the part would hang on it
/// ([`THIN_END`], #687).
fn hangs_on_its_tip(p: &TurnProfile) -> bool {
    let back = p.outer.iter().rev().find(|q| q.r > 1e-9).map(|q| q.r);
    let wide = falling_end(p).map(|i| p.outer[i].r);
    !p.through_bore && back.zip(wide).is_some_and(|(b, w)| b < THIN_END * w)
}

/// `p` for a first setup that leaves the end that narrows towards the back face to the
/// second: from its widest place on it stays a cylinder. `None` when that place lies in
/// front of `reach`, up to which the second setup turns.
fn with_the_end_left(p: &TurnProfile, reach: f64) -> Option<TurnProfile> {
    let at = falling_end(p)?;
    let from = p.outer[at];
    if from.z > reach {
        return None;
    }
    let mut out = p.clone();
    let to_axis = p.outer.last().is_some_and(|q| q.r <= 1e-9);
    out.outer.truncate(at + 1);
    out.outer.push(Zr::new(-p.length, from.r));
    if to_axis {
        out.outer.push(Zr::new(-p.length, 0.0));
    }
    Some(out)
}

/// [`plan_multi_setup_finished`] in two setups. With `leave_end`, the first leaves the end
/// that narrows towards the back face to the second ([`with_the_end_left`]), where that
/// one reaches it and no thread or fit of the first is on it; an error otherwise.
#[allow(clippy::too_many_lines)] // one linear recipe reads best in one place
fn two_setups(
    req: &PlanRequest<'_>,
    opts: &MultiSetupOptions,
    op1: &crate::PlanOverrides,
    op2: &crate::PlanOverrides,
    edges: Option<&EdgeFinish>,
    leave_end: bool,
) -> Result<MultiSetupPlan, PlanError> {
    let mut warnings = Vec::new();

    // 0. Re-orient the part, recognize Op2 features and select Op2's soft-jaw datum
    // transfer first: where Op2's jaws end decides what Op1 can leave to Op2.
    let part_l = req.profile.length;
    let mut op2_profile = reverse_turn_profile(req.profile);
    let mut op2_edge_notes = Vec::new();
    if let Some(e) = edges {
        let finished = finish_edges(&op2_profile, &op2_edge_finish(e, req.profile));
        op2_profile = finished.profile.clone();
        op2_edge_notes = edge_notes(finished);
    }
    let op2_features = recognize_features(&op2_profile);
    let datum = select_op2_clamping(
        &op2_profile,
        &op2_features,
        &req.machine.chuck,
        opts.op2_grip_length_mm,
    );
    // Op2 turns the outside from its front (`z_2 = 0`) up to its jaws and their
    // clearance (`z_2 = -L + grip + clearance`); in Op1's frame (`z_1 = -L - z_2`) that
    // is everything behind `z_1 = -(grip + clearance)`. Op1 leaves what its right-hand
    // tools cannot reach there to Op2 instead of back turning it (#272).
    let op2_jaw_face = datum.op2_jaw_face_z(part_l);
    let op2_reach_z1 = -part_l - (op2_jaw_face + datum.op2_chuck.jaw_clearance);

    // 1. Plan Op1 (G54), reserving `back_face_allowance_mm` behind `-L` when parting off.
    let allow = opts.back_face_allowance_mm.max(0.2);
    let mut op1_stock = req.stock.clone();
    op1_stock.form = if matches!(opts.stock_form, StockForm::RoundBar) {
        req.stock.form
    } else {
        opts.stock_form
    };
    op1_stock.chuck_face_z -= allow;
    op1_stock.parting_z -= allow;
    op1_stock.length += allow;

    // A thread whose run-in Op1's part blocks (a thread on the rear end, behind a wider
    // collar) is cut in Op2, where that end is the front; the rest stay with Op1, which
    // reports any it still cannot reach. A thread in the bore that opens at the back has
    // its cylinder in Op2 only (#436).
    let (op2_threads, op1_threads): (Vec<ThreadRequest>, Vec<ThreadRequest>) =
        req.threads.iter().partition(|t| {
            let not_in_op1 =
                place(t, req.features).is_err() || run_in_blocked(t, req.profile, req.features);
            not_in_op1
                && place(t, &op2_features).is_ok()
                && !run_in_blocked(t, &op2_profile, &op2_features)
        });
    // a fit on a blind bore is held by the setup the bore is in front of: the other has
    // no such cylinder. One that no setup has a cylinder for stays with Op1, which says so.
    let op2_fits: Vec<FitRequest> = req.fits.iter().map(|f| f.flipped(part_l)).collect();
    let in_op1 = |f: &FitRequest| !f.cylinders(req.features).is_empty();
    let in_op2 = |f: &FitRequest| !f.cylinders(&op2_features).is_empty();
    let op1_fits: Vec<FitRequest> = req
        .fits
        .iter()
        .zip(&op2_fits)
        .filter(|(f1, f2)| in_op1(f1) || !in_op2(f2))
        .map(|(f1, _)| f1.clone())
        .collect();
    let op2_fits: Vec<FitRequest> = op2_fits.into_iter().filter(in_op2).collect();
    let end_left = if leave_end {
        let p = with_the_end_left(req.profile, op2_reach_z1);
        let p = p.map(|p| (recognize_features(&p), p));
        let same = |(features, _): &(Vec<Feature>, TurnProfile)| {
            let cylinders = |f: &FitRequest, on: &[Feature]| f.cylinders(on).len();
            op1_threads.iter().all(|t| place(t, features).is_ok())
                && op1_fits
                    .iter()
                    .all(|f| cylinders(f, features) == cylinders(f, req.features))
        };
        let p = p.filter(same).ok_or_else(|| {
            PlanError::Setting("the second setup does not reach the end of the part".into())
        })?;
        Some(p)
    } else {
        None
    };
    let (op1_features, op1_profile) = end_left
        .as_ref()
        .map_or((req.features, req.profile), |(f, p)| (f.as_slice(), p));
    let op1_req = PlanRequest {
        profile: op1_profile,
        features: op1_features,
        stock: &op1_stock,
        threads: &op1_threads,
        fits: &op1_fits,
        ..*req
    };
    let mut op1_plan = plan_setup(
        &op1_req,
        &SetupPlanOptions {
            skip_parting: false,
            back_face_allowance: allow,
            stock_form: op1_stock.form,
            workholding: opts.workholding,
            overrides: op1.clone(),
            partial_parting: opts.partial_parting,
            tailstock: opts.tailstock,
            next_setup_from: Some(op2_reach_z1),
            ..SetupPlanOptions::default()
        },
    )?;
    if let Some(from) = falling_end(req.profile).filter(|_| leave_end) {
        op1_plan.warnings.push(Finding::info(format!(
            "the end behind z {:.2} is left to setup 2, so that the part does not hang on its \
             thin end while it is turned",
            req.profile.outer[from].z
        )));
    }
    let wh1 = opts
        .workholding
        .unwrap_or_else(|| req.machine.chuck.workholding_or_default());
    let clamp1 =
        evaluate_plan_clamping(&op1_plan, req, &wh1, 2.0 * op1_plan.workpiece.stock_radius);
    warnings.extend(op1_plan.warnings.clone());

    // 2. Extract the parted blank from Op1's remaining material and flip into Op2 frame.
    let op1_rem = op1_plan.remaining_material();
    let parted_window = MultiPolygon(vec![rect(
        op1_plan.workpiece.parting_cut_z() - 0.1,
        op1_plan.workpiece.stock_front + 1.0,
        0.0,
        op1_plan.workpiece.stock_radius + 1.0,
    )]);
    let parted_blank_op1 = op1_rem.intersection(&parted_window);
    let carried_mp = flip_material_op1_to_op2(&parted_blank_op1, part_l);
    let carried_rings = multipolygon_to_rings(&carried_mp);

    // 4. Plan Op2 (G55) directly against `carried_stock_op2`.
    let op2_stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: 2.0 * op1_plan.workpiece.stock_radius,
        // the bar "in the chuck" is the gripped length only: from the jaw step's seat
        // to the jaws' face (the end behind the seat passes through the jaw step)
        length: allow - datum_seat(&datum, part_l),
        front_allowance: allow,
        chuck_face_z: op2_jaw_face,
        parting_z: -part_l,
        fits_chuck: true,
        reason: format!(
            "Op1 parted blank flipped 180° onto Ø{:.2} bored soft jaws ({:.1} mm grip, backstop at z={:.2})",
            datum.radial_datum_diameter_mm, datum.op2_grip_length_mm, datum_seat(&datum, part_l)
        ),
    };
    let op2_wh = opts
        .op2_workholding
        .or(datum.op2_chuck.workholding)
        .unwrap_or_else(|| datum.op2_chuck.workholding_or_default());

    let op2_opts = SetupPlanOptions {
        skip_parting: true,
        back_face_allowance: 0.0,
        initial_stock: Some(carried_rings.clone()),
        stock_form: StockForm::RoundBar,
        workholding: Some(op2_wh),
        custom_chuck: Some(datum.op2_chuck.clone()),
        grip_radius: Some(datum.radial_datum_diameter_mm * 0.5),
        overrides: op2.clone(),
        partial_parting: false, // Op2 does not part off
        tailstock: opts.tailstock,
        next_setup_from: None,
        second_finisher: None,
        rework: false,
    };
    let op2_req = PlanRequest {
        profile: &op2_profile,
        features: &op2_features,
        stock: &op2_stock,
        material: req.material,
        machine: req.machine,
        tools: req.tools,
        quality: req.quality,
        threads: &op2_threads,
        fits: &op2_fits,
    };
    let mut op2_plan = plan_setup(&op2_req, &op2_opts)?;
    // no drill opens the bore: its mouth's edges are not made, so they are not broken
    // either (issue #213); planned again with the bore as modelled
    if let (true, Some(e)) = (op2_plan.bore_unmade, edges) {
        let finished = finish_outer_edges(
            &reverse_turn_profile(req.profile),
            &op2_edge_finish(e, req.profile),
        );
        if finished.profile.inner != op2_profile.inner {
            let features = recognize_features(&finished.profile);
            op2_plan = plan_setup(
                &PlanRequest {
                    profile: &finished.profile,
                    features: &features,
                    ..op2_req
                },
                &op2_opts,
            )?;
            op2_edge_notes = edge_notes(finished);
        }
    }
    op2_plan
        .warnings
        .extend(op2_edge_notes.into_iter().map(Finding::info));
    if let Some(why) = &datum.grip_problem {
        op2_plan.warnings.push(Finding::critical(why.clone()));
    }
    for c in crate::stations::changes_between(
        &op1_plan.operations,
        &op2_plan.operations,
        req.tools,
        req.machine,
    ) {
        op2_plan.warnings.push(Finding::info(format!(
            "setup 1 leaves T{} in station {}: change it for T{} before setup 2",
            c.out, c.pocket, c.into
        )));
        op2_plan.left_by_setup_before.push(StationAssignment {
            tool: c.into,
            pocket: c.pocket,
        });
    }
    let mut clamp2 =
        evaluate_plan_clamping(&op2_plan, &op2_req, &op2_wh, datum.radial_datum_diameter_mm);
    if datum.grip_problem.is_some() {
        clamp2.clamping_ok = false;
    }
    warnings.extend(op2_plan.warnings.clone());

    let final_rem = op2_plan.remaining_material();
    let final_rings = multipolygon_to_rings(&final_rem);
    let final_gouge = op1_plan.verification.gouge_area + op2_plan.verification.gouge_area;
    let final_left = op2_plan.verification.leftover_area;
    let total_cycle = op1_plan.cycle_time_s + op2_plan.cycle_time_s;

    Ok(MultiSetupPlan {
        op1: SetupPlan {
            setup_number: 1,
            work_offset: WorkOffset::G54,
            plan: op1_plan,
            clamping: clamp1,
            note: format!("Setup 1 (G54): turn front & part off leaving {allow:.2} mm back-face allowance"),
        },
        op2: Some(SetupPlan {
            setup_number: 2,
            work_offset: WorkOffset::G55,
            plan: op2_plan,
            clamping: clamp2,
            note: format!(
                "Setup 2 (G55): flip onto Ø{:.2} soft jaws, face {allow:.2} mm & finish rear features",
                datum.radial_datum_diameter_mm
            ),
        }),
        datum_transfer: Some(datum),
        carried_stock_op2: carried_rings,
        final_remaining_material: final_rings,
        final_gouge_area: final_gouge,
        final_leftover_area: final_left,
        total_cycle_time_s: total_cycle,
        warnings,
    })
}

/// Computes Pappus revolved volume `2π ∫ r dA` (mm³) over closed polygons in `(z, r)`.
#[must_use]
pub fn pappus_volume_mm3(mp: &MultiPolygon<f64>) -> f64 {
    mp.0.iter()
        .map(|p| {
            let mut pts: Vec<Zr> = p
                .exterior()
                .coords_iter()
                .map(|c| Zr::new(c.x, c.y))
                .collect();
            if pts.len() >= 2 && pts.first().unwrap().distance(*pts.last().unwrap()) < 1e-12 {
                pts.pop();
            }
            let n = pts.len();
            if n < 3 {
                return 0.0;
            }
            let moment: f64 = (0..n)
                .map(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % n]);
                    (a.z * b.r - b.z * a.r) * (a.r + b.r) / 6.0
                })
                .sum::<f64>()
                .abs();
            2.0 * std::f64::consts::PI * moment
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{polygon, union_all};
    use crate::OperationKind;
    use geo::Area;
    use intuicam_analysis::{analyze, AnalysisOptions};
    use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

    fn double_ended_shaft_profile() -> TurnProfile {
        // Front Ø20 × 15 (z ∈ [-15, 0]), center collar Ø36 × 20 (z ∈ [-35, -15]),
        // rear Ø24 × 15 (z ∈ [-50, -35]), total length L = 50 mm.
        let p = Zr::new;
        TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 10.0),
                p(-15.0, 10.0),
                p(-15.0, 18.0),
                p(-35.0, 18.0),
                p(-35.0, 12.0),
                p(-50.0, 12.0),
            ],
            inner: Vec::new(),
            length: 50.0,
            max_radius: 18.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        }
    }

    // Reference: closed-form undercut behind Ø36 collar on Ø24 × 15 mm rear step is
    // `(18 - 12) * 15 = 90.0 mm²`, impossible for Op1 axial turning; 180° rigid flip
    // preserves carried blank area and Pappus volume identically while Op2 finishes the
    // rear step and back face cleanly with near-zero leftover.
    #[test]
    fn double_ended_shaft_plans_two_setups_and_conserves_carried_stock_volume() {
        let prof = double_ended_shaft_profile();
        let feats = recognize_features(&prof);
        assert!(
            needs_second_setup(&prof, &feats).is_some(),
            "double-ended shaft has 90 mm² rear undercut"
        );

        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };

        // Single setup cannot square off the 90° rear shoulder due to the finishing insert's
        // trailing relief angle, leaving an unmachinable triangular shadow wedge (> 15 mm²).
        let single = plan_multi_setup(
            &req,
            &MultiSetupOptions {
                strategy: SetupStrategy::SingleSetup,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(single.op2.is_none());
        assert!(
            single.final_leftover_area > 15.0,
            "expected > 15 mm² rear-shoulder shadow wedge in single setup, got {}",
            single.final_leftover_area
        );

        // Two-setup plan flips onto Ø20 soft jaws and clears the rear Ø24 step & back face.
        let multi = plan_multi_setup(&req, &MultiSetupOptions::default()).unwrap();
        let op2 = multi.op2.as_ref().expect("Op2 generated");
        let datum = multi
            .datum_transfer
            .as_ref()
            .expect("datum transfer populated");
        assert_eq!(multi.op1.work_offset, WorkOffset::G54);
        assert_eq!(op2.work_offset, WorkOffset::G55);
        assert!((datum.radial_datum_diameter_mm - 20.0).abs() < 1e-6);

        // Verify Pappus volume & area conservation between Op1 parted blank and Op2 initial stock.
        let op1_rem = multi.op1.plan.remaining_material();
        let window = MultiPolygon(vec![rect(
            multi.op1.plan.workpiece.parting_cut_z() - 0.1,
            multi.op1.plan.workpiece.stock_front + 1.0,
            0.0,
            multi.op1.plan.workpiece.stock_radius + 1.0,
        )]);
        let blank_op1 = op1_rem.intersection(&window);
        let carried_op2 = union_all(multi.carried_stock_op2.iter().map(|r| polygon(r)).collect());
        assert!(
            (blank_op1.unsigned_area() - carried_op2.unsigned_area()).abs() < 1e-6,
            "area mismatch"
        );
        assert!(
            (pappus_volume_mm3(&blank_op1) - pappus_volume_mm3(&carried_op2)).abs() < 1e-3,
            "Pappus volume mismatch across flip"
        );

        assert!(
            multi.final_gouge_area < 1e-4,
            "gouge={}",
            multi.final_gouge_area
        );
        assert!(
            multi.final_leftover_area < 2.0,
            "Op2 should finish rear step & face; leftover={}",
            multi.final_leftover_area
        );
        // held in both setups (VDI 3106 without safety factors); the full guideline force
        // is more than the generic chuck gives, which is a quality finding
        for setup in [&multi.op1, op2] {
            assert!(setup.clamping.holding_ratio >= 1.0, "{:?}", setup.clamping);
            assert_ne!(setup.clamping_verdict(), ClampingVerdict::Unsafe);
        }
    }

    // Reference: closed form. A lathe centre: shaft Ø12 × 32, collar Ø18 × 3.5, Ø16 and a
    // 60° cone down to Ø0.2 at the chuck end. Held by that tip, a cut of any force F far
    // out bends it with 32·F·l/(π·d³), 90³ = 729 000 times as much as the Ø18 of the
    // collar. So setup 1 cuts nothing behind the collar below Ø18 but the parting groove
    // (#687), and setup 2 makes the cone.
    #[test]
    fn a_cone_at_the_chuck_end_is_left_to_setup_2() {
        let p = Zr::new;
        let length = 60.0;
        let cone = 7.9 / 30f64.to_radians().tan();
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 6.0),
                p(-32.0, 6.0),
                p(-32.0, 9.0),
                p(-35.5, 9.0),
                p(-35.5, 8.0),
                p(cone - length, 8.0),
                p(-length, 0.1),
            ],
            inner: Vec::new(),
            length,
            max_radius: 9.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let machine = MachineProfile::intui_lathe();
        let options = intuicam_analysis::StockOptions {
            diameter: Some(20.0),
            ..Default::default()
        };
        let req = PlanRequest {
            profile: &prof,
            features: &recognize_features(&prof),
            stock: &intuicam_analysis::size_stock(&prof, &machine.chuck, &options),
            material: &builtin_material("42crmo4").unwrap(),
            machine: &machine,
            tools: &ToolLibrary::intui_standard(),
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let two = MultiSetupOptions {
            strategy: SetupStrategy::TwoSetup,
            ..Default::default()
        };
        let m = plan_multi_setup(&req, &two).unwrap();
        for o in &m.op1.plan.operations {
            let low = o.path.moves.iter().filter(|v| v.to.z < -35.5);
            let low = low.map(|v| v.to.r).fold(f64::INFINITY, f64::min);
            let parting = o.kind == OperationKind::PartingOff;
            // the reference point is the nose's centre
            assert!(parting || low >= 9.0, "{:?} down to {low}", o.kind);
        }
        assert!(m.warnings.iter().any(|f| f.contains("left to setup 2")));
        assert!(m.warnings.iter().all(|f| !f.is_critical()));
        assert!(m.final_gouge_area < 1e-4, "{}", m.final_gouge_area);
        assert!(m.final_leftover_area < 0.5, "{}", m.final_leftover_area);
    }

    // Reference: closed form. The shaft's section is analytic (Ø20 × 15, Ø36 × 20, Ø24 ×
    // 15); its rear undercut behind the collar is `(18 − 12) · 15 = 90 mm²`, all of it at
    // `z_1 ≤ −35`, behind Op2's jaws (Ø20 × grip from the Op1 front). Setup 2 turns that
    // end, so setup 1 must not back-turn it (#272): no back turning in Op1, no incomplete
    // finding for it, the handed-over material within the closed-form undercut and
    // wholly outside Op2's jaws, and the two setups together still finish the part.
    #[test]
    fn op1_leaves_the_rear_undercut_to_op2() {
        let prof = double_ended_shaft_profile();
        let feats = recognize_features(&prof);
        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        // the Paulimot set has a left-hand holder (SCLCL1212), so Op1 could back-turn
        let lib = ToolLibrary::paulimot_12mm();
        assert!(lib.get("sclcl-1212").is_some());
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let multi = plan_multi_setup(&req, &MultiSetupOptions::default()).unwrap();
        let op1 = &multi.op1.plan;
        assert!(
            op1.operations
                .iter()
                .all(|o| o.kind != crate::plan::OperationKind::BackTurning),
            "setup 1 back-turns what setup 2 finishes"
        );
        assert!(
            !op1.warnings
                .iter()
                .any(|w| w.severity == crate::finding::Severity::Incomplete
                    && w.message.contains("behind a shoulder")),
            "{:?}",
            op1.warnings
        );
        let handed: Vec<&Finding> = op1
            .warnings
            .iter()
            .filter(|w| w.message.contains("left for setup 2"))
            .collect();
        assert_eq!(handed.len(), 1, "{:?}", op1.warnings);
        assert_eq!(handed[0].severity, crate::finding::Severity::Info);

        // what Op1 leaves outside the finished part, behind the collar's back face
        let part = polygon(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 10.0),
            Zr::new(-15.0, 10.0),
            Zr::new(-15.0, 18.0),
            Zr::new(-35.0, 18.0),
            Zr::new(-35.0, 12.0),
            Zr::new(-50.0, 12.0),
            Zr::new(-50.0, 0.0),
        ]);
        let rem = op1.remaining_material();
        let behind = rem
            .difference(&MultiPolygon(vec![part]))
            .intersection(&MultiPolygon(vec![rect(-50.0, -35.0, 0.0, 18.0)]));
        let a = behind.unsigned_area();
        assert!(
            a > 1.0 && a <= 90.0 + 1e-6,
            "left behind the collar: {a} mm²"
        );
        // Op2's jaws (Op1 frame) end at `-(grip + clearance)`, well in front of it
        let datum = multi.datum_transfer.as_ref().unwrap();
        assert!(-(datum.op2_grip_length_mm + datum.op2_chuck.jaw_clearance) > -35.0);

        // setup 2 removes it: the part is finished without gouging
        assert!(
            multi.final_gouge_area < 1e-4,
            "gouge={}",
            multi.final_gouge_area
        );
        assert!(
            multi.final_leftover_area < 2.0,
            "leftover={}",
            multi.final_leftover_area
        );
        let op2 = &multi.op2.as_ref().unwrap().plan;
        assert!(
            !op2.warnings
                .iter()
                .any(|w| w.message.contains("behind a shoulder")),
            "{:?}",
            op2.warnings
        );
    }

    // Reference: kinematic roughness `Ra = f²/(32·rε)` (closed form, ISO 21920-2 Ra) of the
    // finishing feed set for one setup only: Op1's and Op2's finishing cuts each carry
    // the Ra of their own feed, and an edit of one setup leaves the other's feed alone.
    // Reference: a rigid 180° flip preserves areas. Setup 2 keeps Op1's blind bore as
    // material it must not touch, so its part section is the sample's analytic section
    // (shoelace over `samples::collar_shaft_section`, not over the planner's profile) with
    // the Ø12 × 10 bore and its 118° point filled: 6·10 + ½·6·6/tan 59° mm². ISO 841 /
    // DIN 66217 for X ≥ 0. Op1 drills and bores that bore from its front; after the flip
    // it opens at the back, out of reach from Setup 2's front. Issue #196: the flipped
    // bore closed the section with a chord from the front face to the hole bottom, and
    // Setup 2 drilled and bored that wedge of part, its boring contour running to X-64.4.
    #[test]
    fn a_blind_bore_from_op1_is_not_machined_again_in_op2() {
        let machine = MachineProfile::generic_fanuc();
        let a = analyze(
            &crate::samples::collar_shaft_mesh(),
            &machine.chuck,
            &AnalysisOptions::default(),
        )
        .expect("analysis");
        assert!(!a.profile.through_bore && !a.profile.inner.is_empty());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let m = plan_multi_setup(
            &req,
            &MultiSetupOptions {
                strategy: SetupStrategy::TwoSetup,
                ..MultiSetupOptions::default()
            },
        )
        .expect("plan");
        let op2 = &m.op2.as_ref().expect("second setup").plan;

        let sec = crate::samples::collar_shaft_section();
        let shoelace = sec
            .iter()
            .zip(sec.iter().cycle().skip(1))
            .map(|(a, b)| a.z * b.r - b.z * a.r)
            .sum::<f64>()
            .abs()
            / 2.0;
        let bore = 6.0 * 10.0 + 0.5 * 6.0 * (6.0 / 59f64.to_radians().tan());
        let filled = shoelace + bore;
        let area = op2.workpiece.part().unsigned_area();
        // the mesh is a 160-segment revolution: radii within its chord error
        assert!(
            (area - filled).abs() < 0.01 * filled,
            "Setup 2 section {area:.3} mm² vs the analytic {filled:.3} mm²"
        );
        for o in &op2.operations {
            assert!(
                !matches!(
                    o.kind,
                    crate::OperationKind::Drilling
                        | crate::OperationKind::RoughBoring
                        | crate::OperationKind::FinishBoring
                ),
                "Setup 2 machines the bore again: {:?}",
                o.kind
            );
        }
        assert!(crate::axis_findings(&op2.operations).is_empty());
        assert!(
            op2.warnings.iter().all(|f| !f.is_critical()),
            "{:?}",
            op2.warnings
        );
    }

    // Reference: closed form. Ø40 × 60 with a Ø16 × 15 bore at the front and a Ø22 × 20 bore
    // at the back, each with a 118° point: the finished volume is Pappus's
    // π(20²·60 − 8²·15 − 8²·h₁/3 − 11²·20 − 11²·h₂/3), h = r/tan 59°. Under the rigid flip
    // (ISO 841, z₂ = −L − z₁) each bore is reachable from its own end only, so setup 1 makes
    // Ø16 and setup 2 Ø22 (issue #436), each to the middle of its own ISO 286 zone.
    #[test]
    fn blind_bores_at_both_ends_are_each_made_from_their_own_end() {
        let p = Zr::new;
        let h = |r: f64| r / 59f64.to_radians().tan();
        let prof = TurnProfile {
            outer: vec![p(0.0, 8.0), p(0.0, 20.0), p(-60.0, 20.0), p(-60.0, 11.0)],
            inner: vec![p(0.0, 8.0), p(-15.0, 8.0), p(-15.0 - h(8.0), 0.0)],
            back_inner: vec![p(-40.0 + h(11.0), 0.0), p(-40.0, 11.0), p(-60.0, 11.0)],
            length: 60.0,
            max_radius: 20.0,
            ..TurnProfile::default()
        };
        let back = reverse_turn_profile(&reverse_turn_profile(&prof));
        for (a, b) in [
            (&back.outer, &prof.outer),
            (&back.inner, &prof.inner),
            (&back.back_inner, &prof.back_inner),
        ] {
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(b).all(|(p, q)| p.distance(*q) < 1e-12));
        }
        let feats = recognize_features(&prof);
        assert!(needs_second_setup(&prof, &feats).is_some());
        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let fits = ["Ø16 H8", "Ø22 H8"].map(|f| FitRequest::parse(f).unwrap());
        let mut req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let m = plan_multi_setup(&req, &MultiSetupOptions::default()).expect("plan");
        let op2 = &m.op2.as_ref().expect("second setup").plan;
        let deepest = |p: &Plan| {
            p.operations
                .iter()
                .filter(|o| o.kind == OperationKind::Drilling)
                .flat_map(|o| o.path.moves.iter().map(|m| m.to.z))
                .fold(0.0, f64::min)
        };
        for (plan, depth) in [(&m.op1.plan, 15.0 + h(8.0)), (op2, 20.0 + h(11.0))] {
            let z = -deepest(plan);
            assert!(z > 5.0 && z <= depth + 0.01, "drilled {z} of {depth}");
            assert!(
                plan.warnings.iter().all(|w| !w.is_critical()),
                "{:?}",
                plan.warnings
            );
        }
        let pi = std::f64::consts::PI;
        let volume =
            pi * (400.0 * 60.0 - 64.0 * (15.0 + h(8.0) / 3.0) - 121.0 * (20.0 + h(11.0) / 3.0));
        let made = pappus_volume_mm3(&op2.remaining_material());
        assert!(m.final_gouge_area < 1e-4, "gouge {}", m.final_gouge_area);
        assert!(
            (made - volume).abs() < 0.01 * volume,
            "made {made:.1} mm³, drawn {volume:.1} mm³"
        );

        // each fit goes to the setup that has its bore, and neither setup misses one
        req.fits = &fits;
        let m = plan_multi_setup(&req, &MultiSetupOptions::default()).expect("plan");
        assert!(
            m.warnings.iter().all(|w| !w.message.contains("cylinder")),
            "{:?}",
            m.warnings
        );

        // one setup cannot make the back bore, and says so
        let one = MultiSetupOptions {
            strategy: SetupStrategy::SingleSetup,
            ..MultiSetupOptions::default()
        };
        let single = plan_multi_setup(&req, &one).expect("plan");
        assert!(single
            .warnings
            .iter()
            .any(|w| w.severity == crate::finding::Severity::Incomplete
                && w.message.contains("Ø22.000 bore that opens at the back")));
    }

    /// Ø30 × 30, Ø36 × 15, Ø24 × 15 with a blind bore of radius `rb`, 28 deep, in the Ø30
    /// end, in two setups. Its bottom runs `tip` deeper towards the axis (0: flat).
    fn cup_plan(rb: f64, tip: f64) -> MultiSetupPlan {
        cup_plan_in_jaws(rb, tip, Some(16.0))
    }

    fn cup_plan_in_jaws(rb: f64, tip: f64, jaw_width: Option<f64>) -> MultiSetupPlan {
        cup_plan_deep(rb, 28.0, tip, jaw_width)
    }

    fn cup_plan_deep(rb: f64, deep: f64, tip: f64, jaw_width: Option<f64>) -> MultiSetupPlan {
        let p = Zr::new;
        let prof = TurnProfile {
            outer: vec![
                p(0.0, rb),
                p(0.0, 15.0),
                p(-30.0, 15.0),
                p(-30.0, 18.0),
                p(-45.0, 18.0),
                p(-45.0, 12.0),
                p(-60.0, 12.0),
                p(-60.0, 0.0),
            ],
            inner: vec![p(0.0, rb), p(-deep, rb), p(-deep - tip, 0.0)],
            length: 60.0,
            max_radius: 18.0,
            ..TurnProfile::default()
        };
        let feats = recognize_features(&prof);
        let mut machine = MachineProfile::generic_fanuc();
        machine.chuck.jaw_width = jaw_width;
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        plan_multi_setup(
            &PlanRequest {
                profile: &prof,
                features: &feats,
                stock: &stock,
                material: &builtin_material("c45").unwrap(),
                machine: &machine,
                tools: &ToolLibrary::default_lathe(),
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &MultiSetupOptions {
                strategy: SetupStrategy::TwoSetup,
                ..MultiSetupOptions::default()
            },
        )
        .expect("plan")
    }

    // Reference: ISO 841 / DIN 66217, X ≥ 0 but for the nose radius that faces the bottom to
    // the axis; the flat bottom is the drawing's (issue #440: the retract from the bottom
    // ran on across the axis to X-3.4).
    #[test]
    fn a_wide_flat_bottomed_bore_is_bored_to_the_axis_and_no_further() {
        for rb in [13.0, 14.0] {
            let op1 = cup_plan(rb, 0.0).op1.plan;
            assert!(op1
                .operations
                .iter()
                .any(|o| o.kind == OperationKind::FinishBoring));
            assert!(
                op1.warnings.iter().all(|w| !w.is_critical()),
                "Ø{}: {:?}",
                2.0 * rb,
                op1.warnings
            );
            let v = &op1.verification;
            assert!(
                v.gouge_area < 1e-4 && v.rapid_collision_area < 1e-4,
                "{v:?}"
            );
            // nothing stands on the bottom, from the axis to the corner's nose radius
            let bottom = MultiPolygon(vec![rect(-27.9, 0.0, 0.0, rb - 1.0)]);
            let left = op1
                .remaining_material()
                .intersection(&bottom)
                .unsigned_area();
            assert!(left < 1e-3, "{left} mm² left in the bore");
        }
    }

    // Reference: Roark 7th ed., Table 9.2 case 5, spread over 16 mm wide jaws (integral of
    // the case over the arc, checked in `intuicam_tooling::wall`), and the C45 yield strength
    // of the material table. Grip Ø30 over a Ø28 bore: θ = 60°, α = asin(8/15) = 32.2°,
    // R 14.5, t 1, largest between the jaws: M = W·R/2·(sin α/(α·sin θ) − 1/θ),
    // N = W·sin α/(2α·sin θ), σ = 6M/(b·t²) + N/(b·t).
    // By hand for the chuck's F = 3W = 58 000 N and b 21: 6104 N/mm², so it yields (340) at
    // 58 000·340/6104 = 3231 N. A 5 mm
    // wall (Ø20 bore) carries the same force at 294 N/mm² (issue #439).
    //
    // The 35 mm wide jaws of the Fanuc-style lathe's 8" chuck (issue #638) are bored round the
    // whole Ø30 (α = θ): the ring only carries an even pressure, N = F/(2π) = 9231 N,
    // σ = N/(b·t) = 439.6 N/mm², so it yields at 58 000·340/439.6 = 44 862 N.
    #[test]
    fn soft_jaws_over_a_thin_walled_bore_are_checked() {
        let in_jaws = |rb: f64, jaw_width: Option<f64>| -> Vec<Finding> {
            let plan = cup_plan_in_jaws(rb, 0.0, jaw_width)
                .op2
                .expect("a second setup")
                .plan;
            plan.warnings
                .into_iter()
                .filter(|w| w.message.contains("mm wall of the"))
                .collect()
        };
        let about = |rb: f64| in_jaws(rb, Some(16.0));
        let thin = about(14.0);
        assert_eq!(thin.len(), 1, "{thin:?}");
        assert!(
            thin[0]
                .message
                .contains("1.00 mm wall of the Ø30.0 grip over the Ø28.0 bore")
                && thin[0].message.contains("above about 3231 N"),
            "{thin:?}"
        );
        assert!(about(10.0).is_empty());
        assert!(!thin[0].message.contains("assumed"), "{thin:?}");
        // a width the profile does not give is assumed, and said to be
        let assumed = in_jaws(14.0, None);
        assert!(
            assumed[0].message.contains("above about 3231 N")
                && assumed[0].message.contains("16 mm wide, an assumed width"),
            "{assumed:?}"
        );
        let wide = in_jaws(14.0, MachineProfile::generic_fanuc().chuck.jaw_width);
        assert!(
            wide[0].message.contains("above about 44862 N")
                && wide[0].message.contains("jaws 35 mm wide)"),
            "{wide:?}"
        );
    }

    // Reference: the guard's own model (`intuicam_tooling::wall`, checked there against Roark
    // and Timoshenko); how the planner applies it is a regression. The bore from setup 1 is
    // 55 mm deep, and setup 2 finishes the Ø24 end behind the Ø36 collar over it: a 0.2 mm wall yields under that cut,
    // at the thickness the finding asks for it does not (issue #637).
    #[test]
    fn the_cut_over_an_earlier_bore_must_not_bend_its_wall() {
        let about = |wall: f64| -> Vec<Finding> {
            let plan = cup_plan_deep(12.0 - wall, 55.0, 0.0, Some(16.0));
            let second = plan.op2.expect("a second setup").plan;
            let walls = second.warnings.into_iter();
            walls.filter(|w| w.message.starts_with("wall ")).collect()
        };
        // (the roughing pass before it has a finding of its own, #690)
        let mut thin = about(0.2);
        thin.retain(|w| w.message.contains("finish turning"));
        assert_eq!(thin.len(), 1, "{thin:?}");
        assert!(
            thin[0].is_critical() && thin[0].message.contains("wall 0.20 mm thick"),
            "{thin:?}"
        );
        let asked = thin[0].message.split("at least ").nth(1).unwrap();
        let asked: f64 = asked.split(' ').next().unwrap().parse().unwrap();
        assert!(asked > 0.2 && asked < 2.0, "{asked}");
        assert!(about(asked + 0.05).is_empty());
        // a little below, lighter cuts do
        assert!(about(asked - 0.05).is_empty());
    }

    // Reference: the guard's own model, as above; which passes the planner then takes is a
    // regression. Roughing the same end leaves 0.4 mm more wall but presses several times
    // harder, so walls the finishing cut does not bend need lighter roughing passes (#690).
    #[test]
    fn roughing_over_an_earlier_bore_must_not_bend_its_wall() {
        for (wall, lighter) in [(1.0, true), (2.0, true), (2.4, false)] {
            let plan = cup_plan_deep(12.0 - wall, 55.0, 0.0, Some(16.0));
            let second = plan.op2.expect("a second setup").plan;
            assert!(second.warnings.iter().all(|w| !w.is_critical()));
            let says = |t: &str| second.warnings.iter().any(|w| w.message.starts_with(t));
            assert_eq!(says("thin part: the outside is turned"), lighter, "{wall}");
            let mut ops = second.operations.iter();
            let rough = ops.find(|o| o.kind == OperationKind::RoughTurning);
            let ap = rough.unwrap().cutting.depth_of_cut;
            assert_eq!(ap <= 1.0, lighter, "{wall}: {ap}");
        }
    }

    // Reference: statics. The shape is Curta part 10064 made plain, a Ø3 pin of 44 mm with a
    // relief behind a shoulder (issue #590): the second setup that reaches the relief can only
    // hold on to the pin, which slips or bends, so the first alone is the plan that can be run.
    // Which of both is planned is our choice, no outside reference.
    #[test]
    fn a_second_setup_that_cannot_hold_the_part_is_not_planned() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![p(0.0, 1.5), p(-40.0, 1.5), p(-40.0, 1.0), p(-44.0, 1.0)],
            inner: Vec::new(),
            length: 44.0,
            max_radius: 1.5,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let features = recognize_features(&prof);
        assert!(needs_second_setup(&prof, &features).is_some());
        let machine = MachineProfile::intui_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &features,
            stock: &intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default()),
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &ToolLibrary::intui_standard(),
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let planned = |strategy| {
            let opts = MultiSetupOptions {
                strategy,
                ..Default::default()
            };
            plan_multi_setup(&req, &opts).unwrap()
        };
        let worst = |m: &MultiSetupPlan| m.warnings.iter().map(|w| w.severity).max();
        let asked_for = planned(SetupStrategy::TwoSetup);
        assert!(asked_for.op2.is_some());
        assert_eq!(worst(&asked_for), Some(Severity::Critical));
        let auto = planned(SetupStrategy::Auto);
        assert!(auto.op2.is_none());
        assert_eq!(worst(&auto), Some(Severity::Incomplete));
        let why = |w: &Finding| w.message.starts_with("made in one setup, as a second");
        assert!(auto.warnings.iter().any(why));
    }

    // Reference: closed form. A 118° drill point (ISO 235 / DIN 338 type N) leaves the cone
    // z = −28 − (rb − |r|)/tan 59° on both sides of the axis; no feed move may run with the
    // insert on the far one (issue #463: the pass turned back out along it), and the bar,
    // which is round and so widest in its plan, stays off it too (issue #713).
    #[test]
    fn the_insert_does_not_feed_along_the_far_side_of_a_drilled_cone() {
        let rb = 11.0;
        let tan = 59.0_f64.to_radians().tan();
        let plan = cup_plan(rb, rb / tan).op1.plan;
        let bored: Vec<_> = plan
            .operations
            .iter()
            .filter(|o| {
                matches!(
                    o.kind,
                    OperationKind::RoughBoring | OperationKind::FinishBoring
                )
            })
            .collect();
        assert!(bored.len() == 2, "{}", bored.len());
        for o in bored {
            assert_eq!(o.bar, Some(0.0));
            let gap = |at: Zr| {
                o.outline
                    .iter()
                    .chain(o.holder.iter().flatten())
                    .map(|q| Zr::new(at.z + q.z, at.r + q.r))
                    .filter(|q| q.r < 0.0 && q.r > -rb)
                    .map(|q| q.z + 28.0 + (rb + q.r) / tan)
                    .fold(f64::INFINITY, f64::min)
            };
            let finishing = o.kind == OperationKind::FinishBoring;
            let limit = if finishing { 0.01 } else { 0.5 };
            let mut at = o.path.start;
            let mut reached = f64::INFINITY;
            for m in &o.path.moves {
                assert!(
                    gap(at) > limit || gap(m.to) > limit,
                    "{:?}: {at:?} to {:?} along the far wall",
                    o.kind,
                    m.to
                );
                at = m.to;
                reached = reached.min(gap(at));
            }
            // the near wall is followed until the heel or the bar arrives at the far one
            assert!(!finishing || reached < 0.01, "{reached}");
        }
        let v = &plan.verification;
        assert!(
            v.gouge_area < 1e-4 && v.rapid_collision_area < 1e-4,
            "{v:?}"
        );
        assert!(plan.warnings.iter().all(|w| !w.is_critical()));
    }

    #[test]
    fn overrides_apply_to_their_own_setup_only() {
        use crate::plan::OperationKind;
        use crate::{OperationOverride, PlanOverrides};
        let prof = double_ended_shaft_profile();
        let feats = recognize_features(&prof);
        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let finish_feed = |f: f64| PlanOverrides {
            operations: vec![OperationOverride {
                kind: OperationKind::FinishTurning,
                feed_per_rev: Some(f),
                ..Default::default()
            }],
            ..Default::default()
        };
        let finishing = |p: &crate::Plan| {
            p.operations
                .iter()
                .find(|o| o.kind == OperationKind::FinishTurning)
                .cloned()
                .expect("finish turning")
        };
        let plain = plan_multi_setup(&req, &MultiSetupOptions::default()).unwrap();
        let plain_op2 = finishing(&plain.op2.as_ref().unwrap().plan);
        let (f1, f2) = (0.05, 0.12);
        let multi = plan_multi_setup_with(
            &req,
            &MultiSetupOptions::default(),
            &finish_feed(f1),
            &finish_feed(f2),
        )
        .unwrap();
        let op1 = finishing(&multi.op1.plan);
        let op2 = finishing(&multi.op2.as_ref().expect("Op2").plan);
        for (op, f) in [(&op1, f1), (&op2, f2)] {
            assert!(op.edited);
            assert!((op.cutting.feed_per_rev - f).abs() < 1e-12);
            let ra = f * f / (32.0 * op.nose_radius) * 1000.0;
            assert!((op.cutting.expected_ra_um.unwrap() - ra).abs() < 1e-9);
        }
        // Op1 edited alone: Op2 keeps the planner's feed
        let only1 = plan_multi_setup_with(
            &req,
            &MultiSetupOptions::default(),
            &finish_feed(f1),
            &PlanOverrides::default(),
        )
        .unwrap();
        let op2_kept = finishing(&only1.op2.as_ref().unwrap().plan);
        assert!(!op2_kept.edited);
        assert!((op2_kept.cutting.feed_per_rev - plain_op2.cutting.feed_per_rev).abs() < 1e-12);
    }

    // Reference: collar_shaft is monotonic towards the chuck (except a 3 mm groove) so
    // Auto stays single-setup, and tube stock Ø40 × Ø16 skips pilot drilling directly.
    #[test]
    fn single_setup_collar_shaft_and_tube_stock_direct_boring() {
        let machine = MachineProfile::generic_fanuc();
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();

        // 1. collar_shaft stays single setup under Auto.
        let cs_mesh = crate::samples::collar_shaft_mesh();
        let a_cs = analyze(&cs_mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
        let m_cs = plan_multi_setup(
            &PlanRequest {
                profile: &a_cs.profile,
                features: &a_cs.features,
                stock: &a_cs.stock,
                material: &mat,
                machine: &machine,
                tools: &lib,
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &MultiSetupOptions::default(),
        )
        .unwrap();
        assert!(m_cs.op2.is_none());

        // 2. Bushing sleeve on Ø40 × Ø16 ID tube stock skips pilot drilling and bores cleanly.
        let p = Zr::new;
        let sleeve = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![p(0.0, 12.0), p(0.0, 18.0), p(-30.0, 18.0), p(-30.0, 0.0)],
            inner: vec![p(0.0, 12.0), p(-30.0, 12.0)],
            length: 30.0,
            max_radius: 18.0,
            through_bore: true,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let sleeve_feats = recognize_features(&sleeve);
        let tube_opts = AnalysisOptions {
            stock: intuicam_analysis::StockOptions {
                form: StockForm::Tube {
                    inner_diameter: 16.0,
                },
                diameter: Some(40.0),
                ..Default::default()
            },
            ..Default::default()
        };
        let tube_stock = intuicam_analysis::size_stock(&sleeve, &machine.chuck, &tube_opts.stock);
        let tube_plan = plan_setup(
            &PlanRequest {
                profile: &sleeve,
                features: &sleeve_feats,
                stock: &tube_stock,
                material: &mat,
                machine: &machine,
                tools: &lib,
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &SetupPlanOptions {
                stock_form: tube_opts.stock.form,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            !tube_plan
                .operations
                .iter()
                .any(|o| o.kind == crate::plan::OperationKind::Drilling),
            "tube Ø16 ID should skip pilot drill when boring bar fits"
        );
        assert!(
            tube_plan
                .operations
                .iter()
                .any(|o| o.kind == crate::plan::OperationKind::FinishBoring),
            "tube Ø16 -> Ø24 bore should be finish-bored"
        );
        assert!(tube_plan.verification.gouge_area < 1e-4);
        assert!(tube_plan.verification.leftover_area < 0.5);
    }

    // Reference: VDI 3106 (the force without safety factors). The force asked for
    // falls with the cut, so below the force that holds the shaft under the ordinary cut lies
    // a range where it is held under a lighter one (#672).
    #[test]
    fn a_part_that_slips_under_the_ordinary_cut_is_cut_more_gently() {
        let machine = MachineProfile::generic_fanuc();
        let mesh = crate::samples::collar_shaft_mesh();
        let analysis = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &analysis.profile,
            features: &analysis.features,
            stock: &analysis.stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let with = |force: f64| {
            let mut hold = machine.chuck.workholding_or_default();
            hold.static_clamping_force_n = force;
            let opts = SetupPlanOptions {
                workholding: Some(hold),
                ..Default::default()
            };
            let p = plan_setup(&req, &opts).unwrap();
            let slips =
                (p.warnings.iter()).any(|f| f.message.starts_with("workholding: the part slips"));
            let gentle = (p.warnings.iter()).any(|f| f.message.contains("so that the jaws hold"));
            (slips, gentle, p.cycle_time_s)
        };
        let strong = with(100_000.0);
        assert_eq!((strong.0, strong.1), (false, false));
        let forces = [14_000.0, 16_000.0, 20_000.0].into_iter();
        let gentle: Vec<_> = forces.map(with).filter(|p| p.1).collect();
        assert!(!gentle.is_empty(), "no force where a lighter cut holds");
        for p in gentle {
            assert!(!p.0 && p.2 > strong.2, "{p:?}");
        }
    }

    // Reference: DIN EN 1550 residual grip floor (F_eff < F_0 / 3) and VDI 3106 slip
    // and tipping (less than the force without safety factors) must emit Critical workholding findings inside `plan_setup`.
    #[test]
    fn weak_clamping_or_overspeed_triggers_critical_workholding_finding() {
        let cs_mesh = crate::samples::collar_shaft_mesh();
        let machine = MachineProfile::generic_fanuc();
        let analysis = analyze(&cs_mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();

        // Low static jaw force causes torque safety factor < 1.0 -> Critical finding.
        let mut weak_wh = machine.chuck.workholding_or_default();
        weak_wh.static_clamping_force_n = 400.0;
        let weak_plan = plan_setup(
            &PlanRequest {
                profile: &analysis.profile,
                features: &analysis.features,
                stock: &analysis.stock,
                material: &mat,
                machine: &machine,
                tools: &lib,
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &SetupPlanOptions {
                workholding: Some(weak_wh),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            weak_plan
                .warnings
                .iter()
                .any(|f| f.severity == crate::finding::Severity::Critical
                    && f.message.contains("workholding:")),
            "expected critical workholding finding for 400 N clamping, got: {:?}",
            weak_plan.warnings
        );

        // Heavy hard jaws at high spindle speed exceed EN 1550 residual clamping floor -> Critical finding.
        let mut heavy_wh = machine.chuck.workholding_or_default();
        heavy_wh.jaw_mass_kg = 2.5;
        heavy_wh.jaw_cg_radial_offset_mm = 70.0;
        heavy_wh.static_clamping_force_n = 12_000.0;
        let fast_plan = plan_setup(
            &PlanRequest {
                profile: &analysis.profile,
                features: &analysis.features,
                stock: &analysis.stock,
                material: &mat,
                machine: &machine,
                tools: &lib,
                quality: Quality::default(),
                threads: &[],
                fits: &[],
            },
            &SetupPlanOptions {
                workholding: Some(heavy_wh),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            fast_plan.warnings.iter().any(|f| {
                f.severity == crate::finding::Severity::Critical && f.message.contains("EN 1550")
            }),
            "expected EN 1550 critical finding for heavy jaws at high RPM, got: {:?}",
            fast_plan.warnings
        );
    }

    /// A profile in the setup 1 frame, from `(z, r)` steps front to back.
    fn stepped(steps: &[(f64, f64)]) -> TurnProfile {
        let mut outer = Vec::new();
        let mut z = 0.0;
        for &(len, r) in steps {
            outer.push(Zr::new(z, r));
            z -= len;
            outer.push(Zr::new(z, r));
        }
        let max_radius = steps.iter().map(|s| s.1).fold(0.0, f64::max);
        TurnProfile {
            face_recesses: Vec::new(),
            outer,
            inner: Vec::new(),
            length: -z,
            max_radius,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        }
    }

    // Reference: closed form (#303). Setup 2 of a Ø24→Ø30 taper × 10 | Ø50 × 30 | Ø24 × 10
    // (setup 1 frame) holds the Ø50 cylinder, z₂ ∈ [-40, -10]. Its shoulder at z₂ = -40 seats on
    // the jaw step; the Ø30 end behind it is 10 mm long, and the ModuLathe v2 chuck body
    // stands 26.0 mm behind the jaws' face (`MachineProfile::modulathe_chuck_body`,
    // measured), so the grip is at most 26 - 10 - 1 = 15 mm: jaws over z₂ ∈ [-40, -25].
    // The jaw step bore, r = 25 - 2.5 = 22.5, clears the Ø30 end (r = 15). The chuck is
    // taken without its through bore here (`bore_radius: None`), so the whole end stays in
    // front of the body; the bore's effect is tested in
    // `op2_end_slimmer_than_the_chuck_bore_passes_into_it`.
    #[test]
    fn op2_jaws_grip_the_chosen_cylinder_from_its_shoulder() {
        // the Ø30 end tapers to Ø24 (no cylinder there for the jaws to prefer)
        let mut prof = stepped(&[(10.0, 15.0), (30.0, 25.0), (10.0, 12.0)]);
        prof.outer[0] = Zr::new(0.0, 12.0);
        let mut machine = MachineProfile::modulathe_v2();
        machine.chuck.bore_radius = None;
        let op2 = reverse_turn_profile(&prof);
        let dt = select_op2_clamping(&op2, &recognize_features(&op2), &machine.chuck, None);
        assert!(dt.grip_problem.is_none(), "{:?}", dt.grip_problem);
        assert!((dt.radial_datum_diameter_mm - 50.0).abs() < 1e-6);
        let AxialDatum::JawStepBackstop { z_back_mm } = dt.axial_datum else {
            panic!("{:?}", dt.axial_datum)
        };
        assert!((z_back_mm + 40.0).abs() < 1e-6, "seat {z_back_mm}");
        assert!((dt.op2_grip_length_mm - 15.0).abs() < 1e-6);
        assert!((dt.op2_jaw_face_z(50.0) + 25.0).abs() < 1e-6);

        // setup 2 cuts only in front of its jaws and never touches them
        let feats = recognize_features(&prof);
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let multi = plan_multi_setup(&req, &MultiSetupOptions::default()).unwrap();
        let op2 = multi.op2.as_ref().expect("two setups");
        let wp = &op2.plan.workpiece;
        assert!(
            (wp.chuck_face + 25.0).abs() < 1e-6,
            "jaw face {}",
            wp.chuck_face
        );
        assert!(
            (wp.grip_length - 15.0).abs() < 1e-6,
            "grip {}",
            wp.grip_length
        );
        assert!(
            op2.plan.verification.fixture_collision_area < 1e-3,
            "setup 2 runs into its jaws: {:?}",
            op2.plan.verification
        );
        for op in &op2.plan.operations {
            let lowest = op.path.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
            assert!(
                lowest >= -25.0 + 1.5 - 1e-6,
                "{:?} reaches z {lowest} under the jaws",
                op.kind
            );
        }
        assert!(!op2
            .plan
            .warnings
            .iter()
            .any(|w| w.is_critical() && w.message.starts_with("workholding")));
    }

    /// Setup 2 profile of issue #315's repro (setup 2 frame, front first): a Ø16→Ø20 taper
    /// × 5, Ø50 × 30, Ø20 × 30, a Ø20→Ø16 taper × 5; the end behind the Ø50 is `tail`.
    fn bore_part(tail: &[Zr]) -> TurnProfile {
        let mut outer = vec![
            Zr::new(0.0, 8.0),
            Zr::new(-5.0, 10.0),
            Zr::new(-5.0, 25.0),
            Zr::new(-35.0, 25.0),
        ];
        outer.extend_from_slice(tail);
        let length = -outer.last().unwrap().z;
        TurnProfile {
            face_recesses: Vec::new(),
            outer,
            inner: Vec::new(),
            length,
            max_radius: 25.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn bore_grip(prof: &TurnProfile, chuck: &Chuck) -> DatumTransfer {
        select_op2_clamping(prof, &recognize_features(prof), chuck, None)
    }

    // Reference: closed form (#315). The ModuLathe v2 chuck's through bore is Ø30 (D3 on
    // the Hare & Forbes C202 sheet, r 15.0 measured on the VEVOR model,
    // `MachineProfile::MODULATHE_CHUCK_BORE_RADIUS`), its body 26.0 mm behind the jaws'
    // face. The part's Ø20 end (r 10 < 15 - 0.5 clearance) behind the Ø50 shoulder at
    // z₂ = -35 is 35 mm long: it passes into the bore, so nothing of the end has to stay in
    // front of the body and the grip is min(30 mm cylinder, 26 - 0 - 1) = 25 mm, jaws over
    // z₂ ∈ [-35, -10]. Without the bore (the old solid body) the 35 mm end leaves no room.
    #[test]
    fn op2_end_slimmer_than_the_chuck_bore_passes_into_it() {
        let prof = bore_part(&[
            Zr::new(-35.0, 10.0),
            Zr::new(-65.0, 10.0),
            Zr::new(-70.0, 8.0),
        ]);
        let chuck = MachineProfile::modulathe_v2().chuck;
        assert_eq!(chuck.bore_radius, Some(15.0));
        let dt = bore_grip(&prof, &chuck);
        assert!(dt.grip_problem.is_none(), "{:?}", dt.grip_problem);
        assert!((dt.radial_datum_diameter_mm - 50.0).abs() < 1e-6);
        let AxialDatum::JawStepBackstop { z_back_mm } = dt.axial_datum else {
            panic!("{:?}", dt.axial_datum)
        };
        assert!((z_back_mm + 35.0).abs() < 1e-6, "seat {z_back_mm}");
        assert!(
            (dt.op2_grip_length_mm - 25.0).abs() < 1e-6,
            "grip {}",
            dt.op2_grip_length_mm
        );
        assert_eq!(dt.op2_chuck.bore_radius, Some(15.0));

        let solid = Chuck {
            bore_radius: None,
            ..chuck
        };
        let refused = bore_grip(&prof, &solid)
            .grip_problem
            .expect("solid body refuses");
        assert!(refused.contains("leaves no room"), "{refused}");
    }

    // Reference: closed form (#315). An end wider than the bore clearance everywhere (a
    // Ø32→Ø30.4 cone, r 16 → 15.2 > 14.5) cannot enter it: the 35 mm end must stand in
    // front of the 26.0 mm body, so the grip is refused as with a solid body.
    #[test]
    fn op2_end_wider_than_the_chuck_bore_is_still_refused() {
        let prof = bore_part(&[Zr::new(-35.0, 16.0), Zr::new(-70.0, 15.2)]);
        let chuck = MachineProfile::modulathe_v2().chuck;
        let why = bore_grip(&prof, &chuck).grip_problem.expect("refused");
        assert!(why.contains("Ø30.00 through bore"), "{why}");
        assert!(why.contains("35.0 mm of it wider"), "{why}");
    }

    // Reference: closed form (#315). A cone behind the shoulder, r 20 at z₂ = -35 down to
    // r 2.5 at -70, drops below the bore clearance r 14.5 at 35·(20 - 14.5)/17.5 = 11 mm
    // behind the seat. Those 11 mm stay in front of the body: grip = 26.0 - 11 - 1 = 14 mm;
    // the slim rest of the cone lies in the bore.
    #[test]
    fn op2_tapered_end_enters_the_chuck_bore_where_it_is_slim_enough() {
        let prof = bore_part(&[Zr::new(-35.0, 20.0), Zr::new(-70.0, 2.5)]);
        let chuck = MachineProfile::modulathe_v2().chuck;
        let dt = bore_grip(&prof, &chuck);
        assert!(dt.grip_problem.is_none(), "{:?}", dt.grip_problem);
        assert!(
            (dt.op2_grip_length_mm - 14.0).abs() < 1e-6,
            "grip {}",
            dt.op2_grip_length_mm
        );
        assert!((wide_tail_len(&prof.outer, -35.0, 14.5) - 11.0).abs() < 1e-9);
        assert!((wide_tail_len(&prof.outer, -35.0, 0.0) - 35.0).abs() < 1e-9);
    }

    // Reference: closed form (#315). Cutting the Ø30 bore out of the ModuLathe v2 body,
    // Ø125 over z ∈ [-83.3, -26.0], leaves the rectangle r ∈ [15, 62.5]: area
    // 57.3 × 47.5 mm².
    #[test]
    fn chuck_body_with_bore_is_the_annulus_section() {
        let chuck = MachineProfile::modulathe_v2().chuck;
        let cut = chuck.body_with_bore();
        assert_eq!(cut.len(), 1);
        let area = polygon(&cut[0]).unsigned_area();
        assert!((area - 57.3 * 47.5).abs() < 1e-6, "area {area}");
        assert!(cut[0].iter().all(|p| p.r >= 15.0 - 1e-12));
        let solid = Chuck {
            bore_radius: None,
            ..chuck
        };
        assert_eq!(solid.body_with_bore(), vec![solid.body.clone()]);
    }

    // Reference: closed form, on issue #303's repro part p319 (its setup 2 outline,
    // rounded to 0.1 µm from the plan JSON of `intuicam plan p319.stl`): Ø53.66 over
    // z₂ ∈ [-52.81, -11.09] and a profiled end behind it reaching Ø53.47, 34 mm long.
    // Bored soft jaws grip only their bore's diameter, so they sit over Ø53.66 from its
    // shoulder at z₂ = -52.81, not at the back face (-86.77). The end behind is longer
    // than the 26.0 mm the ModuLathe v2 chuck body leaves behind the jaws' face
    // (`MachineProfile::modulathe_chuck_body`, measured), so no grip holds the part, and
    // the plan says so instead of printing "OK".
    #[test]
    fn op2_grip_on_a_profiled_end_is_refused_with_its_reason() {
        let outer: Vec<Zr> = [
            (0.0, 19.119),
            (-0.2, 19.319),
            (-1.3162, 19.319),
            (-1.3162, 26.3605),
            (-1.5162, 26.5605),
            (-10.8892, 26.5605),
            (-10.8892, 26.6321),
            (-11.0892, 26.8321),
            (-52.8096, 26.8321),
            (-53.0357, 26.6338),
            (-53.1685, 25.6246),
            (-53.6346, 24.4993),
            (-54.3761, 23.5331),
            (-55.3423, 22.7916),
            (-56.4675, 22.3256),
            (-57.6751, 22.1666),
            (-58.8826, 22.3256),
            (-60.0078, 22.7916),
            (-60.9741, 23.5331),
            (-61.7155, 24.4993),
            (-62.1816, 26.2283),
            (-62.2896, 26.6387),
            (-62.5163, 26.7368),
            (-67.7163, 23.9187),
            (-67.7163, 26.5731),
            (-67.7727, 26.6495),
            (-67.8624, 26.6182),
            (-72.2069, 20.2567),
            (-72.3721, 19.002),
            (-72.6571, 19.0272),
            (-72.922, 18.8559),
            (-73.6267, 16.8289),
            (-74.6307, 16.0585),
            (-75.7998, 15.5743),
            (-77.0545, 15.4091),
            (-78.1756, 17.6489),
            (-78.3176, 17.7414),
            (-78.468, 17.6632),
            (-79.4783, 16.0585),
            (-80.4074, 18.3574),
            (-80.6294, 18.4073),
            (-81.2526, 17.8329),
            (-81.7369, 19.6294),
            (-81.8446, 20.0384),
            (-81.8766, 20.06),
            (-81.9021, 20.031),
            (-81.9021, 15.7001),
            (-85.113, 15.7001),
            (-85.113, 20.0567),
            (-85.313, 20.2567),
            (-86.5738, 20.2567),
            (-86.7738, 20.0567),
        ]
        .iter()
        .map(|&(z, r)| Zr::new(z, r))
        .collect();
        let op2 = TurnProfile {
            face_recesses: Vec::new(),
            outer,
            inner: Vec::new(),
            length: 86.7738,
            max_radius: 26.8321,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let machine = MachineProfile::modulathe_v2();
        let dt = select_op2_clamping(&op2, &recognize_features(&op2), &machine.chuck, None);
        assert!((dt.radial_datum_diameter_mm - 53.6642).abs() < 1e-3);
        let AxialDatum::JawStepBackstop { z_back_mm } = dt.axial_datum else {
            panic!("{:?}", dt.axial_datum)
        };
        assert!((z_back_mm + 52.81).abs() < 0.05, "seat {z_back_mm}");
        let why = dt
            .grip_problem
            .expect("the profiled end cannot pass the chuck");
        assert!(
            why.contains("no cylinder of setup 2 can be gripped"),
            "{why}"
        );
    }

    // Reference: closed-form carried blank from Op1 after parting off a Ø36/Ø28/Ø24 × 46 mm
    // bushing with a Ø22 through bore and an Op1-accessible Ø36→Ø30 × 3 mm groove at
    // z₁ ∈ [-27, -24]: Op1 finishes both the Ø22 bore and the collar groove, so Setup 2
    // must drop Drilling, RoughBoring, and Grooving completely and skip/trim FinishBoring
    // without triggering any fit or missing-operation warning.
    #[test]
    fn op2_drops_finished_bore_and_groove_air_cuts() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 14.0),
                p(-14.0, 14.0),
                p(-14.0, 18.0),
                p(-24.0, 18.0),
                p(-24.0, 15.0),
                p(-27.0, 15.0),
                p(-27.0, 18.0),
                p(-32.0, 18.0),
                p(-32.0, 12.0),
                p(-46.0, 12.0),
            ],
            inner: vec![p(0.0, 11.0), p(-46.0, 11.0)],
            length: 46.0,
            max_radius: 18.0,
            through_bore: true,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let feats = recognize_features(&prof);
        assert!(needs_second_setup(&prof, &feats).is_some());

        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let multi = plan_multi_setup(&req, &MultiSetupOptions::default()).unwrap();

        let op1_kinds: Vec<_> = multi.op1.plan.operations.iter().map(|o| o.kind).collect();
        assert!(
            op1_kinds.contains(&OperationKind::FinishBoring),
            "{op1_kinds:?}"
        );
        assert!(
            op1_kinds.contains(&OperationKind::Grooving),
            "{op1_kinds:?}"
        );

        let op2_plan = &multi.op2.as_ref().expect("Op2 generated").plan;
        let op2_kinds: Vec<_> = op2_plan.operations.iter().map(|o| o.kind).collect();
        assert!(
            !op2_kinds.contains(&OperationKind::Drilling),
            "{op2_kinds:?}"
        );
        assert!(
            !op2_kinds.contains(&OperationKind::RoughBoring),
            "{op2_kinds:?}"
        );
        assert!(
            !op2_kinds.contains(&OperationKind::FinishBoring),
            "{op2_kinds:?}"
        );
        assert!(
            !op2_kinds.contains(&OperationKind::Grooving),
            "{op2_kinds:?}"
        );
        assert!(
            !op2_plan
                .warnings
                .iter()
                .any(|w| w.contains("finish-bored") || w.contains("groove")),
            "unexpected dropped-air-cut warnings: {:?}",
            op2_plan.warnings
        );
        assert!(
            multi.final_gouge_area < 1e-4,
            "gouge={}",
            multi.final_gouge_area
        );
        assert!(
            multi.final_leftover_area < 0.2,
            "leftover={}",
            multi.final_leftover_area
        );
    }

    // Reference: closed-form stepped bore (Ø18 front z₁ ∈ [-24, 0], Ø26 rear counterbore
    // z₁ ∈ [-48, -24]) with an Op1-finished Ø44→Ø38 × 3 mm collar groove at z₁ ∈ [-25, -22].
    // Op1 finishes the Ø18 bore and collar groove, leaving the Ø26 counterbore at Ø18. Setup 2
    // must drop Grooving on the finished collar groove and skip re-boring the Ø18 bore past
    // z₂ ≈ -24, while STILL rough/finish boring the Ø26 step cleanly.
    #[test]
    fn op2_still_machines_rear_bore_step_left_by_op1() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 17.0),
                p(-14.0, 17.0),
                p(-14.0, 22.0),
                p(-22.0, 22.0),
                p(-22.0, 19.0),
                p(-25.0, 19.0),
                p(-25.0, 22.0),
                p(-32.0, 22.0),
                p(-32.0, 15.0),
                p(-48.0, 15.0),
            ],
            inner: vec![p(0.0, 9.0), p(-24.0, 9.0), p(-24.0, 13.0), p(-48.0, 13.0)],
            length: 48.0,
            max_radius: 22.0,
            through_bore: true,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let feats = recognize_features(&prof);
        assert!(needs_second_setup(&prof, &feats).is_some());

        let machine = MachineProfile::generic_fanuc();
        let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let multi = plan_multi_setup(&req, &MultiSetupOptions::default()).unwrap();
        let op2_plan = &multi.op2.as_ref().expect("Op2 generated").plan;
        let op2_kinds: Vec<_> = op2_plan.operations.iter().map(|o| o.kind).collect();

        // Rear Ø26 counterbore still requires boring in Setup 2, trimmed to the z₂ ∈ [-24, 0] step.
        assert!(
            op2_kinds.contains(&OperationKind::RoughBoring),
            "{op2_kinds:?}"
        );
        let op2_fb = op2_plan
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishBoring)
            .expect("Op2 FinishBoring still runs on rear Ø26 counterbore");
        let deepest_bore_z = op2_fb
            .path
            .segments()
            .filter(|(_, mv)| mv.kind.cuts())
            .map(|(a, mv)| a.z.min(mv.to.z))
            .fold(f64::INFINITY, f64::min);
        assert!(
            deepest_bore_z > -25.5 && deepest_bore_z < -20.0,
            "FinishBoring should finish Ø26 step (z₂≈-24) without re-cutting Ø18 bore: {deepest_bore_z:.2}"
        );

        // Collar groove was already finished in Op1, so Op2 drops Grooving completely.
        assert!(
            !op2_kinds.contains(&OperationKind::Grooving),
            "expected Op2 to drop Op1-finished collar groove, got {op2_kinds:?}"
        );
        assert!(
            multi.final_gouge_area < 1e-4,
            "gouge={}",
            multi.final_gouge_area
        );
        assert!(
            multi.final_leftover_area < 1.0,
            "leftover={}",
            multi.final_leftover_area
        );
    }

    // Reference: closed-form carried blank (`initial_stock`) on a Ø40 × 48 mm solid cylinder with
    // two Ø40→Ø34 × 3 mm grooves (`z ∈ [-10, -7]` still filled with stock; `z ∈ [-25, -22]` already
    // machined out in Op1): Stage 7 must plunge only the uncut groove at z ∈ [-10, -7] and drop the
    // already-finished groove without gouge or leftover material.
    #[test]
    fn op2_keeps_uncut_groove_and_drops_already_cut_groove_with_initial_stock() {
        let p = Zr::new;
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 20.0),
                p(-7.0, 20.0),
                p(-7.0, 17.0),
                p(-10.0, 17.0),
                p(-10.0, 20.0),
                p(-22.0, 20.0),
                p(-22.0, 17.0),
                p(-25.0, 17.0),
                p(-25.0, 20.0),
                p(-48.0, 20.0),
            ],
            inner: Vec::new(),
            length: 48.0,
            max_radius: 20.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let feats = recognize_features(&prof);
        // Carried blank equals finished section plus uncut material in the front groove z ∈ [-10, -7].
        let carried_mp = union_all(vec![
            polygon(&prof.section()),
            rect(-10.0, -7.0, 17.0, 20.0),
        ]);
        let carried_rings = multipolygon_to_rings(&carried_mp);

        let stock = StockSpec {
            form: StockForm::RoundBar,
            diameter: 40.0,
            length: 48.0,
            front_allowance: 0.0,
            chuck_face_z: -33.0,
            parting_z: -48.0,
            fits_chuck: true,
            reason: "closed-form carried blank with one uncut groove and one finished groove"
                .into(),
        };
        let machine = MachineProfile::generic_fanuc();
        let mat = builtin_material("c45").unwrap();
        let lib = ToolLibrary::default_lathe();
        let req = PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        };
        let plan = plan_setup(
            &req,
            &SetupPlanOptions {
                skip_parting: true,
                back_face_allowance: 0.0,
                initial_stock: Some(carried_rings),
                partial_parting: false,
                ..SetupPlanOptions::default()
            },
        )
        .unwrap();

        let groove_ops: Vec<_> = plan
            .operations
            .iter()
            .filter(|o| o.kind == OperationKind::Grooving)
            .collect();
        assert_eq!(
            groove_ops.len(),
            1,
            "expected exactly 1 Grooving op on uncut front groove, got {} ({:?})",
            groove_ops.len(),
            plan.operations.iter().map(|o| o.kind).collect::<Vec<_>>()
        );
        let cut_zs: Vec<f64> = groove_ops[0]
            .path
            .segments()
            .filter(|(_, mv)| mv.kind.cuts())
            .map(|(_, mv)| mv.to.z)
            .collect();
        assert!(!cut_zs.is_empty());
        assert!(
            cut_zs.iter().all(|&z| z > -11.0 && z < -6.0),
            "expected cuts strictly inside z ∈ [-10, -7], got {cut_zs:?}"
        );
        assert!(
            plan.verification.gouge_area < 1e-4,
            "gouge={}",
            plan.verification.gouge_area
        );
        assert!(
            plan.verification.leftover_area < 0.1,
            "leftover={}",
            plan.verification.leftover_area
        );
    }
}
