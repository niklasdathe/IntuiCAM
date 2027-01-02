//! Operation planning: from an analysed part to an ordered list of operations, each
//! with its tool, cutting data, spindle law, toolpath, time and the reason for the
//! choice. The plan checks itself by simulating the material removal.
//!
//! Order of operations follows common turning practice (Sandvik Coromant, *Metal
//! Cutting Technology*, turning chapter): face, drill, rough outside, rough inside,
//! finish outside, finish inside, grooves, part off.
//!
//! Operation names follow ISO 14649-121 (turning operations: `facing_rough`,
//! `contouring_rough`, `contouring_finish`, `grooving_finish`, `cutting_in`) and
//! ISO 14649-11 (`drilling`). The entity names are **unverified** against the text of
//! the standards (see `docs/references.md`).

use std::borrow::Cow;

use crate::slender::LightCuts;
use intuicam_analysis::features::Side;
use intuicam_analysis::{Feature, FeatureKind, StockSpec, TurnProfile};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::cutting::CuttingRequest;
use intuicam_tooling::iso::{Hand, HolderSpec};
use intuicam_tooling::library::ROUND_BLADE_RADII;
use intuicam_tooling::slenderness::{youngs_modulus, Beam, Support, MAX_UNSUPPORTED_SLENDERNESS};
use intuicam_tooling::workholding::SAFETY_FRICTION;
use intuicam_tooling::{
    evaluate_clamping, recommend, Chuck, ClampingEvaluation, ClampingLoad, CuttingData, HandChange,
    LiveCentre, MachineProfile, Material, MissingTool, OperationClass, Quality, StationAssignment,
    StockForm, Tailstock, TailstockPlace, TailstockUse, Tool, ToolKind, ToolLibrary,
    ToolStationMap, WorkholdingSpec,
};
use serde::{Deserialize, Serialize};

use crate::bore::{bore_sections, drill_point_height, drill_reach_z};
use crate::config::ConfigSpace;
use crate::finding::{Finding, Severity};
use crate::grid::GridOps;
use crate::load::{in_plane_ratio, Load, PeakCut, INERTIA_S};
use crate::ops::{self, CLEARANCE};
use crate::overrides::{self, OperationOverride, PlanOverrides, RoughingStrategy};
use crate::path::{MoveKind, Spindle, Toolpath};
use crate::sequence::{fewest_tool_changes, Ties, THIN_WALL};
use crate::shape::{
    blade_outline, cutting_outline, face_blade_outline, real_insert, tool_outline, turning_outline,
};
use crate::simulate::{verify_with, Cut, Verification};
use crate::thread::{self as threading, ThreadCycle, ThreadRequest};
use crate::workpiece::{mirror, mirror_path, Workpiece};
use geo::{Area, BoundingRect, MultiPolygon};

/// Everything the planner needs.
#[derive(Debug, Clone, Copy)]
pub struct PlanRequest<'a> {
    /// Turning profile of the part (setup coordinates).
    pub profile: &'a TurnProfile,
    /// Recognised features.
    pub features: &'a [Feature],
    /// Bar stock.
    pub stock: &'a StockSpec,
    /// Workpiece material.
    pub material: &'a Material,
    /// Machine.
    pub machine: &'a MachineProfile,
    /// Available tools.
    pub tools: &'a ToolLibrary,
    /// Surface and tolerance targets.
    pub quality: Quality,
    /// Threads to cut (the geometry carries none: they are the user's choice).
    pub threads: &'a [ThreadRequest],
    /// ISO 286 tolerance classes on cylinders (drawing callouts such as `Ø20 h6`).
    pub fits: &'a [crate::fit::FitRequest],
}

/// Kind of operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OperationKind {
    /// Facing the front end.
    Facing,
    /// Finishing the front face, with the finishing tool.
    FinishFacing,
    /// Drilling on the axis.
    Drilling,
    /// Making the centre hole for the tailstock centre in the front face.
    CentreDrilling,
    /// Roughing the outside.
    RoughTurning,
    /// Roughing the bore.
    RoughBoring,
    /// Finishing the outside contour.
    FinishTurning,
    /// Finishing the bore contour.
    FinishBoring,
    /// Cutting what the finishing bar's nose radius left in the corners of a bore, with a
    /// bar of smaller nose radius.
    RestBoring,
    /// Turning towards the tailstock with a left-hand tool (ISO 5608 hand `L`) what the
    /// right-hand tools could not reach: the back face of a collar and the shaft behind
    /// it.
    BackTurning,
    /// Plunging grooves.
    Grooving,
    /// Plunging a ring-shaped recess into the end face, along the axis.
    FaceGrooving,
    /// Single-point thread cutting.
    Threading,
    /// Cutting the part off the bar.
    PartingOff,
}

impl OperationKind {
    /// Operation entity name per ISO 14649-12:2005(E) Annex A (`facing_rough`,
    /// `facing_finish`,
    /// `contouring_rough`, `contouring_finish`, `grooving_finish`, `threading_finish`,
    /// `cutting_in`) and ISO 14649-11 / Annex E (`drilling`, `center_drilling`).
    #[must_use]
    pub fn iso_14649_name(self) -> &'static str {
        match self {
            Self::Facing => "facing_rough",
            Self::FinishFacing => "facing_finish",
            Self::Drilling => "drilling",
            Self::CentreDrilling => "center_drilling",
            Self::RoughTurning | Self::RoughBoring => "contouring_rough",
            // unverified: ISO 14649-121 has no entity for turning towards the tailstock;
            // it is a contouring finish with the feed direction reversed
            Self::FinishTurning | Self::FinishBoring | Self::RestBoring | Self::BackTurning => {
                "contouring_finish"
            }
            Self::Grooving | Self::FaceGrooving => "grooving_finish",
            Self::Threading => "threading_finish",
            Self::PartingOff => "cutting_in",
        }
    }

    /// Display name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Facing => "Facing",
            Self::FinishFacing => "Finish facing",
            Self::Drilling => "Drilling",
            Self::CentreDrilling => "Centre drilling",
            Self::RoughTurning => "Rough turning",
            Self::RoughBoring => "Rough boring",
            Self::FinishTurning => "Finish turning",
            Self::FinishBoring => "Finish boring",
            Self::RestBoring => "Rest boring",
            Self::BackTurning => "Back turning",
            Self::Grooving => "Grooving",
            Self::FaceGrooving => "Face grooving",
            Self::Threading => "Threading",
            Self::PartingOff => "Parting off",
        }
    }

    /// Cutting-data class.
    #[must_use]
    pub fn class(self) -> OperationClass {
        match self {
            Self::Facing => OperationClass::Facing,
            Self::Drilling | Self::CentreDrilling => OperationClass::Drilling,
            Self::RoughTurning | Self::RoughBoring => OperationClass::Roughing,
            Self::FinishFacing
            | Self::FinishTurning
            | Self::FinishBoring
            | Self::RestBoring
            | Self::BackTurning => OperationClass::Finishing,
            Self::Grooving | Self::FaceGrooving => OperationClass::Grooving,
            Self::Threading => OperationClass::Threading,
            Self::PartingOff => OperationClass::Parting,
        }
    }
}

/// One planned operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    /// What it does.
    pub kind: OperationKind,
    /// Tool identifier in the library.
    pub tool_id: String,
    /// Tool name.
    pub tool_name: String,
    /// Turret station / tool number.
    pub tool_number: u32,
    /// `true` for tools working inside the bore.
    pub internal: bool,
    /// Cutting data.
    pub cutting: CuttingData,
    /// Spindle law.
    pub spindle: Spindle,
    /// Path of the tool's reference point (nose centre, drill tip), in the real
    /// half-plane (bores are not mirrored here).
    pub path: Toolpath,
    /// Tool outline about the reference point, as it stands on the machine.
    pub outline: Vec<Zr>,
    /// The tool's holder about the same point, in convex parts (ISO 5608 / ISO 5610
    /// body, see [`intuicam_tooling::HolderBody`]); empty where none is modelled. For an
    /// inside tool the plan view of its bar, which may reach past the axis.
    pub holder: Vec<Vec<Zr>>,
    /// For an inside tool half the height of its bar ([`crate::simulate::Cut::bar`]).
    pub bar: Option<f64>,
    /// Nose (corner) radius about the reference point (mm), 0 for drills.
    pub nose_radius: f64,
    /// Why this tool and these numbers.
    pub reason: String,
    /// Machining time (s), without the tool change.
    pub time_s: f64,
    /// For threading: the cycle the path follows (a post may write it as a canned cycle).
    pub thread: Option<ThreadCycle>,
    /// `true` when an override ([`PlanOverrides`]) changed this operation's tool or
    /// cutting data.
    pub edited: bool,
    /// For the main external roughing: the direction its passes run in (STEP-NC writes
    /// it as the strategy's feed direction). `None` for every other operation.
    pub roughing: Option<crate::overrides::RoughingStrategy>,
    /// The tailstock centre in the front face during this operation, in parts (part
    /// frame). Empty when the work is held in the chuck only.
    pub centre: Vec<Vec<Zr>>,
    /// Cuts of a finishing pass heavier than its depth of cut tells: into a shoulder the
    /// edge cuts the allowance over most of its height at once ([`crate::load`], #465).
    pub peak_cuts: Vec<PeakCut>,
    /// The stretch `[front, back]` (z) this turning operation takes, when thin work is
    /// turned in sections ([`crate::sections`]). `None` when it takes the whole outside.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<[f64; 2]>,
}

/// The result of planning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// Geometry the plan was made against.
    pub workpiece: Workpiece,
    /// Operations in machining order.
    pub operations: Vec<Operation>,
    /// Where every tool starts and ends (reference point): in front of the bar and
    /// above it, reached by moving Z at this X, then X.
    pub tool_change: Zr,
    /// Simulation of all operations on the bar, approach and retract moves included.
    pub verification: Verification,
    /// Total time including tool changes (s).
    pub cycle_time_s: f64,
    /// Boxes `[z0, z1, r0, r1]` threads cut into: the model draws a thread as its
    /// cylinder, so the simulation does not count them as part.
    pub thread_zones: Vec<[f64; 4]>,
    /// Tools that share a turret station with another tool of the plan, each with that
    /// station: the program stops to change one for the other by hand
    /// ([`Plan::hand_changes`]).
    pub shared_stations: Vec<StationAssignment>,
    /// Stations the setup before leaves with another tool than this one needs first, each
    /// with the tool it must hold: the program asks for it before its first move.
    pub left_by_setup_before: Vec<StationAssignment>,
    /// Where the tailstock stands, on a machine where that is known
    /// ([`MachineProfile::tailstock`]).
    pub tailstock: Option<TailstockPlace>,
    /// Set when the program begins with pulling the bar out against the machine's stop
    /// ([`Plan::pull_bar_to_stop`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_stop: Option<crate::BarStopUse>,
    /// Things the user should look at, each with its weight: a critical one (a gouge, a
    /// rapid through material) keeps the program from being released as verified.
    pub warnings: Vec<Finding>,
    /// Bores the plan leaves as drilled (no boring operation follows), for judging them
    /// against the drilled-hole range ([`crate::apply_drilling_capability`]).
    pub drilled_bores: Vec<crate::dimension::DrilledBore>,
    /// Set when the parting blade is too short and a web is left to be cut off by hand.
    pub partial_parting: Option<PartialParting>,
    /// Threads (their designation, e.g. `M24-6g`) the plan does not cut because no
    /// 60° threading tool of the library fits their pitch (or enters the bore); each
    /// has its incomplete finding among the warnings (issue #256).
    pub threads_without_tool: Vec<String>,
    /// Set when the part has a bore and no drill in the library opens it: the bore is
    /// left whole, so the edges of its mouth do not exist on the part made (issue #213).
    pub bore_unmade: bool,
    /// The tool that would finish the bore, when the library has none: a drill for a bore
    /// left whole ([`Self::bore_unmade`]), or a spotting drill for the edge of a drilled one.
    /// [`intuicam_tooling::ToolLibrary::with_missing`] adds it to the job's tools.
    pub missing_tool: Option<MissingTool>,
    /// Boxes `[z0, z1, r0, r1]` of grooves left uncut: external ones no blade in the
    /// library reaches from the higher rim before its holder head widens (issue #207),
    /// internal ones no internal blade fits; each has an Incomplete finding.
    pub uncut_grooves: Vec<[f64; 4]>,
    /// Boxes `[z0, z1, r0, r1]` of outside grooves cut by a blade wider than the
    /// groove, within its width tolerance, widened by the excess at each wall: the
    /// simulation does not count those walls as part (#330).
    pub groove_allowances: Vec<[f64; 4]>,
    /// Boxes `[z0, z1, r0, r1]` of the walls a drill takes back where it is larger than
    /// the hole it makes, within the hole's tolerance: the simulation does not count them
    /// as part (#527).
    pub drill_allowances: Vec<[f64; 4]>,
}

impl Plan {
    /// The changes by hand the program stops for, `before` the operation of that index.
    #[must_use]
    pub fn hand_changes(&self) -> Vec<HandChange> {
        ToolStationMap {
            assignments: self.shared_stations.clone(),
        }
        .hand_changes(self.operations.iter().map(|o| o.tool_number))
    }

    /// The tools the operator has to check before the first move, each with its station:
    /// the setup before, or the last run of this program, left another one there.
    #[must_use]
    pub fn check_at_start(&self) -> Vec<StationAssignment> {
        let mut out = self.left_by_setup_before.clone();
        for c in self.hand_changes() {
            if out.iter().all(|a| a.pocket != c.pocket) {
                out.push(StationAssignment {
                    tool: c.out,
                    pocket: c.pocket,
                });
            }
        }
        out
    }
}

/// A parting-off cut that stops short of the centre (or the bore wall) because the
/// blade does not reach: what is left is cut off by hand. No standard governs this; it
/// is the planner's statement of an incomplete operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartialParting {
    /// The parting blade used.
    pub tool_id: String,
    /// Where the cut is (setup z, mm).
    pub cut_z: f64,
    /// Outer diameter of the web left (mm).
    pub web_diameter: f64,
    /// Inner diameter of the web: 0 for a disc, the bore for a ring (mm).
    pub inner_diameter: f64,
    /// The blade's reach into the bar (mm).
    pub reach: f64,
    /// What the bar needed (mm).
    pub needed: f64,
}

impl PartialParting {
    /// Radial thickness of the web (mm).
    #[must_use]
    pub fn web_depth(&self) -> f64 {
        (self.web_diameter - self.inner_diameter) / 2.0
    }
}

/// Why planning failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum PlanError {
    /// The library lacks a tool the part needs.
    #[error("no suitable tool for {0}")]
    NoTool(Cow<'static, str>),
    /// The contour could not be traced (degenerate geometry).
    #[error("could not trace the {0} contour")]
    NoContour(Cow<'static, str>),
    /// A setting is not a usable value.
    #[error("{0}")]
    Setting(String),
}

/// A planned drill's path and what it reaches.
struct DrillEval {
    path: Toolpath,
    cutting: CuttingData,
    rpm: f64,
    outline: Vec<Zr>,
    point_angle_deg: f64,
    /// Height of the drill's point cone (mm).
    cone: f64,
    /// Deepest cutting `z` of the path (the tip), if it cuts at all.
    z_actual: Option<f64>,
    /// `false` when the holder keeps the drill from entering at all.
    cleared: bool,
    /// `true` when the holder (not the part) limits the depth.
    holder_limited: bool,
    findings: Vec<Finding>,
}

/// A drill that was run, for the boring step and the report.
struct Hole {
    diameter: f64,
    /// The drill's material, for the hole tolerance it holds.
    material: intuicam_tooling::DrillMaterial,
    /// Finishes a section to its own diameter.
    exact: bool,
    /// The drill enters and cuts.
    cleared: bool,
    z_actual: Option<f64>,
    cone: f64,
    holder_limited: bool,
    /// A narrower section stops the drill's full diameter short of the back.
    geometry_limited: bool,
}

#[derive(Clone)]
struct Turning<'a> {
    tool: &'a Tool,
    geometry: intuicam_tooling::CuttingGeometry,
    min_bore: f64,
}

/// The library's turning (or boring) tools that cut towards the chuck: right-hand and
/// neutral holders (ISO 5608 position 5). A left-hand holder cuts towards the tailstock,
/// which no pass here does.
fn turning_tools(lib: &ToolLibrary, internal: bool) -> Vec<Turning<'_>> {
    lib.tools
        .iter()
        .filter_map(|t| match &t.kind {
            ToolKind::Turning {
                internal: i,
                min_bore_diameter,
                holder,
                ..
            } if *i == internal
                && HolderSpec::parse(holder).is_ok_and(|h| h.hand != Hand::Left) =>
            {
                Some(Turning {
                    tool: t,
                    geometry: t.geometry().ok()?,
                    min_bore: *min_bore_diameter,
                })
            }
            _ => None,
        })
        .collect()
}

/// `true` when the tool's leading edge stands at κr ≥ 90° and so cuts up to a square
/// shoulder.
fn squares_shoulders(t: &Turning<'_>) -> bool {
    t.geometry.entering_angle_deg >= 90.0 - 1e-9
}

/// Strongest edge for roughing: a tool that reaches square shoulders, then the largest
/// included angle εr, then the largest nose.
fn pick_rough<'a, 'b>(c: &'b [Turning<'a>]) -> Option<&'b Turning<'a>> {
    c.iter().max_by(|a, b| {
        (
            squares_shoulders(a),
            a.geometry.included_angle_deg,
            a.geometry.nose_radius,
        )
            .partial_cmp(&(
                squares_shoulders(b),
                b.geometry.included_angle_deg,
                b.geometry.nose_radius,
            ))
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// Best access for finishing: a tool that reaches square shoulders, then the smallest
/// included angle εr (reaches into undercuts and down steep flanks), then the largest nose
/// (better finish at the same feed).
fn pick_finish<'a, 'b>(c: &'b [Turning<'a>]) -> Option<&'b Turning<'a>> {
    c.iter().min_by(|a, b| {
        (
            !squares_shoulders(a),
            a.geometry.included_angle_deg,
            -a.geometry.nose_radius,
        )
            .partial_cmp(&(
                !squares_shoulders(b),
                b.geometry.included_angle_deg,
                -b.geometry.nose_radius,
            ))
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// The finishing tool the planner takes by itself (its library id), and the external tools
/// that turn no square shoulder, the most slender insert first.
pub(crate) fn finishing_tools(lib: &ToolLibrary) -> (Option<&str>, Vec<&str>) {
    let mut external = turning_tools(lib, false);
    let first = pick_finish(&external).map(|t| t.tool.id.as_str());
    external.retain(|t| !squares_shoulders(t));
    external.sort_by(|a, b| {
        a.geometry
            .included_angle_deg
            .total_cmp(&b.geometry.included_angle_deg)
    });
    let rest = external.iter().map(|t| t.tool.id.as_str());
    (first, rest.filter(|id| Some(*id) != first).collect())
}

/// Largest share of a tolerance zone the feed marks may take, crest to valley on the
/// diameter: the finishing feed is lowered on a cylinder where they would take more. The
/// rest is for size, tool wear and measuring. A planning choice, no standard.
const MARK_SHARE: f64 = 1.0 / 3.0;

/// Height (mm, on the radius) of the marks a nose of radius `nose` leaves at `feed`
/// mm/rev, from the valleys on the tool path to the crests: a circle set down once per
/// turn, `rε − √(rε² − (f/2)²)` ≈ `f²/(8·rε)`.
#[must_use]
pub fn feed_mark_height(feed: f64, nose: f64) -> f64 {
    let half = (feed / 2.0).min(nose);
    nose - (nose * nose - half * half).max(0.0).sqrt()
}

/// The feed (mm/rev) that leaves marks of `height` (the inverse of [`feed_mark_height`]).
fn feed_for_mark_height(height: f64, nose: f64) -> f64 {
    2.0 * (nose * nose - (nose - height.min(nose)).powi(2)).sqrt()
}

/// [`feed_mark_height`] of finishing with `kind`, by the tool the plan is expected to take
/// (for a bore the bar is only chosen once the hole is drilled, so one that enters the
/// finished `bore`); 0 without one.
fn finishing_mark_height(
    tools: &ToolLibrary,
    ov: &PlanOverrides,
    kind: OperationKind,
    bore: Option<f64>,
    feed: impl Fn(&Tool) -> f64,
) -> f64 {
    let mut able = turning_tools(tools, bore.is_some());
    able.retain(|t| bore.is_none_or(|d| t.min_bore <= d));
    let wanted = ov.for_kind(kind).and_then(|o| o.tool_id.as_deref());
    wanted
        .and_then(|id| able.iter().find(|e| e.tool.id == id))
        .or_else(|| pick_finish(&able))
        .map_or(0.0, |t| {
            feed_mark_height(feed(t.tool), t.geometry.nose_radius)
        })
}

/// A cylinder with a tolerance zone of its own, as finishing cuts it (#448).
struct FitCylinder {
    /// Radius of the tool path's valleys (mm).
    radius: f64,
    /// Ends (setup z, mm).
    z: (f64, f64),
    /// Highest feed marks allowed on the radius (mm).
    marks: f64,
}

/// Lowers the feed of the moves of a finishing `path` (real half-plane) along the
/// `cylinders`, so that the marks of the nose stay as low as the fit wants them.
fn slow_down_on_fits(path: &mut Toolpath, nose: f64, inside: bool, cylinders: &[FitCylinder]) {
    let mut from = path.start;
    for m in &mut path.moves {
        if let MoveKind::Feed { feed } = &mut m.kind {
            let along = (from.r - m.to.r).abs() < 1e-6 && (from.z - m.to.z).abs() > 1e-6;
            let cut = m.to.r.abs() + if inside { nose } else { -nose };
            let mid = 0.5 * (from.z + m.to.z);
            for c in cylinders {
                if along && (cut - c.radius).abs() < 2e-3 && mid <= c.z.0 && mid >= c.z.1 {
                    *feed =
                        feed.min(feed_for_mark_height(c.marks, nose).max(crate::load::MIN_FEED));
                }
            }
        }
        from = m.to;
    }
}

/// Mirrors an outline about the axis, keeping it counter-clockwise.
fn mirror_outline(k: &[Zr]) -> Vec<Zr> {
    k.iter().rev().map(|q| Zr::new(q.z, -q.r)).collect()
}

fn mirror_parts(parts: &[Vec<Zr>]) -> Vec<Vec<Zr>> {
    parts.iter().map(|p| mirror_outline(p)).collect()
}

/// Where the inside tool `tool` of cutting outline `k` may stand (planned mirrored) in
/// `material`, which holds both sides of the bore: its bar stays off the far side too.
fn bar_space(material: &MultiPolygon<f64>, k: &[Zr], tool: &Tool) -> ConfigSpace {
    ConfigSpace::with_bar(material, k, &tool.holder_parts(), tool.bar_half_height())
}

/// The least (mm) the front of a bar stays over the material its insert has yet to face.
const BAR_OVER_FLOOR: f64 = 0.1;

/// `true` when the bar of the inside tool `tool` (cutting outline `k`) runs into `standing`
/// on `path`, or a rapid does, deeper than the simulation lets pass; `k` and `path` are
/// planned mirrored.
fn bar_hits(tool: &Tool, k: &[Zr], path: &Toolpath, standing: &MultiPolygon<f64>) -> bool {
    let none = MultiPolygon(vec![]);
    let cut = crate::simulate::Cut {
        outline: mirror_outline(k),
        holder: mirror_parts(&tool.holder_parts()),
        bar: tool.bar_half_height(),
        path: mirror_path(path),
        centre: Vec::new(),
    };
    let (v, _) = crate::simulate::verify_with(standing, &none, &none, &none, &[cut]);
    v.holder_collision_depth > COLLISION_DEPTH || v.rapid_collision_depth > COLLISION_DEPTH
}

/// The passes along the bore of `path` (planned mirrored) in the order the bar of `tool` can
/// take them in `standing`: each as deep as the bar clears what still stands (the wide part
/// of a bar, or the sleeve that holds it, meets a step in the mouth not bored yet), and the
/// rest of it once the others have made room.
fn by_reach(tool: &Tool, k: &[Zr], path: &Toolpath, standing: &MultiPolygon<f64>) -> Toolpath {
    /// the least (mm) worth going in again for
    const WORTH: f64 = 0.2;
    // each pass runs in from the front at its own radius: `(radius, end, feed)`
    let mut passes: Vec<(f64, f64, f64)> = Vec::new();
    for (from, m) in path.segments() {
        if let MoveKind::Feed { feed } = m.kind {
            if (from.r - m.to.r).abs() < 1e-9 && m.to.z < from.z {
                passes.push((m.to.r, m.to.z, feed));
            }
        }
    }
    let z_start = path.start.z;
    let mut left = standing.clone();
    let mut done: Vec<Option<f64>> = vec![None; passes.len()];
    let mut out = Toolpath::new(path.start);
    let pass = |(r, _, feed): (f64, f64, f64), before: Option<f64>, end: f64| {
        let off = r + ops::RETRACT;
        let mut p;
        if let Some(z) = before {
            p = Toolpath::new(Zr::new(z_start, off));
            p.rapid(Zr::new(z + 2.0 * ops::RETRACT, off));
            p.feed(Zr::new(z + ops::RETRACT, r), feed);
        } else {
            p = Toolpath::new(Zr::new(z_start, r));
        }
        p.feed(Zr::new(end, r), feed);
        p.feed(Zr::new(end + ops::RETRACT, off), feed);
        p.rapid(Zr::new(z_start, off));
        p
    };
    loop {
        let mut further = false;
        for (at, &q) in done.iter_mut().zip(&passes) {
            let top = at.unwrap_or(z_start);
            if top <= q.1 + 1e-9 {
                continue;
            }
            let hits = |z: f64| bar_hits(tool, k, &pass(q, *at, z), &left);
            let mut end = q.1;
            if hits(end) {
                let mut clear = top;
                while clear - end > 0.05 {
                    let mid = 0.5 * (clear + end);
                    if hits(mid) {
                        end = mid;
                    } else {
                        clear = mid;
                    }
                }
                end = clear;
            }
            if top - end < WORTH.min(top - q.1) {
                continue;
            }
            let p = pass(q, *at, end);
            left = crate::simulate::remove(&left, &[(mirror_outline(k), mirror_path(&p))]);
            out.append(&p);
            *at = Some(end);
            further = true;
        }
        if !further {
            return out;
        }
    }
}

/// Splits a mirrored roughing `Toolpath` into individual cutting passes (each returning to
/// `z_start`) and keeps only those satisfying `keep`.
fn filter_rough_passes(
    path: &Toolpath,
    z_start: f64,
    mut keep: impl FnMut(&Toolpath) -> bool,
) -> Toolpath {
    let mut out = Toolpath::new(path.start);
    let mut pass_start = path.start;
    let mut pass_moves = Vec::new();
    let mut has_feed = false;
    let mut cur = path.start;
    for &m in &path.moves {
        pass_moves.push(m);
        if m.kind.cuts() {
            has_feed = true;
        } else if has_feed && m.to.z >= z_start - 1e-6 {
            let pass = Toolpath {
                start: pass_start,
                moves: std::mem::take(&mut pass_moves),
            };
            if keep(&pass) {
                if pass
                    .moves
                    .first()
                    .is_none_or(|first| first.kind.cuts() || first.to.z < z_start - 1e-6)
                {
                    out.rapid(pass.start);
                }
                out.moves.extend(pass.moves);
            }
            pass_start = m.to;
            has_feed = false;
        }
        cur = m.to;
    }
    if has_feed {
        let pass = Toolpath {
            start: pass_start,
            moves: pass_moves,
        };
        if keep(&pass) {
            if pass
                .moves
                .first()
                .is_none_or(|first| first.kind.cuts() || first.to.z < z_start - 1e-6)
            {
                out.rapid(pass.start);
            }
            out.moves.extend(pass.moves);
        }
    }
    if !out.moves.is_empty() {
        out.rapid(cur);
    }
    out
}

/// Trims a mirrored bore contour `chain` to only the contiguous cutting sub-chains whose
/// swept regions intersect `excess` (each segment checked at `> 1e-4` mm², padded by 1–2
/// adjacent points for lead-in/lead-out), keeping sub-chains whose total cut overlap
/// exceeds `min_subchain_area`. Returns `None` if no air-cutting-free moves remain.
#[allow(clippy::too_many_arguments)]
fn trim_bore_contour(
    cs: &ConfigSpace,
    chain: &[Zr],
    k_mirrored: &[Zr],
    part: &MultiPolygon<f64>,
    feed: f64,
    home: Zr,
    excess: &MultiPolygon<f64>,
    min_subchain_area: f64,
) -> Option<Toolpath> {
    if chain.len() < 2 {
        return None;
    }
    // Split long straight contour segments (<= 0.5 mm) so trimming stops right after an
    // edge break or step instead of running the full length of an already-finished cylinder.
    let mut dense = Vec::with_capacity(chain.len());
    for (idx, &q) in chain.iter().enumerate() {
        if let Some(&prev) = idx.checked_sub(1).and_then(|i| chain.get(i)) {
            let len = prev.distance(q);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let m = (len / 0.5).ceil().max(1.0) as usize;
            #[allow(clippy::cast_precision_loss)]
            dense.extend((1..m).map(|i| prev.lerp(q, i as f64 / m as f64)));
        }
        dense.push(q);
    }
    let k_real = mirror_outline(k_mirrored);
    let excess_box = excess.bounding_rect();
    let seg_cuts: Vec<bool> = dense
        .windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let s = crate::simulate::sweep(&k_real, Zr::new(a.z, -a.r), Zr::new(b.z, -b.r));
            if let (Some(sb), Some(eb)) = (s.bounding_rect(), excess_box) {
                if sb.max().x < eb.min().x
                    || eb.max().x < sb.min().x
                    || sb.max().y < eb.min().y
                    || eb.max().y < sb.min().y
                {
                    return false;
                }
            }
            s.intersection(excess).unsigned_area() > 1e-4
        })
        .collect();
    if !seg_cuts.iter().any(|&c| c) {
        return None;
    }
    const PAD: usize = 2;
    let n = dense.len();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < seg_cuts.len() {
        if !seg_cuts[i] {
            i += 1;
            continue;
        }
        let mut j = i;
        while j + 1 < seg_cuts.len() && seg_cuts[j + 1] {
            j += 1;
        }
        let s = i.saturating_sub(PAD);
        let e = (j + 1 + PAD).min(n - 1);
        match ranges.last_mut() {
            Some(prev) if s <= prev.1 => prev.1 = prev.1.max(e),
            _ => ranges.push((s, e)),
        }
        i = j + 1;
    }
    let can_rise = |q: Zr| {
        let safe_r = (q.r + CLEARANCE).min(home.r);
        cs.segment_is_free(q, Zr::new(q.z, safe_r))
            && cs.segment_is_free(Zr::new(q.z, safe_r), Zr::new(q.z, home.r))
    };
    let mut out = Toolpath::new(home);
    let mut any = false;
    for (s, e) in ranges {
        let mut s = s;
        if s > 0 && dense[s].z + CLEARANCE < 0.0 {
            let first = dense[s];
            let approach = Zr::new(first.z + CLEARANCE, first.r);
            let rapid1 = crate::simulate::sweep(
                &k_real,
                Zr::new(approach.z, -home.r),
                Zr::new(approach.z, -approach.r),
            );
            let rapid2 = crate::simulate::sweep(
                &k_real,
                Zr::new(approach.z, -approach.r),
                Zr::new(first.z, -first.r),
            );
            let axial_unsafe = !cs.segment_is_free(Zr::new(approach.z, home.r), approach)
                || !cs.segment_is_free(approach, first)
                || rapid1.intersection(excess).unsigned_area() > 1e-6
                || rapid1.intersection(part).unsigned_area() > 1e-6
                || rapid2.intersection(excess).unsigned_area() > 1e-6;
            if axial_unsafe {
                while s > 0 && !can_rise(dense[s]) {
                    s -= 1;
                }
            }
        }
        let sub = &dense[s..=e];
        let mut tp = ops::contour_pass(cs, sub, feed, home);
        let first = sub[0];
        if s > 0 && first.z + CLEARANCE < 0.0 && can_rise(first) {
            let approach = Zr::new(first.z + CLEARANCE, first.r);
            let rapid1 = crate::simulate::sweep(
                &k_real,
                Zr::new(approach.z, -home.r),
                Zr::new(approach.z, -approach.r),
            );
            let rapid2 = crate::simulate::sweep(
                &k_real,
                Zr::new(approach.z, -approach.r),
                Zr::new(first.z, -first.r),
            );
            let axial_unsafe = !cs.segment_is_free(Zr::new(approach.z, home.r), approach)
                || !cs.segment_is_free(approach, first)
                || rapid1.intersection(excess).unsigned_area() > 1e-6
                || rapid1.intersection(part).unsigned_area() > 1e-6
                || rapid2.intersection(excess).unsigned_area() > 1e-6;
            if axial_unsafe {
                let safe_r = (first.r + CLEARANCE).min(home.r);
                if let Some(pos) = tp
                    .moves
                    .iter()
                    .position(|m| m.kind.cuts() && m.to.distance(first) < 1e-9)
                {
                    let mut radial = Toolpath::new(home);
                    radial.rapid(Zr::new(first.z, home.r));
                    let entry = crate::simulate::sweep(
                        &k_real,
                        Zr::new(first.z, -home.r),
                        Zr::new(first.z, -safe_r),
                    );
                    if entry.intersection(excess).unsigned_area() > 1e-6 {
                        radial.feed(Zr::new(first.z, safe_r), feed);
                    } else {
                        radial.rapid(Zr::new(first.z, safe_r));
                    }
                    radial.feed(first, feed);
                    radial.moves.extend_from_slice(&tp.moves[pos + 1..]);
                    tp = radial;
                }
            }
        }
        let sub_swept = crate::simulate::swept(&k_real, &mirror_path(&tp)).0;
        if excess.intersection(&sub_swept).unsigned_area() <= min_subchain_area {
            continue;
        }
        if !any {
            out = tp;
            any = true;
        } else {
            out.append(&tp);
        }
    }
    any.then_some(out)
}

/// Smallest bore radius along the bore, without the point where it closes on the axis.
fn min_bore_radius(profile: &TurnProfile) -> Option<f64> {
    profile
        .inner
        .iter()
        .map(|p| p.r)
        .filter(|r| *r > 1e-6)
        .reduce(f64::min)
}

/// `true` when the bore is one plain diameter (a drilled hole needs no boring if the
/// drill has that diameter).
fn bore_is_plain(profile: &TurnProfile) -> bool {
    let walls: Vec<f64> = profile
        .inner
        .iter()
        .map(|p| p.r)
        .filter(|r| *r > 1e-6)
        .collect();
    walls.windows(2).all(|w| (w[0] - w[1]).abs() < MODEL_TOL)
}

/// `true` when the bore is a single cylindrical wall `r_bore`, optionally preceded by a
/// single front-face lead-in chamfer or ISO 13715 edge break at the bore mouth.
fn bore_is_plain_with_mouth_chamfer(profile: &TurnProfile, r_bore: f64) -> bool {
    let walls: Vec<Zr> = profile
        .inner
        .iter()
        .copied()
        .filter(|p| p.r > 1e-6)
        .collect();
    if walls.is_empty() {
        return false;
    }
    let body = if walls.len() >= 2
        && walls[0].z.abs() < MODEL_TOL
        && walls[0].r > r_bore + MODEL_TOL
        && (walls[1].r - r_bore).abs() < MODEL_TOL
        && walls[1].z.abs() <= (walls[0].r - r_bore) * 2.0 + 0.5
    {
        &walls[1..]
    } else {
        &walls[..]
    };
    !body.is_empty() && body.iter().all(|p| (p.r - r_bore).abs() < MODEL_TOL)
}

/// How closely sizes read from a model agree with what they stand for (mm): a mesh, or
/// an axis fitted to one, puts a 5 mm radius anywhere within a few µm of 5.
const MODEL_TOL: f64 = 1e-3;

/// How far a face groove's diameter may lie outside the range a face grooving tool is made
/// for (mm): a Ø30 groove read from a mesh measures 29.998, and the clearance its support has
/// in the groove is far larger. A planning choice, no source.
const SUPPORT_TOL: f64 = 0.01;

pub(crate) fn constant_speed(c: &CuttingData) -> Spindle {
    Spindle::ConstantSurfaceSpeed {
        vc: c.cutting_speed,
        max_rpm: c.max_rpm,
    }
}

/// Options for planning one lathe setup ([`plan_setup`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SetupPlanOptions {
    /// Omit parting off (used by second setups held by a bored jaw backstop).
    pub skip_parting: bool,
    /// Extra axial stock left behind `-length` when parting off on Op1 for Op2 facing (mm).
    pub back_face_allowance: f64,
    /// Carried in-process stock polygons in setup `(z, r)` coordinates for Op2.
    pub initial_stock: Option<Vec<Vec<Zr>>>,
    /// Cross-sectional stock form override (defaults to `req.stock.form`).
    pub stock_form: StockForm,
    /// Workholding physics override (`None` uses the chuck's workholding spec).
    pub workholding: Option<WorkholdingSpec>,
    /// Override chuck profile (e.g., Op2 soft jaws with axial backstop).
    pub custom_chuck: Option<Chuck>,
    /// Explicit jaw gripping radius (mm) when clamping a smaller Op1-turned step.
    pub grip_radius: Option<f64>,
    /// Edits of the planner's choices (operations left out, tools, cutting data).
    pub overrides: PlanOverrides,
    /// When no parting blade reaches the centre (or the drilled bore wall), plunge with
    /// the longest-reaching blade only as deep as it reaches and leave a web to be cut
    /// off by hand. The plan says so ([`Plan::partial_parting`], an incomplete finding).
    /// On by default; off keeps the refusal ("the part is not cut off").
    pub partial_parting: bool,
    /// In the first of two setups: the `z` (this setup's frame) behind which the next
    /// setup, flipped end for end, turns the outside. Back turning leaves the material
    /// right-hand tools could not reach that lies wholly behind it to that setup, and
    /// says so ([`crate::back::apply`]). `None` for a single or the last setup.
    pub next_setup_from: Option<f64>,
    /// Hold work that is too slender for the chuck alone ([`slenderness_findings`]) in a
    /// tailstock centre as well. This drills a centre hole into its front face, which
    /// stays there, so it is off unless asked for. On a machine whose tailstock is known,
    /// also where it stands.
    pub tailstock: TailstockUse,
    /// [`Self::initial_stock`] is a finished part that is changed in places (#411): outside
    /// turning keeps only what cuts it, and leaves its other surfaces alone.
    pub rework: bool,
    /// The id of a second outside tool that takes what the finishing tool cannot reach, such
    /// as the wall of a neck that faces the chuck (#703). The planner tries the neutral
    /// tools itself; `None` leaves that material.
    pub second_finisher: Option<String>,
}

impl Default for SetupPlanOptions {
    fn default() -> Self {
        Self {
            skip_parting: false,
            back_face_allowance: 0.0,
            initial_stock: None,
            stock_form: StockForm::default(),
            workholding: None,
            custom_chuck: None,
            grip_radius: None,
            overrides: PlanOverrides::default(),
            partial_parting: true,
            next_setup_from: None,
            tailstock: TailstockUse::Off,
            rework: false,
            second_finisher: None,
        }
    }
}

/// The id of the tool an override of `kind` asks for, when the library has it and
/// `accept` takes it; otherwise an incomplete finding says why the planner's choice is
/// kept.
fn valid_tool_id<'a>(
    ov: &'a PlanOverrides,
    kind: OperationKind,
    lib: &ToolLibrary,
    what: &str,
    accept: impl Fn(&Tool) -> bool,
    warnings: &mut Vec<Finding>,
) -> Option<&'a str> {
    let o = ov.for_kind(kind).filter(|o| o.enabled)?;
    let id = o.tool_id.as_deref()?;
    match lib.tools.iter().find(|t| t.id == id) {
        None => warnings.push(Finding::incomplete(format!(
            "{}: tool {id} is not in the library; the planner's choice is kept",
            kind.label()
        ))),
        Some(t) if !accept(t) => warnings.push(Finding::incomplete(format!(
            "{}: tool {id} cannot be used, it is not {what}; the planner's choice is kept",
            kind.label()
        ))),
        Some(_) => return Some(id),
    }
    None
}

