//! What the posted program does to the material and to the machine: the surface it leaves
//! on every face of the part, and the cutting forces on the way there (issue #184,
//! P3 and P4).
//!
//! Everything is taken from the program read back ([`intuicam_nc::read`]) and the
//! constructed section; the planner's own numbers (`Operation::cutting`) are never used.
//! All results are **predictions** of closed-form models, not measurements.
//!
//! # The surface
//!
//! In a half-plane through the spindle axis the tool is seen once per revolution. Its
//! outline, set down at every revolution's position, cuts the surface out of the
//! material; what stays is the lower envelope of those outlines (the kinematic, or
//! theoretical, profile). Over each straight face of the constructed section the height
//! of that envelope above the face gives
//!
//! - the material **left** on the face or cut **out** of it, held to the face's tolerance
//!   (ISO 2768-1 or an ISO 286 zone), and
//! - the arithmetic mean deviation `Ra` (ISO 21920-2) about the least-squares line, for
//!   faces long enough to hold [`MIN_MARKS`] feed marks. Neither the λs nor the λc profile
//!   filter is applied: the profile has no noise and no waviness to filter out.
//!
//! For a round nose this is `Rt = f²/(8·rε)` and, for the parabola it approximates,
//! `Ra = 4/(9·√3)·Rt = f²/(31.18·rε)`; handbooks round it to `f²/(32·rε)`. Built-up edge,
//! wear, vibration and minimum chip thickness make a real surface rougher.
//!
//! # The forces
//!
//! The cutting edge is split into short elements. At each position along a feed move the
//! elements standing in material cut a chip of thickness `h = f·cos θ` (`θ` between the
//! element's normal and the feed direction, so `h = f·sin κr` on a straight edge) and
//! width `Δb`, and Kienzle's law gives `Fc = Σ kc1.1·h^(1−mc)·Δb` (O. Kienzle, VDI-Z 94,
//! 1952; constants per VDI 3323 group, ISCAR catalogue p. 1112, in
//! `intuicam_tooling::material`). A drill shares the feed between its two lips. A
//! threading pass cuts the area its 60° V gains over the pass before. Tool wear and rake
//! corrections are left out; below about `h = 0.05 mm` the law is an extrapolation.

use std::f64::consts::{PI, TAU};

use std::collections::{BTreeMap, BTreeSet};

use geo::{Area, BoundingRect, MultiPolygon};
use intuicam_analysis::features::Side;
use intuicam_analysis::FeatureKind;
use intuicam_cam::grid::GridOps;
use intuicam_cam::shape::{real_insert, ARC_TOLERANCE};
use intuicam_cam::simulate::sweep;
use intuicam_cam::{FitRequest, OperationKind, Plan};
use intuicam_geom::lathe::Zr;
use intuicam_nc::read::{FeedMode, SpindleSpeed, G76};
use intuicam_nc::{MotionKind, NcProgram, ToolTableEntry};
use intuicam_project::Settings;
use intuicam_tooling::slenderness::{youngs_modulus, Beam, Support};
use intuicam_tooling::workholding::{
    evaluate_clamping, material_friction_factor, ClampingLoad, SAFETY_CLAMPING_FORCE,
    SAFETY_CUTTING_FORCE, SAFETY_FRICTION,
};
use intuicam_tooling::{MachineProfile, Material, ToolKind};
use serde::{Deserialize, Serialize};

use crate::check::{CheckResult, Status};
use crate::generate::GeneratedPart;
use crate::readback::{arc_steps, to_reference};

/// Fewest feed marks a face must hold for its `Ra` to be judged: ISO 21920-3 takes five
/// section lengths, each longer than a feed mark.
pub const MIN_MARKS: f64 = 5.0;
/// How far above the requested `Ra` the simulated one may lie. The planner picks its feed
/// with the handbook form `Ra = f²/(32·rε)`. The exact mean deviation of the parabola is
/// `4/(9·√3)·f²/(8·rε)`, 1.026 times that, and a circle instead of the parabola adds up to
/// `(f/2rε)²/4`, 1.6 % at `f = rε/2`; the rest is the third digit the feed is posted with.
pub const RA_MARGIN: f64 = 1.05;
/// Spacing (mm) of the samples along a face.
const SAMPLE: f64 = 0.005;
/// Heights (mm) above a face beyond which nothing is measured: "not machined".
const CEILING: f64 = 1.0;
/// Longest element of the cutting edge (mm).
const ELEMENT: f64 = 0.02;
/// Step (mm) between the positions the force is taken at.
const FORCE_STEP: f64 = 0.25;

/// A tool as the simulation sees it.
#[derive(Debug, Clone)]
pub struct ProcessTool {
    /// Tool number.
    pub number: u32,
    /// What it does first in the plan (a drill has two lips).
    pub kind: OperationKind,
    /// Outline about the reference point, counter-clockwise and convex.
    pub outline: Vec<Zr>,
    /// Nose or corner radius (mm).
    pub nose_radius: f64,
}

impl ProcessTool {
    /// Cutting edges that share the feed: a twist drill has two lips.
    fn lips(&self) -> f64 {
        if self.kind == OperationKind::Drilling {
            2.0
        } else {
            1.0
        }
    }

    /// The centres of its corner arcs about the reference point: the nose centre, and
    /// for a blade the other corner's.
    fn centres(&self) -> Vec<Zr> {
        let mut c = vec![Zr::new(0.0, 0.0)];
        if matches!(
            self.kind,
            OperationKind::Grooving | OperationKind::PartingOff
        ) {
            let far = self
                .outline
                .iter()
                .map(|p| p.z)
                .fold(f64::NEG_INFINITY, f64::max);
            c.push(Zr::new(far - self.nose_radius, 0.0));
        }
        if self.kind == OperationKind::FaceGrooving {
            let far = self
                .outline
                .iter()
                .map(|p| p.r)
                .fold(f64::NEG_INFINITY, f64::max);
            c.push(Zr::new(0.0, far - self.nose_radius));
        }
        c
    }

    /// Its edges, each with the centre of the corner arc it approximates, if it is one:
    /// the outline draws an arc as chords up to half a micrometre outside the circle,
    /// too coarse for a roughness.
    fn edges(&self) -> Vec<(Zr, Zr, Option<Zr>)> {
        let n = self.outline.len();
        let centres = self.centres();
        let r = self.nose_radius;
        (0..n)
            .map(|i| {
                let (a, b) = (self.outline[i], self.outline[(i + 1) % n]);
                let arc = centres.iter().copied().find(|c| {
                    r > 0.0
                        && (a.distance(*c) - r).abs() < 2.0 * ARC_TOLERANCE
                        && (b.distance(*c) - r).abs() < 2.0 * ARC_TOLERANCE
                });
                (a, b, arc)
            })
            .collect()
    }
}

/// How a step moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motion {
    /// Not cutting.
    Rapid,
    /// Feeding, mm per revolution.
    Feed(f64),
    /// A threading cycle.
    Thread(G76),
    /// Standing still for so many revolutions.
    Dwell(f64),
}

/// One straight move of a tool's reference point.
#[derive(Debug, Clone, Copy)]
pub struct ProcessStep {
    /// Program line.
    pub line: usize,
    /// Index into the tools.
    pub tool: usize,
    /// Start.
    pub from: Zr,
    /// End.
    pub to: Zr,
    /// How it moves.
    pub motion: Motion,
    /// Spindle speed in force.
    pub speed: SpindleSpeed,
    /// Programmed point less the reference point: constant surface speed holds at the
    /// programmed radius.
    pub programmed: Zr,
}

impl ProcessStep {
    /// Spindle speed (rpm) with the reference point at `p`: `n = 1000·vc/(π·D)`.
    fn rpm(&self, p: Zr, machine: &MachineProfile) -> f64 {
        rpm_at(self.speed, (p + self.programmed).r, machine)
    }
}

fn rpm_at(speed: SpindleSpeed, r: f64, machine: &MachineProfile) -> f64 {
    match speed {
        SpindleSpeed::Rpm(n) => n,
        SpindleSpeed::Css { vc, max_rpm } => {
            let n = 1000.0 * vc / (TAU * r.abs().max(1e-3));
            max_rpm.map_or(n, |m| n.min(m))
        }
    }
    .min(machine.effective_max_rpm())
}