/// Plans the turning of a part on a single bar setup.
///
/// # Errors
///
/// [`PlanError`] when no tool in the library can rough or finish the outside.
pub fn plan(req: &PlanRequest<'_>) -> Result<Plan, PlanError> {
    plan_setup(req, &SetupPlanOptions::default())
}

/// Plans one turning setup (first setup, tube/hex stock, or carried second setup).
///
/// # Errors
///
/// [`PlanError`] when no tool in the library can rough or finish the outside.
pub fn plan_setup(req: &PlanRequest<'_>, setup_opts: &SetupPlanOptions) -> Result<Plan, PlanError> {
    // Ra is a positive quantity (ISO 21920-2); NaN or 0 would drop the finishing feed to
    // its floor without a word (#296)
    let ra = req.quality.roughness_ra_um;
    if !(ra.is_finite() && ra > 0.0) {
        return Err(PlanError::Setting(format!(
            "the roughness target Ra is {ra} µm: it must be a positive roughness in µm"
        )));
    }
    // A bar the machine cannot swing or the chuck cannot grip is refused before
    // planning: the plan would be refused for it anyway, and a bar of a typo's size
    // (Ø2200 for Ø22.00) takes the planner minutes of passes (#295).
    let refused = bar_findings(req.stock, req.machine);
    if !refused.is_empty() {
        return Err(PlanError::Setting(
            refused
                .iter()
                .map(|f| f.message.clone())
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    let first = clear_of_the_jaws(plan_at(req, setup_opts)?, req, setup_opts);
    Ok(without_what_cannot_be(first, req, setup_opts))
}

/// Operations a part can do without, tried alone or together from the least to the most that
/// is then missing. A bore is not among them: a part whose wall is too thin to turn is no use
/// solid. A planning choice, no standard.
const DISPENSABLE: [&[OperationKind]; 6] = [
    &[OperationKind::RestBoring],
    &[OperationKind::Threading],
    &[OperationKind::BackTurning],
    &[OperationKind::FaceGrooving],
    &[OperationKind::Grooving],
    &[OperationKind::Grooving, OperationKind::Threading],
];

/// `first`, or where it may not be released, the plan without the one kind of operation that
/// is the reason, where there is one: everything else is still made, and a finding names what
/// is not and why (#680).
fn without_what_cannot_be(
    first: Plan,
    req: &PlanRequest<'_>,
    setup_opts: &SetupPlanOptions,
) -> Plan {
    let Some(why) = first.warnings.iter().find(|w| w.is_critical()) else {
        return first;
    };
    for kinds in DISPENSABLE {
        let planned = |k: &OperationKind| first.operations.iter().any(|o| o.kind == *k);
        if !kinds.iter().any(planned) || (kinds.len() == 2 && !kinds.iter().all(planned)) {
            continue;
        }
        let mut opts = setup_opts.clone();
        opts.overrides
            .operations
            .retain(|o| !kinds.contains(&o.kind));
        (opts.overrides.operations).extend(kinds.iter().map(|&kind| OperationOverride {
            kind,
            enabled: false,
            ..OperationOverride::default()
        }));
        let Ok(plan) = plan_at(req, &opts) else {
            continue;
        };
        let mut plan = clear_of_the_jaws(plan, req, &opts);
        if plan.warnings.iter().any(Finding::is_critical) {
            continue;
        }
        let names: Vec<&str> = (kinds.iter().filter(|k| planned(k)))
            .map(|k| k.label())
            .collect();
        let names = names.join(", ");
        // the finding below says it, with the reason
        plan.warnings
            .retain(|w| w.severity != Severity::Info || !w.message.ends_with(" left out"));
        let why = &why.message;
        plan.warnings.insert(
            0,
            Finding::incomplete(format!(
                "not made: {names}. With it the program would not be safe: {why}. Everything \
                 else is planned; make this by hand, or give the job another tool for it"
            )),
        );
        return plan;
    }
    first
}

/// [`plan_setup`] with the bar standing out of the chuck as the stock says.
fn plan_at(req: &PlanRequest<'_>, setup_opts: &SetupPlanOptions) -> Result<Plan, PlanError> {
    let first = plan_between(req, setup_opts)?;
    let mut plan = crate::neck::or_neutral(first, req, setup_opts, |o| plan_between(req, o));
    crate::centre::stand(&mut plan, req, setup_opts.tailstock);
    Ok(plan)
}

/// Space (mm) between the finished front face and an inside threading insert that moves
/// across it. Planning choice, no standard.
const THREAD_ENTRY: f64 = 0.5;

/// Farthest (mm) the bar is pulled out more than the part and its parting need.
/// Planning choice, no standard.
const MAX_PULL_OUT: u32 = 40;
/// Space (mm) aimed at between the jaws and the tool that hit them: their shape is assumed
/// on most chucks. Planning choice, no standard.
const PAST_JAWS: f64 = 1.0;

/// `first`, or where a tool beside the cutting one would hit the jaws, the plan with the
/// bar as much further out as that tool needs, unless something else is then wrong (#686).
/// In a second setup the part itself is clamped and stays where it is.
fn clear_of_the_jaws(first: Plan, req: &PlanRequest<'_>, setup_opts: &SetupPlanOptions) -> Plan {
    // as `neighbour_findings` words it
    let hits = |f: &[Finding]| {
        f.iter()
            .any(|f| f.is_critical() && f.message.contains("hits the chuck jaws"))
    };
    let held_part = setup_opts.initial_stock.is_some() || setup_opts.custom_chuck.is_some();
    if held_part || setup_opts.rework || !hits(&first.warnings) {
        return first;
    }
    let stations = crate::stations::plan_stations(&first.operations, req.tools, req.machine);
    let hit_with = |out: f64| {
        let mut wp = first.workpiece.clone();
        wp.chuck_face -= out;
        wp.place_chuck_at(&req.machine.chuck, wp.stock_radius);
        hits(&crate::neighbours::neighbour_findings(
            &first.operations,
            req.tools,
            req.machine,
            &wp,
            &stations,
        ))
    };
    let Some(out) = (1..=MAX_PULL_OUT)
        .map(f64::from)
        .find(|out| !hit_with(*out))
    else {
        return first;
    };
    let out = out + PAST_JAWS;
    let mut stock = req.stock.clone();
    stock.chuck_face_z -= out;
    stock.length += out;
    let further = PlanRequest {
        stock: &stock,
        ..*req
    };
    let critical = |p: &Plan| p.warnings.iter().filter(|w| w.is_critical()).count();
    match plan_at(&further, setup_opts) {
        Ok(mut p) if !hits(&p.warnings) && critical(&p) < critical(&first) => {
            let wp = &p.workpiece;
            p.warnings.push(Finding::info(format!(
                "the bar stands {:.1} mm out of the jaws, {out:.0} mm more than the part \
                 needs, so that a tool beside the cutting one does not hit them; saw the bar \
                 {:.1} mm long, not {:.1}",
                wp.stock_front - wp.chuck_face,
                wp.bar_length(),
                req.stock.length
            )));
            p
        }
        _ => first,
    }
}

/// [`plan_setup`] in the chuck, or between it and the tailstock centre when the work needs
/// it and [`SetupPlanOptions::tailstock`] allows it.
fn plan_between(req: &PlanRequest<'_>, setup_opts: &SetupPlanOptions) -> Result<Plan, PlanError> {
    let free = plan_held(req, setup_opts, Hold::default())?;
    if !setup_opts.tailstock.wanted() || !free.warnings.iter().any(asks_for_support) {
        return Ok(lighter_in_the_chuck(free, req, setup_opts));
    }
    let hold_in = |centre: CentreUse<'_>, light: Option<LightCuts>| {
        let hold = Hold {
            centre: Some(centre),
            light,
            sections: false,
        };
        plan_held(req, setup_opts, hold)
            .map_err(|e| e.to_string())
            .and_then(|p| crate::centre::hold(p, req, setup_opts.tailstock))
    };
    let held = crate::centre::fitting_drills(req).and_then(|drills| {
        // what stops the largest hole is said: a place of the tailstock it names is one that
        // the next plan, which tries that hole first, can use
        let mut why = None;
        for drill in drills {
            let mut held = Err(String::new());
            // the roughing tool may be too broad beside the centre where the slimmer
            // finishing tool is not
            for slim_roughing in [false, true] {
                let centre = CentreUse {
                    drill,
                    slim_roughing,
                };
                held = hold_in(centre, None);
                if let Ok(p) = held {
                    // the face is turned before the centre stands in it
                    return Ok(with_lighter_cuts(p, |c| hold_in(centre, Some(c)).ok()));
                }
            }
            why = why.or(held.err());
        }
        Err(why.unwrap_or_default())
    });
    match held {
        Ok(p) => Ok(p),
        Err(why) => {
            let mut p = lighter_in_the_chuck(free, req, setup_opts);
            let text = format!("tailstock centre: {why}; the part is planned in the chuck only");
            // nothing is missing when it can be made without
            p.warnings.push(if p.warnings.iter().any(asks_for_support) {
                Finding::incomplete(text)
            } else {
                Finding::info(text)
            });
            Ok(p)
        }
    }
}

/// [`with_lighter_cuts`] of `free`, planned in the chuck only: over the whole length at once
/// unless it reaches too far out for its diameter ([`crate::slender::MAX_LENGTH_RATIO`]),
/// and else in sections ([`crate::sections`]) unless the bar does so too.
fn lighter_in_the_chuck(free: Plan, req: &PlanRequest<'_>, setup_opts: &SetupPlanOptions) -> Plan {
    let again = |light: LightCuts, sections: bool| {
        let hold = Hold {
            centre: None,
            light: Some(light),
            sections,
        };
        plan_held(req, setup_opts, hold).ok()
    };
    let out_of_chuck = free.workpiece.stock_front - free.workpiece.chuck_face;
    let too_long = out_of_chuck > crate::slender::MAX_LENGTH_RATIO * 2.0 * req.profile.max_radius;
    let whole = if too_long {
        free
    } else {
        with_lighter_cuts(free, |light| again(light, false))
    };
    if setup_opts.rework || setup_opts.initial_stock.is_some() {
        return whole;
    }
    let thinnest_bar = out_of_chuck / crate::slender::MAX_LENGTH_RATIO;
    if thinnest_bar <= req.stock.diameter + 1e-9 {
        return with_lighter_cuts(whole, |light| again(light, true));
    }
    let mut whole = whole;
    let bends = whole
        .warnings
        .iter()
        .any(|f| f.is_critical() && f.message.starts_with(SLENDER));
    let thicker = StockSpec {
        diameter: thinnest_bar.ceil(),
        ..req.stock.clone()
    };
    if bends && bar_findings(&thicker, req.machine).is_empty() {
        whole.warnings.push(Finding::info(format!(
            "thin part: from a bar of Ø{:.0} or more it can be turned in short sections, each \
             finished while the bar behind it is still thick",
            thicker.diameter
        )));
    }
    whole
}

/// `first`, or where a cut bends its part too far, the first plan with lighter cuts on the
/// outside ([`crate::slender`], made by `again`) that does not (#556). The same for a thin
/// wall under a finishing cut, then in the bore too (#590), for the wall over a bore from an
/// earlier setup under a roughing pass (#690), and where the part would slip or tip in the jaws even without safety factors ([`workholding_findings`], #672).
fn with_lighter_cuts(first: Plan, again: impl Fn(LightCuts) -> Option<Plan>) -> Plan {
    let wall = |f: &Finding| f.message.starts_with("wall ") && f.message.contains("too thin: ");
    let rough = |f: &Finding| f.message.contains("too thin: the rough turning");
    let slips = |p: &Plan| {
        (p.warnings.iter())
            .any(|f| f.is_critical() && f.message.starts_with("workholding: the part slips"))
    };
    let bends = |p: &Plan| {
        slips(p)
            || (p.warnings.iter())
                .any(|f| f.is_critical() && (f.message.starts_with(SLENDER) || wall(f)))
    };
    let critical = |p: &Plan| p.warnings.iter().filter(|w| w.is_critical()).count();
    if !bends(&first) {
        return first;
    }
    let in_bore = (first.warnings.iter()).any(|f| f.is_critical() && wall(f) && !rough(f));
    for cuts in crate::slender::LIGHTER {
        let cuts = LightCuts { in_bore, ..cuts };
        let Some(mut light) = again(cuts) else {
            continue;
        };
        if !bends(&light) && critical(&light) < critical(&first) {
            let said = if slips(&first) {
                format!(
                    "workholding: the outside is turned with lighter cuts, roughing at most {} mm \
                     deep at {} mm/rev and finishing {} mm at {} mm/rev, so that the jaws hold \
                     the part ({:.0} s longer)",
                    cuts.rough.0,
                    cuts.rough.1,
                    cuts.finish.0,
                    cuts.finish.1,
                    (light.cycle_time_s - first.cycle_time_s).max(0.0)
                )
            } else if in_bore {
                format!(
                    "thin wall: lighter cuts, roughing the outside at most {} mm deep at {} \
                     mm/rev and finishing both sides of the wall {} mm at {} mm/rev, so that it \
                     does not bend; whether it sings (chatters) is not checked",
                    cuts.rough.0, cuts.rough.1, cuts.finish.0, cuts.finish.1
                )
            } else {
                format!(
                    "thin part: the outside is turned with lighter cuts, roughing at most {} mm \
                     deep at {} mm/rev and finishing {} mm at {} mm/rev, so that it does not \
                     bend away from the tool",
                    cuts.rough.0, cuts.rough.1, cuts.finish.0, cuts.finish.1
                )
            };
            // singing (chatter) is not worked out, and a wall sings sooner than a pin
            light.warnings.push(if in_bore {
                Finding::quality(said)
            } else {
                Finding::info(said)
            });
            return light;
        }
    }
    first
}

/// What a plan does for thin work.
#[derive(Clone, Copy, Default)]
struct Hold<'a> {
    /// Holds it in a tailstock centre as well.
    centre: Option<CentreUse<'a>>,
    /// Cuts its outside no heavier than this.
    light: Option<LightCuts>,
    /// Finishes its outside section by section from the front ([`crate::sections`]).
    sections: bool,
}

/// How a plan makes room for a tailstock centre.
#[derive(Clone, Copy)]
struct CentreUse<'a> {
    /// The centre drill that makes the hole for it.
    drill: &'a Tool,
    /// Roughs with the finishing tool.
    slim_roughing: bool,
}

/// Whether a finding of [`slenderness_findings`] says the chuck alone does not do.
fn asks_for_support(f: &Finding) -> bool {
    f.severity != crate::Severity::Info
        && (f.message.starts_with(SLENDER) || f.message.contains(FIT_BENDS))
}

/// How [`slenderness_findings`]' findings begin.
pub(crate) const SLENDER: &str = "slender part: ";

/// What its findings on a [`FitZone`] say.
const FIT_BENDS: &str = "can bend";

/// [`plan_setup`] with the work held and cut as `hold` says.
fn plan_held(
    req: &PlanRequest<'_>,
    setup_opts: &SetupPlanOptions,
    hold: Hold<'_>,
) -> Result<Plan, PlanError> {
    let (first, relief) = plan_setup_with_relief(req, setup_opts, 0.0, hold)?;
    // Back turning stopped by the bar left for the chuck (#199): turn that bar down to
    // the part's back radius over a longer stretch, where the bar in front of the jaws
    // allows, and plan again.
    let Some(relief) = relief else {
        return Ok(first);
    };
    let wp = &first.workpiece;
    let room = wp.remnant_start() - (wp.chuck_face + MIN_BAR_BEFORE_JAWS);
    let relief = relief.min(room);
    if relief < MIN_RELIEF {
        return Ok(first);
    }
    let (mut second, _) = plan_setup_with_relief(req, setup_opts, relief, hold)?;
    let critical = |p: &Plan| p.warnings.iter().filter(|w| w.is_critical()).count();
    if second.verification.leftover_area + 1e-6 >= first.verification.leftover_area
        || critical(&second) > critical(&first)
    {
        return Ok(first);
    }
    if let Some(op) = second
        .operations
        .iter_mut()
        .find(|o| o.kind == OperationKind::BackTurning)
    {
        op.reason = format!(
            "{}; the bar behind the parting groove is turned down to Ø{:.2} over {:.2} mm \
             more, so the holder clears the bar left for the chuck",
            op.reason,
            2.0 * second.workpiece.back_radius,
            relief
        );
    }
    Ok(second)
}

/// Full bar (mm) kept in front of the chuck jaws when the back-turning relief
/// ([`Workpiece::back_relief`]) lengthens the turned-down stretch behind the part: the
/// parting clearance stock sizing leaves (`StockOptions::parting_clearance`, 2 mm). A
/// planning choice, no standard.
const MIN_BAR_BEFORE_JAWS: f64 = 2.0;
/// How far (mm) in front of the finished face turning starts when a tailstock centre
/// stands in it, instead of [`CLEARANCE`]. Regression value, no outside reference.
const GAP_BESIDE_CENTRE: f64 = 0.5;
/// Smallest back-turning relief (mm) worth a second planning run.
const MIN_RELIEF: f64 = 0.1;

/// [`plan_setup`] with `relief` as the workpiece's [`Workpiece::back_relief`]; also
/// returns the relief back turning asks for ([`crate::back::apply`]).
#[allow(clippy::too_many_lines)] // one linear recipe reads best in one place
fn plan_setup_with_relief(
    req: &PlanRequest<'_>,
    setup_opts: &SetupPlanOptions,
    relief: f64,
    hold: Hold<'_>,
) -> Result<(Plan, Option<f64>), PlanError> {
    let centre = hold.centre;
    let mut warnings = Vec::new();
    let stock_form = if matches!(setup_opts.stock_form, StockForm::RoundBar) {
        req.stock.form
    } else {
        setup_opts.stock_form
    };
    if stock_form.is_interrupted() {
        warnings.push(Finding::quality(
            "hexagonal bar starts with interrupted OD cuts until the corners are turned round",
        ));
    }
    let data = |class, tool: &Tool, diameter: f64| {
        let c = recommend(&CuttingRequest {
            class,
            material: req.material,
            tool,
            machine: req.machine,
            quality: req.quality,
            diameter,
        });
        match hold.light {
            Some(light) => light.cap(class, tool, req.material, c),
            None => c,
        }
    };

    // overrides: what they say about themselves, the cutting data they change
    let ov = &setup_opts.overrides;
    let mut seen_kinds = Vec::new();
    for o in &ov.operations {
        if !seen_kinds.contains(&o.kind) {
            seen_kinds.push(o.kind);
            warnings.extend(o.input_findings());
        }
    }
    let disabled = |kind: OperationKind| ov.for_kind(kind).is_some_and(|o| !o.enabled);
    type Applied = (OperationKind, f64, CuttingData, Option<f64>);
    let applied: std::cell::RefCell<Vec<Applied>> = std::cell::RefCell::new(Vec::new());
    // `record` false evaluates a candidate without reporting its numbers
    let data_over = |kind: OperationKind, tool: &Tool, diameter: f64, record: bool| {
        let base = data(kind.class(), tool, diameter);
        match ov.for_kind(kind) {
            Some(o) if o.enabled && o.changes_data() => {
                let nose = tool.geometry().ok().map(|g| g.nose_radius);
                let mut c = o.apply(base, nose);
                // `apply` scales the power with the asked cutting speed; the spindle turns
                // no faster than its limit
                let real = |vc: f64| {
                    std::f64::consts::PI * diameter * req.machine.rpm_for(vc, diameter)
                        / (1000.0 * vc)
                };
                c.power_kw *= real(c.cutting_speed) / real(base.cutting_speed);
                if record {
                    applied.borrow_mut().push((kind, diameter, c, nose));
                }
                c
            }
            _ => base,
        }
    };
    let data_for =
        |kind: OperationKind, tool: &Tool, diameter: f64| data_over(kind, tool, diameter, true);
    let thread_tool = valid_tool_id(
        ov,
        OperationKind::Threading,
        req.tools,
        "a threading tool",
        |t| matches!(t.kind, ToolKind::Threading { .. }),
        &mut warnings,
    );
    let groove_tool = valid_tool_id(
        ov,
        OperationKind::Grooving,
        req.tools,
        "a grooving or parting blade",
        |t| matches!(t.kind, ToolKind::Grooving { .. } | ToolKind::Parting { .. }),
        &mut warnings,
    );
    let parting_tool = valid_tool_id(
        ov,
        OperationKind::PartingOff,
        req.tools,
        "a parting tool",
        |t| matches!(t.kind, ToolKind::Parting { .. }),
        &mut warnings,
    );

    // parting tool first: its width sets where the bar is cut (unless skipped in Op2)
    let effective_inner_r = (stock_form.inner_diameter() * 0.5).max(req.stock.inner_radius());
    let wall_to_part = (req.stock.radius() - effective_inner_r).max(0.0);
    // the narrowest blade reaching `wall` deep into the bar
    let pick_parting = |wall: f64| {
        req.tools
            .tools
            .iter()
            .filter_map(|t| match t.kind {
                ToolKind::Parting {
                    width, max_depth, ..
                } => Some((t, width, max_depth)),
                _ => None,
            })
            .filter(|(_, _, depth)| *depth >= wall)
            .min_by(|a, b| a.1.total_cmp(&b.1))
    };
    // no blade reaches: the longest-reaching one (of equal reach the narrowest), to cut
    // as deep as it can and leave a web
    let pick_longest = || {
        req.tools
            .tools
            .iter()
            .filter_map(|t| match t.kind {
                ToolKind::Parting {
                    width, max_depth, ..
                } => Some((t, width, max_depth)),
                _ => None,
            })
            .max_by(|a, b| a.2.total_cmp(&b.2).then(b.1.total_cmp(&a.1)))
    };
    let mut parting = if setup_opts.skip_parting {
        None
    } else {
        pick_parting(wall_to_part).or_else(|| {
            if setup_opts.partial_parting {
                pick_longest()
            } else {
                None
            }
        })
    };
    // an override of the parting tool is applied on top of the planner's choice
    if let Some((t, width, depth)) = parting_tool.and_then(|id| {
        req.tools
            .tools
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| match t.kind {
                ToolKind::Parting {
                    width, max_depth, ..
                } => Some((t, width, max_depth)),
                _ => None,
            })
    }) {
        if !setup_opts.skip_parting {
            // the planner's own choice is partial too: no blade reaches fully, so a
            // short override changes nothing about what is left
            let planner_partial = parting.is_some_and(|p| p.2 < wall_to_part);
            if depth < wall_to_part && setup_opts.partial_parting && planner_partial {
                parting = Some((t, width, depth));
            } else if depth < wall_to_part {
                warnings.push(Finding::incomplete(format!(
                    "Parting off: tool {} reaches {depth:.1} mm, the bar needs \
                     {wall_to_part:.1} mm; the planner's choice is kept",
                    t.id
                )));
            } else {
                parting = Some((t, width, depth));
            }
        }
    }
    let parting_width = if setup_opts.skip_parting {
        0.0
    } else {
        parting.map_or(3.0, |p| p.1)
    };
    // threads: where they go; their crest is turned to the major diameter's upper limit
    // d + es (ISO 965-1), not to the modelled diameter
    let mut placed = Vec::new();
    for t in req.threads {
        match threading::place(t, req.features) {
            Ok(p) => {
                // a cylinder carries one thread (ISO 965-1 / ISO 261: one designation per
                // threaded feature): a repeat is dropped, another designation on the
                // same cylinder replaces the earlier one, as a fit given twice does (#301)
                let same_cylinder = |(o, q): &(ThreadRequest, threading::Placement)| {
                    o.thread.internal == t.thread.internal
                        && (q.model_radius - p.model_radius).abs() < 1e-3
                        && (q.front - p.front).abs() < 1e-3
                        && (q.back - p.back).abs() < 1e-3
                };
                if let Some(i) = placed.iter().position(same_cylinder) {
                    let old = placed[i].0.thread;
                    if old == t.thread {
                        warnings.push(Finding::info(format!(
                            "{}: asked twice for the same cylinder; cut once",
                            t.thread
                        )));
                    } else {
                        warnings.push(Finding::info(format!(
                            "{} replaces {old} on the Ø{:.3} cylinder: a cylinder carries one \
                             thread",
                            t.thread,
                            2.0 * p.model_radius
                        )));
                    }
                    placed[i] = (*t, p);
                } else {
                    placed.push((*t, p));
                }
            }
            Err(e) => warnings.push(Finding::incomplete(e)),
        }
    }
    // the only setup from the bar (no second one follows, none came before): a blind bore
    // that opens at the back is never made (#436)
    if setup_opts.initial_stock.is_none() && setup_opts.next_setup_from.is_none() {
        if let (Some(bottom), Some(mouth)) = (
            req.profile.back_inner.first(),
            req.profile.back_inner.last(),
        ) {
            warnings.push(Finding::incomplete(format!(
                "the Ø{:.3} bore that opens at the back (z {:.2}…{:.2}) is not machined: it \
                 faces the chuck; plan two setups to make it from the other end",
                mouth.diameter(),
                mouth.z,
                bottom.z
            )));
        }
    }
    let mut profile = req.profile.clone();
    // every other tool is kept out of the recesses in the front face as if they were
    // solid; the face grooving tool cuts them (7b)
    let face_recesses = std::mem::take(&mut profile.face_recesses);
    let centre_hole = centre.and_then(|c| match c.drill.kind {
        ToolKind::CentreDrill { hole, .. } => Some(hole),
        _ => None,
    });
    if let Some(hole) = centre_hole {
        // the part is made with the hole in its front face, whatever the model says
        profile.inner = hole.wall();
    }
    // the cylinder a thread is cut on is turned to its crest, the middle of its tolerance
    // (ISO 965-1): outside the major diameter, below the model's; inside the minor diameter,
    // which the thread's crests are, however the model draws the bore
    for (t, p) in &placed {
        let crest = t.thread.cut_diameters().0 / 2.0;
        let side = if t.thread.internal {
            &mut profile.inner
        } else {
            &mut profile.outer
        };
        for q in side.iter_mut() {
            let on_cylinder = q.z <= p.front + 1e-3 && q.z >= p.back - 1e-3;
            if on_cylinder
                && (q.r - p.model_radius).abs() < 1e-3
                && (t.thread.internal || crest < q.r)
            {
                q.r = crest;
            }
        }
        // behind an undercut a blind bore goes on at the model's diameter into the drill's
        // cone: one drill makes both, so the cone starts at the crest too (#681)
        if let (true, Some((_, end))) = (t.thread.internal, p.undercut) {
            let cone = (1..side.len()).find(|&i| {
                let narrows = side.get(i + 1).is_some_and(|n| n.r < side[i].r - 1e-3);
                (side[i].z - end).abs() < 1e-3
                    && (side[i].r - p.model_radius).abs() < 1e-3
                    && side[i - 1].r > side[i].r
                    && narrows
            });
            if let Some(i) = cone {
                side[i].r = crest;
            }
        }
    }
    // toleranced cylinders are machined to the middle of their zone (ISO 286 class or
    // explicit limits), so that the feed marks stand centred in it, from their valleys
    // on the path to their crests, which a gauge touches (#448)
    let marks = |hole: bool, diameter: f64| {
        let kind = if hole {
            OperationKind::FinishBoring
        } else {
            OperationKind::FinishTurning
        };
        finishing_mark_height(req.tools, ov, kind, hole.then_some(diameter), |t| {
            let d = if hole {
                diameter
            } else {
                2.0 * req.profile.max_radius
            };
            data_over(kind, t, d, false).feed_per_rev
        })
    };
    let (mut outer_fits, mut inner_fits) = (Vec::new(), Vec::new());
    let (mut outer_marks, mut inner_marks) = (Vec::new(), Vec::new());
    let mut outer_zones: Vec<FitZone> = Vec::new();
    for fit in req.fits {
        let (Some((lo, hi)), Some(target)) = (fit.limits(), fit.target()) else {
            continue;
        };
        let cylinders = fit.cylinders(req.features);
        if cylinders.is_empty() {
            warnings.push(Finding::quality(format!(
                "{fit}: no Ø{:.3} cylinder {}(the model's nominal diameter must be within \
                 {} mm)",
                fit.diameter(),
                match fit.side() {
                    Some(Side::Inner) => "inside ",
                    Some(Side::Outer) => "outside ",
                    None => "",
                },
                crate::fit::MATCH
            )));
            continue;
        }
        let (mut moved_outer, mut moved_inner) = (false, false);
        // the diameter's shift is the marks' height on the radius: half their height on
        // the diameter
        let highest = 0.5 * MARK_SHARE * (hi - lo);
        let shift = |hole: bool| marks(hole, target).min(highest);
        let (wider, below) = (shift(true), shift(false));
        for f in &cylinders {
            let hole = f.side == Side::Inner;
            let threaded = placed.iter().any(|(t, p)| {
                t.thread.internal == hole
                    && (f.d_front / 2.0 - p.model_radius).abs() < 1e-3
                    && f.z_front <= p.front + 1e-3
                    && f.z_back >= p.back - 1e-3
            });
            if threaded {
                warnings.push(Finding::quality(format!(
                    "{fit}: the cylinder at z {:.2} carries a thread, which sets its diameter",
                    f.z_front
                )));
                continue;
            }
            let side = if hole {
                &mut profile.inner
            } else {
                &mut profile.outer
            };
            let model_r = f.d_front / 2.0;
            for q in side.iter_mut() {
                let on = q.z <= f.z_front + 1e-3 && q.z >= f.z_back - 1e-3;
                if on && (q.r - model_r).abs() < 1e-3 {
                    q.r = if hole {
                        (target + wider) / 2.0
                    } else {
                        (target - below) / 2.0
                    };
                }
            }
            let zone = |radius: f64| FitCylinder {
                radius,
                z: (f.z_front, f.z_back),
                marks: highest,
            };
            if hole {
                moved_inner = true;
                inner_marks.push(zone((target + wider) / 2.0));
            } else {
                moved_outer = true;
                outer_marks.push(zone((target - below) / 2.0));
                outer_zones.push(FitZone {
                    name: fit.to_string(),
                    z_front: f.z_front,
                    z_back: f.z_back,
                    width: hi - lo,
                });
            }
        }
        if !(moved_outer || moved_inner) {
            continue;
        }
        match (fit.it_grade(), &fit.class) {
            (Some(g), Some(_)) if g < crate::fit::FINISH_TURNING_IT => {
                warnings.push(Finding::quality(format!(
                    "{fit}: IT{g} is finer than finish turning holds (IT{} at best); \
                     plan a fine finishing or grinding step",
                    crate::fit::FINISH_TURNING_IT
                )));
            }
            (Some(g), None) if g < crate::fit::FINISH_TURNING_IT => {
                warnings.push(Finding::quality(format!(
                    "{fit}: a {:.4} mm zone is {} at Ø{}, finer than finish turning holds \
                     (IT{} at best); plan a fine finishing or grinding step",
                    hi - lo,
                    if g == 0 {
                        "below IT1".to_string()
                    } else {
                        format!("IT{g}")
                    },
                    fit.diameter(),
                    crate::fit::FINISH_TURNING_IT
                )));
            }
            (Some(g), _) if g == crate::fit::FINISH_TURNING_IT => {
                warnings.push(Finding::quality(format!(
                    "{fit}: finish turning holds IT{g} only under the best conditions; make a \
                     test cut, measure it and correct the tool wear"
                )));
            }
            _ => {}
        }
        let source = if fit.class.is_some() {
            "ISO 286"
        } else {
            "drawing limits"
        };
        let note = |d: f64| format!("{fit} ({lo:+.3}/{hi:+.3}, {source}) to Ø{d:.4}");
        if moved_inner {
            inner_fits.push(note(target + wider));
        }
        if moved_outer {
            outer_fits.push(note(target - below));
        }
    }
    let with_fits = |reason: String, fits: &[String]| {
        if fits.is_empty() {
            reason
        } else {
            format!("{reason}; {}", fits.join(", "))
        }
    };
    // the bore as it is made, with threads and fits at their own size, not as the model
    // draws it: a drill or bar chosen for a wider bore would stop at its mouth. The hole
    // for the tailstock centre is not a bore.
    let bore = if centre_hole.is_some() {
        req.profile
    } else {
        &profile
    };
    let mut wp = Workpiece::new(&profile, req.stock, parting_width);
    wp.centre_hole = centre_hole;
    wp.back_face_allowance = setup_opts.back_face_allowance.max(0.0);
    if !setup_opts.skip_parting && setup_opts.initial_stock.is_none() {
        wp.back_relief = relief.max(0.0);
    }
    wp.stock_inner_radius = effective_inner_r;
    if let Some(init) = &setup_opts.initial_stock {
        wp.initial_stock = Some(init.clone());
        // a blank whose through bore an earlier setup made starts as a tube of that
        // bore: no drill is run again through the open hole
        if profile.through_bore && effective_inner_r <= 0.0 {
            let open = init
                .iter()
                .flatten()
                .map(|p| p.r)
                .fold(f64::INFINITY, f64::min);
            if let Some(r_bore) = min_bore_radius(&profile) {
                if open.is_finite() && open > 0.5 {
                    wp.stock_inner_radius = open.min(r_bore);
                }
            }
        }
    }
    let effective_chuck = setup_opts
        .custom_chuck
        .as_ref()
        .unwrap_or(&req.machine.chuck);
    let grip_radius = setup_opts.grip_radius.unwrap_or(wp.stock_radius);
    if setup_opts.custom_chuck.is_some() {
        // setup 2: the end behind the grip may lie in the chuck's through bore (#315)
        wp.place_chuck_with_open_bore(effective_chuck, grip_radius);
    } else {
        wp.place_chuck_at(effective_chuck, grip_radius);
    }
    let d_stock = 2.0 * wp.stock_radius;
    let rapid = req.machine.rapid_rate;
    let mut operations: Vec<Operation> = Vec::new();

    let external = turning_tools(req.tools, false);
    let chosen = |kind: OperationKind, warnings: &mut Vec<Finding>| {
        valid_tool_id(
            ov,
            kind,
            req.tools,
            "an external right-hand or neutral turning tool",
            |t| external.iter().any(|e| e.tool.id == t.id),
            warnings,
        )
        .and_then(|id| external.iter().find(|e| e.tool.id == id))
    };
    let rough = chosen(OperationKind::RoughTurning, &mut warnings)
        .or_else(|| pick_rough(&external))
        .ok_or_else(|| PlanError::NoTool("rough turning".into()))?;
    let finish = chosen(OperationKind::FinishTurning, &mut warnings)
        .or_else(|| pick_finish(&external))
        .ok_or_else(|| PlanError::NoTool("finish turning".into()))?;
    let rough = if centre.is_some_and(|c| c.slim_roughing) {
        finish
    } else {
        rough
    };
    let (gr, gf) = (&rough.geometry, &finish.geometry);
    let (kr, kf) = (turning_outline(gr), turning_outline(gf));
    let rough_data = data_for(OperationKind::RoughTurning, rough.tool, d_stock);
    let finish_data = data_for(
        OperationKind::FinishTurning,
        finish.tool,
        2.0 * req.profile.max_radius,
    );
    // the finishing cut's depth is what roughing leaves
    let mut allowance = finish_data.depth_of_cut.min(rough_data.depth_of_cut / 2.0);
    let mut allowance_edited = false;
    if let Some(a) = ov.finish_allowance {
        if a.is_finite() && a >= 0.0 && a <= rough_data.depth_of_cut {
            allowance = a;
            allowance_edited = true;
        } else {
            warnings.push(Finding::quality(format!(
                "finish allowance {a} mm is outside 0 to the roughing depth of cut {:.2} mm; the \
                 planner's {allowance:.2} mm is kept",
                rough_data.depth_of_cut
            )));
        }
    }
    let home = Zr::new(
        wp.stock_front + gr.nose_radius + CLEARANCE,
        wp.stock_radius + gr.nose_radius + CLEARANCE,
    );

    // tool change point: clear of the bar for every tool outline (they extend at
    // most CLEARANCE + their length behind or above the reference point)
    let tool_change = Zr::new(
        wp.stock_front + 10.0,
        wp.stock_radius.max(centre_hole.map_or(0.0, |_| {
            let own = req.machine.tailstock.as_ref().map(Tailstock::head_radius);
            own.unwrap_or(LiveCentre::default().head_diameter / 2.0)
        })) + 10.0,
    );
    let suppressed: std::cell::RefCell<Vec<OperationKind>> = std::cell::RefCell::new(Vec::new());
    let make = |kind: OperationKind,
                tool: &Tool,
                internal: bool,
                cutting: CuttingData,
                spindle: Spindle,
                path: Toolpath,
                outline: Vec<Zr>,
                nose_radius: f64,
                reason: String|
     -> Option<Operation> {
        if path.moves.is_empty() {
            return None;
        }
        if disabled(kind) {
            suppressed.borrow_mut().push(kind);
            return None;
        }
        // with a centre in the face there is little room in front of it, and the face is
        // finished: turning starts closer to it
        let mut path = path;
        if centre_hole.is_some()
            && matches!(
                kind,
                OperationKind::RoughTurning | OperationKind::FinishTurning
            )
        {
            let near = nose_radius + GAP_BESIDE_CENTRE;
            path.start.z = path.start.z.min(near);
            for m in &mut path.moves {
                m.to.z = m.to.z.min(near);
            }
        }
        // approach: Z at the safe X, then X; retract: X, then Z
        let mut full = Toolpath::new(tool_change);
        full.rapid(Zr::new(path.start.z, tool_change.r));
        full.rapid(path.start);
        full.moves.extend(path.moves.iter().copied());
        full.rapid(Zr::new(full.end().z, tool_change.r));
        full.rapid(tool_change);
        let path = full;
        let time_s = path.time_s(&spindle, rapid);
        Some(Operation {
            kind,
            tool_id: tool.id.clone(),
            tool_name: tool.name.clone(),
            tool_number: tool.number,
            internal,
            cutting,
            spindle,
            path,
            outline,
            holder: if internal {
                mirror_parts(&tool.holder_parts())
            } else {
                tool.holder_parts()
            },
            bar: tool.bar_half_height(),
            nose_radius,
            reason,
            time_s,
            thread: None,
            edited: false,
            roughing: None,
            centre: Vec::new(),
            peak_cuts: Vec::new(),
            section: None,
        })
    };
    // the section the turning pushed next takes
    let section = std::cell::Cell::new(None);
    // the peak cuts of the contour pass pushed next
    let peak_cuts = std::cell::Cell::new(Vec::new());
    let wh_spec = setup_opts
        .workholding
        .unwrap_or_else(|| effective_chuck.workholding_or_default());
    // whether the jaws hold a turning cut with the guideline's safety factor on friction
    let grip = ClampingLoad {
        grip_diameter_mm: (2.0 * grip_radius).max(1.0),
        grip_length_mm: wp.grip_length.max(0.0),
        material_friction_factor: intuicam_tooling::material_friction_factor(req.material),
        supported: wp.centre_hole.is_some(),
        ..NO_LOAD
    };
    let chuck_face = wp.chuck_face;
    let held = |c: &PeakCut, rpm: f64| {
        let load = ClampingLoad {
            overhang_length_mm: (c.at.z - chuck_face).max(0.0),
            spindle_rpm: rpm,
            cutting_force_tangential_n: c.force_n,
            cutting_force_axial_n: c.push_n.z.abs(),
            cutting_force_passive_n: PASSIVE * c.force_n,
            cutting_diameter_mm: 2.0 * c.at.r,
            ..grip
        };
        evaluate_clamping(&wh_spec, &load).holding_ratio >= SAFETY_FRICTION
    };
    // what each operation cuts so far (blade or insert outline and path), for a later
    // operation to plan against the material actually left (parting, #394)
    let cut_log: std::cell::RefCell<Vec<(Vec<Zr>, Toolpath)>> = std::cell::RefCell::new(Vec::new());
    // the same with the turning inserts' edges at their real angles: the opened outline
    // of `cut_log` takes slivers off that stand in the way of the next cut (#547)
    let chip_log: std::cell::RefCell<Vec<(Vec<Zr>, Toolpath)>> =
        std::cell::RefCell::new(Vec::new());
    // `path` kept within the spindle's power and the chuck's grip, and its peak cuts noted
    // (#485), with the cutting data to run it at: above its base speed a spindle has less
    // torque the faster it turns, so where not even the lowest feed keeps the spindle from
    // slowing down, the pass runs no faster than the base speed, and a plunge with the whole
    // trailing edge in the cut becomes a ramp (#524)
    let bar = wp.stock();
    let guard = |edges: &[Zr],
                 c: &CuttingData,
                 path: &Toolpath,
                 outside: Option<(&Tool, &[Zr])>,
                 log: &std::cell::RefCell<Vec<(Vec<Zr>, Toolpath)>>| {
        let standing = &crate::simulate::remove(&bar, &log.borrow());
        let load = |c: &CuttingData| Load {
            edges,
            material: req.material,
            machine: req.machine,
            spindle: constant_speed(c),
            held: &held,
            lips: 1.0,
        };
        let mut c = *c;
        let mut limited = load(&c).limit(path, standing);
        let base = req
            .machine
            .spindle_envelope
            .map_or(f64::INFINITY, |e| e.base_rpm);
        if base < c.max_rpm && load(&c).overloaded_s(&limited, standing) > INERTIA_S {
            c.max_rpm = base;
            limited = load(&c).limit(path, standing);
        }
        if let Some((tool, outline)) = outside {
            // how deep rapids and holder run into material on a path, as the plan's own
            // simulation finds it: a ramp leaves material in place
            let none = MultiPolygon(Vec::new());
            let left = crate::simulate::remove(&bar, &cut_log.borrow());
            let hit = |path: &Toolpath| {
                let mut path = path.clone();
                path.rapid(Zr::new(path.end().z, tool_change.r));
                let cut = Cut {
                    outline: outline.to_vec(),
                    holder: tool.holder_parts(),
                    bar: None,
                    path,
                    centre: Vec::new(),
                };
                let v = verify_with(&left, &none, &none, &none, &[cut]).0;
                v.rapid_collision_depth.max(v.holder_collision_depth)
            };
            let mut path = path.clone();
            // what one pass leaves on its ramp is cut by the next one: a few rounds
            for _ in 0..4 {
                let free = [0.0, 2.0, 4.0].iter().find_map(|&flatter| {
                    let ramped = load(&c).ramped(&path, &limited, standing, flatter);
                    (ramped != path && hit(&ramped) <= hit(&path).max(COLLISION_DEPTH))
                        .then_some(ramped)
                });
                let Some(ramped) = free else {
                    break;
                };
                limited = load(&c).limit(&ramped, standing);
                path = ramped;
            }
        }
        peak_cuts.set(load(&c).peaks(&limited, standing, kienzle_force(req.material, &c)));
        (limited, c)
    };
    // `contour` along `chain`, cut after `before`; walls whose foot it would meet with more
    // edge than the spindle turns are faced first (#536). In the coordinates the pass is
    // planned in: `mirrored` for a bore.
    let walls_first = |cs: &ConfigSpace,
                       chain: &[Zr],
                       contour: Toolpath,
                       before: &Toolpath,
                       g: &intuicam_tooling::CuttingGeometry,
                       c: &CuttingData,
                       bore: Option<f64>,
                       standing: &MultiPolygon<f64>| {
        let mut full = before.clone();
        full.append(&contour);
        let mirrored = bore.is_some();
        let (edges, real) = if mirrored {
            (mirror_outline(&cutting_outline(g)), mirror_path(&full))
        } else {
            (cutting_outline(g), full)
        };
        let load = Load {
            edges: &edges,
            material: req.material,
            machine: req.machine,
            spindle: constant_speed(c),
            held: &held,
            lips: 1.0,
        };
        let mut at = load.overloads(&real, standing);
        if at.is_empty() {
            return contour;
        }
        if mirrored {
            for q in &mut at {
                q.r = -q.r;
            }
        }
        let home = contour.start;
        // the cone a drill left at the bottom of a hole is no higher than 0.7 of its radius
        // (118° point: 0.6)
        let in_front = CLEARANCE + 0.7 * bore.unwrap_or(0.0);
        let feed = c.feed_per_rev;
        match ops::face_walls(cs, chain, &at, g.nose_radius, feed, home, in_front) {
            Some(mut walls) => {
                walls.append(&contour);
                walls
            }
            None => contour,
        }
    };
    let mut push = |kind: OperationKind,
                    tool: &Tool,
                    internal: bool,
                    cutting: CuttingData,
                    spindle: Spindle,
                    path: Toolpath,
                    outline: Vec<Zr>,
                    nose_radius: f64,
                    reason: String| {
        if let Some(mut op) = make(
            kind,
            tool,
            internal,
            cutting,
            spindle,
            path,
            outline,
            nose_radius,
            reason,
        ) {
            op.peak_cuts = peak_cuts.take();
            op.section = section.get();
            cut_log
                .borrow_mut()
                .push((op.outline.clone(), op.path.clone()));
            let edges = if matches!(tool.kind, ToolKind::Turning { .. }) {
                real_insert(&op.outline, op.nose_radius)
            } else {
                op.outline.clone()
            };
            chip_log.borrow_mut().push((edges, op.path.clone()));
            operations.push(op);
        }
    };

    // 1. facing
    let face_r_end = if wp.stock_inner_radius > 0.5 {
        wp.stock_inner_radius - 0.5
    } else {
        -0.1
    };
    // what facing leaves on the front face for the finishing tool (5a)
    let mut face_allowance = 0.0;
    if wp.stock_front > 1e-6 {
        let face_data = data_for(OperationKind::Facing, rough.tool, d_stock);
        let ap = face_data.depth_of_cut.min(wp.stock_front);
        // the roughing feed's marks may already be as fine as asked (Ra = f²/(32 rε))
        let fine = face_data
            .expected_ra_um
            .is_some_and(|got| got <= req.quality.roughness_ra_um * (1.0 + 1e-6));
        if !fine && !disabled(OperationKind::Facing) && !disabled(OperationKind::FinishFacing) {
            face_allowance = allowance.min(MAX_FACE_ALLOWANCE).min(wp.stock_front);
        }
        let finish_face = face_allowance > 1e-6;
        let path = ops::facing(
            &ops::levels(wp.stock_front, face_allowance, ap),
            crate::shape::front_reach(&kr),
            wp.stock_radius,
            face_data.feed_per_rev,
            face_r_end,
        );
        push(
            OperationKind::Facing,
            rough.tool,
            false,
            face_data,
            constant_speed(&face_data),
            path,
            kr.clone(),
            gr.nose_radius,
            format!(
                "{:.2} mm face allowance in passes of ≤ {:.2} mm with the roughing tool{}",
                wp.stock_front,
                ap,
                if finish_face {
                    format!(", {face_allowance:.2} mm left for finishing")
                } else {
                    String::new()
                }
            ),
        );
    }

    // the face's finishing pass (5a)
    let mut finish_face = (face_allowance > 1e-6).then(|| {
        let tool = chosen(OperationKind::FinishFacing, &mut warnings).unwrap_or(finish);
        let k = turning_outline(&tool.geometry);
        let c = data_for(
            OperationKind::FinishFacing,
            tool.tool,
            2.0 * req.profile.max_radius,
        );
        let path = ops::facing(
            &[0.0],
            crate::shape::front_reach(&k),
            wp.stock_radius,
            c.feed_per_rev,
            face_r_end,
        );
        let reason = format!(
            "{face_allowance:.2} mm off the front face; feed {:.3} mm/rev for Ra {:.1} µm",
            c.feed_per_rev,
            c.expected_ra_um.unwrap_or(f64::NAN)
        );
        (tool, c, path, k, reason)
    });

    // 1b. the centre hole, once the face it bears in is finished: the centre then stands
    // in the way of any later cut on that face
    if let (Some(tool), Some(hole)) = (centre.map(|c| c.drill), centre_hole) {
        if let Some((tool, c, path, k, reason)) = finish_face.take() {
            push(
                OperationKind::FinishFacing,
                tool.tool,
                false,
                c,
                constant_speed(&c),
                path,
                k,
                tool.geometry.nose_radius,
                reason,
            );
            face_allowance = 0.0;
        }
        let c = data_for(OperationKind::CentreDrilling, tool, hole.diameter);
        let mut path = Toolpath::new(Zr::new(CLEARANCE, 0.0));
        path.feed(Zr::new(-hole.depth, 0.0), c.feed_per_rev);
        path.rapid(Zr::new(CLEARANCE, 0.0));
        push(
            OperationKind::CentreDrilling,
            tool,
            false,
            c,
            Spindle::Fixed {
                rpm: req.machine.rpm_for(c.cutting_speed, hole.diameter),
            },
            path,
            tool_outline(tool).expect("centre drill outline"),
            0.0,
            format!(
                "centre hole {} for the tailstock centre",
                hole.designation()
            ),
        );
    }

    // a drill's path in the bore: its outline (a drill that finishes a section is taken
    // 2 µm smaller than it) and holder against the part, from the face to the deepest
    // free point
    let eval_drill =
        |tool: &Tool, d: f64, fit_r: Option<f64>, stepped: bool, record: bool| -> DrillEval {
            let ToolKind::Drill {
                point_angle_deg,
                flute_length,
                ref holder,
                ..
            } = tool.kind
            else {
                unreachable!()
            };
            let stickout = holder
                .as_ref()
                .map_or(flute_length, |h| h.effective_stickout(flute_length));
            let cone = drill_point_height(d, point_angle_deg);
            let target = if bore.through_bore {
                -wp.length - cone - 1.0
            } else {
                f64::NEG_INFINITY
            };
            let k = tool_outline(tool).expect("drill outline");
            let fit_outline = match fit_r {
                Some(r) => {
                    crate::shape::drill_outline(d.min(2.0 * r) - 2e-6, point_angle_deg, stickout)
                }
                None => k.clone(),
            };
            let cs_drill_only = ConfigSpace::new(&wp.protected_for_drilling(), &fit_outline);
            let holder_parts = tool.holder_parts();
            let cs = if holder_parts.is_empty() {
                cs_drill_only.clone()
            } else {
                let bar_standing =
                    wp.stock()
                        .intersection(&MultiPolygon(vec![crate::config::rect(
                            wp.stock_back() - 1.0,
                            face_allowance,
                            0.0,
                            wp.stock_radius + 1.0,
                        )]));
                let holder_obstacle = wp.protected_for_drilling().union(&bar_standing);
                ConfigSpace::with_holder_obstacle(
                    &wp.protected_for_drilling(),
                    &holder_obstacle,
                    &fit_outline,
                    &holder_parts,
                )
            };
            let mut depth_hint = if bore.through_bore {
                wp.length + cone
            } else {
                -bore.inner.last().map_or(0.0, |p| p.z)
            };
            if stepped {
                // a narrower section stops the full diameter: the hole is that deep, no more
                depth_hint = depth_hint.min(-drill_reach_z(&bore.inner, d, point_angle_deg));
            }
            // Rule of thumb (unverified): twist drills clear chips without pecking up
            // to about 3×D; deeper holes are pecked every 1.5×D.
            let peck = if depth_hint > 3.0 * d {
                1.5 * d
            } else {
                f64::INFINITY
            };
            let mut c = data_over(OperationKind::Drilling, tool, d, record);
            let rpm = req.machine.rpm_for(c.cutting_speed, d);
            let mut findings = Vec::new();
            let edited = ov
                .for_kind(OperationKind::Drilling)
                .is_some_and(|o| o.enabled && o.changes_data());
            let grip = ClampingLoad {
                spindle_rpm: rpm,
                ..grip
            };
            if let Some(f) = held_drill_feed(
                &wh_spec,
                &grip,
                req.material,
                (d, point_angle_deg),
                c.feed_per_rev,
            )
            .filter(|_| !edited)
            {
                findings.push(Finding::info(format!(
                    "{}: feed lowered from {:.3} to {f:.3} mm/rev so that the jaws hold its \
                     thrust",
                    tool.name, c.feed_per_rev
                )));
                c.power_kw *= (f / c.feed_per_rev).powf(1.0 - req.material.mc);
                c.feed_per_rev = f;
            }
            let path = ops::drill(
                &cs,
                face_allowance,
                wp.chuck_face,
                target,
                peck,
                c.feed_per_rev,
                !bore.through_bore,
            );
            let min_cut_z = |p: &Toolpath| {
                p.moves
                    .iter()
                    .filter(|m| m.kind.cuts())
                    .map(|m| m.to.z)
                    .reduce(f64::min)
            };
            let z_actual = min_cut_z(&path);
            let (mut cleared, mut holder_limited) = (true, false);
            if !holder_parts.is_empty() {
                let drill_only_path = ops::drill(
                    &cs_drill_only,
                    face_allowance,
                    wp.chuck_face,
                    target,
                    peck,
                    c.feed_per_rev,
                    !bore.through_bore,
                );
                match (min_cut_z(&drill_only_path), z_actual) {
                    (Some(z_full), Some(z_act)) if z_act > z_full + 0.05 => {
                        holder_limited = true;
                        findings.push(Finding::incomplete(format!(
                            "{}: drill holder limits hole depth to {:.2} mm (full depth needs \
                         {:.2} mm)",
                            tool.name, -z_act, -z_full
                        )));
                    }
                    (Some(z_full), None) => {
                        cleared = false;
                        findings.push(Finding::incomplete(format!(
                            "{}: drill holder clears 0.00 mm (full depth needs {:.2} mm)",
                            tool.name, -z_full
                        )));
                    }
                    _ => {}
                }
            }
            DrillEval {
                path,
                cutting: c,
                rpm,
                outline: k,
                point_angle_deg,
                cone,
                z_actual,
                cleared,
                holder_limited,
                findings,
            }
        };

    // 2. drilling, and the boring bars that fit the drilled hole (or pre-bored tube ID).
    // A plain bore gets one drill. A stepped bore gets a sequence: the larger, shallower
    // drill that opens the front section first, then the through drill (rule of thumb,
    // unverified: see the reason text).
    let internal = turning_tools(req.tools, true);
    let drill_pref = valid_tool_id(
        ov,
        OperationKind::Drilling,
        req.tools,
        "a drill",
        |t| t.kind.hole_diameter().is_some(),
        &mut warnings,
    );
    let rough_bore_pref = valid_tool_id(
        ov,
        OperationKind::RoughBoring,
        req.tools,
        "an internal turning tool",
        |t| internal.iter().any(|b| b.tool.id == t.id),
        &mut warnings,
    );
    let finish_bore_pref = valid_tool_id(
        ov,
        OperationKind::FinishBoring,
        req.tools,
        "an internal turning tool",
        |t| internal.iter().any(|b| b.tool.id == t.id),
        &mut warnings,
    );
    let drilling_off = disabled(OperationKind::Drilling);
    let mut bore_from: Option<f64> = None; // starting bore radius for rough/finish boring
    let mut bore_z_limit: Option<f64> = None; // axial limit when the drill stops short
    let mut holes: Vec<Hole> = Vec::new(); // drills actually run
    let mut drill_allowances: Vec<[f64; 4]> = Vec::new();
    // a tube with the part's own bore keeps it as bought (#688)
    let mut bore_kept = false;
    let mut bore_unmade = false;
    let mut missing_tool = None;
    let mut threads_without_tool: Vec<String> = Vec::new();
    if let Some(r_bore) = min_bore_radius(bore) {
        let tube_r = wp.stock_inner_radius;
        let tube_admits_bar =
            tube_r > 0.5 && internal.iter().any(|b| b.min_bore <= 2.0 * tube_r + 1e-9);
        if tube_r > r_bore + MODEL_TOL {
            warnings.push(Finding::critical(format!(
                "tube inner diameter Ø{:.1} is larger than the finished Ø{:.3} bore",
                2.0 * tube_r,
                2.0 * r_bore
            )));
        } else if tube_admits_bar || (tube_r - r_bore).abs() < MODEL_TOL {
            bore_kept = (tube_r - r_bore).abs() < MODEL_TOL;
            // Hollow tube already admits a boring bar cleanly without pilot drilling.
            // Still bore whenever any stepped/larger bore section exceeds the tube ID.
            let max_bore_r = bore.inner.iter().map(|p| p.r).fold(r_bore, f64::max);
            if max_bore_r > tube_r + MODEL_TOL {
                bore_from = Some(tube_r);
            }
            if bore_kept {
                warnings.push(Finding::info(format!(
                    "the tube already has the Ø{:.3} bore: it stays as bought, with the \
                     tube's size and surface",
                    2.0 * r_bore
                )));
            }
        } else {
            let plain = bore_is_plain(bore);
            // one diameter, optionally with a mouth chamfer: one drill, as ever
            let single = plain || bore_is_plain_with_mouth_chamfer(bore, r_bore);
            let sections = bore_sections(bore);
            // a drill within the hole's general tolerance makes it; a fit's zone is
            // narrower, and no drill larger than its bore holds it; a thread's minor
            // diameter has limits of its own (ISO 965-1), which the drill must meet
            let makes = |d: f64, r: f64| {
                let thread = placed.iter().map(|(t, _)| t.thread);
                if let Some([least, most]) = thread
                    .filter(|t| t.internal && (t.cut_diameters().0 / 2.0 - r).abs() < 1e-3)
                    .find_map(|t| t.crest_limits())
                {
                    return (least - MODEL_TOL..=most + MODEL_TOL).contains(&d);
                }
                let fitted = inner_marks.iter().any(|f| (f.radius - r).abs() < 1e-3);
                (d - 2.0 * r).abs() <= req.quality.tolerance_at(2.0 * r)
                    && !(fitted && d > 2.0 * r + MODEL_TOL)
            };
            let mut drills: Vec<(&Tool, f64)> = req
                .tools
                .tools
                .iter()
                .filter_map(|t| match t.kind {
                    ToolKind::Drill { .. } => t.kind.hole_diameter().map(|d| (t, d)),
                    _ => None,
                })
                .collect();
            drills.sort_by(|a, b| b.1.total_cmp(&a.1));
            // an override's drill goes first, so every choice below that has more than one
            // eligible drill takes it; the clearance, reach and min-bore tests are unchanged
            if let Some(id) = drill_pref {
                drills.sort_by_key(|(t, _)| t.id != id);
            }
            let bar_admits = |d: f64| internal.iter().any(|b| b.min_bore <= d + 1e-9);
            // a drill of the bore's own diameter finishes a plain hole; otherwise the
            // largest drill that leaves at least 0.5 mm a side and admits a boring bar;
            // if no boring bar fits, accept a plain bore with a front mouth chamfer/edge break
            let exact_plain = drills.iter().find(|(_, d)| plain && makes(*d, r_bore));
            let for_boring = drills
                .iter()
                .find(|(_, d)| *d <= 2.0 * r_bore - 1.0 + MODEL_TOL && bar_admits(*d));
            let exact_chamfered = drills
                .iter()
                .find(|(_, d)| bore_is_plain_with_mouth_chamfer(bore, r_bore) && makes(*d, r_bore));
            // a stepped bore: the smallest section, when a cylindrical wall, is finished
            // by a drill of its diameter; else the largest drill that leaves 0.5 mm
            let narrowest_is_wall = sections
                .iter()
                .any(|s| (s.radius - r_bore).abs() < MODEL_TOL);
            let exact_section = drills
                .iter()
                .find(|(_, d)| narrowest_is_wall && makes(*d, r_bore));
            let (through, through_exact) = if single {
                (
                    exact_plain.or(for_boring).or(exact_chamfered).copied(),
                    exact_plain.is_some() || (for_boring.is_none() && exact_chamfered.is_some()),
                )
            } else {
                (
                    exact_section.or(for_boring).copied(),
                    exact_section.is_some(),
                )
            };
            // enlarging drill for a larger front section: the largest drill that matches
            // a section exactly or leaves ≥ 0.5 mm a side and admits a boring bar, and
            // whose reach (outline and holder) removes material in front of a shoulder
            let mut enlarging: Option<(&Tool, f64, Option<f64>)> = None;
            // (a through drill that a boring bar enters, and leaves oversize, lets that bar
            // bore every section from the one hole: no second drill)
            let bar_does_all = through.is_some_and(|(_, d)| !through_exact && bar_admits(d));
            if !single && !bar_does_all {
                let through_d = through.map_or(2.0 * r_bore, |(_, d)| d);
                for &(tool, d) in &drills {
                    if d <= through_d + 1e-6 || d <= 2.0 * r_bore + MODEL_TOL {
                        continue;
                    }
                    let matched = sections
                        .iter()
                        .filter(|s| s.radius > r_bore + MODEL_TOL)
                        .find_map(|s| {
                            let exact = makes(d, s.radius);
                            (exact || (d <= 2.0 * s.radius - 1.0 + MODEL_TOL && bar_admits(d)))
                                .then_some((s.radius, exact))
                        });
                    let Some((r_s, exact)) = matched else {
                        continue;
                    };
                    let fit_r = exact.then_some(r_s);
                    let ev = eval_drill(tool, d, fit_r, true, false);
                    if ev.z_actual.is_some_and(|z| z <= -0.5) {
                        enlarging = Some((tool, d, fit_r));
                        break;
                    }
                }
            }
            // Order: Sandvik Coromant, "Tips for step and chamfer drilling",
            // https://www.sandvik.coromant.com/en-gb/knowledge/drilling/step-drilling-and-chamfer-drilling
            // (retrieved 2026-12-11), "How to apply": "Stepped holes by drilling two holes:
            // First larger diameter, then smaller. Always start drilling the large diameter
            // to assure centering of drill point and avoid chipping of cutting edges. When
            // drilling the small diameter make sure that the drill point angle is equal to
            // or smaller than the large drill to ensure that the point hits the workpiece
            // first." The page gives these tips under solid carbide drills; they are applied
            // here to DIN 1897 HSS twist drills. Its DC/4 limit on pre-drilled holes is for
            // indexable insert drills and is not applied.
            const ORDER: &str = "larger diameter first, to assure centering of the drill \
                point and avoid chipping of cutting edges (Sandvik Coromant, Tips for step \
                and chamfer drilling, retrieved 2026-12-11)";
            let angle_of = |t: &Tool| match t.kind {
                ToolKind::Drill {
                    point_angle_deg, ..
                } => point_angle_deg,
                _ => 0.0,
            };
            // Point angle: DIN 1414-1:2006-11 §6.11.2 gives 118° with a tolerance of ±3°
            // (value from the owner's copy, not committed). Equal nominal angles therefore
            // do not prove that the smaller drill's real angle is ≤ the larger's; this
            // check compares nominal values only.
            let mut larger_first = true;
            if let (Some((et, ..)), Some((tt, _))) = (enlarging, through) {
                if angle_of(tt) > angle_of(et) + 1e-9 {
                    larger_first = false;
                    warnings.push(Finding::info(format!(
                        "{}: the smaller drill's point angle {:.0}° exceeds the larger drill's \
                         {:.0}°, so the smaller drill goes first (Sandvik Coromant, Tips \
                         for step and chamfer drilling: larger first only when the small \
                         drill's point angle is equal or smaller)",
                        tt.name,
                        angle_of(tt),
                        angle_of(et)
                    )));
                }
            }
            let mut larger: Option<(&Tool, f64, Option<f64>, String)> = None;
            if let Some((tool, d, fit_r)) = enlarging {
                let order = if larger_first {
                    format!("; {ORDER}")
                } else {
                    String::new()
                };
                larger = Some((
                    tool,
                    d,
                    fit_r,
                    match fit_r {
                        Some(r) => format!(
                            "Ø{d} drill makes the Ø{:.3} front section directly and stops at \
                             the shoulder{order}",
                            2.0 * r
                        ),
                        None => format!(
                            "largest drill leaving ≥ 0.5 mm a side for boring the front \
                             section, stopping at the shoulder{order}"
                        ),
                    },
                ));
            }
            let ahead = enlarging.map(|(_, d, _)| d);
            let mut smaller: Option<(&Tool, f64, Option<f64>, String)> = None;
            if let Some((tool, d)) = through {
                smaller = Some((
                    tool,
                    d,
                    through_exact.then_some(r_bore),
                    match (through_exact, ahead) {
                        (true, Some(a)) if larger_first => format!(
                            "Ø{d} drill makes the Ø{:.3} hole directly, after the Ø{a} drill: \
                             {ORDER}",
                            2.0 * r_bore
                        ),
                        (true, _) => {
                            format!("Ø{d} drill makes the Ø{:.3} hole directly", 2.0 * r_bore)
                        }
                        (false, _) => format!(
                            "largest drill leaving ≥ 0.5 mm a side for boring the Ø{:.3} bore",
                            2.0 * r_bore
                        ),
                    },
                ));
            }
            let sequence: Vec<_> = if larger_first {
                larger.into_iter().chain(smaller).collect()
            } else {
                smaller.into_iter().chain(larger).collect()
            };
            if let Some(id) = drill_pref {
                if !sequence.is_empty() && !sequence.iter().any(|s| s.0.id == id) {
                    warnings.push(Finding::incomplete(format!(
                        "Drilling: tool {id} is not used, no bore section can take it (its \
                         diameter matches none, or it leaves less than 0.5 mm a side, or no \
                         boring bar fits its hole); the planner's drill is kept"
                    )));
                }
            }
            for (tool, d, fit_r, reason) in sequence {
                // drilling left out: no hole exists, so no boring bar starts from one
                if drilling_off {
                    suppressed.borrow_mut().push(OperationKind::Drilling);
                    continue;
                }
                let ToolKind::Drill { ref holder, .. } = tool.kind else {
                    unreachable!()
                };
                if let Some(dh) = holder {
                    if !dh.can_clamp(d) {
                        let range = dh
                            .clamping_range()
                            .map(|(lo, hi)| format!(" (holds Ø{lo:.1}–Ø{hi:.1} mm)"))
                            .unwrap_or_default();
                        warnings.push(Finding::critical(format!(
                            "{}: drill Ø{d:.1} mm does not fit its holder{range}",
                            tool.name
                        )));
                    }
                }
                let ev = eval_drill(tool, d, fit_r, !single, true);
                // a narrower bore in front stops the drill before its full diameter
                // enters: it would only spot the mouth, and no boring bar can start from
                // a hole that is not there (#290: a Ø14 drill at a Ø6 mouth, then boring
                // passes that ran out to X2000)
                let narrowed =
                    !single && drill_reach_z(&bore.inner, d, ev.point_angle_deg).is_finite();
                if narrowed && ev.z_actual.is_none_or(|z| z + ev.cone > -MODEL_TOL) {
                    warnings.push(Finding::incomplete(format!(
                        "Drilling: the Ø{d:.1} drill ({}) is left out, the bore narrows in \
                         front of the section it is for, so its full diameter does not enter \
                         the part",
                        tool.name
                    )));
                    continue;
                }
                warnings.extend(ev.findings);
                let drilled = !ev.path.moves.is_empty();
                let exact = fit_r.is_some();
                if let (true, Some(r)) = (drilled, fit_r) {
                    push_drill_allowances(&mut drill_allowances, &bore.inner, r, d / 2.0);
                }
                let material = match &tool.kind {
                    ToolKind::Drill { material, .. } => *material,
                    _ => intuicam_tooling::DrillMaterial::default(),
                };
                holes.push(Hole {
                    diameter: d,
                    material,
                    exact,
                    cleared: drilled && ev.cleared,
                    z_actual: ev.z_actual,
                    cone: ev.cone,
                    holder_limited: ev.holder_limited,
                    geometry_limited: !single
                        && drill_reach_z(&bore.inner, d, ev.point_angle_deg).is_finite(),
                });
                push(
                    OperationKind::Drilling,
                    tool,
                    false,
                    ev.cutting,
                    Spindle::Fixed { rpm: ev.rpm },
                    ev.path,
                    ev.outline,
                    0.0,
                    reason,
                );
            }
            // the boring bar starts from the largest drilled hole a bar fits, and only
            // where that drill's full diameter reaches
            let needs_boring = |h: &Hole| {
                if single {
                    !h.exact
                } else {
                    sections
                        .iter()
                        .any(|s| s.radius > h.diameter / 2.0 + MODEL_TOL)
                }
            };
            if let Some(h) = holes
                .iter()
                .filter(|h| h.cleared && needs_boring(h) && bar_admits(h.diameter))
                .max_by(|a, b| a.diameter.total_cmp(&b.diameter))
            {
                bore_from = Some(h.diameter / 2.0);
                if let Some(z) = h.z_actual {
                    if (h.holder_limited && (!h.exact || !single)) || h.geometry_limited {
                        bore_z_limit = Some((z + h.cone).min(0.0));
                    }
                }
            }
            // The edge of a drilled hole no bar follows into: a 90° spotting drill breaks it.
            // Its point meets the front face at the mouth's radius, so on a 45° chamfer or
            // edge break (ISO 13715) it cuts just that; elsewhere the part stops it.
            let mouth = bore.inner.first().copied().filter(|m| {
                m.z.abs() < MODEL_TOL
                    && bore.inner.get(1).is_some_and(|w| {
                        m.r > w.r + MODEL_TOL
                            && holes.iter().any(|h| {
                                h.exact && h.cleared && makes(h.diameter, w.r)
                                    // the tip turns in the hole, not in solid material
                                    && h.z_actual.is_some_and(|z| z <= -m.r)
                            })
                    })
            });
            if let (None, Some(m)) = (bore_from, mouth) {
                let spotting = req.tools.tools.iter().find_map(|t| match t.kind {
                    ToolKind::Drill {
                        diameter,
                        point_angle_deg,
                        ..
                    } if t.kind.is_spotting_drill() && diameter > 2.0 * m.r + MODEL_TOL => {
                        Some((t, diameter, point_angle_deg))
                    }
                    _ => None,
                });
                if let Some((tool, diameter, angle)) = spotting {
                    let d = 2.0 * m.r;
                    let mut c = data(OperationKind::Drilling.class(), tool, d);
                    // the feed is that of a drill as wide as the mouth
                    c.feed_per_rev = (c.feed_per_rev * d / diameter).max(MIN_DRILL_FEED);
                    let outline = tool_outline(tool).expect("drill outline");
                    let path = ops::drill(
                        &ConfigSpace::with_holder(
                            &wp.protected_for_drilling(),
                            &outline,
                            &tool.holder_parts(),
                            0.0,
                        ),
                        face_allowance,
                        wp.chuck_face,
                        -m.r / (angle.to_radians() / 2.0).tan(),
                        f64::INFINITY,
                        c.feed_per_rev,
                        true,
                    );
                    if !path.moves.is_empty() {
                        push(
                            OperationKind::Drilling,
                            tool,
                            false,
                            c,
                            Spindle::Fixed {
                                rpm: req.machine.rpm_for(c.cutting_speed, d),
                            },
                            path,
                            outline,
                            0.0,
                            format!("breaks the edge of the drilled hole to Ø{d:.2}"),
                        );
                    }
                } else {
                    // worth getting for an edge at about 45° that is not within tolerance
                    let (w, tol) = (bore.inner[1], req.quality.tolerance_at(2.0 * m.r) / 2.0);
                    let wide = m.r - w.r;
                    if 2.0 * m.r <= SPOTTING_DIAMETER && wide > tol && (-w.z - wide).abs() <= tol {
                        missing_tool = Some(MissingTool::SpottingDrill);
                    }
                }
            }
            if holes.is_empty() && through.is_none() {
                bore_unmade = true;
                if single || narrowest_is_wall {
                    missing_tool = req
                        .tools
                        .drill_to_get(2.0 * r_bore, |d| makes(d, r_bore))
                        .map(|diameter| MissingTool::Drill { diameter });
                }
                warnings.push(Finding::incomplete(format!(
                    "no drill in the library opens the Ø{:.3} bore; it is not machined{}",
                    2.0 * r_bore,
                    missing_tool.map_or(String::new(), |t| format!(". A {t} would open it"))
                )));
            }
        }
    }

    // a through bore that was drilled through leaves only the annular wall to part: the
    // blade needs to reach that, not the centre
    let through_open_r = if bore.through_bore {
        holes
            .iter()
            .filter(|h| h.cleared && h.z_actual.is_some_and(|z| z + h.cone <= -wp.length + 1e-6))
            .map(|h| h.diameter / 2.0)
            .reduce(f64::max)
            .map(|r| r.min(wp.back_bore_radius))
    } else {
        None
    };
    if !setup_opts.skip_parting {
        if let Some(r_open) = through_open_r {
            let wall = (wp.stock_radius - (r_open - 0.5).max(effective_inner_r)).max(0.0);
            if wall < wall_to_part {
                parting = pick_parting(wall).or_else(|| {
                    if setup_opts.partial_parting {
                        pick_longest()
                    } else {
                        None
                    }
                });
                wp.parting_width = parting.map_or(3.0, |p| p.1);
            }
        }
    }

    // A bar with the part's finished diameter keeps its own surface there (#556): as on a
    // part that is reworked, outside turning keeps only what cuts
    let finished_bar = wp.initial_stock.is_none()
        && !stock_form.is_interrupted()
        && (wp.stock_radius - req.profile.max_radius).abs() < MODEL_TOL;
    // and in a second setup on what the first has finished (#707)
    let second_setup = wp.initial_stock.is_some() && !setup_opts.rework;
    let only_changes = setup_opts.rework || finished_bar || second_setup;

    // What outside turning keeps off. Reworking a part, that includes the grooves asked
    // for, up to their lower rim: they are left whole to their blade. A turning tool would
    // cut as much of one as its trailing edge lets it, at full depth in one pass.
    let turned_around = |allowance: f64| {
        let protected = wp.protected(allowance);
        if !setup_opts.rework {
            return protected;
        }
        let grooves = req
            .features
            .iter()
            .filter(|f| f.kind == FeatureKind::Groove && f.side == Side::Outer)
            .map(|f| {
                let rim = f.d_front.min(f.d_back) / 2.0;
                crate::config::rect(f.z_back, f.z_front, 0.0, rim + allowance)
            });
        crate::config::union_all(protected.0.into_iter().chain(grooves).collect())
    };
    // the material standing when roughing starts: the bar faced to the finishing allowance
    let faced = wp
        .stock()
        .intersection(&MultiPolygon(vec![crate::config::rect(
            -1e4,
            face_allowance,
            -1e4,
            1e4,
        )]));
    let r_start = if centre_hole.is_some() {
        // the centre stands in the face: come in at its edge
        wp.front_outer_radius - 1e-3
    } else {
        (wp.front_outer_radius - 1.0).max((wp.front_outer_radius + wp.front_bore_radius) / 2.0)
    };
    // 3. in sections: thin work is roughed and finished stretch by stretch from the front,
    // so that the bar behind the tool is still thick (#578)
    if hold.sections {
        if let Some((tool, c, path, k, reason)) = finish_face.take() {
            push(
                OperationKind::FinishFacing,
                tool.tool,
                false,
                c,
                constant_speed(&c),
                path,
                k,
                tool.geometry.nose_radius,
                reason,
            );
        }
        let rough_data = data_for(OperationKind::RoughTurning, finish.tool, d_stock);
        let rn = gf.nose_radius;
        let shome = Zr::new(home.z, wp.stock_radius + rn + CLEARANCE);
        let holder = finish.tool.holder_parts();
        let stretches = crate::sections::stretches(&wp, rn);
        let count = stretches.len();
        for (i, [front, back]) in stretches.into_iter().enumerate() {
            // the bar behind the section stays whole, and the rear end strong enough
            let kept = |allowance: f64| {
                let bar = crate::config::rect(-1e4, back, 0.0, wp.stock_radius + 1.0);
                let rear = crate::sections::rear_neck(&wp)
                    .map(|n| crate::config::rect(-1e4, n.z, 0.0, n.r));
                let extra = std::iter::once(bar).chain(rear);
                let around = turned_around(allowance).0;
                crate::config::union_all(around.into_iter().chain(extra).collect())
            };
            section.set(Some([front, back]));
            for finishing in [false, true] {
                let (allow, c) = if finishing {
                    (0.0, finish_data)
                } else {
                    (allowance, rough_data)
                };
                let keep = kept(allow);
                let cs = ConfigSpace::with_holder(&keep, &kf, &holder, rn);
                let standing = crate::simulate::remove(&faced, &cut_log.borrow());
                let to_turn = standing.difference(&keep);
                let mut path = Toolpath::new(shome);
                if !finishing {
                    path = filter_rough_passes(
                        &ops::rough_turn_with_holder(
                            &cs,
                            &kf,
                            &holder,
                            &standing,
                            wp.stock_radius,
                            front,
                            wp.remnant_start(),
                            rn,
                            rn,
                            c.depth_of_cut,
                            c.feed_per_rev,
                        ),
                        front,
                        |p| crate::rework::cuts_any(&kf, p, &to_turn),
                    );
                }
                let chain = ops::contour_chain(&cs, r_start, wp.remnant_start() + 1.0)
                    .ok_or_else(|| PlanError::NoContour("turning in sections".into()))?;
                let excess = crate::simulate::remove(&to_turn, &[(kf.clone(), path.clone())]);
                if let Some(p) = crate::rework::contour_where_it_cuts(
                    &cs,
                    &chain,
                    &kf,
                    &excess,
                    c.feed_per_rev,
                    shome,
                    false,
                ) {
                    path.append(&p);
                }
                if finishing {
                    slow_down_on_fits(&mut path, rn, false, &outer_marks);
                }
                let (path, c) = guard(
                    &cutting_outline(gf),
                    &c,
                    &path,
                    Some((finish.tool, &kf)),
                    &chip_log,
                );
                let part = format!("section {}/{count} to z {back:.1}", i + 1);
                push(
                    if finishing {
                        OperationKind::FinishTurning
                    } else {
                        OperationKind::RoughTurning
                    },
                    finish.tool,
                    false,
                    c,
                    constant_speed(&c),
                    path,
                    kf.clone(),
                    rn,
                    if finishing {
                        with_fits(part, &outer_fits)
                    } else {
                        format!(
                            "{part}: thin work, finished before the bar behind it is turned; \
                             passes of ≤ {:.2} mm",
                            c.depth_of_cut
                        )
                    },
                );
            }
        }
        section.set(None);
    }
    let strategy = ov.roughing.unwrap_or_default();
    if !hold.sections {
        // 3. rough turning: G71-style passes, then a contour pass at the allowance
        // (the holder too: a pass stops where its holder would meet the part)
        let cs_r = ConfigSpace::with_holder(
            &turned_around(allowance),
            &kr,
            &rough.tool.holder_parts(),
            gr.nose_radius,
        );
        // Transverse passes feed towards −x: the trailing-edge shadow of `cs_r` models what
        // a pass towards −z leaves under its holder, so these stop instead where the holder,
        // swept down against the part, meets it or the stock the passes before left (#251)
        let (mut roughing, standing) = match strategy {
            RoughingStrategy::Longitudinal => (
                ops::rough_turn_with_holder(
                    &cs_r,
                    &kr,
                    &rough.tool.holder_parts(),
                    &faced,
                    wp.stock_radius,
                    0.0,
                    wp.remnant_start(),
                    gr.nose_radius,
                    gr.nose_radius,
                    rough_data.depth_of_cut,
                    rough_data.feed_per_rev,
                ),
                None,
            ),
            RoughingStrategy::Transverse => {
                let protected = turned_around(allowance);
                let holder = rough.tool.holder_parts();
                let cs_face =
                    ConfigSpace::with_holder_obstacle(&protected, &protected, &kr, &holder);
                let (passes, standing) = ops::rough_face_with_holder(
                    &cs_face,
                    &kr,
                    &holder,
                    wp.stock_radius,
                    0.0,
                    wp.remnant_start(),
                    gr.nose_radius,
                    gr.nose_radius,
                    rough_data.depth_of_cut,
                    rough_data.feed_per_rev,
                );
                (passes, Some(standing))
            }
        };
        let chain = ops::contour_chain(&cs_r, r_start, wp.remnant_start() + 1.0)
            .ok_or_else(|| PlanError::NoContour("roughing".into()))?;
        if only_changes {
            let to_turn = faced.difference(&turned_around(allowance));
            roughing = filter_rough_passes(&roughing, 0.0, |p| {
                crate::rework::cuts_any(&kr, p, &to_turn)
            });
            let excess = crate::simulate::remove(&to_turn, &[(kr.clone(), roughing.clone())]);
            if let Some(p) = crate::rework::contour_where_it_cuts(
                &cs_r,
                &chain,
                &kr,
                &excess,
                rough_data.feed_per_rev,
                home,
                false,
            ) {
                roughing.append(&p);
            }
        } else {
            let contour = ops::contour_pass(&cs_r, &chain, rough_data.feed_per_rev, home);
            roughing.append(&walls_first(
                &cs_r,
                &chain,
                contour,
                &roughing,
                gr,
                &rough_data,
                None,
                &faced,
            ));
        }
        let (roughing, rough_data) = guard(
            &cutting_outline(gr),
            &rough_data,
            &roughing,
            Some((rough.tool, &kr)),
            &chip_log,
        );
        let after_roughing = crate::simulate::remove(&faced, &[(kr.clone(), roughing.clone())]);
        push(
            OperationKind::RoughTurning,
            rough.tool,
            false,
            rough_data,
            constant_speed(&rough_data),
            roughing,
            kr.clone(),
            gr.nose_radius,
            format!(
                "strongest edge (εr {:.0}°); {}passes of ≤ {:.2} mm, {:.2} mm left for \
             finishing",
                gr.included_angle_deg,
                // the default keeps the wording recorded programs carry in their comments
                match strategy {
                    RoughingStrategy::Longitudinal => "",
                    RoughingStrategy::Transverse => "transverse ",
                },
                rough_data.depth_of_cut,
                allowance
            ),
        );

        // 3b. rest roughing: where the roughing tool's holder kept it out (a pocket behind a
        // collar, under the holder's trailing clearance) and the finishing tool reaches, the
        // finishing tool roughs first, so that its finishing cut stays at the allowance
        let cs_rest = ConfigSpace::with_holder(
            &turned_around(allowance),
            &kf,
            &finish.tool.holder_parts(),
            gf.nose_radius,
        );
        let top_r = wp.stock_radius + gr.nose_radius.max(gf.nose_radius) + CLEARANCE;
        let lowest = |cs: &ConfigSpace, z: f64, rn: f64| {
            cs.free_intervals_at_z(z, rn, top_r)
                .first()
                .map(|&(lo, _)| lo - rn)
        };
        // (not in the outer grooves: their blades cut them after finishing)
        let in_groove = |z: f64| {
            req.features.iter().any(|f| {
                f.kind == FeatureKind::Groove
                    && f.side == Side::Outer
                    && z >= f.z_back - 1.0
                    && z <= f.z_front + 1.0
            })
        };
        // the lowest each reaches, every half millimetre; the finishing tool's taken as the
        // highest within a millimetre either way, so that a shoulder (which the smaller nose
        // merely comes closer to) does not count, only a stretch the roughing tool missed
        let mut samples = Vec::new();
        let mut z = -0.5;
        while z > wp.remnant_start() {
            if !in_groove(z) {
                // (after transverse passes, the lower of what they and the contour reached)
                let reached = lowest(&cs_r, z, gr.nose_radius).map(|a| {
                    standing
                        .as_ref()
                        .map(|s| s.top_at(z))
                        .filter(|t| t.is_finite())
                        .map_or(a, |t| a.min(t))
                });
                samples.push((z, reached, lowest(&cs_rest, z, gf.nose_radius)));
            }
            z -= 0.5;
        }
        let left = samples
            .iter()
            .filter_map(|&(z, a, _)| {
                let b = samples
                    .iter()
                    .filter(|s| (s.0 - z).abs() <= 1.0 + 1e-9)
                    .map(|s| s.2)
                    .try_fold(f64::NEG_INFINITY, |m, b| b.map(|b| m.max(b)))?;
                Some(a? - b)
            })
            .fold(0.0_f64, f64::max);
        if left > finish_data.depth_of_cut {
            let rest_data = data_for(OperationKind::RoughTurning, finish.tool, d_stock);
            let rhome = Zr::new(home.z, wp.stock_radius + gf.nose_radius + CLEARANCE);
            let mut rest = ops::rough_pockets_with_holder(
                &cs_rest,
                &kf,
                &finish.tool.holder_parts(),
                &after_roughing,
                wp.stock_radius,
                0.0,
                wp.remnant_start(),
                gf.nose_radius,
                gf.nose_radius,
                rest_data.depth_of_cut,
                rest_data.feed_per_rev,
            );
            let to_turn =
                only_changes.then(|| after_roughing.difference(&turned_around(allowance)));
            if let Some(m) = &to_turn {
                rest = filter_rough_passes(&rest, 0.0, |p| crate::rework::cuts_any(&kf, p, m));
            }
            if let Some(chain) = ops::contour_chain(&cs_rest, r_start, wp.remnant_start() + 1.0) {
                let feed = rest_data.feed_per_rev;
                let pass = match &to_turn {
                    Some(m) => {
                        let excess = crate::simulate::remove(m, &[(kf.clone(), rest.clone())]);
                        crate::rework::contour_where_it_cuts(
                            &cs_rest, &chain, &kf, &excess, feed, rhome, false,
                        )
                    }
                    None => Some(ops::contour_pass(&cs_rest, &chain, feed, rhome)),
                };
                if let Some(pass) = pass {
                    rest.append(&pass);
                }
            }
            let (rest, rest_data) = guard(
                &cutting_outline(gf),
                &rest_data,
                &rest,
                Some((finish.tool, &kf)),
                &chip_log,
            );
            push(
                OperationKind::RoughTurning,
                finish.tool,
                false,
                rest_data,
                constant_speed(&rest_data),
                rest,
                kf.clone(),
                gf.nose_radius,
                format!(
                    "rest roughing: up to {left:.2} mm the roughing holder cannot reach, \
                 passes of ≤ {:.2} mm",
                    rest_data.depth_of_cut
                ),
            );
        }
    }
    // 4. rough boring, planned mirrored like external turning
    // a bar must pass the library's minimum bore (a hard limit) and, with its envelope,
    // clear the wall of the first section it has to bore; how far it gets behind that one
    // its space decides (`bar_space`), and what it leaves is reported per section
    let mut bars: Vec<&Turning<'_>> = Vec::new();
    if let Some(r0) = bore_from {
        // the floor of a groove is the grooving blade's work, not the bar's (#681)
        let in_groove = |s: &crate::bore::BoreSection| {
            req.features.iter().any(|f| {
                f.kind == FeatureKind::Groove
                    && f.side == Side::Inner
                    && s.z_front <= f.z_front + 1e-3
                    && s.z_back >= f.z_back - 1e-3
            })
        };
        let to_bore: Vec<_> = bore_sections(bore)
            .into_iter()
            .filter(|s| s.radius > r0 + MODEL_TOL && !in_groove(s))
            .collect();
        let z_floor = bore_z_limit.unwrap_or(f64::NEG_INFINITY);
        let mut rejected = Vec::new();
        for b in internal.iter().filter(|b| b.min_bore <= 2.0 * r0 + 1e-9) {
            match crate::bore::bar_section_conflict(
                b.tool,
                b.geometry.nose_radius,
                &bore.inner,
                &to_bore[..to_bore.len().min(1)],
                z_floor,
            ) {
                Some((s, c)) => rejected.push(format!(
                    "{}: the bar's envelope reaches r {:.3} at z {:.2} (tip at z {:.2}), beyond \
                     the wall r {:.3} of the Ø{:.3} section (z {:.2} … {:.2}); not used for boring",
                    b.tool.name,
                    c.bar_radius,
                    c.z_at,
                    c.z_tip,
                    c.wall_radius,
                    s.diameter(),
                    s.z_back,
                    s.z_front
                )),
                None => bars.push(b),
            }
        }
        for m in rejected {
            warnings.push(if bars.is_empty() {
                Finding::incomplete(m)
            } else {
                Finding::info(m)
            });
        }
    }
    let solid_face = wp.clone(); // with the recesses of 7b filled
                                 // where each bar stops: at the drill's end, or where what holds it meets the work
    let turret_limits: Vec<(&str, Option<f64>)> = {
        let standing = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
        let widest = bore.inner.iter().map(|q| q.r).fold(0.0, f64::max);
        let bars = bars.iter().map(|b| {
            let z = crate::neighbours::bar_reach(
                b.tool,
                req.tools,
                req.machine,
                &standing,
                [bore_from.unwrap_or(widest), widest],
                [home.z, -wp.length - 1.0],
            );
            // the front of the insert, not its nose centre
            let front = z.map(|z| z - b.geometry.nose_radius);
            (b.tool.id.as_str(), front)
        });
        bars.collect()
    };
    let bar_limit = |tool: &Tool| -> Option<f64> {
        let held = turret_limits.iter().find(|(id, _)| *id == tool.id);
        let held = held.and_then(|(_, z)| *z);
        bore_z_limit.into_iter().chain(held).reduce(f64::max)
    };
    let boring_obstacle = |tool: &Tool, allow: f64| {
        let mut obs = solid_face.protected_for_boring(allow);
        if let Some(z_lim) = bar_limit(tool) {
            obs = obs.union(&MultiPolygon(vec![crate::config::rect(
                solid_face.stock_back() - 1.0,
                z_lim,
                -solid_face.stock_radius - 1.0,
                solid_face.stock_radius + 1.0,
            )]));
        }
        obs
    };
    // the bore's contour, up to the axis or to where the insert's heel or the bar meets the
    // far wall
    let bore_chain = |cs: &ConfigSpace,
                      k: &[Zr],
                      tool: &Tool,
                      allow: f64,
                      r_start: f64,
                      z_end: f64,
                      r_stop: f64| {
        let near =
            boring_obstacle(tool, allow).intersection(&MultiPolygon(vec![crate::config::rect(
                -1e4, 1e4, -1e4, 0.0,
            )]));
        ops::contour_chain_until(cs, r_start, z_end, r_stop)
            .map(|c| ops::stop_at_far_wall(&bar_space(&near, k, tool), c))
    };
    // where the finishing contour of a bar of geometry `g` starts and ends: `(r_start, z_end,
    // r_stop)`
    let bore_ends = |tool: &Tool, g: &intuicam_tooling::CuttingGeometry, r0: f64| {
        let limit = bar_limit(tool);
        let rb = wp.front_bore_radius;
        let face = (wp.front_outer_radius - rb).max(0.0);
        let r_start = -(rb + face.min(2.0) / 2.0);
        let (raw_z_end, r_stop) = if bore.through_bore {
            (-wp.length - g.nose_radius - 0.5, f64::INFINITY)
        } else {
            (wp.remnant_start(), -0.3)
        };
        let z_end = limit.map_or(raw_z_end, |z| raw_z_end.max(z));
        // Where the drill stopped short, the obstacle closes the bore with a wall across
        // the whole diameter at the limit, and the contour cannot reach `z_end` past it:
        // it ends where the wall meets the drilled hole (r0), below which the drill has
        // cleared. Never past the axis in any case: a contour that ran on down the wall
        // would cross it and trace the mirrored bore (issue #190).
        let r_stop = if limit.is_some_and(|z| z > raw_z_end) {
            r_stop.min(-r0)
        } else {
            r_stop.min(-0.3)
        };
        (r_start, z_end, r_stop)
    };
    // Bars that reach as much of the bore as the best of them: the back of a thick one meets
    // the far wall before its tip is at the middle of a flat bottom, or in a wider section
    // behind a neck. Told by what their contours leave of a thin skin on the wall.
    let reaching = |bars: &[Turning<'_>], r0: f64| -> Vec<bool> {
        const SKIN: f64 = 0.2;
        // a millimetre of wall: more than nose radii differ by in the corners
        const SAME: f64 = SKIN;
        if bars.len() < 2 {
            return vec![true; bars.len()];
        }
        let near = |allow: f64| {
            let wall = solid_face.protected_for_boring(allow);
            wall.intersection(&MultiPolygon(vec![crate::config::rect(
                -wp.length, 0.0, -1e4, 0.0,
            )]))
        };
        let standing = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
        let skin = mirror(&near(SKIN).difference(&near(0.0))).intersection(&standing);
        let left: Vec<f64> = bars
            .iter()
            .map(|b| {
                let k = turning_outline(&b.geometry);
                let cs = bar_space(&boring_obstacle(b.tool, 0.0), &k, b.tool);
                let (r_start, z_end, r_stop) = bore_ends(b.tool, &b.geometry, r0);
                let chain = bore_chain(&cs, &k, b.tool, 0.0, r_start, z_end, r_stop);
                let mut path = Toolpath::new(Zr::new(0.0, r_start));
                for q in chain.iter().flatten() {
                    path.feed(*q, 1.0);
                }
                let cut =
                    crate::simulate::remove(&skin, &[(mirror_outline(&k), mirror_path(&path))]);
                cut.unsigned_area()
            })
            .collect();
        let best = left.iter().copied().fold(f64::INFINITY, f64::min);
        left.iter().map(|l| *l <= best + SAME).collect()
    };
    let warnings_late: std::cell::RefCell<Vec<Finding>> = std::cell::RefCell::new(Vec::new());
    let bar_pair = bore_from.and_then(|r0| {
        let owned: Vec<Turning<'_>> = bars.iter().map(|b| (*b).clone()).collect();
        let deepest: Vec<Turning<'_>> = owned
            .iter()
            .zip(reaching(&owned, r0))
            .filter(|(_, reaches)| *reaches)
            .map(|(b, _)| b.clone())
            .collect();
        let chosen = |id: Option<&str>, kind: OperationKind| -> Option<&Turning<'_>> {
            let id = id?;
            let found = owned.iter().find(|b| b.tool.id == id);
            if found.is_none() {
                let why = match internal.iter().find(|b| b.tool.id == id) {
                    Some(b) if b.min_bore > 2.0 * r0 + 1e-9 => format!(
                        "its minimum bore Ø{:.1} exceeds the Ø{:.3} hole",
                        b.min_bore,
                        2.0 * r0
                    ),
                    _ => "its envelope does not clear the bore sections".to_string(),
                };
                warnings_late.borrow_mut().push(Finding::incomplete(format!(
                    "{}: tool {id} cannot be used, {why}; the planner's bar is kept",
                    kind.label()
                )));
            }
            found
        };
        let br =
            chosen(rough_bore_pref, OperationKind::RoughBoring).or_else(|| pick_rough(&deepest))?;
        let bf = chosen(finish_bore_pref, OperationKind::FinishBoring)
            .or_else(|| pick_finish(&deepest))?;
        Some((
            r0,
            (br.tool, br.geometry.clone()),
            (bf.tool, bf.geometry.clone()),
        ))
    });
    warnings.append(&mut warnings_late.borrow_mut());
    let remaining_excess = || {
        let cuts = cut_log.borrow();
        crate::simulate::remove(&wp.stock(), &cuts).difference(&wp.part())
    };
    // how far a bar's tip pulls back from the wall of the drilled hole
    let bore_depth = bore.inner.iter().map(|q| -q.z).fold(0.0, f64::max);
    let bar_lift = |tool: &Tool, r0: f64| crate::bore::bar_lift(tool, r0, bore_depth);
    let mut bore_finish = None;
    // boring only what is wider than the bore that is there
    let only_widens = wp.initial_stock.is_some() || bore_kept;
    if let Some((r0, (br_tool, gbr), (bf_tool, gbf))) = bar_pair {
        let d_bore = 2.0 * min_bore_radius(bore).unwrap_or(r0);
        let br_data = data_over(OperationKind::RoughBoring, br_tool, d_bore, false);
        let bf_data = data_over(OperationKind::FinishBoring, bf_tool, d_bore, false);
        let b_allow = bf_data.depth_of_cut.min(br_data.depth_of_cut / 2.0);
        let kbr = turning_outline(&gbr);
        let cs = bar_space(&boring_obstacle(br_tool, b_allow), &kbr, br_tool);
        let z_bore_back =
            bar_limit(br_tool).map_or(wp.remnant_start(), |z| wp.remnant_start().max(z));
        // no pass lies outside the widest section: past a shallow recess the way is
        // free again beside the part, and passes would follow it outwards (#526)
        let widest = -bore.inner.iter().map(|q| q.r).fold(r0, f64::max);
        let along = |z_limit: f64| {
            ops::rough_turn(
                &cs,
                -r0,
                0.0,
                z_limit,
                gbr.nose_radius,
                widest,
                br_data.depth_of_cut,
                br_data.feed_per_rev,
            )
        };
        let bhome = Zr::new(home.z, -r0 + gbr.nose_radius + bar_lift(br_tool, r0));
        let mut rough_path = along(z_bore_back);
        let standing = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
        if bar_hits(br_tool, &kbr, &rough_path, &standing) {
            // the cone the drill's point left on a flatter bottom
            let cone = standing
                .intersection(&MultiPolygon(vec![crate::config::rect(
                    -wp.length, 0.0, 0.0, r0,
                )]))
                .difference(&boring_obstacle(br_tool, b_allow));
            let mouth = cone
                .iter()
                .filter(|q| q.unsigned_area() > 1e-3)
                .flat_map(|q| q.exterior().coords())
                .map(|c| c.x)
                .fold(f64::NEG_INFINITY, f64::max);
            let ahead = br_tool
                .holder_parts()
                .iter()
                .flatten()
                .map(|q| q.z)
                .fold(f64::INFINITY, f64::min)
                + gbr.nose_radius;
            let step = (ahead - BAR_OVER_FLOOR).min(br_data.depth_of_cut);
            if mouth.is_finite() && step > 0.0 {
                let to_mouth = along(z_bore_back.max(mouth + gbr.nose_radius));
                rough_path = by_reach(br_tool, &kbr, &to_mouth, &standing);
                rough_path.append(&ops::rough_floor(
                    &cs,
                    &mirror(&cone),
                    mouth,
                    r0,
                    widest,
                    gbr.nose_radius,
                    step,
                    br_data.feed_per_rev,
                    bhome,
                ));
            } else {
                rough_path = by_reach(br_tool, &kbr, &rough_path, &standing);
            }
        }
        let (r_start, z_end, r_stop) = bore_ends(br_tool, &gbr, r0);
        let chain = bore_chain(&cs, &kbr, br_tool, b_allow, r_start, z_end, r_stop);
        let rough_bore_path = if only_widens {
            let mut full = rough_path.clone();
            if let Some(ref ch) = chain {
                full.append(&ops::contour_pass(&cs, ch, br_data.feed_per_rev, bhome));
            }
            let excess = remaining_excess();
            let kbr_real = mirror_outline(&kbr);
            let swept = crate::simulate::swept(&kbr_real, &mirror_path(&full)).0;
            if excess.intersection(&swept).unsigned_area() <= 0.01 {
                None
            } else {
                let z_start = gbr.nose_radius + CLEARANCE;
                let mut filtered = filter_rough_passes(&rough_path, z_start, |pass| {
                    let pass_swept = crate::simulate::swept(&kbr_real, &mirror_path(pass)).0;
                    excess.intersection(&pass_swept).unsigned_area() > 0.01
                });
                if let Some(ref ch) = chain {
                    if let Some(contour) = trim_bore_contour(
                        &cs,
                        ch,
                        &kbr,
                        &wp.part(),
                        br_data.feed_per_rev,
                        bhome,
                        &excess,
                        0.01,
                    ) {
                        if filtered.moves.is_empty() {
                            filtered = contour;
                        } else {
                            filtered.append(&contour);
                        }
                    }
                }
                (!filtered.moves.is_empty()).then_some(filtered)
            }
        } else {
            let mut full = rough_path;
            if let Some(ch) = chain {
                let contour = ops::contour_pass(&cs, &ch, br_data.feed_per_rev, bhome);
                full.append(&walls_first(
                    &cs,
                    &ch,
                    contour,
                    &full,
                    &gbr,
                    &br_data,
                    Some(r0),
                    &crate::simulate::remove(&wp.stock(), &cut_log.borrow()),
                ));
            }
            Some(full)
        };
        if let Some(path) = rough_bore_path.filter(|p| !p.moves.is_empty()) {
            let br_data = data_for(OperationKind::RoughBoring, br_tool, d_bore);
            let (path, br_data) = guard(
                &mirror_outline(&cutting_outline(&gbr)),
                &br_data,
                &mirror_path(&path),
                None,
                &chip_log,
            );
            push(
                OperationKind::RoughBoring,
                br_tool,
                true,
                br_data,
                constant_speed(&br_data),
                path,
                mirror_outline(&kbr),
                gbr.nose_radius,
                format!(
                    "boring bar for ≥ Ø{:.0}; passes of ≤ {:.2} mm from the Ø{:.1} drilled hole",
                    d_bore.min(2.0 * r0),
                    br_data.depth_of_cut,
                    2.0 * r0
                ),
            );
        } else if !only_widens {
            let _ = data_for(OperationKind::RoughBoring, br_tool, d_bore);
        }
        bore_finish = Some((bf_tool, gbf, bf_data, r_start, z_end, r_stop, r0));
    }

    // 5a. finish facing: the roughing feed's marks go, before the contour that starts on
    // the face
    if let Some((tool, c, path, k, reason)) = finish_face {
        push(
            OperationKind::FinishFacing,
            tool.tool,
            false,
            c,
            constant_speed(&c),
            path,
            k,
            tool.geometry.nose_radius,
            reason,
        );
    }

    if !hold.sections {
        // 5. finish turning
        let cs_f = ConfigSpace::with_holder(
            &turned_around(0.0),
            &kf,
            &finish.tool.holder_parts(),
            gf.nose_radius,
        );
        let chain = ops::contour_chain(&cs_f, r_start, wp.remnant_start() + 1.0)
            .ok_or_else(|| PlanError::NoContour("finishing".into()))?;
        let fhome = Zr::new(home.z, wp.stock_radius + gf.nose_radius + CLEARANCE);
        let standing = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
        let mut finishing = if only_changes {
            crate::rework::contour_where_it_cuts(
                &cs_f,
                &chain,
                &kf,
                &remaining_excess().difference(&turned_around(0.0)),
                finish_data.feed_per_rev,
                fhome,
                second_setup,
            )
            .unwrap_or_else(|| Toolpath::new(fhome))
        } else {
            walls_first(
                &cs_f,
                &chain,
                ops::contour_pass(&cs_f, &chain, finish_data.feed_per_rev, fhome),
                &Toolpath::new(fhome),
                gf,
                &finish_data,
                None,
                &standing,
            )
        };
        slow_down_on_fits(&mut finishing, gf.nose_radius, false, &outer_marks);
        let (finishing, finish_data) = guard(
            &cutting_outline(gf),
            &finish_data,
            &finishing,
            Some((finish.tool, &kf)),
            &chip_log,
        );
        push(
            OperationKind::FinishTurning,
            finish.tool,
            false,
            finish_data,
            constant_speed(&finish_data),
            finishing,
            kf.clone(),
            gf.nose_radius,
            with_fits(
                format!(
                    "best access (εr {:.0}°); feed {:.3} mm/rev for Ra {:.1} µm with rε {:.1} \
                 (Ra = f²/(32 rε))",
                    gf.included_angle_deg,
                    finish_data.feed_per_rev,
                    finish_data.expected_ra_um.unwrap_or(f64::NAN),
                    gf.nose_radius
                ),
                &outer_fits,
            ),
        );

        // 5b. what that tool cannot reach, with the second one: levels down to the finishing
        // allowance, then the contour from corner to corner where it still cuts, so that the
        // two tools hand over where a step does not show (#703)
        if let Some(second) = (setup_opts.second_finisher.as_deref())
            .and_then(|id| external.iter().find(|t| t.tool.id == id))
        {
            let (tool, g) = (second.tool, &second.geometry);
            let k = turning_outline(g);
            let holder = tool.holder_parts();
            let d = 2.0 * req.profile.max_radius;
            let shome = Zr::new(home.z, wp.stock_radius + g.nose_radius + CLEARANCE);
            let nose = g.nose_radius;

            let standing = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
            let cs = ConfigSpace::with_holder(&turned_around(allowance), &k, &holder, nose);
            let c = data_for(OperationKind::RoughTurning, tool, d);
            let levels = ops::rough_pockets_with_holder(
                &cs,
                &k,
                &holder,
                &standing,
                wp.stock_radius,
                0.0,
                wp.remnant_start(),
                nose,
                nose,
                c.depth_of_cut,
                c.feed_per_rev,
            );
            let to_turn = standing.difference(&turned_around(allowance));
            let levels =
                filter_rough_passes(&levels, 0.0, |p| crate::rework::cuts_any(&k, p, &to_turn));
            let edges = cutting_outline(g);
            if !levels.moves.is_empty() {
                let (path, c) = guard(&edges, &c, &levels, Some((tool, &k)), &chip_log);
                push(
                    OperationKind::RoughTurning,
                    tool,
                    false,
                    c,
                    constant_speed(&c),
                    path,
                    k.clone(),
                    nose,
                    format!(
                        "what the first tool cannot reach, passes of ≤ {:.2} mm",
                        c.depth_of_cut
                    ),
                );
            }

            let cs = ConfigSpace::with_holder(&turned_around(0.0), &k, &holder, nose);
            let c = data_for(OperationKind::FinishTurning, tool, d);
            let path = ops::contour_chain(&cs, r_start, wp.remnant_start() + 1.0).and_then(|ch| {
                let excess = remaining_excess().difference(&turned_around(0.0));
                let feed = c.feed_per_rev;
                crate::rework::contour_where_it_cuts(&cs, &ch, &k, &excess, feed, shome, true)
            });
            if let Some(mut path) = path {
                slow_down_on_fits(&mut path, nose, false, &outer_marks);
                let (path, c) = guard(&edges, &c, &path, Some((tool, &k)), &chip_log);
                push(
                    OperationKind::FinishTurning,
                    tool,
                    false,
                    c,
                    constant_speed(&c),
                    path,
                    k,
                    nose,
                    "neutral, for the walls the first tool cannot follow".to_string(),
                );
            }
        }
    }
    // 6. finish boring
    // the bar for rest boring: among the bars that pass the minimum bore and clear every
    // wall, one of smaller nose radius than the finishing bar's (and reaching a square
    // shoulder if that one does), the smallest; it cuts what the nose radius left in the
    // corners, only if the simulation finds any
    type RestBar<'t> = (&'t Tool, intuicam_tooling::CuttingGeometry);
    let mut rest_bar: Option<RestBar<'_>> = None;
    if let Some((ft, g, ..)) = &bore_finish {
        let main_square = g.entering_angle_deg >= 90.0 - 1e-9;
        rest_bar = bars
            .iter()
            .filter(|b| {
                b.tool.id != ft.id
                    && b.geometry.nose_radius < g.nose_radius - 1e-6
                    && (squares_shoulders(b) || !main_square)
            })
            .min_by(|a, b| a.geometry.nose_radius.total_cmp(&b.geometry.nose_radius))
            .map(|b| (b.tool, b.geometry.clone()));
    }
    let main_bore_nose = bore_finish.as_ref().map(|b| b.1.nose_radius);
    let mut rest_geometry = None;
    if let Some((tool, g, c, r_start, z_end, r_stop, r0)) = bore_finish {
        rest_geometry = Some((r_start, z_end, r_stop, r0, c));
        let k = turning_outline(&g);
        let cs = bar_space(&boring_obstacle(tool, 0.0), &k, tool);
        if let Some(chain) = bore_chain(&cs, &k, tool, 0.0, r_start, z_end, r_stop) {
            let bhome = Zr::new(home.z, -r0 + g.nose_radius + bar_lift(tool, r0));
            let standing = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
            let finish_bore_path = if only_widens {
                let excess = remaining_excess();
                trim_bore_contour(
                    &cs,
                    &chain,
                    &k,
                    &wp.part(),
                    c.feed_per_rev,
                    bhome,
                    &excess,
                    1e-4,
                )
            } else {
                Some(walls_first(
                    &cs,
                    &chain,
                    ops::contour_pass(&cs, &chain, c.feed_per_rev, bhome),
                    &Toolpath::new(bhome),
                    &g,
                    &c,
                    Some(r0),
                    &standing,
                ))
            };
            if let Some(path) = finish_bore_path.filter(|p| !p.moves.is_empty()) {
                let d_bore = 2.0 * min_bore_radius(bore).unwrap_or(r0);
                let c = data_for(OperationKind::FinishBoring, tool, d_bore);
                let mut path = mirror_path(&path);
                slow_down_on_fits(&mut path, g.nose_radius, true, &inner_marks);
                let (path, c) = guard(
                    &mirror_outline(&cutting_outline(&g)),
                    &c,
                    &path,
                    None,
                    &chip_log,
                );
                push(
                    OperationKind::FinishBoring,
                    tool,
                    true,
                    c,
                    constant_speed(&c),
                    path,
                    mirror_outline(&k),
                    g.nose_radius,
                    with_fits(
                        format!(
                            "bore contour; feed {:.3} mm/rev for Ra {:.1} µm",
                            c.feed_per_rev,
                            c.expected_ra_um.unwrap_or(f64::NAN)
                        ),
                        &inner_fits,
                    ),
                );
            } else if !only_widens {
                let d_bore = 2.0 * min_bore_radius(bore).unwrap_or(r0);
                let _ = data_for(OperationKind::FinishBoring, tool, d_bore);
            }
        } else {
            warnings.push(Finding::incomplete("could not trace the bore contour"));
        }
    } else if !inner_fits.is_empty() {
        warnings.push(Finding::quality(format!(
            "{}: the bore is not finish-bored, so its tolerance is not held",
            inner_fits.join(", ")
        )));
    }

    // 7. grooves, with grooving blades and, outside, parting blades (a parting tool also
    // plunges grooves: "ab- und einstechen")
    let blades: Vec<(&Tool, f64, f64, f64, bool)> = req
        .tools
        .tools
        .iter()
        .filter_map(|t| match t.kind {
            ToolKind::Grooving {
                width,
                corner_radius,
                max_depth,
                internal,
                ..
            } => Some((t, width, corner_radius, max_depth, internal)),
            ToolKind::Parting {
                width, max_depth, ..
            } => {
                let rc = t.geometry().map_or(0.0, |g| g.nose_radius);
                Some((t, width, rc, max_depth, false))
            }
            _ => None,
        })
        .collect();
    let blades: Vec<_> = match groove_tool {
        Some(id) => blades.into_iter().filter(|b| b.0.id == id).collect(),
        None => blades,
    };
    // per blade: tool, path, outline, corner radius, cutting data, notes; internal
    // grooves are planned mirrored, like boring, and mirrored back when pushed
    type GrooveJob<'t> = (&'t Tool, Toolpath, Vec<Zr>, f64, CuttingData, Vec<String>);
    let mut grooving: Vec<GrooveJob<'_>> = Vec::new();
    let mut uncut_grooves: Vec<[f64; 4]> = Vec::new();
    let mut groove_allowances: Vec<[f64; 4]> = Vec::new();
    let groove_excess = (wp.initial_stock.is_some()
        && req.features.iter().any(|f| f.kind == FeatureKind::Groove))
    .then(remaining_excess);
    for f in req
        .features
        .iter()
        .filter(|f| f.kind == FeatureKind::Groove)
    {
        let width = f.z_front - f.z_back;
        let inside = f.side == Side::Inner;
        // a second setup holds the part from the jaws' face back: an outside groove
        // there is under or behind the jaws, out of the blade's reach (#303)
        if !inside && wp.initial_stock.is_some() && f.z_back < wp.remnant_start() - 1e-6 {
            let rim = f.d_front.max(f.d_back) / 2.0;
            let slot = MultiPolygon(vec![crate::config::rect(f.z_back, f.z_front, 0.0, rim)]);
            let left = wp
                .stock()
                .intersection(&slot)
                .difference(&wp.part())
                .unsigned_area();
            if left > 0.05 {
                warnings.push(Finding::incomplete(format!(
                    "the {width:.2} mm groove at z {:.2} is left uncut: it lies behind \
                     z {:.2}, under the jaws of this setup ({left:.2} mm² stays in it)",
                    f.z_front,
                    wp.remnant_start()
                )));
            }
            continue;
        }
        if let Some(ref excess) = groove_excess {
            let slot = if inside {
                let min_rim = f.d_front.min(f.d_back) / 2.0;
                let max_floor = f.d_front.max(f.d_back) / 2.0 + f.depth;
                crate::config::rect(f.z_back - 0.1, f.z_front + 0.1, min_rim, max_floor + 0.1)
            } else {
                let floor = f.d_front.min(f.d_back) / 2.0 - f.depth;
                let max_rim = f.d_front.max(f.d_back) / 2.0;
                crate::config::rect(f.z_back - 0.1, f.z_front + 0.1, floor - 0.1, max_rim)
            };
            if excess.intersection(&slot).unsigned_area() <= 0.01 {
                continue;
            }
        }
        // a blade as wide as the groove within the width tolerance makes it in one
        // plunge; it is planned at the measured width so it fits between the walls
        let tol = req.quality.tolerance_at(width);
        // Outside, the blade comes down past the higher rim: an undercut under a
        // shoulder (#207) is as deep, for the blade, as from the shoulder's top to the
        // floor, and a holder head wider than the slot must stay above that top. The
        // groove's own depth is taken from its lower rim (`features::groove_at`).
        let reach_needed = if inside {
            f.depth
        } else {
            f.depth + (f.d_front - f.d_back).abs() / 2.0
        };
        let wide_enough = |(_, w, _, _, internal): &&(&Tool, f64, f64, f64, bool)| {
            *internal == inside && *w <= width + tol
        };
        let down_to_the_floor = |w: f64, rc: f64, parts: &[Vec<Zr>]| {
            let floor = f.d_front.min(f.d_back) / 2.0 - f.depth;
            let top = f.d_front.max(f.d_back) / 2.0;
            let w_plan = w.min(width - 2.0 * MODEL_TOL);
            let shift = (w - w_plan) / 2.0;
            let k_plan: Vec<Zr> = blade_outline(w_plan, rc, top - floor + 5.0)
                .into_iter()
                .map(|q| Zr::new(q.z + shift, q.r))
                .collect();
            let cs = ConfigSpace::with_axial_holder(&wp.protected(0.0), &k_plan, parts);
            let r_top = top + rc + CLEARANCE;
            // a half circle in a half circle of its size, both as polygons, meet at their
            // steep sides first: that lifts the blade by some 0.02 mm
            let lift = if rc >= w / 2.0 - 1e-6 {
                (req.quality.tolerance_at(f.depth) / 2.0).min(0.03)
            } else {
                1e-3
            };
            ops::groove_positions(f.z_back + MODEL_TOL, f.z_front - MODEL_TOL, w_plan, rc)
                .into_iter()
                .map(|z| z - shift)
                .all(|z| {
                    cs.free_intervals_at_z(z, r_top - 1000.0, r_top)
                        .first()
                        .is_some_and(|&(lo, hi)| {
                            hi >= r_top - 1e-9 && lo <= floor + rc + MODEL_TOL + lift
                        })
                })
        };
        // A blade whose holder is modelled is held to that body instead: every plunge
        // must reach the floor with the holder clear of the part beside the slot. A
        // head that widens only away from its corner (the measured QA1212R-03) then
        // goes down beside a shoulder at the groove's back wall.
        let reaches = |tool: &Tool, w: f64, rc: f64, max_depth: f64| {
            if inside {
                return max_depth >= reach_needed - 1e-9
                    && crate::bore::groove_bar_fits(
                        tool,
                        rc,
                        &profile.inner,
                        &ops::groove_positions(f.z_back, f.z_front, w.min(width), rc),
                        f.d_front.max(f.d_back) / 2.0 + f.depth,
                    );
            }
            let parts = tool.holder_parts();
            if parts.is_empty() {
                return max_depth >= reach_needed - 1e-9;
            }
            max_depth >= f.depth - 1e-9 && down_to_the_floor(w, rc, &parts)
        };
        let Some(&(tool, w, rc, _, _)) = blades
            .iter()
            .filter(wide_enough)
            .filter(|(t, w, rc, depth, _)| reaches(t, *w, *rc, *depth))
            // the widest blade; of equal ones a grooving blade before a parting blade
            .max_by(|a, b| {
                let grooving = |t: &Tool| matches!(t.kind, ToolKind::Grooving { .. });
                a.1.total_cmp(&b.1).then(grooving(a.0).cmp(&grooving(b.0)))
            })
        else {
            let longest = blades
                .iter()
                .filter(wide_enough)
                .map(|b| b.3)
                .fold(None, |m: Option<f64>, d| Some(m.map_or(d, |m| m.max(d))));
            match longest {
                Some(reach) if !inside => {
                    let floor = f.d_front.min(f.d_back) / 2.0 - f.depth;
                    uncut_grooves.push([f.z_back, f.z_front, floor, f.d_front.max(f.d_back) / 2.0]);
                    // no blade gets down even without its holder: its corners are in the way
                    let form = reach >= reach_needed - 1e-9
                        && (blades.iter().filter(wide_enough))
                            .all(|b| !down_to_the_floor(b.1, b.2, &[]));
                    if form {
                        // a blade with a full radius plunges into a round floor of its size
                        let round = ROUND_BLADE_RADII.into_iter().rev().find(|r| {
                            2.0 * r <= width + tol && down_to_the_floor(2.0 * r, *r, &[])
                        });
                        let blade = round.map(|radius| MissingTool::RoundGrooving {
                            radius,
                            // the rim of a round groove is read a little low: half
                            // millimetres, as blades are sold
                            depth: (2.0 * reach_needed).ceil() / 2.0,
                        });
                        let hint = blade.map_or(String::new(), |t| format!(". A {t} would cut it"));
                        missing_tool = missing_tool.or(blade);
                        warnings.push(Finding::incomplete(format!(
                            "the {width:.2} mm groove at z {:.2} is left uncut: its floor is \
                             round or narrower than its mouth, and the corners of every blade \
                             that fits would cut into the part; it needs a form tool{hint}",
                            f.z_front
                        )));
                        continue;
                    }
                    warnings.push(Finding::incomplete(format!(
                        "the {width:.2} mm groove at z {:.2} is left uncut: its floor lies \
                         {reach_needed:.2} mm below the higher rim, and the longest blade \
                         that fits reaches {reach:.2} mm before its holder widens",
                        f.z_front
                    )));
                }
                _ => {
                    if inside {
                        // the undercut still stands as bar, from the smaller bore at
                        // its rims out to its floor: a thread's run-out must stop
                        // short of it as outside (#207)
                        let rim = f.d_front.min(f.d_back) / 2.0;
                        let floor = f.d_front.max(f.d_back) / 2.0 + f.depth;
                        uncut_grooves.push([f.z_back, f.z_front, rim, floor]);
                    } else {
                        // released uncut (#208), and kept out of the turning passes'
                        // rest machining like an undercut no blade reaches (#207, #321)
                        let floor = f.d_front.min(f.d_back) / 2.0 - f.depth;
                        uncut_grooves.push([
                            f.z_back,
                            f.z_front,
                            floor,
                            f.d_front.max(f.d_back) / 2.0,
                        ]);
                    }
                    warnings.push(Finding::incomplete(format!(
                        "no {}grooving blade fits the {width:.2} mm groove at z {:.2}",
                        if inside { "internal " } else { "" },
                        f.z_front
                    )));
                }
            }
            continue;
        };
        // where the blade starts: outside it comes down from above, so above the larger
        // rim; inside it runs in along the bore, so within the narrowest bore in front
        let rim = if inside {
            profile
                .inner
                .iter()
                .filter(|q| q.z >= f.z_front - 1e-6)
                .map(|q| q.r)
                .fold(f.d_front / 2.0, f64::min)
        } else {
            f.d_front.max(f.d_back) / 2.0
        };
        // in a solid bar the blade would run into the core (#681)
        let solid = holes.is_empty() && wp.initial_stock.is_none();
        if inside && solid && wp.stock_inner_radius < rim - MODEL_TOL {
            warnings.push(Finding::incomplete(format!(
                "the groove at z {:.2} is not cut: its bore is not machined",
                f.z_front
            )));
            continue;
        }
        // The plunges are found for a blade narrower than the groove by the model's
        // accuracy on each side, keeping that far from each wall: the walls of a meshed
        // groove lean by up to that much, and a blade of the width measured at the rim
        // jams before the floor. The real blade is centred on that narrowed one, so a
        // blade as wide as the groove cuts it to its full width, equally at both walls;
        // the program and the simulation use the real blade.
        let w_plan = w.min(width - 2.0 * MODEL_TOL);
        let shift = (w - w_plan) / 2.0;
        let k = blade_outline(w, rc, f.depth + 5.0);
        let k_plan: Vec<Zr> = blade_outline(w_plan, rc, f.depth + 5.0)
            .into_iter()
            .map(|q| Zr::new(q.z + shift, q.r))
            .collect();
        let c_probe = data_over(OperationKind::Grooving, tool, 2.0 * rim, false);
        let mut pos: Vec<f64> =
            ops::groove_positions(f.z_back + MODEL_TOL, f.z_front - MODEL_TOL, w_plan, rc)
                .into_iter()
                .map(|z| z - shift)
                .collect();
        let (cs, r_top) = if inside {
            // mirrored: the bore wall below the axis, the blade entering from the front
            let cs = bar_space(&wp.protected_for_boring(0.0), &k_plan, tool);
            // The blade waits, and runs in along z, inside the narrowest bore it meets:
            // in front of the groove (`rim`) and at its back wall. A drill's point cone
            // left in the groove at that wall (r above the smaller bore behind) is
            // not cleared yet: the blade stays below it and cuts it on the way out, by
            // feed, instead of rapiding through it.
            let r_back = profile
                .inner
                .iter()
                .filter(|q| (q.z - f.z_back).abs() <= 0.05)
                .map(|q| q.r)
                .fold(rim, f64::min);
            let lift = crate::bore::bar_lift(tool, rim, -f.z_back);
            let top = -((rim - lift).min(r_back - 0.1) - rc);
            (cs, top)
        } else {
            (
                ConfigSpace::new(&wp.protected(0.0), &k_plan),
                rim + rc + CLEARANCE,
            )
        };
        if let Some(ref excess) = groove_excess {
            if inside
                && ops::plunges(&cs, &pos, r_top, c_probe.feed_per_rev)
                    .moves
                    .is_empty()
            {
                warnings.push(Finding::incomplete(format!(
                    "the internal grooving blade does not reach the groove at z {:.2}",
                    f.z_front
                )));
                continue;
            }
            let k_real = if inside {
                mirror_outline(&k)
            } else {
                k.clone()
            };
            pos.retain(|&z| {
                let single = ops::plunges(&cs, &[z], r_top, c_probe.feed_per_rev);
                if single.moves.is_empty() {
                    return false;
                }
                let sp = if inside { mirror_path(&single) } else { single };
                let swept = crate::simulate::swept(&k_real, &sp).0;
                excess.intersection(&swept).unsigned_area() > 0.01
            });
            if pos.is_empty() {
                continue;
            }
        }
        // a blade wider than the groove, within its width tolerance, takes the excess
        // from both walls on purpose: the simulation does not count that as a gouge
        if !inside && w > width {
            let over = (w - width) / 2.0 + MODEL_TOL;
            push_groove_allowance(&mut groove_allowances, f, over);
        }
        let c = data_for(OperationKind::Grooving, tool, 2.0 * rim);
        let path = if inside {
            let mut path = Toolpath::new(Zr::new(home.z, r_top));
            let plunges = ops::plunges(&cs, &pos, r_top, c.feed_per_rev);
            if plunges.moves.is_empty() {
                warnings.push(Finding::incomplete(format!(
                    "the internal grooving blade does not reach the groove at z {:.2}",
                    f.z_front
                )));
                continue;
            }
            path.rapid(plunges.start);
            path.append(&plunges);
            path
        } else {
            ops::plunges(&cs, &pos, r_top, c.feed_per_rev)
        };
        let note = format!(
            "{width:.2} × {:.2} mm groove at z {:.2}: {} plunge(s)",
            f.depth,
            f.z_front,
            pos.len()
        );
        if let Some(g) = grooving.iter_mut().find(|g| g.0.id == tool.id) {
            // between grooves, retract clear of everything first: outside above the bar,
            // inside to the new groove's start, already within the narrowest bore in
            // front of it; then along z, then in
            let safe = if inside {
                path.start.r
            } else {
                wp.stock_radius + rc + CLEARANCE
            };
            let end = g.1.end();
            g.1.rapid(Zr::new(end.z, safe));
            g.1.rapid(Zr::new(path.start.z, safe));
            g.1.append(&path);
            g.5.push(note);
        } else {
            grooving.push((tool, path, k, rc, c, vec![note]));
        }
    }
    for (tool, mut path, k, rc, c, notes) in grooving {
        let inside = tool.is_internal();
        // out to the front: inside along the bore the blade is already within the
        // narrowest bore in front of the groove; outside it first rises clear of the
        // bar, since a diameter in front of the groove can be larger than its rims (#297)
        if !inside {
            let end = path.end();
            let z_min = end.z + k.iter().map(|q| q.z).fold(f64::INFINITY, f64::min);
            let lowest = end.r + k.iter().map(|q| q.r).fold(f64::INFINITY, f64::min);
            let in_front = profile
                .outer
                .iter()
                .filter(|q| q.z >= z_min - 1e-6)
                .map(|q| q.r)
                .fold(0.0, f64::max);
            let safe = wp.stock_radius + rc + CLEARANCE;
            // the blade's lowest point must stay above every diameter in front of it
            if in_front + MODEL_TOL > lowest && end.r < safe {
                path.rapid(Zr::new(end.z, safe));
            }
        }
        path.rapid(Zr::new(home.z, path.end().r));
        push(
            OperationKind::Grooving,
            tool,
            inside,
            c,
            constant_speed(&c),
            if inside { mirror_path(&path) } else { path },
            if inside { mirror_outline(&k) } else { k },
            rc,
            format!(
                "widest blade not wider than the groove; {}",
                notes.join("; ")
            ),
        );
    }

    // 7b. ring-shaped recesses in the front face, after the face is finished: plunged along
    // the axis, the outer wall first, so that the support, curved for that diameter, runs in
    // the groove its own insert has just cut
    let recessed = {
        let mut p = profile.clone();
        p.face_recesses.clone_from(&face_recesses);
        p.section()
    };
    let mut recess_cuts = 0;
    for recess in &face_recesses {
        let (Some(inner), Some(outer)) = (recess.first(), recess.last()) else {
            continue;
        };
        let mouth = inner.z.max(outer.z);
        let floor = recess.iter().map(|q| q.z).fold(f64::INFINITY, f64::min);
        let (width, depth, d) = (outer.r - inner.r, mouth - floor, 2.0 * outer.r);
        let tol = req.quality.tolerance_at(width);
        let fits = |t: &&Tool| match t.kind {
            ToolKind::FaceGrooving {
                width: w,
                max_depth,
                min_diameter,
                max_diameter,
                ..
            } => {
                w <= width + tol
                    && max_depth >= depth - MODEL_TOL
                    && (min_diameter - SUPPORT_TOL..=max_diameter + SUPPORT_TOL).contains(&d)
            }
            _ => false,
        };
        let blade_width = |t: &Tool| t.geometry().map_or(0.0, |g| g.width);
        let named = format!(
            "the ring-shaped recess in the front face, Ø{:.2} to Ø{d:.2} and {depth:.2} mm deep",
            2.0 * inner.r
        );
        let Some(tool) = req
            .tools
            .tools
            .iter()
            .filter(fits)
            .max_by(|a, b| blade_width(a).total_cmp(&blade_width(b)))
        else {
            let missing = MissingTool::for_face_recess(width, depth, d);
            let hint = missing.map_or(String::new(), |t| format!(". A {t} would cut it"));
            warnings.push(Finding::incomplete(format!(
                "{named}, is left uncut: no face grooving tool fits it{hint}"
            )));
            missing_tool = missing_tool.or(missing);
            continue;
        };
        let (w, rc) = (blade_width(tool), tool.nose_radius());
        // planned for a blade narrower than the recess by the model's accuracy on each
        // side, as for a groove (7.)
        let w_plan = w.min(width - 2.0 * MODEL_TOL);
        let shift = (w - w_plan) / 2.0;
        let k = face_blade_outline(w, rc, depth + 5.0);
        let k_plan: Vec<Zr> = face_blade_outline(w_plan, rc, depth + 5.0)
            .into_iter()
            .map(|q| Zr::new(q.z, q.r + shift))
            .collect();
        // with z and r exchanged the recess is a groove in the top of the part
        let part = MultiPolygon(vec![crate::config::polygon(&recessed)]);
        let cs = ConfigSpace::new(&part, &k_plan).transposed();
        let pos: Vec<f64> =
            ops::groove_positions(inner.r + MODEL_TOL, outer.r - MODEL_TOL, w_plan, rc)
                .into_iter()
                .map(|r| r - shift)
                .collect();
        let c = data_for(OperationKind::FaceGrooving, tool, d);
        let plunges = ops::plunges(&cs, &pos, mouth + rc + CLEARANCE, c.feed_per_rev).transposed();
        if plunges.moves.is_empty() {
            warnings.push(Finding::incomplete(format!(
                "{named}, is left uncut: {} does not reach into it",
                tool.name
            )));
            continue;
        }
        let mut path = Toolpath::new(Zr::new(home.z, plunges.start.r));
        path.rapid(plunges.start);
        path.append(&plunges);
        path.rapid(Zr::new(home.z, path.end().r));
        push(
            OperationKind::FaceGrooving,
            tool,
            false,
            c,
            constant_speed(&c),
            path,
            k,
            rc,
            format!(
                "Ø{:.2} to Ø{d:.2}, {depth:.2} mm deep: {} plunge(s) along the axis, the outer \
                 wall first",
                2.0 * inner.r,
                pos.len()
            ),
        );
        recess_cuts += 1;
    }

    // 8. threads, after the undercuts they run into
    let before_threads = placed
        .iter()
        .any(|(t, _)| t.thread.internal)
        .then(|| crate::simulate::remove(&wp.stock(), &cut_log.borrow()));
    let mut cycles = Vec::new();
    let mut thread_zones = Vec::new();
    for (t, p) in &placed {
        let th = &t.thread;
        // how deep the bar goes into the bore: the cylinder, or the thread's own length
        let bar_reach = |t: &ThreadRequest, p: &threading::Placement| {
            t.length
                .map_or(p.front - p.back, |l| l.min(p.front - p.back))
        };
        let fits = |tool: &&Tool| match tool.kind {
            ToolKind::Threading {
                profile_angle_deg,
                min_pitch,
                max_pitch,
                internal,
                min_bore_diameter,
                ..
            } => {
                (profile_angle_deg - 60.0).abs() < 1e-6
                    && (min_pitch - 1e-9..=max_pitch + 1e-9).contains(&th.pitch)
                    && internal == th.internal
                    && (!internal || min_bore_diameter <= th.cut_diameters().0 + 1e-9)
                    && threading::bar_clearance(tool, th, bar_reach(t, p)).is_some()
            }
            _ => false,
        };
        let Some((tool, g)) = req
            .tools
            .tools
            .iter()
            .filter(|t| thread_tool.is_none_or(|id| t.id == id))
            .find(fits)
            .and_then(|t| Some((t, t.geometry().ok()?)))
        else {
            threads_without_tool.push(th.to_string());
            warnings.push(Finding::incomplete(if th.internal {
                format!(
                    "{th}: no internal 60° threading tool for pitch {} that enters Ø{:.3} {:.1} mm deep",
                    th.pitch,
                    th.cut_diameters().0,
                    bar_reach(t, p)
                )
            } else {
                format!("{th}: no 60° threading tool for pitch {}", th.pitch)
            }));
            continue;
        };
        if th.internal
            && bore_unmade
            && wp.initial_stock.is_none()
            && wp.stock_inner_radius < th.cut_diameters().0 / 2.0 - 0.25
        {
            warnings.push(Finding::incomplete(format!(
                "{th}: not cut: its bore is not machined"
            )));
            continue;
        }
        let rn = g.nose_radius;
        let (mut z_end, mut note) = threading::end_z(p, th.depth(), rn);
        if let Some(l) = t.length {
            // a thread drawn shorter than its cylinder runs out in the cylinder's own
            // material (DIN 76-1 run-out x behind the usable length): its drawn length
            // is held, so the missing undercut is no finding
            if p.front - l >= z_end - 1e-9 {
                note = None;
            }
            z_end = z_end.max(p.front - l);
        }
        if z_end > p.front - th.pitch {
            warnings.push(Finding::incomplete(format!(
                "{th}: the cylinder is too short to thread"
            )));
            continue;
        }
        let (crest_d, root_d) = th.cut_diameters();
        let (crest_r, root_r) = (crest_d / 2.0, root_d / 2.0);
        // the tool runs in from the front: nothing there may stand in the thread's way
        let blocked = if th.internal {
            profile
                .inner
                .iter()
                .any(|q| q.z > p.front + 1e-3 && q.r < crest_r - 1e-3)
        } else {
            profile
                .outer
                .iter()
                .any(|q| q.z > p.front + 1e-3 && q.r > root_r + 1e-3)
        };
        if blocked {
            warnings.push(Finding::incomplete(format!(
                "{th}: the part is {} in front of the thread, so the tool cannot run in",
                if th.internal { "narrower" } else { "wider" }
            )));
            continue;
        }
        let Some(outline) = tool_outline(tool) else {
            continue;
        };
        let outline = if th.internal {
            mirror_outline(&outline)
        } else {
            outline
        };
        // the thread's own groove may be cut from the part; nothing else
        let zone_box = if th.internal {
            [
                p.back,
                p.front + 1.0,
                (p.model_radius.min(crest_r) - 1.0).max(0.0),
                root_r + 1e-3,
            ]
        } else {
            [
                p.back,
                p.front + 1.0,
                root_r - 1e-3,
                p.model_radius.max(crest_r) + 1.0,
            ]
        };
        let zone = crate::config::rect(zone_box[0], zone_box[1], zone_box[2], zone_box[3]);
        // an undercut left uncut (#207) still stands as bar: the run-out must stop short
        // of it, as of a shoulder; so does what the drill's point leaves behind a thread in
        // a blind hole
        let behind = if th.internal {
            crate::simulate::remove(&wp.stock(), &cut_log.borrow()).intersection(&MultiPolygon(
                vec![crate::config::rect(-wp.length, p.back, 0.0, root_r)],
            ))
        } else {
            MultiPolygon(vec![])
        };
        let keep = crate::config::union_all(
            wp.part()
                .0
                .into_iter()
                .chain(behind.0)
                .chain(
                    uncut_grooves
                        .iter()
                        .map(|g| crate::config::rect(g[0], g[1], g[2], g[3])),
                )
                .collect(),
        )
        .difference(&MultiPolygon(vec![zone.clone()]));
        let holder_parts = if th.internal {
            mirror_parts(&tool.holder_parts())
        } else {
            tool.holder_parts()
        };
        let z_start = p.front + threading::RUN_IN_PITCHES * th.pitch;
        // a thread deep in a bore has its run-in inside the part or just in front of it: the
        // tool goes to the drive line clear of the front face, and in and out along it (#681)
        let front = outline.iter().chain(holder_parts.iter().flatten());
        let ahead = front.map(|q| -q.z).fold(0.0, f64::max) + THREAD_ENTRY;
        let path_of = |c: &ThreadCycle| {
            let cycle = c.path();
            if !th.internal {
                return cycle;
            }
            let entry = c.z_start.max(ahead);
            let mut path = Toolpath::new(Zr::new(entry, cycle.start.r));
            if entry > c.z_start {
                path.rapid(cycle.start);
            }
            path.append(&cycle);
            path.rapid(Zr::new(entry, path.end().r));
            path
        };
        // where the run-out may end: the insert, body and all, must stay clear of the
        // part behind the thread over every pass (the same sweep the verification makes)
        // the holder too, where it is modelled: a holder wider than the insert on the
        // shoulder side meets the shoulder behind a cut undercut before the insert does
        let bar = tool.bar_half_height();
        let touches = |c: &ThreadCycle| {
            path_of(c).segments().any(|(a, m)| {
                // an overlap is a touch when it reaches deeper into the part than the
                // model is accurate, as in the verification: a sliver of the tool
                // grazing the thread's own root is polygon arithmetic, not a touch
                std::iter::once(crate::simulate::sweep(&outline, a, m.to))
                    .chain(
                        crate::simulate::holder_sweeps(&holder_parts, bar, a, m.to)
                            .into_iter()
                            .map(|h| h.region),
                    )
                    .any(|region| {
                        let overlap = MultiPolygon(vec![region]).intersection(&keep);
                        overlap.unsigned_area() > 1e-6
                            && crate::simulate::depth_into(&overlap, &keep) > COLLISION_DEPTH
                    })
            })
        };
        let wanted = z_end;
        let clearance =
            threading::bar_clearance(tool, th, bar_reach(t, p)).unwrap_or(threading::CLEARANCE);
        let mut cycle = threading::cycle_for(th, z_start, z_end, rn, clearance);
        while touches(&cycle) && z_end <= p.front - th.pitch {
            z_end += 0.1;
            cycle = threading::cycle_for(th, z_start, z_end, rn, clearance);
        }
        if z_end > p.front - th.pitch {
            warnings.push(Finding::incomplete(format!(
                "{th}: the insert does not fit the thread's length"
            )));
            continue;
        }
        if th.internal {
            let corridor = MultiPolygon(vec![crate::config::rect(
                z_end + 1e-3,
                0.0,
                0.0,
                (crest_r - 0.25).max(0.0),
            )]);
            if before_threads
                .as_ref()
                .is_some_and(|m| m.intersection(&corridor).unsigned_area() > 0.05)
            {
                warnings.push(Finding::incomplete(format!(
                    "{th}: not cut: its bore is not machined"
                )));
                continue;
            }
        }
        // a shorter run-out is worth a warning only once the full thread no longer
        // reaches the end of its cylinder; otherwise it is said in the reason
        let mut aside = None;
        let note = if z_end > wanted + 1e-9 {
            let text = format!(
                "the insert would touch the part behind the thread, so the run-out ends at \
                 z {z_end:.2}"
            );
            if z_end > p.back + 1e-6 {
                Some(note.map_or(text.clone(), |n| format!("{n}; {text}")))
            } else {
                aside = Some(text);
                note
            }
        } else {
            note
        };
        let c = data_for(OperationKind::Threading, tool, th.diameter);
        // the synchronised feed n·P must stay within the machine's feed rate
        let rpm = req
            .machine
            .rpm_for(c.cutting_speed, th.diameter)
            .min(req.machine.max_feed_rate / th.pitch);
        // in threading the feed per revolution is the lead, and the first pass the
        // deepest (ISO 3002-3 feed f per revolution); vc follows the speed actually run
        let c = CuttingData {
            cutting_speed: std::f64::consts::PI * th.diameter * rpm / 1000.0,
            feed_per_rev: th.pitch,
            depth_of_cut: cycle.depths()[0],
            ..c
        };
        let mut reason = if th.internal {
            format!(
                "{th} in the Ø{:.3} bore, bored to Ø{crest_d:.3} (minor diameter D1, ISO 965-1): \
                 {} passes of constant chip area to {:.3} mm, {:.1}° flank \
                 infeed, {} spring pass",
                2.0 * p.model_radius,
                cycle.depths().len() - cycle.spring_passes as usize,
                cycle.depth,
                cycle.compound_deg,
                cycle.spring_passes
            )
        } else {
            format!(
                "{th} on the Ø{:.3} cylinder, crest turned to Ø{crest_d:.3} (major diameter d, ISO 965-1): \
                 {} passes of constant chip area to {:.3} mm, {:.1}° flank \
                 infeed, {} spring pass",
                2.0 * p.model_radius,
                cycle.depths().len() - cycle.spring_passes as usize,
                cycle.depth,
                cycle.compound_deg,
                cycle.spring_passes
            )
        };
        if let Some([least, most]) = th.pitch_diameter_limits() {
            reason.push_str(&format!(
                "; pitch diameter Ø{least:.3} to Ø{most:.3}, cut to the middle"
            ));
        }
        if let Some(n) = note {
            // short of an undercut left uncut, the thread is not made to its drawn length
            let behind_uncut = uncut_grooves
                .iter()
                .any(|g| g[1] >= p.back - 1e-3 && g[0] <= p.back + 1e-3);
            warnings.push(if behind_uncut {
                Finding::incomplete(format!(
                    "{th}: {n}, short of its undercut, which is left uncut"
                ))
            } else {
                Finding::quality(format!("{th}: {n}"))
            });
            reason.push_str("; ");
            reason.push_str(&n);
        }
        if let Some(remark) = th.restriction() {
            warnings.push(Finding::info(format!("{th}: {remark} (ISO 261)")));
        }
        if let Some(a) = aside {
            reason.push_str("; ");
            reason.push_str(&a);
        }
        if !disabled(OperationKind::Threading) {
            thread_zones.push(zone_box);
        }
        push(
            OperationKind::Threading,
            tool,
            th.internal,
            c,
            Spindle::Fixed { rpm },
            path_of(&cycle),
            outline,
            rn,
            reason,
        );
        cycles.push(cycle);
    }

    // 9. parting off
    let mut partial_parting: Option<PartialParting> = None;
    if !setup_opts.skip_parting {
        if let Some((tool, w, depth)) = parting {
            const RC: f64 = 0.1; // corner of the parting blade outline (shape::tool_outline)
            const CONTACT: f64 = 0.05; // how far the tip has to stand inside the bore's wall
            let r_end = if let Some(r_open) = through_open_r {
                r_open - 0.5
            } else if req.profile.through_bore && wp.stock_inner_radius > 0.5 {
                wp.back_bore_radius - 0.5
            } else if wp.stock_inner_radius > 0.5 {
                wp.stock_inner_radius - 0.5
            } else {
                -RC - 0.2
            };
            // the tip goes no deeper than the blade's reach `depth` allows: behind it the
            // holder widens beyond the slot (the Paulimot QA1212 head from 9.5 mm) and
            // would run into the bar beside the cut. The path is the centre of the blade's
            // corner, so the tip (the corner's lowest point) is `RC` below it.
            //
            // With the holder's body known, the reach counts from the bar as the earlier
            // operations left it, not from the raw bar (#394): the bar beside the slot is
            // turned down to the part's back radius, so a head that widens over the part
            // can go deeper. The blade and holder are checked, at the cut's z, against
            // that material without the slot itself (what the blade removes).
            let parts = tool.holder_parts();
            let z_cut = wp.parting_cut_z() - w + RC - ops::CONTACT_CLEARANCE;
            let r_top = wp.stock_radius + RC + CLEARANCE;
            let left = if parts.is_empty() {
                None
            } else {
                let after = crate::simulate::remove(&wp.stock(), &cut_log.borrow());
                let slot = MultiPolygon(vec![crate::config::rect(
                    z_cut - RC - 0.01,
                    wp.parting_cut_z() - 1e-6,
                    -1.0,
                    r_top + 1.0,
                )]);
                let mut material = after.difference(&slot).0;
                material.extend(wp.fixture().0);
                let material = crate::config::union_all(material);
                let k = blade_outline(w, RC, wp.stock_radius + 5.0);
                let cs = ConfigSpace::with_axial_holder(&material, &k, &parts);
                // the bar's surface in the slot, as turning left it: the reach counts
                // from there
                let surface = after
                    .intersection(&MultiPolygon(vec![crate::config::rect(
                        z_cut - RC + 0.05,
                        wp.parting_cut_z() - 0.05,
                        -1.0,
                        r_top + 1.0,
                    )]))
                    .0
                    .iter()
                    .flat_map(|p| p.exterior().coords())
                    .map(|c| c.y)
                    .fold(0.0, f64::max);
                cs.free_intervals_at_z(z_cut, r_end, r_top)
                    .first()
                    .filter(|&&(_, hi)| hi >= r_top - 1e-9)
                    .map(|&(lo, _)| (lo, surface))
            };
            let (r_end, surface) = match left {
                Some((lo, surface)) => (r_end.max(lo), surface),
                None => (r_end.max(wp.stock_radius - depth + RC), wp.stock_radius),
            };
            // what the bar needs: down to the bore wall (through bore) or the inner radius
            let inner_edge =
                through_open_r.map_or(effective_inner_r, |r| (r - 0.5).max(effective_inner_r));
            let needed = (surface - inner_edge).max(0.0);
            // A bore opened past the drill comes free as soon as the tip is inside its wall:
            // the ring behind the cut then belongs to the bar, not to the part.
            let comes_free = || {
                let z = wp.parting_cut_z();
                let r_tip = r_end - RC;
                crate::simulate::remove(&wp.stock(), &cut_log.borrow())
                    .intersection(&MultiPolygon(vec![crate::config::rect(
                        z + 0.02,
                        z + 0.5,
                        -1.0,
                        r_tip + CONTACT,
                    )]))
                    .unsigned_area()
                    < 1e-6
            };
            let is_partial = r_end - RC > inner_edge + 1e-6 && !comes_free();
            if is_partial {
                // the web ends where the tip stops; the reach, as the holder allows it,
                // counts from the bar's surface beside the slot
                let r_web = r_end - RC;
                let depth = surface - r_web;
                let cut_z = wp.parting_cut_z();
                let web_d = 2.0 * r_web;
                let z_txt = format!("{cut_z:.2}").replace('-', "\u{2212}");
                let what = if inner_edge > 0.0 {
                    format!(
                        "a ring from \u{d8}{:.1} to \u{d8}{web_d:.1} mm",
                        2.0 * inner_edge
                    )
                } else {
                    format!("a web of \u{d8}{web_d:.1} mm")
                };
                warnings.push(Finding::incomplete(format!(
                    "PARTIAL PARTING: tool {} reaches {depth:.1} mm, the bar needs {needed:.1} \
                     mm; {what} remains at z {z_txt} ({w:.1} mm cut width). Cut it off by hand \
                     (saw) after the program.",
                    tool.id
                )));
                partial_parting = Some(PartialParting {
                    tool_id: tool.id.clone(),
                    cut_z,
                    web_diameter: web_d,
                    inner_diameter: 2.0 * inner_edge,
                    reach: depth,
                    needed,
                });
            }
            let c = data_for(OperationKind::PartingOff, tool, d_stock);
            let path = ops::part_off(
                wp.parting_cut_z(),
                w,
                RC,
                wp.stock_radius + RC + CLEARANCE,
                r_end,
                c.feed_per_rev,
                2.0,
            );
            push(
                OperationKind::PartingOff,
                tool,
                false,
                c,
                constant_speed(&c),
                path,
                blade_outline(w, RC, depth + 5.0),
                RC,
                match through_open_r {
                    _ if is_partial => format!(
                        "longest-reaching blade ({w} mm), plunges to \u{d8}{:.1} only; web left \
                         for cutting off by hand",
                        2.0 * r_end
                    ),
                    Some(r) => format!(
                        "narrowest blade reaching the wall of the drilled Ø{:.3} bore ({w} mm); \
                         half feed over the last 2 mm",
                        2.0 * r
                    ),
                    None => format!(
                        "narrowest blade reaching the centre ({w} mm); half feed over the last \
                         2 mm"
                    ),
                },
            );
        } else if let Some(r_open) = through_open_r {
            warnings.push(Finding::incomplete(format!(
                "no parting tool reaches the {:.1} mm wall around the drilled bore; the part is \
                 not cut off",
                wp.stock_radius - (r_open - 0.5)
            )));
        } else {
            warnings.push(Finding::incomplete(
                "no parting tool reaches the centre; the part is not cut off",
            ));
        }
    }

    // A thin wall round a drilled hole bends under the outside finishing cut once the hole is
    // there. Turned first, the outside is cut on solid material, and the drill's thrust and
    // torque run through the solid in front of its point into the chuck, not through the
    // wall behind it. (Not for a bored hole, where the bar presses on the wall itself, nor
    // with a tailstock centre standing where the drill has to go.)
    let only_drilled = operations
        .iter()
        .all(|o| !o.internal || o.kind == OperationKind::Drilling);
    let drill_last = only_drilled
        && wp.centre_hole.is_none()
        && bent_wall(req.profile, req.material, &operations).is_some();
    if drill_last {
        for o in operations
            .iter_mut()
            .filter(|o| o.kind == OperationKind::Drilling)
        {
            o.reason
                .push_str("; after the outside, whose cut would bend the thin wall");
        }
    }

    for (op, c) in operations
        .iter_mut()
        .filter(|o| o.kind == OperationKind::Threading)
        .zip(cycles)
    {
        op.thread = Some(c);
    }
    // The outside and the bore are planned one after the other; cut in the order with the
    // fewest tool changes (#525). A centre hole ties the two together: as planned then.
    if wp.centre_hole.is_none() {
        let spotting: Vec<u32> = req
            .tools
            .tools
            .iter()
            .filter(|t| t.kind.is_spotting_drill())
            .map(|t| t.number)
            .collect();
        let r_max = req.profile.outer.iter().map(|q| q.r).fold(0.0, f64::max);
        let ties = Ties {
            spotting,
            drill_last,
            // chamfers count: the edge between them is the first to give
            thin_wall: thinnest_place(req.profile, f64::INFINITY)
                .is_some_and(|(t, _, _)| t < THIN_WALL * 2.0 * r_max),
        };
        let order = fewest_tool_changes(&operations, &ties);
        operations = order.into_iter().map(|i| operations[i].clone()).collect();
        // a bar that finishes the bore before the face is finished also cuts what stands on
        // the face: its feed is held to that cut
        let face = operations
            .iter()
            .position(|o| o.kind == OperationKind::FinishFacing)
            .unwrap_or(0);
        for i in 0..face {
            let op = &operations[i];
            let Some(g) = (op.kind == OperationKind::FinishBoring)
                .then(|| req.tools.get(&op.tool_id)?.geometry().ok())
                .flatten()
            else {
                continue;
            };
            let edges = mirror_outline(&cutting_outline(&g));
            let load = Load {
                edges: &edges,
                material: req.material,
                machine: req.machine,
                spindle: op.spindle,
                held: &held,
                lips: 1.0,
            };
            let before: Vec<(Vec<Zr>, Toolpath)> = operations[..i]
                .iter()
                .map(|o| (o.outline.clone(), o.path.clone()))
                .collect();
            let before = crate::simulate::remove(&wp.stock(), &before);
            let path = load.limit(&op.path, &before);
            let force = kienzle_force(req.material, &op.cutting);
            let peaks = load.peaks(&path, &before, force);
            operations[i].path = path;
            operations[i].peak_cuts = peaks;
        }
    }

    // what the overrides did: flag the operations, say what was left out, check the numbers
    let mut suppressed = suppressed.borrow().clone();
    suppressed.dedup();
    let mut left_out: Vec<OperationKind> = Vec::new();
    for k in suppressed {
        if !left_out.contains(&k) {
            left_out.push(k);
            warnings.push(Finding::info(format!("{} left out", k.label())));
        }
    }
    let strategy_edited = strategy != RoughingStrategy::default();
    // the main external roughing (rest roughing with the finishing tool comes after it)
    if let Some(op) = operations
        .iter_mut()
        .find(|o| o.kind == OperationKind::RoughTurning && !o.internal)
    {
        op.roughing = Some(strategy);
        if strategy_edited && ov.for_kind(op.kind).is_none_or(|o| !o.enabled) {
            op.edited = true;
            op.reason.push_str(" (edited)");
        }
    }
    for op in &mut operations {
        let Some(o) = ov.for_kind(op.kind).filter(|o| o.enabled) else {
            continue;
        };
        let tool_taken = o.tool_id.as_deref() == Some(op.tool_id.as_str());
        let allowance_taken = allowance_edited && op.kind == OperationKind::RoughTurning;
        let strategy_taken = strategy_edited && op.roughing.is_some();
        if o.changes_data() || tool_taken || allowance_taken || strategy_taken {
            op.edited = true;
            op.reason.push_str(" (edited)");
        }
    }
    let mut reported: Vec<Finding> = Vec::new();
    for (kind, diameter, c, nose) in applied.borrow().iter() {
        if let Some(o) = ov.for_kind(*kind) {
            for f in overrides::data_findings(
                o,
                c,
                *nose,
                *diameter,
                req.quality.roughness_ra_um,
                req.machine,
            ) {
                if !reported.contains(&f) {
                    reported.push(f);
                }
            }
        }
    }
    warnings.extend(reported);

    // a roughness the finishing feed cannot reach: the feed stops at its floor, and the
    // plan says what that gives (Ra = f²/(32 rε), kinematic roughness) (#296)
    let ra = req.quality.roughness_ra_um;
    for op in operations.iter().filter(|o| {
        matches!(
            o.kind,
            OperationKind::FinishTurning | OperationKind::FinishBoring
        ) && !o.edited
    }) {
        if let Some(got) = op
            .cutting
            .expected_ra_um
            .filter(|got| *got > ra * (1.0 + 1e-6))
        {
            warnings.push(Finding::quality(format!(
                "{}: Ra {ra} µm asked, Ra {got:.2} µm is the best the rε {:.1} tool reaches \
                 at its slowest finishing feed, f {:.3} mm/rev (Ra = f²/(32 rε))",
                op.kind.label(),
                op.nose_radius,
                op.cutting.feed_per_rev
            )));
        }
    }

    // simulation and time: what the simulation does not count as part, threads and the
    // walls of grooves cut by a wider blade or of holes made by a larger drill
    let protect_zones: Vec<[f64; 4]> = thread_zones
        .iter()
        .chain(&groove_allowances)
        .chain(&drill_allowances)
        .copied()
        .collect();
    let cuts: Vec<Cut> = operations.iter().map(Operation::cut).collect();
    if recess_cuts == face_recesses.len() && recess_cuts > 0 {
        wp.section = recessed;
    }
    let (mut verification, mut standing) = verify_with(
        &wp.stock(),
        &protected_part(&wp, &protect_zones),
        &wp.keep_after_turning(),
        &wp.fixture(),
        &cuts,
    );
    // A rapid that grazes material no deeper than a light cut, and none of the part, is
    // run at the operation's feed instead: the free space the paths are planned in is a
    // polygon approximation, and an exit can brush a sliver an earlier tool left (#297).
    if verification.rapid_collision_area > 1e-6
        && verification.rapid_collision_depth > COLLISION_DEPTH
    {
        let grazes = crate::simulate::grazing_rapids(
            &wp.stock(),
            &protected_part(&wp, &protect_zones),
            &cuts,
            GRAZE_DEPTH,
        );
        let mut changed = false;
        for (ci, mi) in grazes {
            let op = &mut operations[ci];
            if op.kind == OperationKind::Threading || op.cutting.feed_per_rev <= 0.0 {
                continue;
            }
            op.path.moves[mi].kind = MoveKind::Feed {
                feed: op.cutting.feed_per_rev,
            };
            changed = true;
        }
        if changed {
            let cuts: Vec<Cut> = operations.iter().map(Operation::cut).collect();
            (verification, standing) = verify_with(
                &wp.stock(),
                &protected_part(&wp, &protect_zones),
                &wp.keep_after_turning(),
                &wp.fixture(),
                &cuts,
            );
        }
    }
    // per bore interval: what the plan left standing, and why
    let sections = bore_sections(&profile);
    let inner_grooves: Vec<(f64, f64)> = req
        .features
        .iter()
        .filter(|f| f.kind == FeatureKind::Groove && f.side == Side::Inner)
        .map(|f| (f.z_back, f.z_front))
        .collect();
    // 6b. internal rest boring: what the finishing bar's nose radius left in the corners
    // of the bore (a thin leftover, within the finishing allowance), cut with the bar of
    // smaller nose radius, only along those corners
    if let (Some((rtool, rg)), Some((r_start, z_end, r_stop, r0, c)), Some(main_nose)) =
        (rest_bar, rest_geometry, main_bore_nose)
    {
        let boxes = crate::bore::corner_residuals(
            &standing,
            &sections,
            &inner_grooves,
            &wp.keep_after_turning(),
            0.5,
        );
        let at = operations
            .iter()
            .position(|o| o.kind == OperationKind::FinishBoring);
        if let (false, Some(at)) = (boxes.is_empty(), at) {
            let k = turning_outline(&rg);
            let cs = bar_space(&boring_obstacle(rtool, 0.0), &k, rtool);
            if let Some(chain) = bore_chain(&cs, &k, rtool, 0.0, r_start, z_end, r_stop) {
                let bhome = Zr::new(home.z, -r0 + rg.nose_radius + bar_lift(rtool, r0));
                let d_bore = 2.0 * min_bore_radius(bore).unwrap_or(r0);
                let rc = data(OperationClass::Finishing, rtool, d_bore);
                let path = crate::bore::rest_pass(
                    &cs,
                    &chain,
                    &boxes,
                    main_nose + rg.nose_radius + 1.0,
                    c.feed_per_rev.min(rc.feed_per_rev),
                    bhome,
                );
                let note = format!(
                    "rest boring: the corners the finishing bar's nose radius {main_nose:.1} \
                     left (r²(1 − π/4) each at a square shoulder), cut with rε {:.1}",
                    rg.nose_radius
                );
                let edges = mirror_outline(&cutting_outline(&rg));
                let load = Load {
                    edges: &edges,
                    material: req.material,
                    machine: req.machine,
                    spindle: constant_speed(&rc),
                    held: &held,
                    lips: 1.0,
                };
                let before: Vec<(Vec<Zr>, Toolpath)> = operations[..=at]
                    .iter()
                    .map(|o| (o.outline.clone(), o.path.clone()))
                    .collect();
                let before = crate::simulate::remove(&wp.stock(), &before);
                let path = load.limit(&mirror_path(&path), &before);
                let peaks = load.peaks(&path, &before, kienzle_force(req.material, &rc));
                if let Some(mut op) = make(
                    OperationKind::RestBoring,
                    rtool,
                    true,
                    rc,
                    constant_speed(&rc),
                    path,
                    mirror_outline(&k),
                    rg.nose_radius,
                    note,
                ) {
                    op.peak_cuts = peaks;
                    operations.insert(at + 1, op);
                    let cuts: Vec<Cut> = operations.iter().map(Operation::cut).collect();
                    (verification, standing) = verify_with(
                        &wp.stock(),
                        &protected_part(&wp, &protect_zones),
                        &wp.keep_after_turning(),
                        &wp.fixture(),
                        &cuts,
                    );
                }
            }
        }
    }
    // 5b. back turning: what right-hand tools could not reach, with a left-hand tool
    let wants_relief = crate::back::apply(
        &crate::back::Context {
            req,
            wp: &wp,
            outer: &profile.outer,
            thread_zones: &protect_zones,
            tool_change,
            finish_nose: gf.nose_radius,
            data: &data,
            next_setup_from: setup_opts.next_setup_from,
            held: &held,
        },
        &mut operations,
        &mut verification,
        &mut standing,
        &mut warnings,
    );
    // 5c. a grooving or parting blade plunging at rapid into material an earlier
    // operation left above its rim (behind a shoulder no right-hand tool reached) feeds
    // in from just above that material instead (#330)
    if verification.rapid_collision_area > 1e-6
        && verification.rapid_collision_depth > COLLISION_DEPTH
    {
        let cuts: Vec<Cut> = operations.iter().map(Operation::cut).collect();
        let blade: Vec<bool> = operations
            .iter()
            .map(|o| matches!(o.kind, OperationKind::Grooving | OperationKind::PartingOff))
            .collect();
        let plunges = crate::simulate::material_plunges(
            &wp.stock(),
            &protected_part(&wp, &protect_zones),
            &cuts,
            &blade,
            PLUNGE_GAP,
        );
        let mut changed = vec![false; operations.len()];
        // last move first, so the moves inserted keep the indices still to come valid
        for (ci, mi, r) in plunges.into_iter().rev() {
            let op = &mut operations[ci];
            let feed = op.cutting.feed_per_rev;
            if feed <= 0.0 {
                continue;
            }
            let from = if mi == 0 {
                op.path.start
            } else {
                op.path.moves[mi - 1].to
            };
            let to = op.path.moves[mi].to;
            op.path.moves[mi].kind = MoveKind::Feed { feed };
            if r < from.r - 1e-9 {
                op.path.moves.insert(
                    mi,
                    crate::path::Move {
                        kind: MoveKind::Rapid,
                        to: Zr::new(to.z, r),
                    },
                );
            }
            changed[ci] = true;
        }
        if changed.iter().any(|&c| c) {
            for (op, _) in operations.iter_mut().zip(&changed).filter(|(_, &c)| c) {
                op.time_s = op.path.time_s(&op.spindle, req.machine.rapid_rate);
            }
            let cuts: Vec<Cut> = operations.iter().map(Operation::cut).collect();
            (verification, standing) = verify_with(
                &wp.stock(),
                &protected_part(&wp, &protect_zones),
                &wp.keep_after_turning(),
                &wp.fixture(),
                &cuts,
            );
        }
    }
    warnings.extend(simulation_findings(&verification, "simulation"));
    warnings.extend(axis_findings(&operations));
    // what an operation left out by an override would have removed stays on the part
    if !left_out.is_empty() && verification.leftover_area > 1e-3 {
        warnings.push(Finding::incomplete(format!(
            "simulation: {} left out; {:.3} mm² of material stays on the part, up \
             to {:.3} mm thick",
            left_out
                .iter()
                .map(|k| k.label())
                .collect::<Vec<_>>()
                .join(", "),
            verification.leftover_area,
            verification.leftover_depth
        )));
    }
    let open_d = holes
        .iter()
        .filter(|h| h.cleared)
        .map(|h| h.diameter)
        .fold(0.0, f64::max);
    let drill_diameters: Vec<f64> = req
        .tools
        .tools
        .iter()
        .filter_map(|t| t.kind.hole_diameter())
        .collect();
    let smallest_bar = internal.iter().map(|b| b.min_bore).reduce(f64::min);
    let bar_follows = operations.iter().any(|o| {
        matches!(
            o.kind,
            OperationKind::RoughBoring | OperationKind::FinishBoring | OperationKind::RestBoring
        )
    });
    let mut bore_reported = false;
    for s in &sections {
        // a groove is the blade's business: its own finding says what is missing
        if inner_grooves
            .iter()
            .any(|&(b, f)| (s.z_back - b).abs() < MODEL_TOL && (s.z_front - f).abs() < MODEL_TOL)
        {
            continue;
        }
        let interval = MultiPolygon(vec![crate::config::rect(
            s.z_back, s.z_front, 0.0, s.radius,
        )]);
        let left = standing.intersection(&interval);
        let area = left.unsigned_area();
        // thicker than the 0.5 mm a side the plan leaves for boring: a corner the nose
        // radius cannot reach is thinner
        if area <= 1e-4 || crate::simulate::leftover_depth(&left, &wp.keep_after_turning()) <= 0.5 {
            continue;
        }
        let d = s.diameter();
        let tol = req.quality.tolerance_at(d);
        // the cone of the drill that made this section, all corners of it at the walls: named
        // with the other marks of the drills below
        let drilled = holes.iter().any(|h| (h.diameter - d).abs() <= tol);
        if drilled
            && !bar_follows
            && crate::simulate::depth_into(&left, &wp.keep_after_turning()) <= 0.5
        {
            continue;
        }
        let reason = if drilling_off {
            "drilling left out".to_string()
        } else if left_out
            .iter()
            .any(|k| matches!(k, OperationKind::RoughBoring | OperationKind::FinishBoring))
        {
            "boring left out".to_string()
        } else if drill_diameters.iter().any(|dd| (dd - d).abs() <= tol) {
            format!("the Ø{d:.3} drill does not reach it: holder, shoulder or axial reach")
        } else if open_d > 0.0 && d > open_d + MODEL_TOL {
            match smallest_bar {
                Some(m) if m > open_d + 1e-9 => {
                    format!("no boring bar fits Ø{open_d:.3}: smallest minimum bore Ø{m:.1}")
                }
                None => "no internal boring bar in the library".to_string(),
                Some(_) => match bore_z_limit {
                    Some(z) => format!(
                        "axial reach: the bar stops at z {z:.2}, where the drilled Ø{open_d:.1} \
                         hole ends at full diameter"
                    ),
                    None => "axial reach or tool access".to_string(),
                },
            }
        } else {
            format!("no matching drill: none of Ø{d:.3} ± {tol:.3}, and no bar can open it")
        };
        bore_reported = true;
        warnings.push(Finding::incomplete(format!(
            "bore Ø{d:.3} z {:.2}…{:.2}: {area:.1} mm² left (not machined: {reason})",
            s.z_front, s.z_back
        )));
    }
    // drilled only: the larger drill's point cone on a step and the edges of the mouth and
    // the steps stay, for no bar follows (#438)
    if !bore_reported && !bar_follows && !holes.is_empty() {
        let z_bottom = profile.inner.iter().map(|p| p.z).fold(0.0, f64::min);
        let r_max = profile.inner.iter().map(|p| p.r).fold(0.0, f64::max);
        let cavity = MultiPolygon(vec![crate::config::rect(z_bottom, 0.0, 0.0, r_max)]);
        let keep = wp.keep_after_turning();
        for left in standing.intersection(&cavity).difference(&keep).0 {
            let Some(at) = left.bounding_rect() else {
                continue;
            };
            // a groove is the blade's business, as above
            let grooved = inner_grooves
                .iter()
                .any(|&(b, f)| at.min().x < f - MODEL_TOL && at.max().x > b + MODEL_TOL);
            // its smaller leg: how far a face or wall beside it is from where it was drawn
            let size = at.width().min(at.height());
            // a film along a chamfer the spotting drill cut, as thick as the contact clearance
            let film = left.unsigned_area() <= MODEL_TOL * at.width().hypot(at.height());
            if grooved || film || size <= req.quality.tolerance_at(2.0 * at.max().y) / 2.0 {
                continue;
            }
            warnings.push(Finding::incomplete(format!(
                "the drills leave {:.2} × {:.2} mm of material in the bore at z {:.2}…{:.2}, \
                 Ø{:.3}…Ø{:.3} (a drill's point cone or an unbroken edge): no boring bar \
                 follows them",
                at.width(),
                at.height(),
                at.max().x,
                at.min().x,
                2.0 * at.min().y,
                2.0 * at.max().y
            )));
        }
    }
    // bored: what the bar leaves where it cannot reach, such as the edge a through bore ends
    // with, but for the corners its nose rounds
    if !bore_reported && bar_follows {
        let z_bottom = profile.inner.iter().map(|p| p.z).fold(0.0, f64::min);
        let r_max = profile.inner.iter().map(|p| p.r).fold(0.0, f64::max);
        let cavity = MultiPolygon(vec![crate::config::rect(z_bottom, 0.0, 0.0, r_max)]);
        let keep = wp.keep_after_turning();
        // the wall runs from the front to the back: the part lies to its right
        let corners: Vec<Zr> = profile
            .inner
            .windows(3)
            .filter(|w| (w[1] - w[0]).cross(w[2] - w[1]) > 1e-9)
            .map(|w| w[1])
            .collect();
        for left in standing.intersection(&cavity).difference(&keep).0 {
            let Some(at) = left.bounding_rect() else {
                continue;
            };
            let holds = |q: &Zr| {
                (at.min().x - 1e-2..=at.max().x + 1e-2).contains(&q.z)
                    && (at.min().y - 1e-2..=at.max().y + 1e-2).contains(&q.r)
            };
            let grooved = inner_grooves
                .iter()
                .any(|&(b, f)| at.min().x < f - MODEL_TOL && at.max().x > b + MODEL_TOL);
            let later = setup_opts
                .next_setup_from
                .is_some_and(|z| at.max().x <= z + 1e-9);
            if grooved || later || corners.iter().any(holds) {
                continue;
            }
            let thick = crate::simulate::leftover_depth(&MultiPolygon(vec![left]), &keep);
            if thick <= crate::back::MIN_DEPTH {
                continue;
            }
            warnings.push(Finding::incomplete(format!(
                "a little material stays in the bore where the boring bar does not reach: \
                 {:.2} × {:.2} mm at z {:.2}…{:.2}, Ø{:.3}…Ø{:.3}; take it off by hand or in a \
                 second setup",
                at.width(),
                at.height(),
                at.max().x,
                at.min().x,
                2.0 * at.min().y,
                2.0 * at.max().y
            )));
        }
    }
    let shared_stations = crate::stations::shared_stations(&operations, req.tools, req.machine);
    warnings.extend(tool_changer_findings(
        &operations,
        &req.machine.tool_changer,
        &shared_stations,
    ));
    warnings.extend(machine_findings(&wp, req.machine));
    if wp.initial_stock.is_none() {
        warnings.extend(stock_findings(req.stock, req.profile.max_radius));
    }
    // station assignment: only a turret has stations to assign (a toolpost or gang plate
    // is covered by the tool-changer finding above)
    if matches!(
        req.machine.tool_changer,
        intuicam_tooling::ToolChanger::Turret { .. }
    ) {
        warnings.extend(crate::stations::turret_findings(
            &operations,
            req.tools,
            req.machine,
            &wp,
        ));
    }
    let bored = operations.iter().any(|o| {
        matches!(
            o.kind,
            OperationKind::RoughBoring | OperationKind::FinishBoring | OperationKind::RestBoring
        )
    });
    // each drill's own material (`ToolKind::Drill::material`)
    let drilled_bores: Vec<crate::dimension::DrilledBore> = if bored {
        Vec::new()
    } else {
        holes
            .iter()
            .filter(|h| h.cleared)
            .map(|h| crate::dimension::DrilledBore {
                diameter_mm: h.diameter,
                material: h.material,
            })
            .collect()
    };
    let clamping = clamping_check(
        &wp,
        req.material,
        req.machine,
        req.tools,
        &wh_spec,
        &operations,
        2.0 * grip_radius,
    );
    warnings.extend(workholding_findings(&wp, &wh_spec, &clamping));
    warnings.extend(wall_findings(
        req.profile,
        req.material,
        &wp,
        &wh_spec,
        effective_chuck.jaw_width,
        &clamping,
        &operations,
    ));
    warnings.extend(slenderness_findings(
        &wp,
        req.material,
        &req.quality,
        &outer_zones,
        &operations,
    ));
    warnings.extend(crate::slender::snap_finding(&wp, req.material, &operations));
    let cycle = operations.iter().map(|o| o.time_s).sum::<f64>()
        + crate::stations::tool_change_seconds(&operations, req.tools, req.machine, tool_change.r);
    Ok((
        Plan {
            workpiece: wp,
            operations,
            tool_change,
            verification,
            cycle_time_s: cycle,
            shared_stations,
            left_by_setup_before: Vec::new(),
            bar_stop: None,
            tailstock: None,
            warnings,
            thread_zones,
            drilled_bores,
            partial_parting,
            bore_unmade,
            missing_tool,
            threads_without_tool,
            uncut_grooves,
            groove_allowances,
            drill_allowances,
        },
        wants_relief,
    ))
}