/// The program's moves as steps of the tools' reference points.
#[must_use]
pub fn steps_of(
    nc: &NcProgram,
    table: &[ToolTableEntry],
    tools: &[ProcessTool],
    machine: &MachineProfile,
) -> Vec<ProcessStep> {
    let mut steps: Vec<ProcessStep> = Vec::new();
    let mut dwells = nc.dwells.iter().peekable();
    for (mi, m) in nc.motions.iter().enumerate() {
        while let Some(d) = dwells.next_if(|d| d.after_motions <= mi) {
            if let Some(&s) = steps.last() {
                steps.push(ProcessStep {
                    line: d.line,
                    from: s.to,
                    motion: Motion::Dwell(d.seconds * s.rpm(s.to, machine) / 60.0),
                    ..s
                });
            }
        }
        let Some(n) = m.tool else { continue };
        let (Some(tool), Some(d)) = (
            tools.iter().position(|t| t.number == n),
            table.iter().find(|t| t.number == n).and_then(to_reference),
        ) else {
            continue;
        };
        let speed = m.spindle.speed.unwrap_or(SpindleSpeed::Rpm(0.0));
        let per_rev = |feed: f64| match m.feed_mode {
            FeedMode::PerRevolution => feed,
            FeedMode::PerMinute => feed / rpm_at(speed, m.to.r, machine).max(1e-9),
        };
        let (ends, motion) = match m.kind {
            MotionKind::Rapid => (vec![m.to], Motion::Rapid),
            MotionKind::Linear { feed } => (vec![m.to], Motion::Feed(per_rev(feed))),
            MotionKind::Arc {
                clockwise,
                centre,
                feed,
            } => (
                arc_steps(m.from, m.to, centre, clockwise),
                Motion::Feed(per_rev(feed)),
            ),
            // passes of a thread cut with G33 lead by lead: the posts here write G76
            MotionKind::Thread { .. } => (vec![m.to], Motion::Rapid),
            MotionKind::ThreadCycle(c) => (vec![m.to], Motion::Thread(c)),
        };
        let mut at = m.from + d;
        for e in ends {
            let to = e + d;
            steps.push(ProcessStep {
                line: m.line,
                tool,
                from: at,
                to,
                motion,
                speed,
                programmed: Zr::new(-d.z, -d.r),
            });
            at = to;
        }
    }
    steps
}

/// The cut at one position of a tool.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    /// Width of the cut across the feed (mm): the depth of cut `ap` of a turning pass.
    pub width: f64,
    /// Length of cutting edge in the material (mm).
    pub edge: f64,
    /// Cutting force `Fc` (N).
    pub force: f64,
    /// Cutting torque about the spindle axis (N·m).
    pub torque: f64,
    /// `Σ Fc·|n_r|`: the cutting force on edge elements facing the axis, weighted by how
    /// much they do (N). The passive force is a fraction of it.
    pub radial: f64,
    /// The same along the axis (N): the feed force of a longitudinal pass is a fraction
    /// of it.
    pub axial: f64,
}

/// Kienzle's cutting force (N) of a chip `h` thick and `b` wide (mm):
/// `Fc = kc1.1·b·h^(1−mc)`.
#[must_use]
pub fn kienzle(material: &Material, b: f64, h: f64) -> f64 {
    if h <= 0.0 {
        return 0.0;
    }
    material.kc11 * b * h.powf(1.0 - material.mc)
}

/// The material near a step, for asking whether a point is inside.
struct Standing(Vec<(Zr, Zr)>);

impl Standing {
    /// The boundary of `wp` over the z range `lo..hi`.
    fn new(wp: &MultiPolygon<f64>, lo: f64, hi: f64) -> Self {
        Self(
            wp.0.iter()
                .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
                .flat_map(|r| r.0.windows(2))
                .filter(|w| w[0].x.max(w[1].x) >= lo && w[0].x.min(w[1].x) <= hi)
                .map(|w| (Zr::new(w[0].x, w[0].y), Zr::new(w[1].x, w[1].y)))
                .collect(),
        )
    }

    /// Even-odd rule along a ray towards +r.
    fn contains(&self, p: Zr) -> bool {
        self.0
            .iter()
            .filter(|(a, b)| {
                (a.z > p.z) != (b.z > p.z) && a.r + (b.r - a.r) * (p.z - a.z) / (b.z - a.z) > p.r
            })
            .count()
            % 2
            == 1
    }
}

/// An element of a cutting edge: its ends, outward normal and length.
struct Element {
    from: Zr,
    to: Zr,
    normal: Zr,
    length: f64,
}

impl Element {
    /// The middle and length of the part of the element, moved by `d`, that stands in the
    /// material. The element where the edge enters it counts in part: counted whole, a cut
    /// 0.4 mm wide comes out up to a tenth too wide (#547).
    fn engaged(&self, d: Zr, standing: &Standing) -> Option<(Zr, f64)> {
        let (a, b) = (self.from + d, self.to + d);
        match (standing.contains(a), standing.contains(b)) {
            (false, false) => None,
            (true, true) => Some((a.lerp(b, 0.5), self.length)),
            (a_in, _) => {
                let (within, beyond) = if a_in { (a, b) } else { (b, a) };
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..8 {
                    let m = 0.5 * (lo + hi);
                    if standing.contains(within.lerp(beyond, m)) {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                let share = 0.5 * (lo + hi);
                Some((within.lerp(beyond, 0.5 * share), share * self.length))
            }
        }
    }
}

fn elements(tool: &ProcessTool) -> Vec<Element> {
    let mut out = Vec::new();
    for (a, b, _) in tool.edges() {
        let l = a.distance(b);
        if l < 1e-9 {
            continue;
        }
        let u = (b - a) * (1.0 / l);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (l / ELEMENT).ceil() as usize;
        #[allow(clippy::cast_precision_loss)]
        out.extend((0..n).map(|k| Element {
            from: a.lerp(b, k as f64 / n as f64),
            to: a.lerp(b, (k + 1) as f64 / n as f64),
            normal: Zr::new(u.r, -u.z), // counter-clockwise: outside is on the right
            length: l / n as f64,
        }));
    }
    out
}

/// The cut of `tool` with its reference point at `p`, feeding along the unit vector `dir`
/// at `f` mm/rev into `standing`.
fn cut_at(
    tool: &ProcessTool,
    elements: &[Element],
    p: Zr,
    dir: Zr,
    f: f64,
    standing: &Standing,
    material: &Material,
) -> Cut {
    let lips = tool.lips();
    let mut c = Cut::default();
    for e in elements {
        let facing = e.normal.dot(dir);
        // the middle of the chip lies half a feed ahead of the edge
        if facing <= 1e-6 {
            continue;
        }
        let Some((q, length)) = e.engaged(p + dir * (0.5 * f), standing) else {
            continue;
        };
        if q.r <= 0.0 {
            continue;
        }
        let force = lips * kienzle(material, length, f * facing / lips);
        c.width += length * facing;
        c.edge += length;
        c.force += force;
        c.torque += force * q.r / 1000.0;
        c.radial += force * e.normal.r.abs();
        c.axial += force * e.normal.z.abs();
    }
    c
}

/// The heaviest cut of one tool, by one measure.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Peak {
    /// Program line.
    pub line: usize,
    /// Tool number.
    pub tool: u32,
    /// Reference point.
    pub at: Zr,
    /// Feed (mm/rev).
    pub feed: f64,
    /// Spindle speed (rpm).
    pub rpm: f64,
    /// The cut.
    pub cut: Cut,
    /// Net cutting power `P = 2π·n·M` (kW), ISO 80000-4.
    pub power_kw: f64,
    /// Net power the machine gives at that speed (kW).
    pub available_kw: f64,
    /// Grip torque at that speed over cutting torque (VDI 3106).
    pub grip_safety: f64,
}

/// The loads of one tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolLoad {
    /// Tool number.
    pub tool: u32,
    /// The first operation it does.
    pub kind: OperationKind,
    /// Where the cutting force is largest.
    pub force: Peak,
    /// Where it takes the largest share of the available power.
    pub power: Peak,
    /// Where the grip has the least in hand.
    pub grip: Peak,
}

/// The surfaces whose finish is judged apart: each is left by its own kind of operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    /// The turned or bored contour.
    Contour,
    /// The front face.
    Front,
    /// Walls and floor of a groove.
    Groove,
}

impl Surface {
    /// The name of its finish check.
    #[must_use]
    pub fn check(self) -> &'static str {
        match self {
            Self::Contour => "finish",
            Self::Front => "finish-front",
            Self::Groove => "finish-groove",
        }
    }
}