/// How well a setup holds its work: the cuts of its operations against the chuck.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClampingCheck {
    /// The chuck at the setup's highest speed, without a cutting load (EN 1550).
    pub at_peak_speed: ClampingEvaluation,
    /// Highest spindle speed of the setup (rpm).
    pub peak_rpm: f64,
    /// The cut nearest to moving the part in the jaws (lowest
    /// [`ClampingEvaluation::holding_ratio`]).
    pub slip: (ClampingLoad, ClampingEvaluation),
    /// The cut that asks for the most clamping force by VDI 3106 (lowest
    /// [`ClampingEvaluation::guideline_ratio`]).
    pub guideline: (ClampingLoad, ClampingEvaluation),
}

impl ClampingCheck {
    /// The worst of the three as one evaluation: speed values at the peak speed, the
    /// required force of the cut that asks for the most, and the lowest ratios.
    #[must_use]
    pub fn evaluation(&self) -> ClampingEvaluation {
        ClampingEvaluation {
            required: self.guideline.1.required,
            holding_ratio: self.slip.1.holding_ratio,
            guideline_ratio: self.guideline.1.guideline_ratio,
            clamping_ok: self.at_peak_speed.clamping_ok && self.guideline.1.clamping_ok,
            ..self.at_peak_speed
        }
    }
}