/// How a face came out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceSurface {
    /// Ends on the constructed section.
    pub from: Zr,
    /// See `from`.
    pub to: Zr,
    /// `cylinder`, `face` or `cone`.
    pub shape: String,
    /// `true` in the bore.
    pub internal: bool,
    /// Which finish check judges it.
    pub surface: Surface,
    /// Tool that cut most of it last; `None` when nothing came within 1 mm.
    pub tool: Option<u32>,
    /// Its operation.
    pub kind: Option<OperationKind>,
    /// Program line that cut most of it last.
    pub line: usize,
    /// Feed there (mm/rev).
    pub feed: f64,
    /// Share of the face (its corners left out) a tool came within 1 mm of.
    pub covered: f64,
    /// Highest point of the surface over the constructed face (mm): material left.
    pub left: f64,
    /// Lowest point (mm), negative where the cut goes into the part.
    pub low: f64,
    /// Mean height (mm).
    pub mean: f64,
    /// Lowest height (mm) a measuring face finds: it rests on the peaks, so this is the
    /// least of the highest points within one feed mark's length.
    pub contact_low: f64,
    /// Limits of the height along the normal (mm): the face's tolerance.
    pub limits: (f64, f64),
    /// The tolerance's name.
    pub tolerance: String,
    /// `Ra` (µm), when the face is long enough to judge.
    pub ra_um: Option<f64>,
    /// How far the part bends away from the last cut there (mm), at most.
    pub deflection: f64,
    /// The steps whose cuts are left on it.
    #[serde(skip)]
    cutters: Vec<usize>,
    /// The plan itself warns that this face can bend out of its fit.
    #[serde(default)]
    pub bend_reported: bool,
    /// Why the face is not judged (uncut as the plan says, or a thread on it).
    pub excused: Option<String>,
}

impl FaceSurface {
    /// `true` when an ISO 286 zone applies to it.
    #[must_use]
    pub fn has_fit(&self) -> bool {
        self.tolerance.starts_with("ISO 286")
    }

    /// The share of its tolerance the face uses: over 1 is out. A toleranced diameter is
    /// a two-point size (ISO 14405-1) measured on the peaks; elsewhere the lowest valley
    /// counts, so that no cut into the part goes unseen.
    #[must_use]
    pub fn tolerance_used(&self) -> f64 {
        let (lo, hi) = self.limits;
        let (mid, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
        let low = if self.has_fit() {
            self.contact_low
        } else {
            self.low
        };
        ((self.left - mid) / half).max((mid - low) / half)
    }

    /// Where it is, for a message.
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "{}{} z {:.2}…{:.2} Ø{:.2}…{:.2}",
            if self.internal { "inner " } else { "" },
            self.shape,
            self.from.z,
            self.to.z,
            2.0 * self.from.r,
            2.0 * self.to.r
        )
    }
}

/// What the program does to the part and the machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessReport {
    /// Every straight face long enough to measure.
    pub faces: Vec<FaceSurface>,
    /// Per tool, in the order of use.
    pub loads: Vec<ToolLoad>,
    /// Requested `Ra` (µm).
    pub requested_ra_um: f64,
    /// Least torque safety factor the chuck must have in hand (VDI 3106).
    pub grip_target: f64,
    /// Area (mm²) of the chips: width of cut summed along every feed move.
    pub chip_area: f64,
    /// Area (mm²) the simulation took off the section on the same moves.
    pub removed_area: f64,
}

/// Measures the profile height above the line `a → b` (material on the left of it) cut
/// by `steps`, at points `SAMPLE` apart between `t0` and `t1` along it: `(height, step)`
/// at each, the height at most [`CEILING`].
#[must_use]
pub fn profile_over(
    a: Zr,
    b: Zr,
    (t0, t1): (f64, f64),
    steps: &[ProcessStep],
    tools: &[ProcessTool],
) -> Vec<(f64, usize)> {
    let u = (b - a).normalized();
    let n = Zr::new(u.r, -u.z);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = ((t1 - t0) / SAMPLE).floor() as usize + 1;
    let mut h = vec![(CEILING, usize::MAX); count];
    // the edges of each tool that can touch the face, as (t, n) about the reference point
    type FaceEdge = (Zr, Zr, Option<(Zr, f64)>);
    let to_face = |p: Zr| Zr::new(p.dot(u), p.dot(n));
    let edges: Vec<Vec<FaceEdge>> = tools
        .iter()
        .map(|t| {
            t.edges()
                .into_iter()
                .filter(|(p, q, _)| {
                    let d = *q - *p;
                    Zr::new(d.r, -d.z).dot(n) < -1e-12
                })
                .map(|(p, q, c)| {
                    let (mut p, mut q) = (to_face(p), to_face(q));
                    if p.z > q.z {
                        std::mem::swap(&mut p, &mut q);
                    }
                    (p, q, c.map(|c| (to_face(c), t.nose_radius)))
                })
                .collect()
        })
        .collect();
    // the far side of each tool, to tell a tool that stands over the face from one that
    // works somewhere behind it
    let backs: Vec<Vec<(Zr, Zr)>> = tools
        .iter()
        .map(|t| {
            t.edges()
                .into_iter()
                .filter(|(p, q, _)| {
                    let d = *q - *p;
                    Zr::new(d.r, -d.z).dot(n) > 1e-12
                })
                .map(|(p, q, _)| {
                    let (p, q) = (to_face(p), to_face(q));
                    if p.z > q.z {
                        (q, p)
                    } else {
                        (p, q)
                    }
                })
                .collect()
        })
        .collect();
    let back_at = |tool: usize, t: f64| {
        backs[tool]
            .iter()
            .filter(|(p, q)| p.z <= t && t <= q.z && q.z - p.z > 1e-12)
            .map(|(p, q)| p.r + (q.r - p.r) * (t - p.z) / (q.z - p.z))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let lowest: Vec<f64> = edges
        .iter()
        .map(|es| {
            es.iter()
                .map(|(p, q, _)| p.r.min(q.r))
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    let mut stamp = |tool: usize, step: usize, at: Zr| {
        let c = to_face(at - a);
        if c.r + lowest[tool] >= CEILING {
            return;
        }
        for (p, q, arc) in &edges[tool] {
            if c.r + p.r.min(q.r) >= CEILING {
                continue;
            }
            // the part of the edge under the ceiling
            let (mut lo, mut hi) = (p.z, q.z);
            let slope = (q.r - p.r) / (q.z - p.z);
            if slope.abs() > 1e-12 {
                let x = p.z + (CEILING - c.r - p.r) / slope;
                if slope > 0.0 {
                    hi = hi.min(x);
                } else {
                    lo = lo.max(x);
                }
            }
            let first = ((c.z + lo - t0) / SAMPLE).ceil().max(0.0);
            let last = ((c.z + hi - t0) / SAMPLE).floor();
            if last < first {
                continue;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let (first, last) = (first as usize, (last as usize).min(count - 1));
            for (i, best) in h.iter_mut().enumerate().take(last + 1).skip(first) {
                #[allow(clippy::cast_precision_loss)]
                let t = t0 + i as f64 * SAMPLE - c.z;
                let height = match arc {
                    Some((m, r)) => {
                        let dt = t - m.z;
                        m.r - (r * r - dt * dt).max(0.0).sqrt()
                    }
                    None => p.r + slope * (t - p.z),
                } + c.r;
                if height < -1e-2 && c.r + back_at(tool, t) < 0.0 {
                    continue; // behind the face, in another part of the workpiece
                }
                if height < best.0 {
                    *best = (height, step);
                }
            }
        }
    };
    // revolutions run on from one feed move into the next
    let mut phase = 0.0;
    for (k, s) in steps.iter().enumerate() {
        let per_rev = match s.motion {
            Motion::Feed(per_rev) => per_rev,
            Motion::Dwell(revs) => {
                // a whole turn at this depth: the outline stands here all round
                if revs >= 1.0 {
                    stamp(s.tool, k, s.to);
                }
                continue;
            }
            Motion::Rapid | Motion::Thread(_) => {
                phase = 0.0;
                continue;
            }
        };
        let f = per_rev / tools[s.tool].lips();
        let (len, mut x) = (s.from.distance(s.to), phase * f);
        if len > 1e-12 && f > 1e-9 {
            while x <= len {
                stamp(s.tool, k, s.from.lerp(s.to, x / len));
                x += f;
            }
            phase = (x - len) / f;
        }
    }
    h
}

/// `Ra` (µm) of equally spaced heights (mm): the arithmetic mean deviation from the
/// least-squares line (ISO 21920-2:2021, unverified clause).
#[must_use]
pub fn mean_deviation_um(h: &[f64]) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let n = h.len() as f64;
    if h.len() < 2 {
        return 0.0;
    }
    let mid = (n - 1.0) / 2.0;
    let mean = h.iter().sum::<f64>() / n;
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, y) in h.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let x = i as f64 - mid;
        sxy += x * (y - mean);
        sxx += x * x;
    }
    let slope = sxy / sxx;
    h.iter()
        .enumerate()
        .map(|(i, y)| {
            #[allow(clippy::cast_precision_loss)]
            let x = i as f64 - mid;
            (y - mean - slope * x).abs()
        })
        .sum::<f64>()
        / n
        * 1000.0
}

/// The forces along the program.
struct Forces {
    loads: Vec<ToolLoad>,
    /// Largest `Cut::radial` on each step.
    radial: Vec<f64>,
    chip_area: f64,
    removed_area: f64,
    /// The work as a beam from the jaw face, as it stands after each step asked for.
    beams: BTreeMap<usize, Beam>,
}

struct Setup<'a> {
    machine: &'a MachineProfile,
    material: &'a Material,
    grip_diameter: f64,
    grip_length: f64,
    overhang: f64,
    /// The z of the jaw face.
    chuck_face: f64,
    /// From the jaw face to the front of the part (mm).
    beam_length: f64,
}