/// Checks every cutting move of `operations` against the chuck
/// ([`intuicam_tooling::required_clamping`], VDI 3106:2004-04).
///
/// Each end of a cutting move is one load: the operation's Kienzle force (a thread's from
/// its V-shaped chip section) at that diameter
/// (the uncut one, a depth of cut outside the tool point), that distance from the jaws
/// and that spindle speed. The feed force is feed and passive force together
/// ([`in_plane_ratio`]), what it comes to for an edge square to the axis, and
/// the passive force `0.4·F_c` (the ratio in both worked examples of the guideline).
/// A grooving or parting blade cuts over its whole width and feeds radially, so that its
/// feed force is the passive one; a drill
/// loads the jaws with its torque and thrust ([`drilling_load`]). A finishing pass adds
/// its [`Operation::peak_cuts`], the turns into its shoulders.
#[must_use]
pub fn clamping_check(
    wp: &Workpiece,
    material: &Material,
    machine: &MachineProfile,
    tools: &ToolLibrary,
    spec: &WorkholdingSpec,
    operations: &[Operation],
    grip_diameter_mm: f64,
) -> ClampingCheck {
    let top = machine.effective_max_rpm();
    let peak_rpm = operations
        .iter()
        .map(|op| {
            match op.spindle {
                Spindle::Fixed { rpm } => rpm,
                Spindle::ConstantSurfaceSpeed { max_rpm, .. } => max_rpm,
            }
            .min(top)
        })
        .fold(0.0_f64, f64::max);
    let idle = ClampingLoad {
        grip_diameter_mm: grip_diameter_mm.max(1.0),
        grip_length_mm: wp.grip_length.max(0.0),
        overhang_length_mm: (wp.stock_front - wp.chuck_face).max(0.0),
        spindle_rpm: peak_rpm,
        cutting_force_tangential_n: 0.0,
        cutting_force_axial_n: 0.0,
        cutting_force_passive_n: 0.0,
        cutting_diameter_mm: 0.0,
        material_friction_factor: intuicam_tooling::material_friction_factor(material),
        drilling_torque_nm: 0.0,
        supported: false,
    };
    let at_peak_speed = evaluate_clamping(spec, &idle);
    let mut check = ClampingCheck {
        at_peak_speed,
        peak_rpm,
        slip: (idle, at_peak_speed),
        guideline: (idle, at_peak_speed),
    };
    for op in operations {
        let tool = tools.get(&op.tool_id).map(|t| &t.kind);
        let drill = match tool {
            // it opens up a hole: no chisel edge at work, lips as wide as it is deep
            Some(
                k @ ToolKind::Drill {
                    point_angle_deg, ..
                },
            ) if k.is_spotting_drill() => {
                let tip = op.path.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
                let d = -2.0 * tip * (point_angle_deg.to_radians() / 2.0).tan();
                Some(drilling_load(
                    material,
                    d,
                    0.0,
                    *point_angle_deg,
                    op.cutting.feed_per_rev,
                ))
            }
            Some(ToolKind::Drill {
                diameter,
                point_angle_deg,
                ..
            }) => Some(drilling_load(
                material,
                *diameter,
                *diameter,
                *point_angle_deg,
                op.cutting.feed_per_rev,
            )),
            Some(ToolKind::CentreDrill { hole, .. }) => Some(drilling_load(
                material,
                hole.diameter,
                hole.pilot_diameter,
                120.0,
                op.cutting.feed_per_rev,
            )),
            _ => None,
        };
        let blade = tool.and_then(blade_width);
        let f_c = match (&op.thread, blade) {
            (Some(cycle), _) => thread_force(material, cycle),
            (None, Some(width)) => plunging_force(material, width, op),
            (None, None) => kienzle_force(material, &op.cutting),
        };
        if f_c <= 0.0 && drill.is_none() {
            continue;
        }
        // a thread's chips are thinner than any the ratio is known for
        let in_plane = in_plane_ratio(match op.thread {
            Some(_) => 0.0,
            None => op.cutting.feed_per_rev,
        });
        let ends = op
            .path
            .segments()
            .filter(|(_, m)| m.kind.cuts())
            .flat_map(|(from, m)| [from, m.to])
            .map(|at| {
                let r = (at.r.abs() + op.cutting.depth_of_cut).min(wp.stock_radius);
                // a blade's far corner stands its width in front of the reference point
                let z = (at.z + blade.unwrap_or(0.0)).min(wp.stock_front);
                (f_c, r, z, op.spindle.rpm_at(at.r), in_plane)
            });
        let peaks = op.peak_cuts.iter().map(|c| {
            let axial = c.push_n.z.abs() / c.force_n;
            (c.force_n, c.at.r, c.at.z, op.spindle.rpm_at(c.at.r), axial)
        });
        for (f_c, r, z, rpm, in_plane) in ends.chain(peaks) {
            let cut = ClampingLoad {
                overhang_length_mm: (z - wp.chuck_face).max(0.0),
                spindle_rpm: rpm.min(top),
                supported: !op.centre.is_empty(),
                ..idle
            };
            let load = if let Some((torque, thrust)) = drill {
                ClampingLoad {
                    drilling_torque_nm: torque,
                    cutting_force_axial_n: thrust,
                    ..cut
                }
            } else {
                ClampingLoad {
                    cutting_force_tangential_n: f_c,
                    cutting_force_axial_n: if blade.is_some() { 0.0 } else { in_plane * f_c },
                    cutting_force_passive_n: if blade.is_some() {
                        in_plane.max(PASSIVE) * f_c
                    } else {
                        PASSIVE * f_c
                    },
                    cutting_diameter_mm: 2.0 * r,
                    ..cut
                }
            };
            let eval = evaluate_clamping(spec, &load);
            if eval.holding_ratio < check.slip.1.holding_ratio {
                check.slip = (load, eval);
            }
            if eval.guideline_ratio < check.guideline.1.guideline_ratio {
                check.guideline = (load, eval);
            }
        }
    }
    check
}

/// The findings of a [`clamping_check`]: DIN EN 1550 centrifugal force loss, slip and
/// tipping by VDI 3106, and the minimum jaw grip length.
///
/// A part that moves in the jaws even without safety factors is critical; one that is
/// held but misses the guideline's safety factors is a quality finding.
#[must_use]
pub fn workholding_findings(
    wp: &Workpiece,
    spec: &WorkholdingSpec,
    check: &ClampingCheck,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let eval = check.at_peak_speed;
    let peak_rpm = check.peak_rpm;
    let grip_diameter_mm = check.slip.0.grip_diameter_mm;
    if eval.effective_clamping_force_n < spec.static_clamping_force_n / 3.0 - 1e-6 {
        out.push(Finding::critical(format!(
            "workholding: centrifugal force at {peak_rpm:.0} rpm drops clamping to {:.0} N \
             (below EN 1550 minimum 1/3·F₀ = {:.0} N; max safe speed {:.0} rpm)",
            eval.effective_clamping_force_n,
            spec.static_clamping_force_n / 3.0,
            eval.max_safe_rpm_en1550
        )));
    }
    let (slip_load, slip) = check.slip;
    let (load, target) = check.guideline;
    let cut = |l: &ClampingLoad| {
        if l.drilling_torque_nm > 0.0 {
            format!(
                "drilling with {:.1} N·m and {:.0} N of thrust",
                l.drilling_torque_nm, l.cutting_force_axial_n
            )
        } else {
            format!(
                "a {:.0} N cut on Ø{:.1}, {:.1} mm in front of the jaws,",
                l.cutting_force_tangential_n, l.cutting_diameter_mm, l.overhang_length_mm
            )
        }
    };
    if slip.holding_ratio < 1.0 {
        out.push(Finding::critical(format!(
            "workholding: the part slips or tips in the jaws: {} needs {:.0} N of clamping \
             force without any safety factor (VDI 3106), and {:.0} N are left at {:.0} rpm",
            cut(&slip_load),
            slip.required.limit_force_n,
            slip.effective_clamping_force_n,
            slip_load.spindle_rpm
        )));
    } else if target.guideline_ratio < 1.0 {
        out.push(Finding::quality(format!(
            "workholding: VDI 3106 asks for {:.0} N of clamping force with its safety \
             factors, the chuck gives {:.0} N ({})",
            target.required.static_force_n,
            spec.static_clamping_force_n,
            cut(&load).trim_start_matches("a ").trim_end_matches(',')
        )));
    }
    if wp.grip_length > 1e-6 && !eval.grip_length_ok {
        out.push(Finding::quality(format!(
            "workholding: jaw grip length {:.1} mm is below recommended {:.1} mm for Ø{:.1} stock",
            wp.grip_length, eval.min_recommended_grip_length_mm, grip_diameter_mm
        )));
    }
    out
}

/// Steepest slope `|dr/dz|` of a wall surface the wall guard measures across (about
/// 27°): steeper segments are faces, chamfers and edge breaks, where the radial distance
/// is no wall thickness.
const WALL_SLOPE: f64 = 0.5;

/// The radius (mm) of `poly` at `z` and the slope of the segment that gives it: the
/// largest radius over its segments that span `z`, radial faces left out. `None` where
/// no segment spans `z`.
fn radius_at(poly: &[Zr], z: f64) -> Option<(f64, f64)> {
    poly.windows(2)
        .filter_map(|s| {
            let (a, b) = (s[0], s[1]);
            let (lo, hi) = (a.z.min(b.z), a.z.max(b.z));
            if hi - lo < 1e-9 || z < lo - 1e-12 || z > hi + 1e-12 {
                return None;
            }
            let slope = (b.r - a.r) / (b.z - a.z);
            Some((a.r + slope * (z - a.z), slope.abs()))
        })
        .reduce(|x, y| if y.0 > x.0 { y } else { x })
}