impl Setup<'_> {
    fn peak(&self, s: &ProcessStep, tool: u32, at: Zr, feed: f64, cut: Cut) -> Peak {
        let rpm = s.rpm(at, self.machine);
        let spec = self.machine.chuck.workholding_or_default();
        let eval = evaluate_clamping(
            &spec,
            &ClampingLoad {
                grip_diameter_mm: self.grip_diameter,
                grip_length_mm: self.grip_length,
                overhang_length_mm: self.overhang,
                spindle_rpm: rpm,
                cutting_force_tangential_n: cut.force,
                cutting_force_axial_n: 0.0,
                cutting_force_passive_n: 0.0,
                // the diameter at which the force makes the torque the elements add up to
                cutting_diameter_mm: 2000.0 * cut.torque / cut.force.max(1e-9),
                material_friction_factor: material_friction_factor(self.material),
                drilling_torque_nm: 0.0,
                // the torque alone; the planner's own check covers tipping
                supported: true,
            },
        );
        Peak {
            line: s.line,
            tool,
            at,
            feed,
            rpm,
            cut,
            power_kw: TAU * rpm / 60.0 * cut.torque / 1000.0,
            available_kw: self.machine.available_power_kw(rpm),
            grip_safety: eval.holding_ratio.min(1e6),
        }
    }
}

/// The passes of a `G76` cycle as cuts: pass `n` is `J·n^(1/R)` deep until the full depth
/// `K` (LinuxCNC G-code reference, G76). A pass takes the area the 60° V gains,
/// `(d² − d₀²)·tan 30°`, along the flanks it touches.
fn thread_cuts(c: &G76, r_crest: f64, material: &Material) -> Vec<Cut> {
    let tan = (PI / 6.0).tan();
    let mut cuts = Vec::new();
    let (mut before, mut n) = (0.0, 1.0_f64);
    while before < c.depth - 1e-9 && n < 1000.0 {
        let d = (c.first_depth * n.powf(1.0 / c.degression.max(1e-6))).min(c.depth);
        if d <= before {
            break;
        }
        let area = (d * d - before * before) * tan;
        // modified flank infeed at nearly 30° cuts one flank; a radial one both
        let edge = if c.compound_deg > 15.0 { 1.0 } else { 2.0 } * d / (PI / 6.0).cos();
        let force = kienzle(material, edge, area / edge);
        cuts.push(Cut {
            width: 2.0 * d * tan,
            edge,
            force,
            torque: force * r_crest / 1000.0,
            radial: 0.5 * force,
            axial: force,
        });
        before = d;
        n += 1.0;
    }
    cuts
}

/// How far (mm) rounding to the program's 0.001 mm, in Z and in the diameter X, can shift
/// one end of a move against the other.
const ROUNDING: f64 = 0.0012;

/// Unit direction of the last of `steps`. The ends of a move shorter than its `feed` are
/// rounded far enough to turn it, by 6° for 0.01 mm: there the direction is that of the
/// path over one turn, the distance the chip is as thick as, unless the move turns off it
/// by more than rounding does (#547).
fn direction(steps: &[ProcessStep], feed: f64) -> Zr {
    let last = steps[steps.len() - 1];
    let own = last.to - last.from;
    let len = own.length();
    let own = own * (1.0 / len);
    if len >= feed {
        return own;
    }
    let (mut from, mut left) = (last.to, feed);
    for s in steps.iter().rev() {
        let joined = matches!(s.motion, Motion::Feed(_)) && s.tool == last.tool;
        if !joined || s.to.distance(from) > 1e-9 {
            break;
        }
        let len = s.from.distance(s.to);
        if len >= left {
            from = s.to.lerp(s.from, left / len);
            break;
        }
        (from, left) = (s.from, left - len);
    }
    let way = last.to - from;
    if way.length() < 1e-9 {
        return own;
    }
    let way = way.normalized();
    if own.distance(way) <= ROUNDING / len {
        way
    } else {
        own
    }
}

fn forces(
    stock: &MultiPolygon<f64>,
    steps: &[ProcessStep],
    tools: &[ProcessTool],
    setup: &Setup<'_>,
    watched: &BTreeSet<usize>,
) -> Forces {
    let edges: Vec<Vec<Element>> = tools.iter().map(elements).collect();
    let mut wp = stock.clone();
    let mut out = Forces {
        loads: Vec::new(),
        radial: vec![0.0; steps.len()],
        chip_area: 0.0,
        removed_area: 0.0,
        beams: BTreeMap::new(),
    };
    let (e, _) = youngs_modulus(setup.material);
    let mut note = |p: Peak, kind: OperationKind| {
        if p.cut.force <= 0.0 {
            return;
        }
        let Some(l) = out.loads.iter_mut().find(|l| l.tool == p.tool) else {
            out.loads.push(ToolLoad {
                tool: p.tool,
                kind,
                force: p,
                power: p,
                grip: p,
            });
            return;
        };
        if p.cut.force > l.force.cut.force {
            l.force = p;
        }
        if p.power_kw / p.available_kw > l.power.power_kw / l.power.available_kw {
            l.power = p;
        }
        if p.grip_safety < l.grip.grip_safety {
            l.grip = p;
        }
    };
    for (k, s) in steps.iter().enumerate() {
        let tool = &tools[s.tool];
        let f = match s.motion {
            Motion::Rapid | Motion::Dwell(_) => continue,
            Motion::Thread(c) => {
                let r = s.from.r.abs();
                for cut in thread_cuts(&c, r, setup.material) {
                    note(setup.peak(s, tool.number, s.from, c.pitch, cut), tool.kind);
                }
                continue;
            }
            Motion::Feed(f) => f,
        };
        let len = s.from.distance(s.to);
        if len < 1e-9 {
            continue;
        }
        let swept = MultiPolygon(vec![sweep(&tool.outline, s.from, s.to)]);
        let Some(b) = swept.bounding_rect() else {
            continue;
        };
        let met = swept.intersection(&wp).unsigned_area();
        if met <= 0.0 {
            continue;
        }
        let dir = direction(&steps[..=k], f);
        let standing = Standing::new(&wp, b.min().x - f, b.max().x + f);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (len / FORCE_STEP).ceil().max(4.0) as usize;
        for i in 0..n {
            #[allow(clippy::cast_precision_loss)]
            let at = s.from.lerp(s.to, (i as f64 + 0.5) / n as f64);
            let cut = cut_at(tool, &edges[s.tool], at, dir, f, &standing, setup.material);
            #[allow(clippy::cast_precision_loss)]
            let ds = len / n as f64;
            out.chip_area += cut.width * ds;
            out.radial[k] = out.radial[k].max(cut.radial);
            note(setup.peak(s, tool.number, at, f, cut), tool.kind);
        }
        out.removed_area += met;
        wp = wp.difference(&swept);
        if watched.contains(&k) {
            let beam = Beam::sample(setup.beam_length, e, 400, |x| {
                diameters_at(&wp, setup.chuck_face + x)
            });
            out.beams.insert(k, beam);
        }
    }
    out
}