/// The thinnest radial wall between the outer profile and the bore: `(t, z, r_outer)` in
/// mm, `None` without a bore. Taken at every vertex of both profiles (just inside each
/// segment) and midway between, which holds the minimum of two polylines; only where
/// both surfaces are walls, not faces or chamfers ([`WALL_SLOPE`]; a steep thin cone is
/// not checked).
pub(crate) fn thinnest_wall(profile: &TurnProfile) -> Option<(f64, f64, f64)> {
    thinnest_place(profile, WALL_SLOPE)
}

/// [`thinnest_wall`] where neither surface is steeper than `slope`.
fn thinnest_place(profile: &TurnProfile, slope: f64) -> Option<(f64, f64, f64)> {
    if profile.inner.len() < 2 {
        return None;
    }
    let mut zs: Vec<f64> = profile
        .outer
        .iter()
        .chain(profile.inner.iter())
        .map(|p| p.z)
        .collect();
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut samples = Vec::new();
    for w in zs.windows(2) {
        samples.extend([w[0] + 1e-6, 0.5 * (w[0] + w[1]), w[1] - 1e-6]);
    }
    samples
        .into_iter()
        .filter_map(|z| {
            let (ri, si) = radius_at(&profile.inner, z)?;
            let (ro, so) = radius_at(&profile.outer, z)?;
            (ri > 1e-6 && ro > ri && si <= slope && so <= slope).then_some((ro - ri, z, ro))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// Kienzle cutting force (N) per mm of edge for chips `h` (mm) thick: `kc1.1·h^(1−mc)`.
fn chip_force(material: &Material, h: f64) -> f64 {
    let h = h.max(0.0);
    material.specific_cutting_force(h.max(0.01)) * h
}

/// Torque (N·m) and thrust (N) of a twist drill of `diameter` (mm) at `feed` (mm/rev) into
/// solid material; `pilot` is the diameter its web belongs to, smaller than `diameter`
/// only for a centre drill.
///
/// - Torque, closed form with Kienzle's force: each of the two lips cuts a chip `f/2` wide
///   in the feed direction over the radius `d/2`, `h = f/2·sin(σ/2)` thick, and its force
///   acts at `d/4`: `M = kc·d²·f/8` (Böge, *Handbuch Maschinenbau* (2021), eq. 58.77,
///   p. 1216).
/// - Thrust with the chisel edge: *Machinery's Handbook*, 31st ed., "Estimating drilling
///   thrust, torque, and power", pages 1151 to 1153: `T = 2·K_d·F_f·F_T·B + K_d·D²·J` in
///   lb and inch, with `F_f = f^0.8`, `F_T = D^0.8` and, for a drill of standard design
///   (chisel edge 0.18·D), `B` 1.355 and `J` 0.030.
///   `K_d` is 24 000 lb/in² for steel of 200 BHN; it is taken here in proportion to
///   `kc1.1` from C45 (1500 N/mm²), an assumption that has not been checked for every
///   material.
///
/// The drill is sharp: the handbook multiplies both by 1.3 for ordinary wear, which the
/// guideline's safety factor on the cutting force covers. A split point or thinned web
/// pushes less, and so does a drill that opens up a hole.
fn drilling_load(
    material: &Material,
    diameter: f64,
    pilot: f64,
    point_angle_deg: f64,
    feed: f64,
) -> (f64, f64) {
    const N_PER_LB: f64 = 4.448_222;
    const INCH: f64 = 25.4;
    let f = feed.max(0.0);
    if f <= 0.0 {
        return (0.0, 0.0);
    }
    let sin = (point_angle_deg.to_radians() / 2.0).sin();
    let kc = material.specific_cutting_force((0.5 * f * sin).max(0.01));
    let kd = 24_000.0 * material.kc11 / 1500.0;
    let lips = 2.0 * (f / INCH).powf(0.8) * (diameter / INCH).powf(0.8) * 1.355;
    let chisel = (pilot / INCH).powi(2) * 0.030;
    (
        kc * diameter * diameter * f / 8000.0,
        N_PER_LB * kd * (lips + chisel),
    )
}

/// Passive force over cutting force, as both worked examples of VDI 3106:2004-04 take it.
pub(crate) const PASSIVE: f64 = 0.4;

/// A clamping load with nothing in it.
const NO_LOAD: ClampingLoad = ClampingLoad {
    grip_diameter_mm: 0.0,
    grip_length_mm: 0.0,
    overhang_length_mm: 0.0,
    spindle_rpm: 0.0,
    cutting_force_tangential_n: 0.0,
    cutting_force_axial_n: 0.0,
    cutting_force_passive_n: 0.0,
    cutting_diameter_mm: 0.0,
    material_friction_factor: 1.0,
    drilling_torque_nm: 0.0,
    supported: false,
};

/// Widest mouth (mm) the spotting drill to get ([`MissingTool::SpottingDrill`]) breaks the
/// edge of: a little less than its diameter of 10 mm.
const SPOTTING_DIAMETER: f64 = 9.5;

/// Smallest feed (mm/rev) a drill is slowed down to: below it the lips rub instead of
/// cutting. The finishing feed's floor, a planning choice.
const MIN_DRILL_FEED: f64 = crate::load::MIN_FEED;

/// The feed (mm/rev) below `feed` at which the jaws just hold a drill of `(diameter,
/// point angle)` with VDI 3106's safety factor on friction
/// ([`SAFETY_FRICTION`]); `None` where they hold it at `feed`, or not even at
/// [`MIN_DRILL_FEED`] (the clamping check then reports it).
fn held_drill_feed(
    spec: &WorkholdingSpec,
    grip: &ClampingLoad,
    material: &Material,
    (d, angle): (f64, f64),
    feed: f64,
) -> Option<f64> {
    let held = |f: f64| {
        let (torque, thrust) = drilling_load(material, d, d, angle, f);
        let load = ClampingLoad {
            drilling_torque_nm: torque,
            cutting_force_axial_n: thrust,
            ..*grip
        };
        evaluate_clamping(spec, &load).holding_ratio >= SAFETY_FRICTION
    };
    if feed <= MIN_DRILL_FEED || held(feed) || !held(MIN_DRILL_FEED) {
        return None;
    }
    let (mut lo, mut hi) = (MIN_DRILL_FEED, feed);
    for _ in 0..30 {
        let m = 0.5 * (lo + hi);
        if held(m) {
            lo = m;
        } else {
            hi = m;
        }
    }
    Some(lo)
}

/// Largest Kienzle force (N) of the passes of a 60° thread (ISO 68-1).
///
/// A V tool at depth `d` has cut the section `A(d) = w·d + d²·tan 30°`, so a pass from
/// `a` to `b` removes `A(b) − A(a)` with chips `(b − a)·sin 30°` thick on the flanks.
/// `w = P/4` is the root flat of the basic external profile, the wider of the two.
fn thread_force(material: &Material, cycle: &crate::thread::ThreadCycle) -> f64 {
    thread_forces(material, cycle).fold(0.0, f64::max)
}

/// [`thread_force`] of the last pass that cuts.
fn last_thread_force(material: &Material, cycle: &crate::thread::ThreadCycle) -> f64 {
    thread_forces(material, cycle).last().unwrap_or(0.0)
}

/// The Kienzle force (N) of every pass of a thread that cuts.
fn thread_forces(
    material: &Material,
    cycle: &crate::thread::ThreadCycle,
) -> impl Iterator<Item = f64> {
    let width = 0.25 * cycle.pitch;
    let area = move |d: f64| width * d + d * d / 3.0_f64.sqrt();
    let mut from = 0.0_f64;
    let mut forces = Vec::new();
    for to in cycle.depths() {
        if to > from + 1e-9 {
            let kc = material.specific_cutting_force((0.5 * (to - from)).max(0.02));
            forces.push(kc * (area(to) - area(from)));
            from = to;
        }
    }
    forces.into_iter()
}

/// The width of a grooving or parting blade; `None` for other tools.
fn blade_width(kind: &ToolKind) -> Option<f64> {
    match kind {
        ToolKind::Grooving { width, .. }
        | ToolKind::FaceGrooving { width, .. }
        | ToolKind::Parting { width, .. } => Some(*width),
        _ => None,
    }
}

/// Cutting force (N) of a blade fed radially: the whole edge cuts chips as thick as the feed.
fn plunging_force(material: &Material, width: f64, op: &Operation) -> f64 {
    width * chip_force(material, op.cutting.feed_per_rev)
}

/// How much larger (mm) the diameter comes out that `op`, a groove or an outside thread,
/// cuts on work held in the chuck alone, because the tool pushes the work away; with the
/// push (N).
///
/// The passive force ([`PASSIVE`], for a blade [`in_plane_ratio`] where it is more) bends the
/// part and the bar behind it as a cantilever, `2·δ` on the diameter. A thread takes its size
/// from its last cutting pass. A blade that stays a turn on the floor takes some of it away
/// again, which is left out: the figure is the upper end.
pub(crate) fn unsupported_growth(
    wp: &Workpiece,
    material: &Material,
    tools: &ToolLibrary,
    op: &Operation,
) -> Option<(f64, f64)> {
    let blade = tools.get(&op.tool_id).and_then(|t| blade_width(&t.kind));
    let push = match (&op.thread, blade) {
        (Some(cycle), _) => PASSIVE * last_thread_force(material, cycle),
        (None, Some(width)) => {
            in_plane_ratio(op.cutting.feed_per_rev).max(PASSIVE)
                * plunging_force(material, width, op)
        }
        (None, None) => return None,
    };
    let front = (op.path.segments().filter(|(_, m)| m.kind.cuts()))
        .map(|(from, m)| (from.z.max(m.to.z) + blade.unwrap_or(0.0) / 2.0).min(0.0))
        .fold(f64::NEG_INFINITY, f64::max);
    let reach = -wp.chuck_face;
    if !front.is_finite() || reach <= 1e-6 {
        return None;
    }
    let (e, _) = youngs_modulus(material);
    let beam = Beam::sample(reach, e, 800, |x| part_diameters(wp, wp.chuck_face + x));
    let bend = beam.deflection_at(push, front - wp.chuck_face, Support::ChuckOnly);
    Some((push, 2.0 * bend))
}

/// Kienzle cutting force `F_c = kc(h)·ap·f` (N) of an operation, as
/// [`clamping_check`] takes it (`h ≈ f`, `κr` near 90°); 0 for plunging tools.
pub(crate) fn kienzle_force(material: &Material, cutting: &CuttingData) -> f64 {
    let ap = cutting.depth_of_cut.max(0.0);
    let f = cutting.feed_per_rev.max(0.0);
    if ap <= 1e-6 || f <= 1e-6 {
        return 0.0;
    }
    material.specific_cutting_force((f * 0.996).max(0.02)) * ap * f
}

/// The finding when a finishing operation of `operations` would bend the part's thinnest
/// wall beyond the strength of the material ([`wall_findings`]).
fn bent_wall(
    profile: &TurnProfile,
    material: &Material,
    operations: &[Operation],
) -> Option<Finding> {
    let inner_kind = |k: OperationKind| {
        matches!(
            k,
            OperationKind::Drilling
                | OperationKind::RoughBoring
                | OperationKind::FinishBoring
                | OperationKind::RestBoring
        )
    };
    let first = |inner: bool| {
        operations
            .iter()
            .position(|o| (o.internal || inner_kind(o.kind)) == inner)
    };
    let wall = thinnest_wall(profile)?;
    let (first_inner, first_outer) = (first(true), first(false));
    let (w, op) = operations
        .iter()
        .enumerate()
        .filter(|(i, o)| {
            let inner = o.internal || inner_kind(o.kind);
            let other = if inner { first_outer } else { first_inner };
            matches!(
                o.kind,
                OperationKind::FinishTurning
                    | OperationKind::FinishBoring
                    | OperationKind::RestBoring
                    | OperationKind::BackTurning
            ) && other.is_some_and(|j| j < *i)
        })
        .map(|(_, o)| (kienzle_force(material, &o.cutting), o))
        .filter(|(w, _)| *w > 0.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    wall_under_cut(material, wall, w, (op.kind, op.cutting.depth_of_cut))
}

/// [`bent_wall`] for the bores an earlier setup left in the bar ([`Workpiece::initial_stock`],
/// #637): each finishing cut on the outside against the thinnest wall it finishes over them.
fn bent_carried_wall(
    profile: &TurnProfile,
    material: &Material,
    wp: &Workpiece,
    operations: &[Operation],
) -> Option<Finding> {
    let stock = wp.initial_stock.as_ref()?;
    operations
        .iter()
        .filter(|o| {
            !o.internal
                && matches!(
                    o.kind,
                    OperationKind::FinishTurning | OperationKind::BackTurning
                )
        })
        .filter_map(|o| {
            let cuts = o.path.moves.iter().filter(|m| m.kind.cuts());
            let (lo, hi) = cuts.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), m| {
                (lo.min(m.to.z), hi.max(m.to.z))
            });
            let wall = thinnest_carried_wall(profile, stock, lo, hi)?;
            let w = kienzle_force(material, &o.cutting);
            (w > 0.0).then_some((wall, w, o))
        })
        .filter_map(|(wall, w, o)| {
            let cut = (o.kind, o.cutting.depth_of_cut);
            Some((wall.0, wall_under_cut(material, wall, w, cut)?))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, finding)| finding)
}

/// [`bent_carried_wall`] for roughing (#690): each pass against the wall it leaves over the
/// bore at that moment, with the depth it really cuts there, which is less than the plan's
/// where a pass before it took a part.
fn bent_carried_wall_roughing(
    material: &Material,
    wp: &Workpiece,
    operations: &[Operation],
) -> Option<Finding> {
    // step (mm) at which the wall is sampled, and the least depth (mm) that counts as a cut
    const STEP: f64 = 0.5;
    const TO_CUT: f64 = 0.01;
    let stock = wp.initial_stock.as_ref()?;
    // `(z, bore, outside)` of the bar over the earlier setup's bores
    let mut bar: Vec<(f64, f64, f64)> = Vec::new();
    let mut z = wp.chuck_face + 0.5 * STEP;
    while z < wp.stock_front {
        let rs = stock.iter().flat_map(|ring| section_crossings(ring, z));
        let (ri, ro) = rs.fold((f64::INFINITY, 0.0_f64), |(a, b), r| (a.min(r), b.max(r)));
        if ri > 1e-3 && ro > ri {
            bar.push((z, ri, ro));
        }
        z += STEP;
    }
    let mut worst: Option<(f64, Finding)> = None;
    for o in operations.iter().filter(|o| !o.internal) {
        let rough = o.kind == OperationKind::RoughTurning;
        let mut from = o.path.start;
        for m in &o.path.moves {
            let (a, b) = (from, m.to);
            from = b;
            if !m.kind.cuts() || (a.z - b.z).abs() < 1e-9 {
                continue;
            }
            for (z, ri, top) in &mut bar {
                let t = (*z - a.z) / (b.z - a.z);
                if !(0.0..=1.0).contains(&t) {
                    continue;
                }
                // the nose's lowest point
                let r = a.r + t * (b.r - a.r) - o.nose_radius;
                let ap = *top - r;
                if ap < TO_CUT {
                    continue;
                }
                *top = r;
                // deeper than the passes: what they left at a shoulder their nose does not
                // reach into. Its thrust runs along the wall (#465)
                let shoulder = ap > o.cutting.depth_of_cut + 1e-6;
                if !rough || r <= *ri || shoulder {
                    continue;
                }
                let cut = CuttingData {
                    depth_of_cut: ap,
                    ..o.cutting
                };
                let w = kienzle_force(material, &cut);
                let wall = (r - *ri, *z, r);
                if worst.as_ref().is_none_or(|(t, _)| wall.0 < *t) {
                    if let Some(f) = wall_under_cut(material, wall, w, (o.kind, ap)) {
                        worst = Some((wall.0, f));
                    }
                }
            }
        }
    }
    worst.map(|(_, f)| f)
}

/// [`thinnest_wall`] between the finished outside and the bores of the bar as it comes into
/// this setup, for `z` in `lo..hi` and only where this setup still has the outside to cut.
fn thinnest_carried_wall(
    profile: &TurnProfile,
    stock: &[Vec<Zr>],
    lo: f64,
    hi: f64,
) -> Option<(f64, f64, f64)> {
    // what a finishing cut takes at least; the outside that an earlier setup finished has none
    const TO_CUT: f64 = 0.01;
    const EPS: f64 = 1e-6;
    let mut zs: Vec<f64> = profile
        .outer
        .iter()
        .chain(stock.iter().flatten())
        .map(|p| p.z)
        .filter(|z| *z > lo && *z < hi)
        .chain([lo, hi])
        .collect();
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() < 4.0 * EPS);
    // bore and outside of the bar at `z`
    let bar = |z: f64| {
        let rs = stock.iter().flat_map(|ring| section_crossings(ring, z));
        rs.fold(None, |span: Option<(f64, f64)>, r| {
            Some(span.map_or((r, r), |(a, b)| (a.min(r), b.max(r))))
        })
    };
    let mut thinnest: Option<(f64, f64, f64)> = None;
    for w in zs.windows(2) {
        let (a, b) = (w[0] + EPS, w[1] - EPS);
        // straight between two corners
        let (Some((ra, _)), Some((rb, _))) = (bar(a), bar(b)) else {
            continue;
        };
        if (rb - ra).abs() > WALL_SLOPE * (b - a) {
            continue;
        }
        for z in [a, 0.5 * (a + b), b] {
            let (Some((ri, bar_r)), Some((ro, slope))) = (bar(z), radius_at(&profile.outer, z))
            else {
                continue;
            };
            if ri > 1e-3
                && ro > ri
                && slope <= WALL_SLOPE
                && bar_r > ro + TO_CUT
                && thinnest.is_none_or(|(t, ..)| ro - ri < t)
            {
                thinnest = Some((ro - ri, z, ro));
            }
        }
    }
    thinnest
}

/// The finding when a cut of this kind and depth (mm), pressing with the force `w` (N), bends a wall
/// `(t, z, r_outer)` beyond the strength of the material ([`wall_findings`]).
fn wall_under_cut(
    material: &Material,
    (t, z, r_out): (f64, f64, f64),
    w: f64,
    (kind, ap): (OperationKind, f64),
) -> Option<Finding> {
    let strength = material.yield_strength?;
    let nu = material.poisson_ratio.unwrap_or(0.3);
    let sigma = intuicam_tooling::wall::wall_stress_under_cut(w, r_out - 0.5 * t, t, ap, nu);
    if sigma < strength {
        return None;
    }
    let t_min = intuicam_tooling::wall::min_wall_under_cut(w, r_out, ap, nu, strength);
    Some(Finding::critical(format!(
        "wall {t:.2} mm thick at z {z:.2} (Ø{:.3} outside) is too thin: the {} cut \
         (F_c {w:.0} N, ap {ap:.2} mm) bends it to {sigma:.0} N/mm², above the strength of {}, \
         {strength:.0} N/mm²; this cut needs a wall of at least {t_min:.2} mm (plate on shell \
         model, unverified)",
        2.0 * r_out,
        kind.label().to_lowercase(),
        material.id.to_uppercase()
    )))
}

/// Whether the part's thinnest wall survives the finishing cut, and a tube's wall the
/// jaws (issue #209; models and sources in [`intuicam_tooling::wall`]).
///
/// - The cut: every finishing operation that runs once both sides of the wall are
///   being cut presses on the finished wall with its Kienzle force; a wall whose bending
///   stress under it reaches the material's strength is critical (the wall yields or
///   breaks, the part cannot be made), with the thinnest wall that cut allows. The
///   heavier cut at a shoulder ([`Operation::peak_cuts`]) is left out: its thrust runs
///   along the wall, which carries it as compression instead of bending (#465). In a second
///   setup the wall over a bore of the first one counts too, where this setup finishes the
///   outside (#637), and under each roughing pass (#690).
/// - The jaws: a tube gripped on its outside is a ring under the jaws. The clamping
///   force VDI 3106 asks for with its safety factors, up to the most the chuck gives,
///   must not yield it (critical); the chuck's full static force yielding it is a
///   quality finding (lower the clamping pressure).
///
/// `jaw_width` is the chuck's ([`intuicam_tooling::Chuck::jaw_width`]). A material without a
/// strength is not checked.
#[must_use]
pub fn wall_findings(
    profile: &TurnProfile,
    material: &Material,
    wp: &Workpiece,
    spec: &WorkholdingSpec,
    jaw_width: Option<f64>,
    clamping: &ClampingCheck,
    operations: &[Operation],
) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(strength) = material.yield_strength else {
        return out;
    };
    out.extend(bent_wall(profile, material, operations));
    out.extend(bent_carried_wall(profile, material, wp, operations));
    out.extend(bent_carried_wall_roughing(material, wp, operations));
    // a bore made in an earlier setup, under the jaws of this one
    out.extend(carried_wall_finding(
        wp, spec, jaw_width, clamping, material, strength,
    ));
    // a tube held on its outside
    let t_tube = wp.stock_radius - wp.stock_inner_radius;
    if wp.stock_inner_radius > 1e-6 && t_tube > 1e-6 && wp.grip_length > 1e-6 {
        let f_vdi = clamping.guideline.1.required.static_force_n;
        // the jaws never press harder than the chuck can; one too weak for the guideline
        // is a finding of its own ([`workholding_findings`])
        let f_set = f_vdi.min(spec.static_clamping_force_n);
        let r_mean = wp.stock_radius - 0.5 * t_tube;
        let stress = |f: f64| {
            intuicam_tooling::wall::tube_clamping_stress(
                spec.jaw_count,
                f,
                r_mean,
                t_tube,
                wp.grip_length,
            )
        };
        let cuts = clamping.guideline.1.required.slip_force_n > 0.0;
        let (s_set, s_full) = (stress(f_set), stress(spec.static_clamping_force_n));
        if cuts && s_set >= strength {
            out.push(Finding::critical(format!(
                "the {t_tube:.2} mm wall of the Ø{:.1} tube yields in the jaws: {f_set:.0} N \
                 bend it to {s_set:.0} N/mm², above the strength of {}, {strength:.0} N/mm² \
                 (Roark Table 9.2 case 5); VDI 3106 asks for {f_vdi:.0} N to hold the cut, \
                 the chuck gives {:.0} N",
                2.0 * wp.stock_radius,
                material.id.to_uppercase(),
                spec.static_clamping_force_n
            )));
        } else if s_full >= strength {
            out.push(Finding::quality(format!(
                "the chuck's {:.0} N would yield the {t_tube:.2} mm wall of the Ø{:.1} tube \
                 ({s_full:.0} N/mm² against {strength:.0} N/mm², Roark Table 9.2 case 5): clamp \
                 with no more than about {:.0} N (VDI 3106 asks for {f_vdi:.0} N)",
                spec.static_clamping_force_n,
                2.0 * wp.stock_radius,
                spec.static_clamping_force_n * strength / s_full
            )));
        }
    }
    out
}

/// What bored soft jaws do to the wall over a bore made in an earlier setup (#439): the
/// ring of [`intuicam_tooling::wall::ring_under_jaw_arcs`] under the force the wall yields at,
/// against the force the cut needs.
///
/// - The wall yields before the jaws hold the cut at all
///   ([`intuicam_tooling::RequiredClamping::limit_force_n`], no safety factor, plus what the
///   jaws lose at speed): no clamping force works, a [`Finding::critical`]. Where the bore ends
///   within the grip its floor, which the ring leaves out, stiffens the wall:
///   [`Finding::quality`].
/// - The chuck's full force would yield it: a [`Finding::quality`] with the force to stay under.
fn carried_wall_finding(
    wp: &Workpiece,
    spec: &WorkholdingSpec,
    jaw_width: Option<f64>,
    clamping: &ClampingCheck,
    material: &Material,
    strength: f64,
) -> Option<Finding> {
    let wall = wall_in_jaws(wp, spec)?;
    let t = wall.thickest();
    let full = spec.static_clamping_force_n;
    let width = jaw_width.unwrap_or(ASSUMED_JAW_WIDTH);
    let stress = intuicam_tooling::wall::tube_clamping_stress_arcs(
        spec.jaw_count,
        full,
        wall.outer - 0.5 * t,
        t,
        wp.grip_length * wall.fullness(),
        intuicam_tooling::wall::jaw_half_angle(spec.jaw_count, width, wall.outer),
    );
    if stress < strength {
        return None;
    }
    let most = full * strength / stress;
    let (_, slip) = &clamping.slip;
    let least = slip.required.limit_force_n + slip.centrifugal_force_n;
    let holds = slip.required.limit_force_n <= 0.0 || most >= least;
    let asked = clamping.guideline.1.required.static_force_n;
    let jaws = if jaw_width.is_some() {
        format!("jaws {width:.0} mm wide")
    } else {
        format!("jaws {width:.0} mm wide, an assumed width")
    };
    let what = format!(
        "the {:.2} mm wall of the Ø{:.1} grip over the Ø{:.1} bore yields in the soft jaws \
         above about {most:.0} N ({}, {strength:.0} N/mm²; Roark Table 9.2 case 5 over {jaws})",
        wall.outer - wall.inner.1,
        2.0 * wall.outer,
        2.0 * wall.inner.1,
        material.id.to_uppercase(),
    );
    Some(if holds {
        Finding::quality(format!(
            "{what}: clamp with no more than that; the part starts to move below {least:.0} N, \
             and VDI 3106 asks for {asked:.0} N"
        ))
    } else {
        let message = format!("{what}, but the part moves below {least:.0} N");
        if wall.bored >= wp.grip_length - 0.5 {
            Finding::critical(format!(
                "{message}: no clamping force holds this cut; take lighter cuts or grip where \
                 the part is solid"
            ))
        } else {
            Finding::quality(format!(
                "{message}; the floor of the bore lies within the grip and stiffens the wall, \
                 which is left out here"
            ))
        }
    })
}

/// Width (mm) assumed for a bored soft jaw where the machine profile gives none: that of the owner's Ø100 chuck, the only one
/// measured ([`MachineProfile::MODULATHE_CHUCK_JAW_WIDTH`]).
const ASSUMED_JAW_WIDTH: f64 = MachineProfile::MODULATHE_CHUCK_JAW_WIDTH;

/// The wall between the jaws and a bore they press over, as one ring. The jaws bend all of
/// it alike, so a stretch of wall carries the moment by its stiffness, as `t³`, and a short
/// recess leans on the thicker wall beside it (Euler–Bernoulli beam of stepped width:
/// `I = ∫t³/12 dz`, `σ = M·t_max/(2·I)`).
#[derive(Debug, Clone, Copy, PartialEq)]
struct WallInJaws {
    /// Gripped radius (mm).
    outer: f64,
    /// Smallest and largest bore radius within the grip (mm).
    inner: (f64, f64),
    /// Length of the grip that lies over a bore (mm).
    bored: f64,
    /// Mean of `t³` over that length (mm³).
    mean_cube: f64,
}

impl WallInJaws {
    /// Wall thickness at the thickest place, where the bending stress is largest (mm).
    fn thickest(&self) -> f64 {
        self.outer - self.inner.0
    }

    /// Length of a wall [`Self::thickest`] all along that is as stiff, per length of grip
    /// over the bore: 1 for an even wall.
    fn fullness(&self) -> f64 {
        self.mean_cube / self.thickest().powi(3)
    }
}

/// The wall under bored soft jaws that hold a part made hollow in an earlier setup
/// ([`Workpiece::initial_stock`], #439); `None` for other jaws and where the grip is solid.
fn wall_in_jaws(wp: &Workpiece, spec: &WorkholdingSpec) -> Option<WallInJaws> {
    const STEP: f64 = 0.25;
    let intuicam_tooling::JawType::SoftBored {
        bore_diameter_mm, ..
    } = spec.jaw_type
    else {
        return None;
    };
    let stock = wp.initial_stock.as_ref()?;
    let outer = 0.5 * bore_diameter_mm;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (wp.grip_length / STEP).ceil() as usize;
    if n == 0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let bores: Vec<f64> = (0..n)
        .map(|i| wp.chuck_face - wp.grip_length * (i as f64 + 0.5) / n as f64)
        .map(|z| {
            stock
                .iter()
                .flat_map(|ring| section_crossings(ring, z))
                .fold(f64::INFINITY, f64::min)
        })
        .filter(|r| *r > 1e-3 && *r < outer - 1e-6)
        .collect();
    let widest = bores.iter().copied().reduce(f64::max)?;
    let narrowest = bores.iter().copied().reduce(f64::min)?;
    #[allow(clippy::cast_precision_loss)]
    Some(WallInJaws {
        outer,
        inner: (narrowest, widest),
        bored: wp.grip_length * bores.len() as f64 / n as f64,
        mean_cube: bores.iter().map(|r| (outer - r).powi(3)).sum::<f64>() / bores.len() as f64,
    })
}

/// Radii where the line `z = const` crosses the closed `(z, r)` section, sorted.
fn section_crossings(section: &[Zr], z: f64) -> Vec<f64> {
    let n = section.len();
    let mut rs = Vec::new();
    for i in 0..n {
        let (a, b) = (section[i], section[(i + 1) % n]);
        if (a.z <= z) != (b.z <= z) {
            let t = (z - a.z) / (b.z - a.z);
            rs.push(a.r + t * (b.r - a.r));
        }
    }
    rs.sort_by(f64::total_cmp);
    rs
}

/// An outside cylinder with a tolerance zone of its own, for the slenderness guard.
#[derive(Debug, Clone, PartialEq)]
pub struct FitZone {
    /// The fit as shown, such as `Ø8 k6`.
    pub name: String,
    /// Front end of the cylinder (setup z, mm), where it bends most.
    pub z_front: f64,
    /// Back end of the cylinder (setup z, mm).
    pub z_back: f64,
    /// Width of the zone on the diameter (mm).
    pub width: f64,
}

/// The slenderness guard (issue #210): how far the work stands out of the chuck, and
/// how far the finishing cut bends it.
///
/// - Beyond [`MAX_UNSUPPORTED_SLENDERNESS`] (3 × D, US Army TC 9-524 page 7-30) the work
///   needs a tailstock centre or a steady rest: a [`Finding::quality`] asks for it.
/// - The finished part (the bar behind it up to the jaws) is a beam clamped at the jaw
///   face ([`intuicam_tooling::slenderness`]); under the peak Kienzle force of the
///   finishing passes it must bend less than half the diameter tolerance (the diameter
///   grows by twice the deflection). If it does not, the plan is refused
///   ([`Finding::critical`]), naming whether a tailstock centre would hold the tolerance.
/// - Each cylinder in `fits` must bend less than half its own zone the same way (#449). It
///   is only reported ([`Finding::quality`]): the load is an upper bound, and a fit is
///   brought to size by measuring.
///
/// - In the turns into a shoulder the cut is heavier ([`Operation::peak_cuts`]) and pushes
///   along the axis: [`shoulder_size_error`] judges it where it acts, against the
///   tolerance of the diameter in front of the shoulder (#484). It is only reported
///   ([`Finding::quality`]): the error stays within that last cut.
///
/// The radial load along the shaft is taken as the tangential force `Fc = kc·ap·f`, an
/// upper bound: feed and passive force together are 0.65 to 0.75 of it (Dubbel 2 (2020),
/// p. 885), and only the passive force bends the part directly, the cutting force in
/// second order (Denkena/Tönshoff, *Spanen* (2011), p. 62).
#[must_use]
pub fn slenderness_findings(
    wp: &Workpiece,
    material: &Material,
    quality: &Quality,
    fits: &[FitZone],
    operations: &[Operation],
) -> Vec<Finding> {
    let finishing = operations.iter().filter(|o| {
        matches!(
            o.kind,
            OperationKind::FinishTurning | OperationKind::BackTurning
        )
    });
    let force_of = |op: &Operation| {
        let (ap, f) = (op.cutting.depth_of_cut, op.cutting.feed_per_rev);
        if ap > 1e-6 && f > 1e-6 {
            let h = (f * 0.996).max(0.02); // hm = f·sin κr, κr ≈ 85–95°
            material.specific_cutting_force(h) * ap * f
        } else {
            0.0
        }
    };
    if operations.iter().any(|o| o.section.is_some()) {
        let cuts: Vec<([f64; 2], f64)> = finishing
            .filter_map(|o| Some((o.section?, force_of(o))))
            .collect();
        return crate::sections::findings(wp, material, quality, fits, &cuts);
    }
    let force = finishing.map(force_of).fold(0.0, f64::max);
    let mut out = slender_findings_under(wp, material, quality, fits, force);
    if !out.iter().any(Finding::is_critical) {
        let peaks: Vec<&PeakCut> = operations
            .iter()
            .filter(|o| {
                matches!(
                    o.kind,
                    OperationKind::FinishTurning | OperationKind::BackTurning
                )
            })
            .flat_map(|o| &o.peak_cuts)
            .collect();
        out.extend(shoulder_findings(wp, material, quality, fits, &peaks));
    }
    out
}

/// The part and the bar behind it up to the jaws as a beam, with its outer diameter and
/// bore (mm) at setup `z`.
pub(crate) fn part_diameters(wp: &Workpiece, z: f64) -> (f64, f64) {
    let d_bar = 2.0 * wp.stock_radius;
    if z < -wp.length {
        return (d_bar, 2.0 * wp.stock_inner_radius);
    }
    let rs = section_crossings(&wp.section, z.min(-1e-9));
    match (rs.first(), rs.last()) {
        (Some(&lo), Some(&hi)) if hi > lo + 1e-9 => (2.0 * hi, 2.0 * lo.max(0.0)),
        (_, Some(&hi)) => (2.0 * hi, 0.0),
        _ => (d_bar, 0.0),
    }
}

/// How much larger (mm, negative: smaller) the diameter `d` in front of a shoulder comes
/// out because the part bends under `cut`, the heaviest cut into that shoulder.
///
/// - The push across the axis bends the part straight away from the tool: `+2·δ`.
/// - The push along the axis acts beside it, at the radius of the cut, and turns the part
///   with the moment `F·r`: a push at the chuck towards the tool, one at the tailstock
///   (back turning) away from it.
/// - The cutting force bends it square to both, which moves the surface by the second
///   order only: `δ²/d` on the radius (Pythagoras), `+2·δ²/d`.
fn shoulder_size_error(beam: &Beam, support: Support, x: f64, d: f64, cut: &PeakCut) -> f64 {
    let across = beam.deflection_at(-cut.push_n.r, x, support);
    let along = beam.deflection_by_moment(cut.push_n.z * cut.at.r, x, support);
    let side = beam.deflection_at(cut.force_n, x, support);
    2.0 * (across + along + side * side / d.max(0.1))
}

/// The findings of [`shoulder_size_error`] for the cuts `peaks`: the worst against the
/// general tolerance and the worst on each fit.
fn shoulder_findings(
    wp: &Workpiece,
    material: &Material,
    quality: &Quality,
    fits: &[FitZone],
    peaks: &[&PeakCut],
) -> Vec<Finding> {
    /// Distance (mm) from the cut within which the diameter in front of its shoulder is
    /// looked for: wider than the finishing allowance. A planning choice, no standard.
    const NEAR: f64 = 1.0;
    let reach = -wp.chuck_face;
    if reach <= 1e-6 || wp.stock_radius <= 0.0 {
        return Vec::new();
    }
    let (e, _) = youngs_modulus(material);
    let beam = Beam::sample(reach, e, 800, |x| part_diameters(wp, wp.chuck_face + x));
    let support = if wp.centre_hole.is_some() {
        Support::Tailstock
    } else {
        Support::ChuckOnly
    };
    // per limit: (share of it, finding)
    let mut general: Option<(f64, Finding)> = None;
    let mut on_fit: Vec<Option<(f64, Finding)>> = vec![None; fits.len()];
    for cut in peaks {
        let z = cut.at.z.clamp(-wp.length, 0.0);
        let d = (-10..=10)
            .map(|i| z + NEAR * f64::from(i) / 10.0)
            .filter(|z| (-wp.length..=0.0).contains(z))
            .map(|z| part_diameters(wp, z).0)
            .fold(f64::INFINITY, f64::min);
        if !d.is_finite() {
            continue;
        }
        let error = shoulder_size_error(&beam, support, z - wp.chuck_face, d, cut);
        let what = |limit: String| {
            Finding::quality(format!(
                "heavy finishing cut at z {z:.2}: much of the edge is in the material at \
                 once, with {:.0} N, and the part bends so that Ø{d:.2} comes out {:.4} mm {} there, \
                 more than {limit}; finish it with a lower feed or less allowance",
                cut.force_n,
                error.abs(),
                if error > 0.0 { "larger" } else { "smaller" },
            ))
        };
        let tol = quality.tolerance_at(d);
        let share = error.abs() / tol;
        if share > 1.0 && general.as_ref().is_none_or(|g| share > g.0) {
            general = Some((share, what(format!("its ±{tol:.3} mm tolerance"))));
        }
        for (fit, worst) in fits.iter().zip(&mut on_fit) {
            let share = error.abs() / (fit.width / 2.0);
            if (fit.z_back - NEAR..=fit.z_front + NEAR).contains(&z)
                && share > 1.0
                && worst.as_ref().is_none_or(|w| share > w.0)
            {
                let limit = format!("half the {:.4} mm zone of {}", fit.width, fit.name);
                *worst = Some((share, what(limit)));
            }
        }
    }
    general
        .into_iter()
        .chain(on_fit.into_iter().flatten())
        .map(|(_, f)| f)
        .collect()
}