/// The turning angle (rad) of the closed section at corner `i`: negative at a concave
/// corner of a counter-clockwise section.
fn turn_at(s: &[Zr], i: usize) -> f64 {
    let n = s.len();
    let (u, v) = (s[i] - s[(i + n - 1) % n], s[(i + 1) % n] - s[i]);
    u.cross(v).atan2(u.dot(v))
}

fn in_box(p: Zr, b: &[f64; 4]) -> bool {
    p.z >= b[0] - 1e-3 && p.z <= b[1] + 1e-3 && p.r >= b[2] - 1e-3 && p.r <= b[3] + 1e-3
}

/// Outer and bore diameters of the work `wp` at `z`; zero where nothing is left of it.
fn diameters_at(wp: &MultiPolygon<f64>, z: f64) -> (f64, f64) {
    let (lo, hi) = wp
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .flat_map(|r| r.lines())
        .filter(|l| (l.start.x <= z) != (l.end.x <= z))
        .map(|l| l.start.y + (l.end.y - l.start.y) * (z - l.start.x) / (l.end.x - l.start.x))
        .fold((f64::INFINITY, 0.0_f64), |(lo, hi), r| {
            (lo.min(r), hi.max(r))
        });
    (2.0 * hi, 2.0 * lo.min(hi).max(0.0))
}

/// Runs the program `nc` of `plan` and measures what it does to `part`.
#[must_use]
pub fn analyse(
    part: &GeneratedPart,
    plan: &Plan,
    settings: &Settings,
    nc: &NcProgram,
    table: &[ToolTableEntry],
) -> ProcessReport {
    let turning = |id: &str| {
        settings
            .tools
            .get(id)
            .is_some_and(|t| matches!(t.kind, ToolKind::Turning { .. }))
    };
    let mut tools: Vec<ProcessTool> = Vec::new();
    for o in &plan.operations {
        if tools.iter().all(|t| t.number != o.tool_number) {
            tools.push(ProcessTool {
                number: o.tool_number,
                kind: o.kind,
                outline: if turning(&o.tool_id) {
                    real_insert(&o.outline, o.nose_radius)
                } else {
                    o.outline.clone()
                },
                nose_radius: o.nose_radius,
            });
        }
    }
    let machine = &settings.machine;
    let steps = steps_of(nc, table, &tools, machine);
    let wp = &plan.workpiece;
    let bar = 2.0 * wp.stock_radius;
    let setup = Setup {
        machine,
        material: &settings.material,
        grip_diameter: bar,
        grip_length: wp.grip_length.max(0.0),
        overhang: (wp.stock_front - wp.chuck_face).max(1.0),
        chuck_face: wp.chuck_face,
        beam_length: (-wp.chuck_face).max(0.0),
    };

    let mut faces = Vec::new();
    let s = &part.section;
    for i in 0..s.len() {
        let j = (i + 1) % s.len();
        let (a, b) = (s[i], s[j]);
        let len = a.distance(b);
        // the axis; the back face, which the parting blade leaves
        if a.r.max(b.r) < 1e-6 || (a.z - b.z).abs() < 1e-9 && (a.z + part.length).abs() < 1e-6 {
            continue;
        }
        if let Some(f) = measure(part, plan, settings, &steps, &tools, (a, b), {
            let nose = tools
                .iter()
                .filter(|t| t.kind != OperationKind::Threading)
                .map(|t| t.nose_radius)
                .fold(0.0, f64::max);
            let margin = |turn: f64| {
                if turn < 0.0 {
                    // a nose leaves its fillet up to r·tan(θ/2) from a concave corner
                    nose * (-turn / 2.0).tan() + 0.05
                } else {
                    // edges are broken (ISO 13715)
                    if settings.edges.deburr {
                        settings.edges.break_size + 0.05
                    } else {
                        0.05
                    }
                }
            };
            (margin(turn_at(s, i)), len - margin(turn_at(s, j)))
        }) {
            faces.push(((a, b), f));
        }
    }
    let watched = faces
        .iter()
        .filter(|(_, f)| !f.internal)
        .flat_map(|(_, f)| f.cutters.iter().copied())
        .collect();
    let forces = forces(&wp.stock(), &steps, &tools, &setup, &watched);
    let faces = faces
        .into_iter()
        .map(|((a, b), mut f)| {
            if !f.internal {
                // every cut's own force bends the work, as thick as it is then, away from it
                f.deflection = f
                    .cutters
                    .iter()
                    .filter_map(|k| {
                        let beam = forces.beams.get(k)?;
                        let front = steps[*k].from.z.max(steps[*k].to.z);
                        let x = front.min(a.z.max(b.z)).min(0.0) - wp.chuck_face;
                        let x = x.clamp(0.0, beam.length);
                        Some(beam.deflection_at(forces.radial[*k], x, Support::ChuckOnly))
                    })
                    .fold(0.0, f64::max);
                // the slenderness guard's finding names the fit and where on it the part bends
                // (behind the edge break, if any)
                f.bend_reported = f.tolerance.strip_prefix("ISO 286 ").is_some_and(|fit| {
                    let start = format!("{fit}: under the ");
                    plan.warnings.iter().any(|w| {
                        w.message.starts_with(&start)
                            && w.message
                                .split_once(" at z ")
                                .and_then(|(_, t)| t.split_once(',')?.0.parse::<f64>().ok())
                                .is_some_and(|z| z > a.z.min(b.z) - 1e-2 && z < a.z.max(b.z) + 1e-2)
                    })
                });
            }
            f
        })
        .collect();
    ProcessReport {
        faces,
        loads: forces.loads,
        requested_ra_um: settings.quality.roughness_ra_um,
        grip_target: SAFETY_CLAMPING_FORCE * SAFETY_CUTTING_FORCE * SAFETY_FRICTION,
        chip_area: forces.chip_area,
        removed_area: forces.removed_area,
    }
}

/// The fit asked for on the cylinder `a → b` of `side`.
fn fit_on(settings: &Settings, a: Zr, b: Zr, side: Side) -> Option<&FitRequest> {
    settings.fits.iter().find(|f| {
        f.side().is_none_or(|s| s == side)
            && (a.r - b.r).abs() < 1e-9
            && (2.0 * a.r - f.diameter()).abs() <= intuicam_cam::fit::MATCH
    })
}

/// The least of the highest points of `h` within any stretch of one `feed` (mm).
fn contact_low(h: &[(f64, usize)], feed: f64) -> f64 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let window = ((feed / SAMPLE).ceil() as usize + 1).min(h.len()).max(1);
    h.windows(window)
        .map(|w| w.iter().map(|x| x.0).fold(f64::NEG_INFINITY, f64::max))
        .fold(f64::INFINITY, f64::min)
}

/// The longest stretch of a face's samples no drill cut last, without what the nose of the tool
/// next to a drilled stretch runs out over (`nose`, mm): what `Ra` is taken over (#636). A
/// drill's own surface comes from its margins, and the step between the two is no roughness.
fn turned_stretch(drilled: &[bool], nose: impl Fn(usize) -> f64) -> std::ops::Range<usize> {
    let mut best = 0..0;
    let mut start = 0;
    for end in 0..=drilled.len() {
        if end < drilled.len() && !drilled[end] {
            continue;
        }
        if start < end {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let run_out = |at: usize| (nose(at) / SAMPLE).ceil() as usize;
            let from = start + if start > 0 { run_out(start) } else { 0 };
            let to = if end < drilled.len() {
                end.saturating_sub(run_out(end - 1))
            } else {
                end
            };
            if to.saturating_sub(from) > best.len() {
                best = from..to;
            }
        }
        start = end + 1;
    }
    best
}

fn measure(
    part: &GeneratedPart,
    plan: &Plan,
    settings: &Settings,
    steps: &[ProcessStep],
    tools: &[ProcessTool],
    (a, b): (Zr, Zr),
    (t0, t1): (f64, f64),
) -> Option<FaceSurface> {
    if t1 - t0 < 10.0 * SAMPLE {
        return None;
    }
    let u = (b - a).normalized();
    let mid = a.lerp(b, 0.5);
    let internal = part.features.iter().any(|f| {
        f.side == Side::Inner
            && f.kind != FeatureKind::FrontFace
            && f.kind != FeatureKind::BackFace
            && mid.z <= f.z_front + 1e-6
            && mid.z >= f.z_back - 1e-6
            && 2.0 * mid.r <= f.d_max + 1e-6
            && 2.0 * mid.r >= f.d_min - 1e-6
    });
    let shape = if u.r.abs() < 1e-9 {
        "cylinder"
    } else if u.z.abs() < 1e-9 {
        "face"
    } else {
        "cone"
    };
    let excused = if internal && plan.bore_unmade {
        Some("no drill opens the bore, as the plan says".to_string())
    } else if plan.uncut_grooves.iter().any(|g| in_box(mid, g)) {
        Some("groove left uncut, as the plan says".to_string())
    } else if plan.thread_zones.iter().any(|g| in_box(mid, g)) {
        Some("a thread is cut on it".to_string())
    } else {
        None
    };
    let side = if internal { Side::Inner } else { Side::Outer };
    // a fit is asked for on cylinders; the floor of a groove of the same diameter keeps
    // the general tolerance (`FitRequest::applies_to`)
    let groove_floor = part.features.iter().any(|f| {
        f.kind == FeatureKind::Groove && f.side == side && mid.z < f.z_front && mid.z > f.z_back
    });
    let fit = fit_on(settings, a, b, side).filter(|_| !groove_floor);
    let (limits, tolerance) =
        if let Some((f, (lo, hi))) = fit.and_then(|f| f.limits().map(|l| (f, l))) {
            // height counts outwards from the material: a bore gets smaller by it
            let l = if internal {
                (-hi / 2.0, -lo / 2.0)
            } else {
                (lo / 2.0, hi / 2.0)
            };
            (l, format!("ISO 286 {f}"))
        } else {
            // the diameter's tolerance across the axis, the length's along it; a cone may use
            // the one that moves it further
            let q = &settings.quality;
            let across = q.tolerance_at((2.0 * mid.r).max(0.5)) / 2.0 * u.z.abs();
            let along = q.tolerance_at(mid.z.abs().max(0.5)) * u.r.abs();
            let t = across.max(along);
            (
                (-t, t),
                format!("ISO 2768-{}", settings.quality.general_tolerance.letter()),
            )
        };
    let h = profile_over(a, b, (t0, t1), steps, tools);
    let cut: Vec<f64> = h
        .iter()
        .filter(|x| x.1 != usize::MAX)
        .map(|x| x.0)
        .collect();
    #[allow(clippy::cast_precision_loss)]
    let covered = cut.len() as f64 / h.len() as f64;
    let tool_at = |i: usize| (h[i].1 != usize::MAX).then(|| &tools[steps[h[i].1].tool]);
    let drilled: Vec<bool> = (0..h.len())
        .map(|i| tool_at(i).is_some_and(|t| t.kind == OperationKind::Drilling))
        .collect();
    let turned = &h[turned_stretch(&drilled, |i| tool_at(i).map_or(0.0, |t| t.nose_radius))];
    // the program line that cut most of what the finish is judged on
    let mut by_line: BTreeMap<usize, (usize, usize)> = Default::default();
    let of = if turned.is_empty() { &h } else { turned };
    for (_, k) in of.iter().filter(|x| x.1 != usize::MAX) {
        by_line.entry(steps[*k].line).or_insert((0, *k)).0 += 1;
    }
    let by_step: BTreeSet<usize> = h.iter().map(|x| x.1).filter(|k| *k != usize::MAX).collect();
    let owner = by_line.values().max_by_key(|v| v.0).map(|v| &steps[v.1]);
    let feed = owner.map_or(0.0, |s| match s.motion {
        Motion::Feed(f) => f,
        _ => 0.0,
    });
    let kind = owner.map(|s| tools[s.tool].kind);
    #[allow(clippy::cast_precision_loss)]
    let judged = covered >= 1.0 && turned.len() as f64 * SAMPLE >= MIN_MARKS * feed.max(SAMPLE);
    #[allow(clippy::cast_precision_loss)]
    let mean = if cut.is_empty() {
        CEILING
    } else {
        cut.iter().sum::<f64>() / cut.len() as f64
    };
    Some(FaceSurface {
        from: a,
        to: b,
        shape: shape.into(),
        internal,
        surface: if a.z.abs().max(b.z.abs()) < 1e-6 {
            Surface::Front
        } else if part.features.iter().any(|f| {
            f.kind == FeatureKind::Groove
                && f.side == side
                && mid.z <= f.z_front + 1e-6
                && mid.z >= f.z_back - 1e-6
                && 2.0 * mid.r < f.d_max
        }) {
            Surface::Groove
        } else {
            Surface::Contour
        },
        tool: owner.map(|s| tools[s.tool].number),
        kind,
        line: owner.map_or(0, |s| s.line),
        feed,
        covered,
        left: h.iter().map(|x| x.0).fold(f64::NEG_INFINITY, f64::max),
        low: h.iter().map(|x| x.0).fold(f64::INFINITY, f64::min),
        mean,
        contact_low: contact_low(&h, feed),
        limits,
        tolerance,
        ra_um: judged.then(|| mean_deviation_um(&turned.iter().map(|x| x.0).collect::<Vec<_>>())),
        deflection: 0.0,
        cutters: by_step.into_iter().collect(),
        bend_reported: false,
        excused,
    })
}

impl ProcessReport {
    /// The bench checks: `removal`, `fit` (with fits asked for), `finish` with
    /// `finish-front` and `finish-groove`, `chips`, `power`, `chuck-torque` and `deflection`.
    #[must_use]
    pub fn checks(&self) -> Vec<CheckResult> {
        let mut out = Vec::new();
        let judged: Vec<&FaceSurface> = self.faces.iter().filter(|f| f.excused.is_none()).collect();
        let share = FaceSurface::tolerance_used;
        for (name, reference, fits) in [
            (
                "removal",
                "ISO 2768-1 tolerance of each face: the surface the posted program leaves over the constructed one (share of the tolerance used)",
                false,
            ),
            (
                "fit",
                "ISO 286-1 tolerance zone of each toleranced cylinder: the surface the posted program leaves (share of the half zone used)",
                true,
            ),
        ] {
            let of: Vec<&&FaceSurface> = judged
                .iter()
                .filter(|f| f.has_fit() == fits)
                .collect();
            let Some(worst) = of.iter().max_by(|a, b| share(a).total_cmp(&share(b))) else {
                if !fits {
                    out.push(CheckResult::skipped(name, reference, "no face to measure".into()));
                }
                continue;
            };
            out.push(CheckResult::measured(
                name,
                reference,
                share(worst),
                1.0,
                format!(
                    "{} faces; worst {}: {:.4} to {:.4} mm over the face, {} allows {:.4} to {:.4}{}",
                    of.len(),
                    worst.describe(),
                    worst.low,
                    worst.left,
                    worst.tolerance,
                    worst.limits.0,
                    worst.limits.1,
                    worst.tool.map_or(", no tool comes near it".into(), |t| format!(
                        ", last cut by T{t} line {}",
                        worst.line
                    ))
                ),
            ));
        }
        const RA: &str = "ISO 21920-2 Ra of the kinematic profile f²/(8·rε) the posted feeds leave (prediction), against the Ra asked for";
        for surface in [Surface::Contour, Surface::Front, Surface::Groove] {
            let of = || judged.iter().filter(|f| f.surface == surface);
            match of()
                .filter_map(|f| f.ra_um.map(|ra| (ra, f)))
                .max_by(|a, b| a.0.total_cmp(&b.0))
            {
                Some((ra, f)) => out.push(CheckResult::measured(
                    surface.check(),
                    RA,
                    ra,
                    self.requested_ra_um * RA_MARGIN,
                    format!(
                        "Ra {ra:.3} µm for {} µm asked, roughest {}: T{} line {} at {:.3} mm/rev",
                        self.requested_ra_um,
                        f.describe(),
                        f.tool.unwrap_or(0),
                        f.line,
                        f.feed
                    ),
                )),
                None if of().next().is_some() => out.push(CheckResult::skipped(
                    surface.check(),
                    RA,
                    "no face long enough to measure".into(),
                )),
                None => {}
            }
        }
        const CHIPS: &str = "conservation of area: the chips' width along the path is the area taken off the section (relative difference)";
        if self.removed_area > 0.0 {
            out.push(CheckResult::measured(
                "chips",
                CHIPS,
                (self.chip_area - self.removed_area).abs() / self.removed_area,
                CHIP_BALANCE,
                format!(
                    "{:.2} mm² of chips, {:.2} mm² removed",
                    self.chip_area, self.removed_area
                ),
            ));
        }
        let at = |p: &Peak| {
            format!(
                "T{} line {}: {:.0} N, {:.2} mm wide at {:.3} mm/rev and {:.0} rpm, r {:.1}",
                p.tool, p.line, p.cut.force, p.cut.width, p.feed, p.rpm, p.at.r
            )
        };
        const POWER: &str = "Kienzle cutting force and P = 2π·n·M (ISO 80000-4) against the machine profile's net spindle power (share used, prediction)";
        const GRIP: &str = "VDI 3106 torque safety of the chuck under the Kienzle cutting torque (required over available, prediction)";
        let load = |p: &Peak| p.power_kw / p.available_kw;
        match self
            .loads
            .iter()
            .map(|l| &l.power)
            .max_by(|a, b| load(a).total_cmp(&load(b)))
        {
            Some(p) => out.push(CheckResult::measured(
                "power",
                POWER,
                load(p),
                1.0,
                format!("{:.2} of {:.2} kW, {}", p.power_kw, p.available_kw, at(p)),
            )),
            None => out.push(CheckResult::skipped("power", POWER, "nothing cut".into())),
        }
        if let Some(p) = self
            .loads
            .iter()
            .map(|l| &l.grip)
            .min_by(|a, b| a.grip_safety.total_cmp(&b.grip_safety))
        {
            out.push(CheckResult::measured(
                "chuck-torque",
                GRIP,
                self.grip_target / p.grip_safety,
                1.0,
                format!(
                    "{:.1} N·m, safety {:.1} for {:.1} wanted, {}",
                    p.cut.torque,
                    p.grip_safety,
                    self.grip_target,
                    at(p)
                ),
            ));
        }
        const BEND: &str = "Euler–Bernoulli cantilever from the jaw face (Roark 7th ed. Table 8.1 case 1a), as thick as each cut leaves it, under the last cuts on each cylinder, passive force taken as large as the cutting force there: diameter growth 2δ over the tolerance";
        let bend = |f: &FaceSurface| 2.0 * f.deflection / (f.limits.1 - f.limits.0);
        match judged
            .iter()
            .filter(|f| f.shape == "cylinder" && !f.internal && !f.bend_reported)
            .max_by(|a, b| bend(a).total_cmp(&bend(b)))
        {
            Some(f) => out.push(CheckResult::measured(
                "deflection",
                BEND,
                bend(f),
                1.0,
                format!(
                    "{} bends {:.4} mm under T{} line {}",
                    f.describe(),
                    f.deflection,
                    f.tool.unwrap_or(0),
                    f.line
                ),
            )),
            None => out.push(CheckResult::skipped(
                "deflection",
                BEND,
                "no outer cylinder measured".into(),
            )),
        }
        debug_assert!(out
            .iter()
            .all(|c| c.status != Status::Skip || c.value.is_none()));
        out
    }
}