/// [`slenderness_findings`] for a given peak finishing force `force` (N).
fn slender_findings_under(
    wp: &Workpiece,
    material: &Material,
    quality: &Quality,
    fits: &[FitZone],
    force: f64,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let reach = -wp.chuck_face;
    if reach <= 1e-6 || wp.stock_radius <= 0.0 {
        return out;
    }
    let d_bar = 2.0 * wp.stock_radius;
    let overhang = (wp.stock_front - wp.chuck_face).max(reach);
    let ratio = overhang / d_bar;
    let length = wp.length;
    let diameters = |z: f64| part_diameters(wp, z);
    let (e, e_source) = youngs_modulus(material);
    let beam = Beam::sample(reach, e, 800, |x| {
        let z = wp.chuck_face + x;
        // turned down behind the part as well, as far as the blade that cuts it off needs
        if (wp.remnant_start()..-length).contains(&z) {
            crate::sections::diameters_in(wp, None, f64::NEG_INFINITY, z)
        } else {
            diameters(z)
        }
    });
    // the thinnest finished diameter holds the tightest general tolerance
    let d_min = (0..=200)
        .map(|i| diameters(-length * f64::from(i) / 200.0).0)
        .fold(d_bar, f64::min)
        .max(0.1);
    let tol = quality.tolerance_at(d_min);
    if force > 0.0 {
        let bent_fits = |support: Support| {
            fits.iter()
                .filter_map(|fit| {
                    let bend = beam.deflection_at(force, fit.z_front - wp.chuck_face, support);
                    let z = (fit.z_front * 100.0).round() / 100.0 + 0.0; // never "-0.00"
                    let advice = match support {
                        Support::ChuckOnly => "or support the part",
                        Support::Tailstock => "or finish with a lighter cut",
                    };
                    (2.0 * bend > fit.width / 2.0).then(|| {
                        Finding::quality(format!(
                            "{}: under the {force:.0} N finishing force the part {FIT_BENDS} \
                             {bend:.4} mm away from the tool at z {z:.2}, so the diameter grows \
                             by up to {:.4} mm of its {:.4} mm zone; take a spring pass and \
                             measure, {advice}",
                            fit.name,
                            2.0 * bend,
                            fit.width
                        ))
                    })
                })
                .collect::<Vec<_>>()
        };
        let (free, at) = beam.max_deflection(force, Support::ChuckOnly);
        if let Some(hole) = &wp.centre_hole {
            let (held, at) = beam.max_deflection(force, Support::Tailstock);
            let what = format!(
                "{SLENDER}held in the chuck and a tailstock centre ({}); under the {force:.0} N \
                 finishing force it bends {held:.3} mm at most, {at:.0} mm out of the chuck, \
                 instead of {free:.3} mm",
                hole.designation()
            );
            out.push(if 2.0 * held <= tol {
                Finding::info(what)
            } else {
                Finding::critical(format!(
                    "{what}: diameters grow by {:.3} mm, more than the ±{tol:.3} mm tolerance of \
                     Ø{d_min:.1}; it needs a steady rest or a lighter finishing cut",
                    2.0 * held
                ))
            });
            out.extend(bent_fits(Support::Tailstock));
            return out;
        }
        if 2.0 * free > tol {
            let (held, _) = beam.max_deflection(force, Support::Tailstock);
            let fix = if 2.0 * held <= tol {
                format!(
                    "a tailstock centre would cut it to {held:.3} mm: support the part and \
                     plan it again"
                )
            } else {
                format!(
                    "even a tailstock centre leaves {held:.3} mm: it needs a steady rest or a \
                     lighter finishing cut"
                )
            };
            out.push(Finding::critical(format!(
                "{SLENDER}under the {force:.0} N finishing force it bends {free:.3} mm away \
                 from the tool {:.0} mm out of the chuck (E {e:.0} N/mm², {e_source}), so \
                 diameters grow by {:.3} mm, more than the ±{tol:.3} mm tolerance of Ø{d_min:.1}; \
                 {fix}",
                at,
                2.0 * free
            )));
            return out;
        }
        out.extend(bent_fits(Support::ChuckOnly));
    }
    if wp.centre_hole.is_none() && ratio > MAX_UNSUPPORTED_SLENDERNESS {
        out.push(Finding::quality(format!(
            "{SLENDER}the bar stands {overhang:.0} mm out of the chuck, {ratio:.1} times its \
             Ø{d_bar:.1}; beyond {MAX_UNSUPPORTED_SLENDERNESS:.0} times it needs a tailstock \
             centre or a steady rest (US Army TC 9-524, p. 7-30), which this plan does not set up"
        )));
    }
    out
}

/// The part less the zones threads cut into (the model draws a thread as its cylinder).
/// Records the box `[z0, z1, r0, r1]` of an outside groove `f` widened by `over` at
/// each wall, from its floor to its higher rim: the walls a blade wider than the groove
/// (within the width tolerance) cuts back (#330).
fn push_groove_allowance(boxes: &mut Vec<[f64; 4]>, f: &Feature, over: f64) {
    let floor = f.d_front.min(f.d_back) / 2.0 - f.depth;
    boxes.push([
        f.z_back - over,
        f.z_front + over,
        floor - MODEL_TOL,
        f.d_front.max(f.d_back) / 2.0 + MODEL_TOL,
    ]);
}

/// The boxes a drill of `drill_r` takes back from the walls of radius `r` it makes: each
/// cylinder of that radius, with the edges beside it as far as they are narrower than the
/// drill (a mouth chamfer). None where the drill is not larger.
fn push_drill_allowances(boxes: &mut Vec<[f64; 4]>, inner: &[Zr], r: f64, drill_r: f64) {
    if drill_r <= r + MODEL_TOL {
        return;
    }
    // z where the edge from the wall point `a` to `b` is as wide as the drill
    let end = |a: Zr, b: Zr| {
        if b.r <= a.r + 1e-9 {
            a.z
        } else {
            a.z + (b.z - a.z) * ((drill_r - a.r) / (b.r - a.r)).min(1.0)
        }
    };
    for (i, w) in inner.windows(2).enumerate() {
        if w.iter().any(|q| (q.r - r).abs() > 1e-3) || (w[0].z - w[1].z).abs() < MODEL_TOL {
            continue;
        }
        let from = i.checked_sub(1).map_or(w[0].z, |j| end(w[0], inner[j]));
        let to = inner.get(i + 2).map_or(w[1].z, |&n| end(w[1], n));
        boxes.push([
            from.min(to) - MODEL_TOL,
            from.max(to) + MODEL_TOL,
            r - MODEL_TOL,
            drill_r + MODEL_TOL,
        ]);
    }
}

pub(crate) fn protected_part(wp: &Workpiece, zones: &[[f64; 4]]) -> MultiPolygon<f64> {
    let zones: Vec<_> = zones
        .iter()
        .map(|b| crate::config::rect(b[0], b[1], b[2], b[3]))
        .collect();
    wp.part().difference(&MultiPolygon(zones))
}

/// Deepest (mm) a cut may reach into the part, or a rapid into material, before it is a
/// collision: the model's own accuracy. Smaller is the polygon arithmetic and the
/// tessellation of the model, not the toolpath.
pub const COLLISION_DEPTH: f64 = MODEL_TOL;

/// Deepest (mm) a rapid may graze material other than the part and still be run at
/// feed instead (a light cut; the finishing allowance is 0.4 mm). Regression value, no
/// outside reference.
const GRAZE_DEPTH: f64 = 0.1;

/// Most (mm) facing leaves on the front face for the finishing tool: tools roughing the
/// outside or the bore wait [`ops::CLEARANCE`] in front of z 0, a drill half a millimetre
/// in front of what is left. A planning choice, no standard.
const MAX_FACE_ALLOWANCE: f64 = 0.5;

/// Height (mm) above the material standing over a groove's rim at which a blade's
/// plunge turns from rapid to feed ([`crate::simulate::material_plunges`]). Regression
/// value, no outside reference: the clearance of a feed-in, as small as keeps the slow
/// grooving feed short.
const PLUNGE_GAP: f64 = 0.5;

/// Bars the machine cannot take at all, before planning: larger than its largest
/// turning diameter, or gripped across more than the chuck opens (a hexagon is gripped
/// across its flats). Critical.
#[must_use]
pub fn bar_findings(stock: &StockSpec, machine: &MachineProfile) -> Vec<Finding> {
    let d = stock.diameter;
    let mut out = Vec::new();
    if d > machine.max_turning_diameter + 1e-9 {
        out.push(Finding::critical(format!(
            "the Ø{d:.1} bar is larger than the {}'s largest turning diameter, Ø{:.2}",
            machine.name, machine.max_turning_diameter
        )));
    }
    let grip = match stock.form {
        StockForm::HexBar { across_flats } if across_flats > 0.0 => across_flats,
        _ => d,
    };
    if grip > machine.chuck.max_grip_diameter + 1e-9 {
        out.push(Finding::critical(format!(
            "the Ø{grip:.1} bar is larger than the chuck grips, Ø{:.1}",
            machine.chuck.max_grip_diameter
        )));
    }
    out
}

/// What the bar leaves of the part (#294): a turned diameter is never larger than the
/// round bar, and a hexagon is round only within its flats (EN 10278: the inscribed
/// circle of a hexagon bar is its width across flats). A bar smaller than the part is
/// critical; a bar exactly as large leaves the bar's own surface on the part.
#[must_use]
pub fn stock_findings(stock: &StockSpec, part_radius: f64) -> Vec<Finding> {
    let part_d = 2.0 * part_radius;
    let (round, name) = match stock.form {
        StockForm::HexBar { across_flats } => {
            (across_flats, format!("SW {across_flats:.1} hexagon"))
        }
        StockForm::RoundBar | StockForm::Tube { .. } => {
            (stock.diameter, format!("Ø{:.1} bar", stock.diameter))
        }
    };
    let mut out = Vec::new();
    if round < part_d - MODEL_TOL {
        out.push(Finding::critical(match stock.form {
            StockForm::HexBar { .. } => format!(
                "the {name}'s flats lie inside the part's largest diameter Ø{part_d:.3}: \
                 the flats stay on the part"
            ),
            _ => format!("the {name} is smaller than the part's largest diameter Ø{part_d:.3}"),
        }));
    } else if round < part_d + MODEL_TOL {
        out.push(Finding::quality(format!(
            "the {name} is as large as the part's largest diameter Ø{part_d:.3}: that \
             diameter keeps the bar's own surface, it is not turned"
        )));
    }
    out
}

/// Whether the bar fits the machine: larger than the largest turning diameter it
/// would hit the bed or the slides, larger than the chuck opens it cannot be held.
#[must_use]
pub fn machine_findings(wp: &Workpiece, machine: &MachineProfile) -> Vec<Finding> {
    let d = 2.0 * wp.stock_radius;
    let mut out = Vec::new();
    if d > machine.max_turning_diameter + 1e-9 {
        out.push(Finding::critical(format!(
            "the Ø{d:.1} bar is larger than the {}'s largest turning diameter, Ø{:.2}",
            machine.name, machine.max_turning_diameter
        )));
    }
    if d > machine.chuck.max_grip_diameter + 1e-9 {
        out.push(Finding::critical(format!(
            "the Ø{d:.1} bar is larger than the chuck grips, Ø{:.1}",
            machine.chuck.max_grip_diameter
        )));
    }
    if wp.length > machine.max_turning_length + 1e-9 {
        out.push(Finding::critical(format!(
            "the {:.1} mm part is longer than the {}'s longest turning length, {:.1} mm",
            wp.length, machine.name, machine.max_turning_length
        )));
    }
    out
}

/// What the tool changer means for the plan: more tools than an automatic changer holds
/// is incomplete (the operator must reload during the program); a toolpost changed by
/// hand stops the program at every change, which is how it gets every tool, however many
/// positions it has. Tool numbers are the library's (the crib's), not stations:
/// which station holds which tool is set up on the machine.
#[must_use]
pub fn tool_changer_findings(
    operations: &[Operation],
    changer: &intuicam_tooling::ToolChanger,
    shared: &[StationAssignment],
) -> Vec<Finding> {
    let mut tools: Vec<u32> = operations.iter().map(|o| o.tool_number).collect();
    tools.sort_unstable();
    tools.dedup();
    let mut out = Vec::new();
    let held = changer.stations();
    #[allow(clippy::cast_possible_truncation)]
    let used = tools.len() as u32;
    // tools that share a station need one place between them
    let pockets: std::collections::BTreeSet<u32> = shared.iter().map(|a| a.pocket).collect();
    let needed = tools.len() + pockets.len() - shared.len();
    // a toolpost changed by hand is reloaded at every change anyway (the stops below):
    // more tools than positions is only a shortfall for an automatic changer
    if needed > held as usize && changer.automatic() {
        out.push(Finding::incomplete(format!(
            "the plan uses {used} tools, the {} holds {held}: reload tools during the program",
            changer.label()
        )));
    }
    if !changer.automatic() {
        let changes = operations
            .windows(2)
            .filter(|w| w[0].tool_number != w[1].tool_number)
            .count()
            + usize::from(!operations.is_empty());
        out.push(Finding::info(format!(
            "{} stops the program {changes} times for the operator to change tools",
            changer.label()
        )));
    }
    out
}

/// Operations whose tool reference point goes past the spindle axis by more than its
/// nose radius plus [`AXIS_OVERRUN`]. X is radial and positive away from the axis
/// (ISO 841 / DIN 66217). Facing and parting run their edge a little past the centre on
/// purpose, so that no pip stays; a point further past than that puts the cutting edge
/// on the far side, which no planned operation does: such a path is a planning fault.
#[must_use]
pub fn axis_findings(operations: &[Operation]) -> Vec<Finding> {
    operations
        .iter()
        .filter_map(|o| {
            let low = o
                .path
                .segments()
                .map(|(_, m)| m.to.r)
                .fold(o.path.start.r, f64::min);
            (low < -(o.nose_radius + AXIS_OVERRUN)).then(|| {
                Finding::critical(format!(
                    "{} ({}): the tool crosses the spindle axis, to X{:.3}",
                    o.kind.label(),
                    o.tool_id,
                    2.0 * low
                ))
            })
        })
        .collect()
}

/// How far (mm) past the point where its edge reaches the axis a tool may run. No
/// standard gives this; the planner's own overruns are 0.1 mm (facing) and 0.2 mm
/// (parting off), and the fault this guards against (issue #190) ran 20 mm past.
pub const AXIS_OVERRUN: f64 = 0.5;

/// The gouge of a simulation in words, judged the way [`simulation_findings`] judges
/// it: a cut no deeper than [`COLLISION_DEPTH`] is the rounding of the polygon
/// arithmetic along the finished faces (issue #214: 0.34 nm on Sample 1), not a cut
/// into the part, and reads "no gouge". A deeper one gives its area with its depth.
#[must_use]
pub fn gouge_summary(v: &Verification) -> String {
    if v.gouge_depth <= COLLISION_DEPTH {
        "no gouge".to_owned()
    } else {
        format!(
            "gouge {:.4} mm², up to {:.3} mm deep",
            v.gouge_area, v.gouge_depth
        )
    }
}

/// The critical findings of a simulation, the `source` naming what was simulated (the
/// plan's toolpaths, the posted program read back).
#[must_use]
pub fn simulation_findings(v: &Verification, source: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    if v.gouge_area > 1e-4 && v.gouge_depth > COLLISION_DEPTH {
        out.push(Finding::critical(format!(
            "{source}: {:.4} mm² cut from the part, up to {:.3} mm deep",
            v.gouge_area, v.gouge_depth
        )));
    }
    if v.rapid_collision_area > 1e-6 && v.rapid_collision_depth > COLLISION_DEPTH {
        out.push(Finding::critical(format!(
            "{source}: a rapid move runs through {:.4} mm² of material, up to {:.3} mm deep",
            v.rapid_collision_area, v.rapid_collision_depth
        )));
    }
    if v.holder_collision_area > 1e-6 && v.holder_collision_depth > COLLISION_DEPTH {
        out.push(Finding::critical(format!(
            "{source}: a tool holder runs through {:.4} mm² of material, up to {:.3} mm deep",
            v.holder_collision_area, v.holder_collision_depth
        )));
    }
    if v.fixture_collision_area > 1e-6 && v.fixture_collision_depth > COLLISION_DEPTH {
        out.push(Finding::critical(format!(
            "{source}: a tool or its holder runs {:.3} mm into the chuck ({:.4} mm²)",
            v.fixture_collision_depth, v.fixture_collision_area
        )));
    }
    out
}

impl Operation {
    /// The operation as the simulation runs it: outline, holder and path.
    #[must_use]
    pub fn cut(&self) -> Cut {
        Cut {
            outline: self.outline.clone(),
            holder: self.holder.clone(),
            bar: self.bar,
            path: self.path.clone(),
            centre: self.centre.clone(),
        }
    }
}

impl Plan {
    /// Simulates `cuts` (outline and holder about the reference point, path) on this
    /// plan's bar, as the plan's own operations were: the same stock, part, material to
    /// keep and chuck. Used to check toolpaths that come from elsewhere, such as the
    /// posted program read back.
    #[must_use]
    pub fn simulate(&self, cuts: &[Cut]) -> Verification {
        self.simulate_material(cuts).0
    }

    /// [`Plan::simulate`], with the material left standing after the cuts.
    #[must_use]
    pub fn simulate_material(&self, cuts: &[Cut]) -> (Verification, MultiPolygon<f64>) {
        verify_with(
            &self.workpiece.stock(),
            &protected_part(&self.workpiece, &self.protected_zones()),
            &self.workpiece.keep_after_turning(),
            &self.workpiece.fixture(),
            cuts,
        )
    }

    /// The tailstock centre as it stands while the posted program runs tool `number`,
    /// once the centre hole is drilled. A run of one tool that goes on after the centre is
    /// backed off counts as unsupported.
    #[must_use]
    pub fn centre_for_tool(&self, number: u32, centre_drilled: bool) -> Vec<Vec<Zr>> {
        let after = self
            .operations
            .iter()
            .position(|o| o.kind == OperationKind::CentreDrilling)
            .filter(|_| centre_drilled);
        let Some(after) = after else {
            return Vec::new();
        };
        let mut runs = self.operations[after + 1..]
            .iter()
            .filter(|o| o.tool_number == number);
        let Some(first) = runs.next() else {
            return Vec::new();
        };
        if runs.any(|o| o.centre.is_empty()) {
            return Vec::new();
        }
        first.centre.clone()
    }

    /// `true` when `number` is the tool that drills the centre hole.
    #[must_use]
    pub fn drills_centre(&self, number: u32) -> bool {
        self.operations
            .iter()
            .any(|o| o.kind == OperationKind::CentreDrilling && o.tool_number == number)
    }

    /// Boxes the simulation does not count as part: [`Plan::thread_zones`],
    /// [`Plan::groove_allowances`] and [`Plan::drill_allowances`].
    #[must_use]
    pub fn protected_zones(&self) -> Vec<[f64; 4]> {
        self.thread_zones
            .iter()
            .chain(&self.groove_allowances)
            .chain(&self.drill_allowances)
            .copied()
            .collect()
    }

    /// The plan's own operations as the simulation runs them.
    #[must_use]
    pub fn cuts(&self) -> Vec<Cut> {
        self.operations.iter().map(Operation::cut).collect()
    }

    /// The material the plan's own operations leave standing.
    #[must_use]
    pub fn remaining_material(&self) -> MultiPolygon<f64> {
        self.simulate_material(&self.cuts()).1
    }
}

#[cfg(test)]
mod tests {
    // Reference: closed form of Kienzle's force. Per mm of edge kc1.1·h^(1−mc); a Ø10 drill
    // with a 118° point at 0.2 mm/rev: h = 0.1·sin 59° and M = kc·d²·f/8 (Böge, Handbuch
    // Maschinenbau (2021), eq. 58.77, p. 1216).
    #[test]
    fn blades_and_drills_load_the_jaws_by_kienzle() {
        let m = intuicam_tooling::builtin_material("c45").unwrap();
        let want = m.kc11 * 0.05_f64.powf(1.0 - m.mc);
        assert!((super::chip_force(&m, 0.05) - want).abs() < 1e-6 * want);
        assert_eq!(super::chip_force(&m, 0.0), 0.0);
        let sin = 59.0_f64.to_radians().sin();
        let kc = m.kc11 * (0.1 * sin).powf(-m.mc);
        let (torque, _) = super::drilling_load(&m, 10.0, 10.0, 118.0, 0.2);
        assert!((torque - kc * 100.0 * 0.2 / 8000.0).abs() < 1e-9 * torque);
    }

    // Reference: Machinery's Handbook, 31st ed., worked example on page 1153: a 7/8 in
    // drill of standard design in steel of 200 BHN at 0.008 in/rev needs a thrust of
    // 2313 lb with a wear factor of 1.30, so 1779 lb sharp.
    #[test]
    fn drilling_thrust_is_that_of_the_handbook_example() {
        let m = intuicam_tooling::builtin_material("c45").unwrap();
        let (_, thrust) = super::drilling_load(&m, 0.875 * 25.4, 0.875 * 25.4, 118.0, 0.2032);
        let want = 2313.0 / 1.3 * 4.448_222;
        assert!((thrust - want).abs() < 0.005 * want, "{thrust} for {want}");
    }

    // Reference: VDI 3106:2004-04 eqs. 5 and 6, slip without tipping: a part with friction
    // µ both ways holds a drill while S_µ·√((2M/(d·µ))² + (T/µ)²) ≤ F. The feed found meets
    // that with equality; one the chuck holds is left alone.
    #[test]
    fn a_drill_is_fed_as_fast_as_the_jaws_hold_it() {
        let m = intuicam_tooling::builtin_material("c45").unwrap();
        let mut spec = intuicam_tooling::WorkholdingSpec {
            friction_coeff: Some(0.25),
            jaw_mass_kg: 0.0,
            static_clamping_force_n: 14_000.0,
            ..Default::default()
        };
        let grip = super::ClampingLoad {
            grip_diameter_mm: 32.0,
            grip_length_mm: 15.0,
            ..super::NO_LOAD
        };
        let f = super::held_drill_feed(&spec, &grip, &m, (18.0, 118.0), 0.2).unwrap();
        let (torque, thrust) = super::drilling_load(&m, 18.0, 18.0, 118.0, f);
        let need = 1.3 * (2000.0 * torque / (32.0 * 0.25)).hypot(thrust / 0.25);
        assert!((need - 14_000.0).abs() < 1.0, "{need} at {f}");
        spec.static_clamping_force_n = 100_000.0;
        assert!(super::held_drill_feed(&spec, &grip, &m, (18.0, 118.0), 0.2).is_none());
    }

    // Reference: Dubbel, Taschenbuch für den Maschinenbau 2 (2020), Tab. 41.4, p. 925:
    // measured feed force of drilling Ck 60, kf1.1 1170 ± 100 N/mm², 1−mf 0.57, taken for
    // each of the two lips, b = d/(2·sin 59°), h = f/2·sin 59°. A second, independent
    // source for the same force; Ck 60 (group 4) is set at its own kc1.1. The two agree
    // within 20 % over the drills and feeds of a small lathe.
    #[test]
    fn drilling_thrust_agrees_with_measured_coefficients() {
        let mut m = intuicam_tooling::builtin_material("c45").unwrap();
        m.kc11 = intuicam_tooling::material::material_group(4)
            .unwrap()
            .kc11
            .unwrap();
        let sin = 59.0_f64.to_radians().sin();
        for (d, f) in [(5.0, 0.1), (8.0, 0.15), (10.0, 0.2), (13.0, 0.25)] {
            let want = 2.0 * d / (2.0 * sin) * (0.5 * f * sin).powf(0.57) * 1170.0;
            let (_, thrust) = super::drilling_load(&m, d, d, 118.0, f);
            assert!(
                (thrust / want - 1.0).abs() < 0.2,
                "Ø{d}: {thrust} for {want}"
            );
        }
    }

    // Reference: closed forms of a uniform cantilever (Roark 7th ed. Table 8.1): a force F
    // at a bends it F·a³/(3EI), a moment M there M·a²/(2EI). A 1000 N push at the chuck at
    // r 15 turns the part towards the tool, one at the tailstock away from it; 1000 N of
    // cutting force moves the surface by √(r² + δ²) − r ≈ δ²/d.
    #[test]
    fn a_shoulder_cut_bends_the_part_by_its_moment() {
        use intuicam_tooling::slenderness::{second_moment, Beam, Support};
        let ei = 210_000.0 * second_moment(20.0, 0.0);
        let beam = Beam::uniform(100.0, ei, 400);
        let a = 60.0_f64;
        let cut = |force_n: f64, z: f64, r: f64| super::PeakCut {
            at: Zr::new(-40.0, 15.0),
            force_n,
            push_n: Zr::new(z, r),
        };
        let error = |c| super::shoulder_size_error(&beam, Support::ChuckOnly, a, 20.0, &c);
        let turn = 2.0 * 15_000.0 * a * a / (2.0 * ei);
        assert!((error(cut(0.0, -1000.0, 0.0)) + turn).abs() < 1e-6 * turn);
        assert!((error(cut(0.0, 1000.0, 0.0)) - turn).abs() < 1e-6 * turn);
        let away = 1000.0 * a.powi(3) / (3.0 * ei);
        assert!((error(cut(0.0, 0.0, -1000.0)) - 2.0 * away).abs() < 1e-6 * away);
        let second = 2.0 * (10.0_f64.hypot(away) - 10.0);
        assert!((error(cut(1000.0, 0.0, 0.0)) - second).abs() < 1e-4 * second);
    }

    // Reference: the closed form above on a Ø20 bar 50 mm out of the chuck: 1500 N at the
    // chuck, 14 mm beside the axis, 30 mm out: 2·M·a²/(2EI) = 0.0115 mm smaller. Half of a
    // 13 µm zone is less than that, half of a 33 µm zone and ±0.1 mm are more.
    #[test]
    fn a_shoulder_is_reported_on_the_fit_it_bends_out_of() {
        let c45 = intuicam_tooling::material::builtin_material("c45").unwrap();
        let q = Quality::default();
        let wp = bar(50.0);
        let cut = super::PeakCut {
            at: Zr::new(wp.chuck_face + 30.0, 14.0),
            force_n: 0.0,
            push_n: Zr::new(-1500.0, 0.0),
        };
        let say = |width: f64, z_front: f64| {
            let fit = FitZone {
                name: "Ø20 h6".into(),
                z_front,
                z_back: z_front - 10.0,
                width,
            };
            super::shoulder_findings(&wp, &c45, &q, &[fit], &[&cut])
        };
        let got = say(0.013, cut.at.z + 10.0);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].message.contains("0.0115 mm smaller"), "{got:?}");
        assert!(say(0.033, cut.at.z + 10.0).is_empty());
        assert!(say(0.013, cut.at.z - 5.0).is_empty(), "behind the fit");
    }

    // Reference: closed form. With degression 2 a sharp V would remove the same section in
    // every pass; with the P/4 root flat of ISO 68-1 the first pass, d = 0.4 mm at
    // P = 1.5 mm, removes 0.375·0.4 + 0.4²·tan 30° = 0.242376 mm² with a 0.2 mm chip, more
    // than each later one.
    #[test]
    fn thread_force_uses_the_v_shaped_section() {
        let material = intuicam_tooling::builtin_material("c45").unwrap();
        let cycle = crate::thread::ThreadCycle {
            pitch: 1.5,
            z_start: 3.0,
            z_end: -10.0,
            drive_r: 13.0,
            crest_r: 12.0,
            depth: 0.92,
            first_depth: 0.4,
            degression: 2.0,
            compound_deg: 0.0,
            spring_passes: 1,
        };
        let want = material.kc11 * 0.2_f64.powf(-material.mc) * 0.242_376;
        let got = super::thread_force(&material, &cycle);
        assert!((got - want).abs() < 1e-3 * want, "got {got}, want {want}");
    }

    use super::*;
    use intuicam_analysis::stock::StockForm;

    fn verification(gouge_area: f64, gouge_depth: f64) -> Verification {
        Verification {
            gouge_area,
            gouge_depth,
            rapid_collision_area: 0.0,
            rapid_collision_depth: 0.0,
            leftover_area: 0.0,
            leftover_depth: 0.0,
            holder_collision_area: 0.0,
            holder_collision_depth: 0.0,
            fixture_collision_area: 0.0,
            fixture_collision_depth: 0.0,
        }
    }

    // Reference: no outside authority; regression test for issue #214. The values are
    // the ones measured on Sample 1 (default_lathe, main af1e8c3): 2.15e-6 mm² over
    // 3.36e-7 mm depth, far below the 1 µm model tolerance.
    #[test]
    fn sub_nanometre_rounding_is_not_reported_as_a_gouge() {
        let v = verification(2.15e-6, 3.36e-7);
        assert_eq!(gouge_summary(&v), "no gouge");
        assert!(simulation_findings(&v, "plan").is_empty());
        // At the limit it is still rounding; past it the area and depth are shown.
        assert_eq!(
            gouge_summary(&verification(1e-3, COLLISION_DEPTH)),
            "no gouge"
        );
        assert_eq!(
            gouge_summary(&verification(0.0213, 0.05)),
            "gouge 0.0213 mm², up to 0.050 mm deep"
        );
    }

    // Reference: cantilever with an end load, δ = F·L³/(3·E·I) (Roark 7th ed. Table 8.1
    // case 1a), and ISO 2768-1 Table 1 class m, ±0.2 mm over 6–30 mm. A Ø20 C45 part held
    // 200 mm out (I = 7854 mm⁴, E = 210 000 N/mm²) under 100 N bends 0.1617 mm, so its
    // diameter grows by 0.323 mm > 0.2: refused; a tailstock centre cuts it to
    // 0.0098·F·L³/(E·I) = 0.0048 mm. At 100 mm it bends 0.0202 mm (within tolerance) but
    // stands 101/22 = 4.6 bar diameters out, beyond TC 9-524's 3 (page 7-30); at 50 mm,
    // 51/22 = 2.3: nothing to say.
    #[test]
    fn slender_parts_are_refused_or_asked_to_be_supported() {
        let c45 = intuicam_tooling::material::builtin_material("c45").unwrap();
        let q = Quality::default();
        let long = slender_findings_under(&bar(200.0), &c45, &q, &[], 100.0);
        assert_eq!(long.len(), 1, "{long:?}");
        assert!(long[0].is_critical());
        assert!(
            long[0].message.contains("bends 0.162 mm"),
            "{}",
            long[0].message
        );
        assert!(long[0]
            .message
            .contains("a tailstock centre would cut it to 0.005 mm"));
        let mid = slender_findings_under(&bar(100.0), &c45, &q, &[], 100.0);
        assert_eq!(mid.len(), 1, "{mid:?}");
        assert!(!mid[0].is_critical());
        assert!(mid[0].message.contains("4.6 times"), "{}", mid[0].message);
        assert!(slender_findings_under(&bar(50.0), &c45, &q, &[], 100.0).is_empty());
        // a tighter tolerance than the bend refuses even the 100 mm part
        let tight = Quality {
            tolerance_mm: Some(0.02),
            ..q
        };
        assert!(slender_findings_under(&bar(100.0), &c45, &tight, &[], 100.0)[0].is_critical());
    }

    // Reference: δ = F·L³/(3·E·I) (Roark 7th ed. Table 8.1 case 1a) and ISO 286-1 Table 1,
    // IT6 over 18–30 mm = 13 µm, IT9 = 52 µm. The Ø20 bar 50 mm out under 200 N bends
    // 0.0051 mm, so the diameter grows by 0.0101 mm: more than half of IT6, less than half
    // of IT9. At 25 mm from the jaws it is an eighth of that.
    #[test]
    fn a_cylinder_that_bends_out_of_its_fit_is_reported() {
        let c45 = intuicam_tooling::material::builtin_material("c45").unwrap();
        let q = Quality::default();
        let findings = |z_front: f64, width: f64| {
            let fit = FitZone {
                name: "Ø20 h6".into(),
                z_front,
                z_back: -30.0,
                width,
            };
            slender_findings_under(&bar(50.0), &c45, &q, &[fit], 200.0)
        };
        let tight = findings(0.0, 0.013);
        assert_eq!(tight.len(), 1, "{tight:?}");
        assert!(!tight[0].is_critical());
        assert!(
            tight[0].message.starts_with("Ø20 h6: under the 200 N"),
            "{}",
            tight[0].message
        );
        assert!(findings(0.0, 0.052).is_empty());
        assert!(findings(-25.0, 0.013).is_empty());
        // the finding asks for a centre, and a centre at the front end (a propped
        // cantilever does not move at the prop) takes the bend away
        assert!(asks_for_support(&tight[0]));
        let mut held = bar(50.0);
        held.centre_hole = Some(intuicam_tooling::CentreHole::sizes()[2]);
        let fit = FitZone {
            name: "Ø20 h6".into(),
            z_front: 0.0,
            z_back: -30.0,
            width: 0.013,
        };
        let held = slender_findings_under(&held, &c45, &q, &[fit], 200.0);
        assert!(!held.iter().any(asks_for_support), "{held:?}");
    }

    // Reference: Roark 7th ed. Table 9.2 case 5: the stress of the ring grows in
    // proportion to the clamping force, and the jaws apply no more than the chuck gives.
    // The strength is set to the stress at 18 kN.
    #[test]
    fn a_tube_is_judged_at_the_guideline_force_up_to_the_chucks() {
        let mut wp = bar(40.0);
        wp.stock_inner_radius = 8.0;
        wp.grip_length = 12.0;
        let t = wp.stock_radius - 8.0;
        let mut material = intuicam_tooling::builtin_material("c45").unwrap();
        material.yield_strength = Some(intuicam_tooling::wall::tube_clamping_stress(
            3,
            18_000.0,
            wp.stock_radius - 0.5 * t,
            t,
            12.0,
        ));
        let profile = TurnProfile {
            face_recesses: Vec::new(),
            outer: Vec::new(),
            inner: Vec::new(),
            length: 40.0,
            max_radius: 10.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let machine = MachineProfile::generic_fanuc();
        let tools = ToolLibrary::default_lathe();
        let judge = |asked: f64, chuck: f64| {
            let spec = WorkholdingSpec {
                static_clamping_force_n: chuck,
                ..WorkholdingSpec::default()
            };
            let mut clamping =
                super::clamping_check(&wp, &material, &machine, &tools, &spec, &[], 22.0);
            clamping.guideline.1.required.slip_force_n = 500.0;
            clamping.guideline.1.required.static_force_n = asked;
            super::wall_findings(&profile, &material, &wp, &spec, None, &clamping, &[])
        };
        // 24 kN asked for, and the chuck can give it: the wall yields
        let yields = judge(24_000.0, 58_000.0);
        assert_eq!(yields.len(), 1, "{yields:?}");
        assert!(yields[0].is_critical());
        // a 14 kN chuck cannot press that hard
        assert!(judge(24_000.0, 14_000.0).is_empty());
        // 5 kN do, the chuck's full force would be too much
        let too_strong = judge(5_000.0, 58_000.0);
        assert_eq!(too_strong.len(), 1, "{too_strong:?}");
        assert!(!too_strong[0].is_critical());
        assert!(too_strong[0].contains("no more than about 18000 N"));
    }

    fn bar(length: f64) -> Workpiece {
        let zr = |z, r| Zr { z, r };
        let profile = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                zr(0.0, 0.0),
                zr(0.0, 10.0),
                zr(-length, 10.0),
                zr(-length, 0.0),
            ],
            inner: Vec::new(),
            length,
            max_radius: 10.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: Vec::new(),
        };
        let stock = StockSpec {
            form: StockForm::RoundBar,
            diameter: 22.0,
            length: length + 10.0,
            front_allowance: 1.0,
            chuck_face_z: -length,
            parting_z: -length,
            fits_chuck: true,
            reason: String::new(),
        };
        Workpiece::new(&profile, &stock, 3.0)
    }

    /// Reference: the machine profile's own limit, `max_turning_length` (500 mm for the
    /// generic Fanuc-style lathe; a profile value, not a standard). A part of exactly
    /// that length is released, one 0.1 mm longer is a critical refusal.
    #[test]
    fn part_longer_than_the_machines_turning_length_is_refused() {
        let m = MachineProfile::generic_fanuc();
        let limit = m.max_turning_length;
        assert!((limit - 500.0).abs() < 1e-9);
        let critical = |l: f64| {
            machine_findings(&bar(l), &m)
                .iter()
                .any(|f| format!("{f:?}").contains("longest turning length"))
        };
        assert!(!critical(limit));
        assert!(critical(limit + 0.1));
    }
}