/// How closely the chips must add up to the area removed (relative): the positions are
/// [`FORCE_STEP`] apart, so the run in and out of the material is sampled that coarsely.
pub const CHIP_BALANCE: f64 = 0.03;

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_cam::config::rect;
    use intuicam_tooling::material::builtin_material;

    fn z(z: f64, r: f64) -> Zr {
        Zr::new(z, r)
    }

    /// A sharp tool whose straight edge stands at `kappa` degrees to a feed towards −z.
    fn sharp(kappa: f64) -> ProcessTool {
        let lead = (180.0 - kappa).to_radians();
        ProcessTool {
            number: 1,
            kind: OperationKind::RoughTurning,
            outline: vec![
                z(0.0, 0.0),
                z(30.0, 1.0),
                z(20.0 * lead.cos(), 20.0 * lead.sin()),
            ],
            nose_radius: 0.0,
        }
    }

    fn step(from: Zr, to: Zr, f: f64, speed: SpindleSpeed) -> ProcessStep {
        ProcessStep {
            line: 1,
            tool: 0,
            from,
            to,
            motion: Motion::Feed(f),
            speed,
            programmed: z(0.0, 0.0),
        }
    }

    fn run(tool: ProcessTool, stock: (f64, f64, f64, f64), s: ProcessStep) -> Forces {
        let machine = MachineProfile::generic_fanuc();
        let material = builtin_material("c45").unwrap();
        let setup = Setup {
            machine: &machine,
            material: &material,
            grip_diameter: 100.0,
            grip_length: 20.0,
            overhang: 50.0,
            chuck_face: -50.0,
            beam_length: 50.0,
        };
        let stock = MultiPolygon(vec![rect(stock.0, stock.1, stock.2, stock.3)]);
        forces(&stock, &[s], &[tool], &setup, &BTreeSet::from([0]))
    }

    // Reference: hand calculation with the Sandvik Coromant turning formulas for one
    // longitudinal pass: C45 (VDI 3323 group 2: kc1.1 1500 N/mm², mc 0.22), ap 2 mm,
    // fn 0.3 mm/rev, κr 90°: hm = 0.3 mm, kc = 1500·0.3^−0.22 = 1954.9 N/mm²,
    // Fc = kc·ap·fn = 1172.9 N; at vc 200 m/min in the middle of the cut
    // Pc = vc·ap·fn·kc/60 000 = 3.910 kW. At κr 45° hm = 0.3·sin 45° = 0.2121 mm,
    // kc = 2109.8 N/mm², Fc = 1265.9 N.
    #[test]
    fn a_longitudinal_pass_matches_the_formula_sheet() {
        for (kappa, fc) in [(90.0, 1172.9), (45.0, 1265.9)] {
            // cut from r 50 to r 48, 200 m/min at r 49
            let rpm = 200_000.0 / (TAU * 49.0);
            let f = run(
                sharp(kappa),
                (-40.0, 0.0, 0.0, 50.0),
                step(z(5.0, 48.0), z(-30.0, 48.0), 0.3, SpindleSpeed::Rpm(rpm)),
            );
            let p = f.loads[0].force;
            assert!((p.cut.width - 2.0).abs() < 0.03, "ap {}", p.cut.width);
            assert!(
                (p.cut.force - fc).abs() < 0.015 * fc,
                "κr {kappa}: {} N",
                p.cut.force
            );
            let pc = 200.0 * 2.0 * 0.3 * (fc / 0.6) / 60_000.0;
            assert!((p.power_kw - pc).abs() < 0.015 * pc, "{} kW", p.power_kw);
        }
    }

    // Reference: the same formula sheet, ap = (D − d)/2: a finishing cut is as wide as its
    // depth, however the edge is divided into elements (#547).
    #[test]
    fn a_shallow_cut_is_as_wide_as_it_is_deep() {
        for ap in [0.391, 0.4, 0.409] {
            let f = run(
                sharp(90.0),
                (-40.0, 0.0, 0.0, 50.0),
                step(
                    z(5.0, 50.0 - ap),
                    z(-30.0, 50.0 - ap),
                    0.176,
                    SpindleSpeed::Rpm(1000.0),
                ),
            );
            let width = f.loads[0].force.cut.width;
            assert!((width - ap).abs() < 2e-4, "{width} for {ap}");
        }
    }

    // Reference: construction. A 45° cone written in steps of 0.01 mm whose last end is
    // rounded by half a µm is still cut at 45°; a move that turns off square is not rounding.
    #[test]
    fn the_rounding_of_a_short_move_does_not_turn_the_cut() {
        let cone = |end: Zr| {
            let mut at = z(0.0, 10.0);
            let mut steps = Vec::new();
            for i in 1..=30 {
                let d = 0.007 * f64::from(i);
                let to = z(-d, 10.0 + d) + if i == 30 { end } else { z(0.0, 0.0) };
                steps.push(step(at, to, 0.2, SpindleSpeed::Rpm(1000.0)));
                at = to;
            }
            let d = direction(&steps, 0.2);
            d.r.atan2(-d.z).to_degrees()
        };
        let rounded = cone(z(0.0005, 0.0));
        // over a turn of 0.2 mm the half µm still counts for 0.0005/0.2 rad = 0.14°
        assert!((rounded - 45.0).abs() < 0.15, "{rounded}");
        let square = cone(z(0.007, 0.0));
        assert!((square - 90.0).abs() < 1e-6, "{square}");
    }

    // Reference: Sandvik Coromant drilling formulas, Pc = fn·vc·Dc·kc/(240·10³) kW with
    // kc = kc1.1·hm^−mc and hm = fn/2·sin κr (κr 59° for a 118° point): the two lips of a
    // drill share the feed.
    #[test]
    fn a_drill_matches_the_drilling_formula() {
        let (d, f, rpm): (f64, f64, f64) = (12.0, 0.2, 2000.0);
        let drill = ProcessTool {
            number: 1,
            kind: OperationKind::Drilling,
            outline: intuicam_cam::shape::drill_outline(d, 118.0, 80.0),
            nose_radius: 0.0,
        };
        let r = run(
            drill,
            (-60.0, 0.0, 0.0, 30.0),
            step(z(5.0, 0.0), z(-40.0, 0.0), f, SpindleSpeed::Rpm(rpm)),
        );
        let h = f / 2.0 * 59.0_f64.to_radians().sin();
        let kc = 1500.0 * h.powf(-0.22);
        let vc = PI * d * rpm / 1000.0;
        let pc = f * vc * d * kc / 240_000.0;
        let got = r.loads[0].power.power_kw;
        assert!((got - pc).abs() < 0.01 * pc, "{got} kW for {pc} kW");
    }

    // Reference: conservation of area. A pass 2 mm deep and 40 mm long takes 80 mm² off
    // the section, and the chips add up to the same.
    #[test]
    fn chips_add_up_to_the_area_removed() {
        let f = run(
            sharp(90.0),
            (-40.0, 0.0, 0.0, 50.0),
            step(z(5.0, 48.0), z(-45.0, 48.0), 0.3, SpindleSpeed::Rpm(600.0)),
        );
        assert!((f.removed_area - 80.0).abs() < 0.01, "{}", f.removed_area);
        assert!((f.chip_area - 80.0).abs() < 1.0, "{}", f.chip_area);
    }

    // Reference: LinuxCNC G-code reference, G76: with degression R = 2 pass n is J·√n
    // deep, so every pass cuts the same area J²·tan 30° of the 60° V. By hand for
    // J 0.4, K 1.2 (nine passes) with flank infeed in C45: area 0.092376 mm², first
    // pass along 0.4/cos 30° = 0.46188 mm of flank, h = 0.2 mm,
    // Fc = 1500·0.46188·0.2^0.78 = 197.4 N.
    #[test]
    fn thread_passes_cut_equal_areas() {
        let c = G76 {
            pitch: 2.0,
            z_end: -20.0,
            crest_offset: 0.0,
            first_depth: 0.4,
            depth: 1.2,
            degression: 2.0,
            compound_deg: 29.5,
            spring_passes: 1,
        };
        let m = builtin_material("c45").unwrap();
        let cuts = thread_cuts(&c, 10.0, &m);
        assert_eq!(cuts.len(), 9);
        assert!((cuts[0].force - 197.4).abs() < 0.2, "{}", cuts[0].force);
        for k in &cuts {
            // Fc = kc1.1·b^mc·A^(1−mc)
            let area = (k.force / (m.kc11 * k.edge.powf(m.mc))).powf(1.0 / (1.0 - m.mc));
            assert!((area - 0.16 * (PI / 6.0).tan()).abs() < 1e-9, "{area}");
        }
    }

    // Reference: closed forms of the kinematic profile of a round nose: height
    // Rt = rε − √(rε² − f²/4) (≈ f²/(8·rε)), mean deviation 4/(9·√3)·Rt
    // = f²/(31.18·rε) for the parabola it approximates; f 0.2 mm/rev, rε 0.8 mm:
    // Rt 6.27 µm, Ra 1.604 µm (Sandvik's rounded f²/(32·rε) gives 1.5625 µm).
    #[test]
    fn a_round_nose_leaves_the_closed_form_profile() {
        let cnmg = intuicam_tooling::ToolLibrary::default_lathe();
        let t = cnmg.get("od-finish").unwrap();
        let g = t.geometry().unwrap();
        let outline = real_insert(&intuicam_cam::shape::turning_outline(&g), g.nose_radius);
        let r = g.nose_radius;
        let tool = ProcessTool {
            number: 1,
            kind: OperationKind::FinishTurning,
            outline,
            nose_radius: r,
        };
        let f = 0.2 * (r / 0.8_f64).sqrt(); // the feed for the same Ra with this nose
        let s = step(
            z(3.0, 20.0 + r),
            z(-33.0, 20.0 + r),
            f,
            SpindleSpeed::Rpm(1000.0),
        );
        let h = profile_over(z(-0.0, 20.0), z(-30.0, 20.0), (1.0, 29.0), &[s], &[tool]);
        let h: Vec<f64> = h.iter().map(|x| x.0).collect();
        let rt = h.iter().copied().fold(f64::MIN, f64::max) * 1000.0;
        let exact = (r - (r * r - f * f / 4.0).sqrt()) * 1000.0;
        assert!((rt - exact).abs() < 0.01 * exact, "Rt {rt} for {exact}");
        assert!(h.iter().all(|x| *x > -1e-9));
        let ra = mean_deviation_um(&h);
        assert!((ra - 1.604).abs() < 0.01 * 1.604, "Ra {ra}");
    }

    // Reference: closed form. A face whose first 2 mm a drill left 0.05 mm deeper: over all of
    // it the step alone counts as Ra of some 10 µm, over the bored rest the sine's 2A/π does
    // (#636).
    #[test]
    fn the_step_to_a_drilled_stretch_is_no_roughness() {
        let n = (10.0 / SAMPLE).round() as usize;
        let edge = (2.0 / SAMPLE).round() as usize;
        let drilled: Vec<bool> = (0..n).map(|i| i < edge).collect();
        let h: Vec<f64> = (0..n)
            .map(|i| {
                let x = i as f64 * SAMPLE;
                if drilled[i] {
                    -0.05
                } else {
                    0.001 * (TAU * 5.0 * x).sin()
                }
            })
            .collect();
        assert!(mean_deviation_um(&h) > 5.0);
        let part = turned_stretch(&drilled, |_| 0.4);
        assert_eq!(part, edge + (0.4 / SAMPLE).ceil() as usize..n);
        assert!((mean_deviation_um(&h[part]) - 2.0 / PI).abs() < 0.02);
        // a face without a drill counts whole, one all drilled not at all
        assert_eq!(turned_stretch(&[false; 9], |_| 0.4), 0..9);
        assert!(turned_stretch(&[true; 9], |_| 0.4).is_empty());
    }

    // Reference: closed form, the mean deviation of a sine of amplitude A over whole
    // periods is 2A/π; a slope is no roughness (ISO 21920-2 removes the nominal form).
    #[test]
    fn mean_deviation_of_a_sine() {
        let n = 100_000;
        let h: Vec<f64> = (0..n)
            .map(|i| {
                let x = f64::from(i) / f64::from(n);
                0.001 * (TAU * 50.0 * x).sin() + 0.02 * x
            })
            .collect();
        assert!((mean_deviation_um(&h) - 2.0 / PI).abs() < 2e-3);
    }

    // Reference: ISO 5608 style L: tool cutting edge angle κr 95°, so the major edge
    // leans 5° away from a square shoulder, and a C insert's 80° corner leaves the minor
    // edge at κr' = 5° to the cylinder (ISO 3002-1).
    #[test]
    fn insert_edges_stand_at_their_real_angles() {
        let lib = intuicam_tooling::ToolLibrary::default_lathe();
        let t = lib
            .tools
            .iter()
            .find(|t| {
                t.geometry().is_ok_and(|g| {
                    matches!(
                        t.kind,
                        ToolKind::Turning {
                            internal: false,
                            ..
                        }
                    ) && (g.entering_angle_deg - 95.0).abs() < 1e-9
                        && (g.included_angle_deg - 80.0).abs() < 1e-9
                })
            })
            .expect("a PCLN or SCLC holder");
        let g = t.geometry().unwrap();
        let o = real_insert(&intuicam_cam::shape::turning_outline(&g), g.nose_radius);
        assert!(intuicam_geom::lathe::polygon_area(&o) > 0.0);
        let n = o.len();
        let angles: Vec<f64> = (0..n)
            .map(|i| o[(i + 1) % n] - o[i])
            .filter(|d| d.length() > 2.0)
            .map(|d| d.r.atan2(d.z).to_degrees().rem_euclid(180.0))
            .collect();
        assert!(angles.iter().any(|a| (a - 85.0).abs() < 1e-6), "{angles:?}");
        assert!(angles.iter().any(|a| (a - 5.0).abs() < 1e-6), "{angles:?}");
    }
}
