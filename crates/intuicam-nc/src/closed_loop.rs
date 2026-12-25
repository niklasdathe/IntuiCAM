//! Every collision along a recorded run (closed-loop verification, phase C3;
//! `docs/plans/closed-loop-verification.md`).
//!
//! The run is LinuxCNC's servo-rate trace ([`crate::trace`]). Four checks walk it:
//!
//! * **Machine, 3D** ([`machine_collisions`]): the parts of the slides (carriage, cross
//!   slide, toolpost) against everything they move against: the static machine
//!   (headstock, bed, covers), the tailstock, the chuck and spindle, and each other. The
//!   pairs that touch by design (a bearing block on its rail) are left out by name. The
//!   spindle group is checked as the solid it sweeps when it turns, the revolved envelope
//!   of each part ([`spindle_envelope`]), so a jaw is never missed between two samples
//!   whatever the spindle speed (the plan's "swept jaw envelope").
//! * **Tool and holder, 2D** ([`stock_collisions`]): the plan's own material-removal
//!   simulation ([`intuicam_cam::Plan::simulate`]) run on the trace: a rapid into material,
//!   a feed into material with the spindle stopped, a holder rubbing the in-process stock,
//!   a tool or holder in the chuck. The first sample at which each appears is found by
//!   bisection over the trace, so the finding carries its program line and time.
//! * **Turret, 2D** ([`turret_collisions`]): the tools beside the cutting one, the turret's
//!   disc and what stands behind it against the work, the chuck and the tailstock centre.
//! * **Trace** ([`trace_findings`]): a position beyond the soft limits, a spindle reversal
//!   during a feed.
//!
//! **Continuity** (conservative advancement; Mirtich, "Impulse-based dynamic simulation
//! of rigid body systems", PhD thesis, UC Berkeley 1996, §2.3): two parts that are `d`
//! apart cannot touch before their relative displacement reaches `d`. The slides only
//! translate, and between two servo samples LinuxCNC's position moves along a chord of
//! its path (at 1 kHz and the ModuLathe's 500 mm/s², `[AXIS_Z]MAX_ACCELERATION` of the
//! sim's ini, the chord stands off the path by at most `a·Δt²/8` = 0.06 µm), so the relative displacement over an interval is the length of
//! the difference of the two translations. A pair is only measured again when the
//! displacement accumulated since its last distance reaches that distance; inside an
//! interval where it could, the interval is advanced in steps of the current distance
//! until the parts are apart at its end or come within [`RunCheckOptions::contact_mm`].
//! No contact between samples is missed. A part that the operator moves at a program stop
//! (the tailstock, [`Stand`]) slides straight to its new place in one interval, so what
//! stands in its way there is found too.
//!
//! Frames: the machine twin's ([`crate::trace::MachineKinematics`]), ISO 841 / DIN 66217
//! axes, jaw face at `z = 0`, meshes placed at pose zero. Contact points are reported in
//! LinuxCNC machine coordinates.
//!
//! No I/O: the caller reads the meshes and the trace.

use std::collections::BTreeSet;
use std::f64::consts::PI;

use intuicam_cam::neighbours::neighbour_findings;
use intuicam_cam::plan::COLLISION_DEPTH;
use intuicam_cam::simulate::Verification;
use intuicam_cam::{Finding, Plan, Severity};
use intuicam_geom::distance::{
    aabb_aabb_distance_sq, prepared_distance, MeshDistanceResult, PreparedMesh,
};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{Aabb, DMat4, DVec3, Frame};
use intuicam_tooling::{MachineProfile, ToolLibrary, Travel};
use serde::{Deserialize, Serialize};

use crate::check::ToolTableEntry;
use crate::trace::{trace_cuts_by, MachineKinematics, MachineTrace, TraceSample};

/// How a body of the machine moves with the trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Moves {
    /// Stands still (bed, headstock, covers), or is moved by hand only ([`Stand`]).
    Fixed,
    /// Turns with the spindle (spindle, chuck, jaws): checked as its revolved envelope.
    Spindle,
    /// Moves with machine `Z` (the carriage).
    CarriageZ,
    /// Moves with machine `X` and `Z` (cross slide, toolpost).
    CrossSlideX,
}

impl Moves {
    /// The body's translation at the twin's slide position `(x, z)`.
    fn offset(self, x: f64, z: f64) -> DVec3 {
        match self {
            Moves::Fixed | Moves::Spindle => DVec3::ZERO,
            Moves::CarriageZ => DVec3::new(0.0, 0.0, z),
            Moves::CrossSlideX => DVec3::new(x, 0.0, z),
        }
    }

    fn slides(self) -> bool {
        matches!(self, Moves::CarriageZ | Moves::CrossSlideX)
    }
}

/// Axial step (mm) of the revolved envelope of a spindle part ([`spindle_envelope`]).
pub const ENVELOPE_STEP_MM: f64 = 0.1;

/// Angular segments of the revolved envelope's mesh. The polygon is circumscribed (its
/// radius is enlarged by `1 / cos(π / n)`), so the mesh encloses the true envelope.
pub const ENVELOPE_SEGMENTS: usize = 256;

/// The `(z, r)` section of the solid that `mesh` sweeps turning about the `Z` axis: a
/// stepped profile closed along the axis (counter-clockwise), steps of `step` mm.
///
/// In each step the radius is the largest vertex radius of the triangles that reach into
/// it (a face lying on a step's edge counts for the step below it). The distance from the axis is convex, so over a triangle it peaks at a vertex: the
/// section encloses every point of the mesh, by at most the triangle's own extent along
/// `Z` times the slope of its surface.
#[must_use]
pub fn spindle_envelope(mesh: &TriMesh, step: f64) -> Vec<Zr> {
    let b = mesh.bounds();
    if b.is_empty() || mesh.triangles.is_empty() {
        return Vec::new();
    }
    let (z0, z1) = (b.min.z, b.max.z);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (((z1 - z0) / step).ceil() as usize).max(1);
    let mut r = vec![0.0_f64; n];
    // the closed bins [z0 + k·step, z0 + (k + 1)·step] that cover [lo, hi]; a face flat on a
    // bin edge goes to the bin below it (either would hold it)
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let bins = |lo: f64, hi: f64| {
        let (a, b) = ((lo - z0) / step, (hi - z0) / step);
        let near = |v: f64| (v - v.round()).abs() < 1e-6;
        let ka = if near(a) { a.round() } else { a.floor() };
        let kb = if near(b) { b.round() - 1.0 } else { b.floor() };
        let clamp = |k: f64| (k.max(0.0) as usize).min(n - 1);
        if kb < ka {
            (clamp(kb), clamp(kb))
        } else {
            (clamp(ka), clamp(kb))
        }
    };
    for t in &mesh.triangles {
        let p = t.map(|i| mesh.positions[i as usize]);
        let rt = p.iter().map(|q| q.x.hypot(q.y)).fold(0.0_f64, f64::max);
        let lo = p.iter().map(|q| q.z).fold(f64::INFINITY, f64::min);
        let hi = p.iter().map(|q| q.z).fold(f64::NEG_INFINITY, f64::max);
        let (ka, kb) = bins(lo, hi);
        for v in &mut r[ka..=kb] {
            *v = v.max(rt);
        }
    }
    // runs of one radius, as (lo, hi, r)
    let mut runs: Vec<(f64, f64, f64)> = Vec::new();
    for (k, &rk) in r.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let (lo, hi) = (
            z0 + step * k as f64,
            if k + 1 == n {
                z1
            } else {
                z0 + step * (k + 1) as f64
            },
        );
        match runs.last_mut() {
            Some(last) if last.2 == rk => last.1 = hi,
            _ => runs.push((lo, hi, rk)),
        }
    }
    let mut poly = vec![Zr::new(z0, 0.0), Zr::new(z1, 0.0)];
    for &(lo, hi, rk) in runs.iter().rev() {
        poly.push(Zr::new(hi, rk));
        poly.push(Zr::new(lo, rk));
    }
    poly
}

/// A place the operator moves a part to by hand at a program stop: from there on it stands
/// off its place at pose zero by `shift`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stand {
    /// The stop's program line (`0`: from the start).
    pub line: i32,
    /// From the place at pose zero, mm.
    pub shift: DVec3,
}

/// Where a part with these `stands` (in program order) is at each sample: it moves in the
/// first interval in which the program runs on behind the stop, when the slides stand.
#[must_use]
pub fn shifts_along(stands: &[Stand], samples: &[TraceSample]) -> Vec<DVec3> {
    let mut next = stands.iter().peekable();
    let mut at = DVec3::ZERO;
    samples
        .iter()
        .map(|s| {
            while let Some(p) = next.next_if(|p| s.line > p.line) {
                at = p.shift;
            }
            at
        })
        .collect()
}

/// When a body is there: a turret's disc has another shape in the machine for each tool, and
/// sweeps a whole turn while it changes them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum During {
    /// All the time.
    #[default]
    Always,
    /// While one of these tools is in use.
    Tools(Vec<i32>),
    /// While the tool changes, and while any tool but these is in use.
    Changes(Vec<i32>),
}

impl During {
    /// Whether the body is there, at each sample.
    #[must_use]
    pub fn along(&self, samples: &[TraceSample]) -> Vec<bool> {
        let changes = |k: usize| {
            samples[k].motion_type == 4
                || (k > 0 && samples[k - 1].tool != samples[k].tool)
                || samples
                    .get(k + 1)
                    .is_some_and(|n| n.tool != samples[k].tool)
        };
        (0..samples.len())
            .map(|k| match self {
                During::Always => true,
                During::Tools(own) => own.contains(&samples[k].tool),
                During::Changes(others) => changes(k) || !others.contains(&samples[k].tool),
            })
            .collect()
    }
}

/// One part of the machine, meshed in the twin's frame at pose zero.
pub struct MachineBody {
    /// `group/label`, as in the designed-contact list.
    pub name: String,
    /// How it moves.
    pub moves: Moves,
    /// Where it is moved to by hand during the run, in program order.
    pub stands: Vec<Stand>,
    /// When it is there.
    pub during: During,
    mesh: PreparedMesh,
    bounds: Aabb,
}

impl MachineBody {
    /// The body `name` with its mesh at pose zero. A [`Moves::Spindle`] body is replaced
    /// by the mesh of its revolved envelope ([`spindle_envelope`]).
    #[must_use]
    pub fn new(name: impl Into<String>, moves: Moves, mesh: &TriMesh) -> Self {
        let mesh = if moves == Moves::Spindle {
            let k = 1.0 / (PI / ENVELOPE_SEGMENTS as f64).cos();
            let poly: Vec<Zr> = spindle_envelope(mesh, ENVELOPE_STEP_MM)
                .into_iter()
                .map(|p| Zr::new(p.z, p.r * k))
                .collect();
            revolve(&poly, ENVELOPE_SEGMENTS, &Frame::WORLD)
        } else {
            mesh.clone()
        };
        let prepared = PreparedMesh::new(&mesh);
        let bounds = prepared.bounds();
        Self {
            name: name.into(),
            moves,
            stands: Vec::new(),
            during: During::Always,
            mesh: prepared,
            bounds,
        }
    }

    /// The body moved by hand to `stands` at the program's stops.
    #[must_use]
    pub fn with_stands(mut self, stands: Vec<Stand>) -> Self {
        self.stands = stands;
        self
    }

    /// The body there only `during` a part of the run.
    #[must_use]
    pub fn only(mut self, during: During) -> Self {
        self.during = during;
        self
    }

    /// Bounds of the (enveloped) mesh at pose zero.
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

/// The machine for the 3D check: its bodies and the pairs that move against each other.
pub struct MachineScene {
    /// The bodies.
    pub bodies: Vec<MachineBody>,
    /// Pairs checked (indices into `bodies`).
    pub pairs: Vec<(usize, usize)>,
    /// Pairs left out because they touch by design.
    pub designed: usize,
    /// Pairs that run past each other with a small gap by design: a contact counts, the
    /// margin for rapids does not.
    running: BTreeSet<(usize, usize)>,
}

impl MachineScene {
    /// The scene of `bodies`: every pair with at least one slide part in it, whose two
    /// parts move against each other, except the `designed` contacts (by name, either
    /// order).
    #[must_use]
    pub fn new(bodies: Vec<MachineBody>, designed: &[(String, String)]) -> Self {
        let set: BTreeSet<(&str, &str)> = designed
            .iter()
            .flat_map(|(a, b)| [(a.as_str(), b.as_str()), (b.as_str(), a.as_str())])
            .collect();
        let mut pairs = Vec::new();
        let mut left_out = 0;
        for i in 0..bodies.len() {
            for j in (i + 1)..bodies.len() {
                let (a, b) = (&bodies[i], &bodies[j]);
                if a.moves == b.moves || !(a.moves.slides() || b.moves.slides()) {
                    continue;
                }
                if set.contains(&(a.name.as_str(), b.name.as_str())) {
                    left_out += 1;
                    continue;
                }
                // the moving part first
                if a.moves.slides() {
                    pairs.push((i, j));
                } else {
                    pairs.push((j, i));
                }
            }
        }
        Self {
            bodies,
            pairs,
            designed: left_out,
            running: BTreeSet::new(),
        }
    }

    /// The scene with the pairs `gaps` (by name, either order) taken as running past each
    /// other with a small gap by design: only a contact of theirs is reported.
    #[must_use]
    pub fn with_running_gaps(mut self, gaps: &[(String, String)]) -> Self {
        self.running = gaps
            .iter()
            .filter_map(|(a, b)| Some((self.find(a)?, self.find(b)?)))
            .flat_map(|(a, b)| [(a, b), (b, a)])
            .collect();
        self
    }
}

impl MachineScene {
    /// Index of the body called `name`.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<usize> {
        self.bodies.iter().position(|b| b.name == name)
    }

    /// Exact distance between bodies `a` and `b` with the slides at the twin's `(x, z)`
    /// (witness points in the twin's frame); `None` if a mesh is empty.
    #[must_use]
    pub fn distance_at(&self, a: usize, b: usize, x: f64, z: f64) -> Option<MeshDistanceResult> {
        let (p, q) = (&self.bodies[a], &self.bodies[b]);
        prepared_distance(
            &p.mesh,
            &DMat4::from_translation(p.moves.offset(x, z)),
            &q.mesh,
            &DMat4::from_translation(q.moves.offset(x, z)),
        )
    }
}

/// Thresholds of the run check.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RunCheckOptions {
    /// Parts closer than this are in contact (mm): far below the meshes' 10 µm chord.
    pub contact_mm: f64,
    /// Rapids that bring a slide closer than this to a part that does not slide (chuck,
    /// headstock, tailstock, bed) are reported as a quality finding (mm). A design choice of the plan, not from a standard.
    pub rapid_margin_mm: f64,
}

impl Default for RunCheckOptions {
    fn default() -> Self {
        Self {
            contact_mm: 0.001,
            rapid_margin_mm: 1.0,
        }
    }
}

/// What a finding of the run is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunFindingKind {
    /// Two parts of the machine touch (3D).
    MachineContact,
    /// A rapid passes a part of the machine closer than the margin (3D).
    MachineClearance,
    /// A tool or its holder runs into the chuck (2D).
    Fixture,
    /// A holder runs through material (2D).
    Holder,
    /// The turret, a tool beside the cutting one or the slide behind it runs into the
    /// work, the chuck or the tailstock centre (2D).
    Turret,
    /// A rapid runs through material (2D).
    RapidIntoMaterial,
    /// A feed runs through material with the spindle stopped (2D).
    CutSpindleStopped,
    /// The machine stands beyond a soft limit.
    SoftLimit,
    /// The spindle reverses during a feed.
    SpindleReversal,
    /// A cut needs more power than the spindle gives.
    SpindleLoad,
}

/// One finding of the run, located on the trace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunFinding {
    /// What it is.
    pub kind: RunFindingKind,
    /// How much it weighs.
    pub severity: Severity,
    /// Index of the sample at or after which it happens.
    pub sample: usize,
    /// Machine time, s (interpolated inside the servo period).
    pub t_s: f64,
    /// Program line LinuxCNC was executing (`motion.program-line`).
    pub line: i32,
    /// Machine `X` and `Z` at that moment, mm.
    pub x_mm: f64,
    /// See `x_mm`.
    pub z_mm: f64,
    /// The two things that meet (`group/label` for machine parts).
    pub a: String,
    /// See `a`.
    pub b: String,
    /// Distance (3D) or depth (2D), mm.
    pub value_mm: f64,
    /// Contact point on `a` and on `b`, machine coordinates (3D only).
    pub point_a: Option<[f64; 3]>,
    /// See `point_a`.
    pub point_b: Option<[f64; 3]>,
    /// For people.
    pub message: String,
}

impl RunFinding {
    /// As a plan finding, with the line and time.
    #[must_use]
    pub fn to_finding(&self) -> Finding {
        Finding::new(
            self.severity,
            format!(
                "run on the machine: {} (line {}, t = {:.3} s)",
                self.message, self.line, self.t_s
            ),
        )
    }
}

/// Counts of the 3D check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct MachineCheckStats {
    /// Pairs checked.
    pub pairs: usize,
    /// Pairs left out as designed contacts.
    pub designed: usize,
    /// Samples walked.
    pub samples: usize,
    /// Bounding-box distances taken.
    pub box_queries: usize,
    /// Exact mesh distances taken.
    pub mesh_queries: usize,
}

/// Below this (mm) above the threshold, conservative advancement calls it a contact:
/// keeps the number of steps finite when two parts graze.
const ADVANCE_EPS_MM: f64 = 1e-4;

struct Distance {
    value: f64,
    exact: bool,
    points: Option<(DVec3, DVec3)>,
}

/// Every contact of the slides with the rest of the machine along `trace` (module docs).
/// One finding per pair: its first contact (critical), and before that its first rapid
/// within the margin (quality).
#[must_use]
#[allow(clippy::too_many_lines)] // one walk per pair
pub fn machine_collisions(
    scene: &MachineScene,
    kin: &MachineKinematics,
    trace: &MachineTrace,
    opts: &RunCheckOptions,
) -> (Vec<RunFinding>, MachineCheckStats) {
    let samples = &trace.samples;
    let mut stats = MachineCheckStats {
        pairs: scene
            .pairs
            .iter()
            .map(|&(a, b)| (&scene.bodies[a].name, &scene.bodies[b].name))
            .collect::<BTreeSet<_>>()
            .len(),
        designed: scene.designed,
        samples: samples.len(),
        ..MachineCheckStats::default()
    };
    let mut out = Vec::new();
    if samples.is_empty() {
        return (out, stats);
    }
    // slide positions in the twin's frame
    let pos: Vec<(f64, f64)> = samples
        .iter()
        .map(|s| {
            let p = kin.pose(s);
            (p.x, p.z)
        })
        .collect();
    let rapid = |s: &TraceSample| matches!(s.motion_type, 1 | 4);
    for &(ia, ib) in &scene.pairs {
        let (a, b) = (&scene.bodies[ia], &scene.bodies[ib]);
        let by_hand =
            [a, b].map(|p| (!p.stands.is_empty()).then(|| shifts_along(&p.stands, samples)));
        // where the two stand at sample `k`
        let both = |k: usize| {
            let hand = |i: usize| by_hand[i].as_ref().map_or(DVec3::ZERO, |s| s[k]);
            let (x, z) = pos[k];
            (
                a.moves.offset(x, z) + hand(0),
                b.moves.offset(x, z) + hand(1),
            )
        };
        let rel = |(p, q): (DVec3, DVec3)| p - q;
        let at = |k: usize, tau: f64| {
            if tau <= 0.0 {
                both(k)
            } else {
                let (p, q) = (both(k), both(k + 1));
                (p.0.lerp(q.0, tau), p.1.lerp(q.1, tau))
            }
        };
        let distance = |(ta, tb): (DVec3, DVec3), want: f64, stats: &mut MachineCheckStats| {
            let moved = |bb: Aabb, t: DVec3| Aabb {
                min: bb.min + t,
                max: bb.max + t,
            };
            stats.box_queries += 1;
            let lb = aabb_aabb_distance_sq(moved(a.bounds, ta), moved(b.bounds, tb)).sqrt();
            if lb > want {
                return Distance {
                    value: lb,
                    exact: false,
                    points: None,
                };
            }
            stats.mesh_queries += 1;
            let r = prepared_distance(
                &a.mesh,
                &DMat4::from_translation(ta),
                &b.mesh,
                &DMat4::from_translation(tb),
            );
            match r {
                Some(r) => Distance {
                    value: r.distance,
                    exact: true,
                    points: Some((r.point_a, r.point_b)),
                },
                None => Distance {
                    value: f64::INFINITY,
                    exact: true,
                    points: None,
                },
            }
        };
        let mut quality_done = false;
        let report = |k: usize,
                      tau: f64,
                      d: &Distance,
                      critical: bool,
                      out: &mut Vec<RunFinding>| {
            let (s0, s1) = (&samples[k], &samples[(k + 1).min(samples.len() - 1)]);
            let lerp = |u: f64, v: f64| u + tau * (v - u);
            let s = if tau > 0.0 { s1 } else { s0 };
            let to_m = |p: DVec3| kin.to_machine([p.x, p.y, p.z]);
            let (pa, pb) = d
                .points
                .map_or((None, None), |(p, q)| (Some(to_m(p)), Some(to_m(q))));
            let (x, z) = (lerp(s0.x_mm, s1.x_mm), lerp(s0.z_mm, s1.z_mm));
            let message = if critical {
                format!("{} touches {} at X {x:.3} Z {z:.3}", a.name, b.name)
            } else {
                format!(
                    "a rapid passes {} within {:.3} mm of {} (margin {:.1} mm) at X {x:.3} Z {z:.3}",
                    a.name, d.value, b.name, opts.rapid_margin_mm
                )
            };
            out.push(RunFinding {
                kind: if critical {
                    RunFindingKind::MachineContact
                } else {
                    RunFindingKind::MachineClearance
                },
                severity: if critical {
                    Severity::Critical
                } else {
                    Severity::Quality
                },
                sample: if tau > 0.0 { k + 1 } else { k },
                t_s: lerp(s0.t_s, s1.t_s),
                line: s.line,
                x_mm: x,
                z_mm: z,
                a: a.name.clone(),
                b: b.name.clone(),
                value_mm: d.value,
                point_a: pa,
                point_b: pb,
                message,
            });
        };
        // the rapid margin is for the setup and the machine's static parts; slides that
        // run on each other only have to stay apart
        let margin = !b.moves.slides() && !scene.running.contains(&(ia, ib));
        let thr = |k: usize, quality_done: bool| {
            if margin && !quality_done && rapid(&samples[k]) {
                opts.rapid_margin_mm.max(opts.contact_mm)
            } else {
                opts.contact_mm
            }
        };

        let there = {
            let (p, q) = (a.during.along(samples), b.during.along(samples));
            move |k: usize| p[k] && q[k]
        };

        // the anchor: a lower bound of the distance at sample `k0`, and the displacement
        // accumulated since
        let mut d0 = 0.0;
        let mut moved = 0.0;
        let mut done = false;
        for k in 0..samples.len() {
            if !there(k) {
                continue;
            }
            if k == 0 || !there(k - 1) {
                // the first sample, or a body that comes in here
                let first = distance(both(k), opts.rapid_margin_mm + 10.0, &mut stats);
                d0 = first.value;
                moved = 0.0;
                if first.value <= thr(k, quality_done) + ADVANCE_EPS_MM {
                    let exact = if first.exact {
                        first
                    } else {
                        distance(both(k), f64::NEG_INFINITY, &mut stats)
                    };
                    let critical = exact.value <= opts.contact_mm + ADVANCE_EPS_MM;
                    report(k, 0.0, &exact, critical, &mut out);
                    if critical {
                        break;
                    }
                    quality_done = true;
                }
                continue;
            }
            let step = rel(both(k)) - rel(both(k - 1));
            let step = step.length();
            if step == 0.0 {
                continue;
            }
            // a rapid on either end of the interval asks for the margin
            let t = thr(k - 1, quality_done).max(thr(k, quality_done));
            if moved + step < d0 - t {
                moved += step;
                continue;
            }
            // measure again at the interval's start
            let mut cur = distance(both(k - 1), step + t + 1.0, &mut stats);
            if cur.value - t > step {
                d0 = cur.value;
                moved = step;
                continue;
            }
            // advance through the interval
            let mut tau = 0.0;
            loop {
                if cur.value <= t + ADVANCE_EPS_MM {
                    if !cur.exact {
                        cur = distance(at(k - 1, tau), f64::NEG_INFINITY, &mut stats);
                        if cur.value > t + ADVANCE_EPS_MM {
                            continue;
                        }
                    }
                    let critical = cur.value <= opts.contact_mm + ADVANCE_EPS_MM;
                    report(k - 1, tau, &cur, critical, &mut out);
                    if critical {
                        done = true;
                    } else {
                        quality_done = true;
                    }
                    break;
                }
                tau += (cur.value - t) / step;
                if tau >= 1.0 {
                    break;
                }
                cur = distance(at(k - 1, tau), step + t + 1.0, &mut stats);
            }
            if done {
                break;
            }
            let end = distance(both(k), step + 1.0, &mut stats);
            d0 = end.value;
            moved = 0.0;
        }
    }
    out.sort_by(|p, q| p.t_s.total_cmp(&q.t_s));
    // a part with several shapes (During) is still one part: its first contact counts
    let mut seen = BTreeSet::new();
    out.retain(|f| seen.insert((f.a.clone(), f.b.clone(), f.severity == Severity::Critical)));
    (out, stats)
}

/// Commanded spindle speeds (rpm) below this count as stopped.
pub const SPINDLE_STOPPED_RPM: f64 = 0.5;

/// Whether a sample must not cut: a rapid or tool change, or the spindle stopped.
fn must_not_cut(s: &TraceSample) -> bool {
    matches!(s.motion_type, 1 | 4) || s.spindle_rpm.abs() < SPINDLE_STOPPED_RPM
}

/// The tool and holder against the bar and the chuck along `trace` (module docs): the
/// plan's simulation, each kind of hit located at its first sample by bisection.
#[must_use]
pub fn stock_collisions(
    plan: &Plan,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    first_line: i32,
) -> Vec<RunFinding> {
    let run = |k: usize| -> Verification {
        let prefix = MachineTrace {
            samples: trace.samples[..k].to_vec(),
        };
        let cuts = trace_cuts_by(plan, &prefix, tools, work_zero, first_line, must_not_cut);
        plan.simulate(&cuts.cuts)
    };
    type Test = fn(&Verification) -> Option<f64>;
    let kinds: [(RunFindingKind, Test); 3] = [
        (RunFindingKind::RapidIntoMaterial, |v| {
            (v.rapid_collision_area > 1e-6 && v.rapid_collision_depth > COLLISION_DEPTH)
                .then_some(v.rapid_collision_depth)
        }),
        (RunFindingKind::Holder, |v| {
            (v.holder_collision_area > 1e-6 && v.holder_collision_depth > COLLISION_DEPTH)
                .then_some(v.holder_collision_depth)
        }),
        (RunFindingKind::Fixture, |v| {
            (v.fixture_collision_area > 1e-6 && v.fixture_collision_depth > COLLISION_DEPTH)
                .then_some(v.fixture_collision_depth)
        }),
    ];
    let n = trace.samples.len();
    let full = run(n);
    let mut out = Vec::new();
    for (kind, test) in kinds {
        if test(&full).is_none() {
            continue;
        }
        let (mut lo, mut hi) = (0, n);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if test(&run(mid)).is_some() {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let depth = test(&run(hi)).unwrap_or(0.0);
        let s = &trace.samples[hi - 1];
        let kind = if kind == RunFindingKind::RapidIntoMaterial && !matches!(s.motion_type, 1 | 4) {
            RunFindingKind::CutSpindleStopped
        } else {
            kind
        };
        let what = match kind {
            RunFindingKind::RapidIntoMaterial => "a rapid runs into the material",
            RunFindingKind::CutSpindleStopped => {
                "a feed runs into the material with the spindle stopped"
            }
            RunFindingKind::Holder => "the tool holder runs into the material",
            _ => "the tool or its holder runs into the chuck",
        };
        out.push(RunFinding {
            kind,
            severity: Severity::Critical,
            sample: hi - 1,
            t_s: s.t_s,
            line: s.line,
            x_mm: s.x_mm,
            z_mm: s.z_mm,
            a: format!("T{}", s.tool),
            b: if kind == RunFindingKind::Fixture {
                "chuck".into()
            } else {
                "workpiece".into()
            },
            value_mm: depth,
            point_a: None,
            point_b: None,
            message: format!(
                "{what}, {depth:.3} mm deep, at X {:.3} Z {:.3}",
                s.x_mm, s.z_mm
            ),
        });
    }
    out
}

/// What rides on the turret and its slide beside the cutting tool against the work, the
/// chuck and the tailstock centre, along `trace`: the plan's own check
/// ([`intuicam_cam::neighbours`]) on the path the machine ran, each hit located at its
/// first sample by bisection. Empty for a machine whose turret is not known.
#[must_use]
pub fn turret_collisions(
    plan: &Plan,
    machine: &MachineProfile,
    library: &ToolLibrary,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    first_line: i32,
) -> Vec<RunFinding> {
    if machine.turret_geometry.is_none() || library.stations.is_empty() {
        return Vec::new();
    }
    let stations = intuicam_cam::stations::plan_stations(&plan.operations, library, machine);
    let run = |k: usize| -> Vec<String> {
        let prefix = MachineTrace {
            samples: trace.samples[..k].to_vec(),
        };
        let cuts = trace_cuts_by(plan, &prefix, tools, work_zero, first_line, must_not_cut);
        let ops: Vec<_> = cuts
            .cuts
            .into_iter()
            .zip(cuts.tools)
            .filter_map(|(cut, tool)| {
                let mut op = plan
                    .operations
                    .iter()
                    .find(|o| o.tool_number == tool)?
                    .clone();
                (op.path, op.outline, op.centre) = (cut.path, cut.outline, cut.centre);
                Some(op)
            })
            .collect();
        neighbour_findings(&ops, library, machine, &plan.workpiece, &stations)
            .into_iter()
            .filter(Finding::is_critical)
            .map(|f| f.message)
            .collect()
    };
    let n = trace.samples.len();
    let mut hits = run(n);
    hits.sort();
    hits.dedup();
    hits.into_iter()
        .filter_map(|message| {
            let (mut lo, mut hi) = (0, n);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if run(mid).contains(&message) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let s = trace.samples.get(hi - 1)?;
            Some(RunFinding {
                kind: RunFindingKind::Turret,
                severity: Severity::Critical,
                sample: hi - 1,
                t_s: s.t_s,
                line: s.line,
                x_mm: s.x_mm,
                z_mm: s.z_mm,
                a: format!("turret with T{}", s.tool),
                b: "workpiece, chuck or centre".into(),
                value_mm: 0.0,
                point_a: None,
                point_b: None,
                message: format!("{message}, at X {:.3} Z {:.3}", s.x_mm, s.z_mm),
            })
        })
        .collect()
}

/// What the trace alone shows (module docs): the first sample beyond each soft limit,
/// and each spindle reversal during a feed (`motion_type` 2 or 3).
#[must_use]
pub fn trace_findings(trace: &MachineTrace, travel: &Travel) -> Vec<RunFinding> {
    let mut out = Vec::new();
    let base = |kind, k: usize, s: &TraceSample, value: f64, message: String| RunFinding {
        kind,
        severity: Severity::Critical,
        sample: k,
        t_s: s.t_s,
        line: s.line,
        x_mm: s.x_mm,
        z_mm: s.z_mm,
        a: "slides".into(),
        b: String::new(),
        value_mm: value,
        point_a: None,
        point_b: None,
        message,
    };
    for (axis, limits) in [("X", travel.x_limits), ("Z", travel.z_limits)] {
        let Some(l) = limits else { continue };
        let first = trace.samples.iter().enumerate().find(|(_, s)| {
            let v = if axis == "X" { s.x_mm } else { s.z_mm };
            l.violation(v) > 1e-6
        });
        if let Some((k, s)) = first {
            let v = if axis == "X" { s.x_mm } else { s.z_mm };
            let mut f = base(
                RunFindingKind::SoftLimit,
                k,
                s,
                l.violation(v),
                format!(
                    "{axis} {v:.3} is beyond the soft limits {:.3}…{:.3}",
                    l.min, l.max
                ),
            );
            f.b = format!("{axis} limit");
            out.push(f);
        }
    }
    for (k, w) in trace.samples.windows(2).enumerate() {
        let (p, q) = (w[0].spindle_rpm, w[1].spindle_rpm);
        let feeding = matches!(w[1].motion_type, 2 | 3) || matches!(w[0].motion_type, 2 | 3);
        if feeding
            && p.abs() >= SPINDLE_STOPPED_RPM
            && q.abs() >= SPINDLE_STOPPED_RPM
            && p.signum() != q.signum()
        {
            let mut f = base(
                RunFindingKind::SpindleReversal,
                k + 1,
                &w[1],
                0.0,
                format!("the spindle reverses from {p:.0} to {q:.0} rpm during a feed"),
            );
            f.a = "spindle".into();
            out.push(f);
        }
    }
    out
}

/// Every check of the run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunCheck {
    /// The findings, in machine time.
    pub findings: Vec<RunFinding>,
    /// The 3D check's counts (none without a scene).
    pub machine: Option<MachineCheckStats>,
}

impl RunCheck {
    /// The critical findings.
    pub fn critical(&self) -> impl Iterator<Item = &RunFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Critical)
    }
}

/// [`machine_collisions`] (when a scene is given), [`stock_collisions`] and
/// [`trace_findings`] on one run, its program lines and motion types first aligned with
/// the positions ([`MachineTrace::with_labels_aligned`]).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn check_run(
    scene: Option<&MachineScene>,
    kin: &MachineKinematics,
    plan: &Plan,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    first_line: i32,
    travel: &Travel,
    opts: &RunCheckOptions,
) -> RunCheck {
    // the labels name the move the position belongs to (issue #286)
    let aligned = trace.with_labels_aligned(trace.label_lead());
    let trace = &aligned;
    let mut out = RunCheck::default();
    if let Some(scene) = scene {
        let (f, stats) = machine_collisions(scene, kin, trace, opts);
        out.findings.extend(f);
        out.machine = Some(stats);
    }
    out.findings
        .extend(stock_collisions(plan, trace, tools, work_zero, first_line));
    out.findings.extend(trace_findings(trace, travel));
    out.findings.sort_by(|p, q| p.t_s.total_cmp(&q.t_s));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::revolved_volume;
    use intuicam_geom::mesh::box_mesh;

    fn sample(k: u64, x: f64, z: f64, motion_type: i32) -> TraceSample {
        #[allow(clippy::cast_precision_loss)]
        TraceSample {
            sample: k,
            t_s: k as f64 * 0.001,
            x_mm: x,
            z_mm: z,
            spindle_revs: 0.0,
            spindle_rpm: 1000.0,
            vel_mm_s: 0.0,
            tool: 1,
            line: 10 + i32::try_from(k / 1000).unwrap(),
            motion_type,
            in_position: false,
        }
    }

    // Reference: closed form. A cylinder r = 10 over z ∈ [0, 20] revolves to itself: the
    // envelope's section is the rectangle, its volume π·10²·20 (Pappus), within the
    // tessellation of the input cylinder (inscribed 64-gon: radius exact at vertices).
    #[test]
    fn envelope_of_a_cylinder_is_the_cylinder() {
        let rect = [
            Zr::new(0.0, 0.0),
            Zr::new(20.0, 0.0),
            Zr::new(20.0, 10.0),
            Zr::new(0.0, 10.0),
        ];
        let mesh = revolve(&rect, 64, &Frame::WORLD);
        let env = spindle_envelope(&mesh, 0.1);
        let v = revolved_volume(&env);
        let want = PI * 100.0 * 20.0;
        assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    }

    // Reference: closed form. A box x ∈ [30, 40], y ∈ [−5, 5] (a jaw) sweeps the annulus up
    // to its far corner's radius √(40² + 5²); the envelope (solid to the axis) is the
    // cylinder of that radius.
    #[test]
    fn envelope_of_a_jaw_reaches_its_far_corner() {
        let mesh = box_mesh(DVec3::new(30.0, -5.0, -10.0), DVec3::new(40.0, 5.0, 0.0));
        let env = spindle_envelope(&mesh, 0.1);
        let r = env.iter().map(|p| p.r).fold(0.0, f64::max);
        assert!((r - 40.0_f64.hypot(5.0)).abs() < 1e-12);
        let v = revolved_volume(&env);
        let want = PI * (1625.0) * 10.0;
        assert!((v - want).abs() <= 1e-9 * want);
    }

    // Reference: closed form. A stepped jaw (the sim's `chuck_jaw_1`: x 15…33.6 over
    // z −9…0, to 53 over −18…−9, to 71 over −45…−18, y ±8) sweeps three cylinders of the
    // far corners' radii √(33.6² + 8²), √(53² + 8²), √(71² + 8²), each step starting exactly
    // on its face.
    #[test]
    fn envelope_of_a_stepped_jaw_steps_on_its_faces() {
        let mut mesh = box_mesh(DVec3::new(15.0, -8.0, -9.0), DVec3::new(33.6, 8.0, 0.0));
        for (lo, hi) in [
            (DVec3::new(15.0, -8.0, -18.0), DVec3::new(53.0, 8.0, -9.0)),
            (DVec3::new(15.0, -8.0, -45.0), DVec3::new(71.0, 8.0, -18.0)),
        ] {
            let b = box_mesh(lo, hi);
            let k = u32::try_from(mesh.positions.len()).unwrap();
            mesh.positions.extend(b.positions);
            mesh.triangles
                .extend(b.triangles.iter().map(|t| t.map(|i| i + k)));
        }
        let env = spindle_envelope(&mesh, 0.1);
        let r_at = |z: f64| {
            env.windows(2)
                .filter(|w| w[0].r == w[1].r && w[0].z.min(w[1].z) < z && z < w[0].z.max(w[1].z))
                .map(|w| w[0].r)
                .fold(0.0, f64::max)
        };
        assert!((r_at(-0.05) - 33.6_f64.hypot(8.0)).abs() < 1e-9);
        assert!((r_at(-8.95) - 33.6_f64.hypot(8.0)).abs() < 1e-9);
        assert!((r_at(-9.05) - 53.0_f64.hypot(8.0)).abs() < 1e-9);
        assert!((r_at(-17.95) - 53.0_f64.hypot(8.0)).abs() < 1e-9);
        assert!((r_at(-18.05) - 71.0_f64.hypot(8.0)).abs() < 1e-9);
    }

    // Reference: closed form. A 10 mm cube on the cross slide moves at 50 mm/s (0.05 mm
    // per 1 ms sample) along +Z towards a fixed cube whose face is at z = 100; with the
    // moving cube's face at z = 5 + Z, contact is at Z = 95 exactly, between samples
    // 1900 and 1901 (Z = 95.00 at sample 1900). A rapid gets the 1 mm margin first, at
    // Z = 94.
    #[test]
    fn conservative_advancement_finds_the_first_contact_between_samples() {
        let moving = MachineBody::new(
            "cross_slide_x/cube",
            Moves::CrossSlideX,
            &box_mesh(DVec3::new(-5.0, -5.0, -5.0), DVec3::new(5.0, 5.0, 5.0)),
        );
        let fixed = MachineBody::new(
            "tailstock/block",
            Moves::Fixed,
            &box_mesh(DVec3::new(-5.0, -5.0, 100.0), DVec3::new(5.0, 5.0, 110.0)),
        );
        let scene = MachineScene::new(vec![moving, fixed], &[]);
        assert_eq!(scene.pairs.len(), 1);
        let kin = MachineKinematics { jaw_face_z_mm: 0.0 };
        // offset start so contact falls between samples: z = 0.025 + 0.05·k
        let trace = MachineTrace {
            samples: (0..2000)
                .map(|k| sample(k, 0.0, 0.025 + 0.05 * k as f64, 1))
                .collect(),
        };
        let (f, stats) = machine_collisions(&scene, &kin, &trace, &RunCheckOptions::default());
        assert_eq!(f.len(), 2, "{f:#?}");
        let (q, c) = (&f[0], &f[1]);
        assert_eq!(q.kind, RunFindingKind::MachineClearance);
        assert!((q.z_mm - 94.0).abs() < 2e-3, "{q:?}");
        assert_eq!(c.kind, RunFindingKind::MachineContact);
        assert!((c.z_mm - 95.0).abs() < 2e-3, "{c:?}");
        let pb = c.point_b.unwrap();
        assert!((pb[2] - 100.0).abs() < 2e-3);
        assert_eq!(c.sample, 1900);
        // the walk measured rarely: far fewer exact queries than samples
        assert!(stats.mesh_queries < 200, "{stats:?}");
    }

    // Reference: closed form. The cube's face stands at z = 5 + Z and the block's at z = 100.
    // The operator slides the block 40 mm nearer at the stop in line 5: before it the cube
    // passes Z = 70 freely, behind it they meet at Z = 60 - 5 = 55. Slid 70 mm nearer, the
    // block itself runs into the cube standing at Z = 40 at the stop, face at 45, in the
    // line behind it.
    #[test]
    fn a_part_moved_by_hand_stands_at_its_new_place_from_the_stop_on() {
        let run = |shift: f64| {
            let moving = MachineBody::new(
                "cross_slide_x/cube",
                Moves::CrossSlideX,
                &box_mesh(DVec3::new(-5.0, -5.0, -5.0), DVec3::new(5.0, 5.0, 5.0)),
            );
            let block = MachineBody::new(
                "tailstock/block",
                Moves::Fixed,
                &box_mesh(DVec3::new(-5.0, -5.0, 100.0), DVec3::new(5.0, 5.0, 110.0)),
            )
            .with_stands(vec![Stand {
                line: 5,
                shift: DVec3::new(0.0, 0.0, shift),
            }]);
            let scene = MachineScene::new(vec![moving, block], &[]);
            // to Z 70 in line 3, back to Z 40 in line 4, to Z 70 again in line 6
            let there = (0..=700).map(|k| (0.1 * k as f64, 3));
            let back = (1..=300).map(|k| (70.0 - 0.1 * k as f64, 4));
            let again = (1..=300).map(|k| (40.0 + 0.1 * k as f64, 6));
            let samples = (0..).zip(there.chain(back).chain(again));
            let trace = MachineTrace {
                samples: samples
                    .map(|(k, (z, line))| {
                        let mut s = sample(k, 0.0, z, 2);
                        s.line = line;
                        s
                    })
                    .collect(),
            };
            let kin = MachineKinematics { jaw_face_z_mm: 0.0 };
            machine_collisions(&scene, &kin, &trace, &RunCheckOptions::default()).0
        };
        assert!(run(0.0).is_empty());
        let f = run(-40.0);
        assert_eq!((f.len(), f[0].line), (1, 6), "{f:#?}");
        assert!((f[0].z_mm - 55.0).abs() < 2e-3, "{f:#?}");
        let f = run(-70.0);
        assert_eq!((f.len(), f[0].sample), (1, 1001), "{f:#?}");
        assert!((f[0].z_mm - 40.0).abs() < 0.1 + 1e-9, "{f:#?}");
    }

    // Reference: closed form. A 2 x 20 mm bar on the slide lies along Z with tool 1 (its end
    // at z = 10 + Z) and along X with tool 2 (its face at z = 1 + Z); while the tools change
    // it sweeps a disc of 10 mm radius. Against a wall at z = 50 tool 1 meets it at Z = 40
    // and tool 2 passes there. A change at Z = 45 sweeps into the wall, one at Z = 30 not.
    #[test]
    fn a_turret_part_has_the_shape_of_the_tool_in_use() {
        let run = |change_at: f64, first: i32, then: i32| {
            let bar = |x: f64, z: f64| box_mesh(DVec3::new(-x, -1.0, -z), DVec3::new(x, 1.0, z));
            let part = |x: f64, z: f64, during: During| {
                MachineBody::new("turret_disc/bar", Moves::CrossSlideX, &bar(x, z)).only(during)
            };
            let wall = box_mesh(DVec3::new(-50.0, -5.0, 50.0), DVec3::new(50.0, 5.0, 60.0));
            let scene = MachineScene::new(
                vec![
                    part(1.0, 10.0, During::Tools(vec![1])),
                    part(10.0, 1.0, During::Tools(vec![2])),
                    part(10.0, 10.0, During::Changes(vec![1, 2])),
                    MachineBody::new("static/wall", Moves::Fixed, &wall),
                ],
                &[],
            );
            // to the change in feed, the turret at rest, on to Z 48
            let go = (0..=450).map(|k| (0.1 * k as f64, first));
            let go = go.take_while(|&(z, _)| z <= change_at + 1e-9);
            let rest = [(change_at, first), (change_at, then), (change_at, then)];
            let on = (1..=480).map(|k| (0.1 * k as f64, then));
            let on = on.skip_while(|&(z, _)| z <= change_at + 1e-9);
            let trace = MachineTrace {
                samples: (0..)
                    .zip(go.chain(rest).chain(on))
                    .map(|(k, (z, tool))| {
                        let mut s = sample(k, 0.0, z, 2);
                        s.tool = tool;
                        s
                    })
                    .collect(),
            };
            let kin = MachineKinematics { jaw_face_z_mm: 0.0 };
            let (f, stats) = machine_collisions(&scene, &kin, &trace, &RunCheckOptions::default());
            assert_eq!(stats.pairs, 1, "one part, whatever its shape");
            f.iter().map(|f| f.z_mm).collect::<Vec<_>>()
        };
        assert_eq!(run(30.0, 1, 2), [] as [f64; 0]);
        let z = run(30.0, 2, 1);
        assert!(z.len() == 1 && (z[0] - 40.0).abs() < 2e-3, "{z:?}");
        let z = run(45.0, 2, 1);
        assert!(z.len() == 1 && (z[0] - 45.0).abs() < 1e-9, "{z:?}");
    }

    // Reference: closed form. A 0.5 mm wall crossed in one 2 mm servo step (a rapid far
    // beyond the machine's speed): the contact is still found, at the wall.
    #[test]
    fn a_thin_wall_is_not_jumped() {
        let moving = MachineBody::new(
            "carriage_z/plate",
            Moves::CarriageZ,
            &box_mesh(DVec3::new(-5.0, -5.0, -0.1), DVec3::new(5.0, 5.0, 0.0)),
        );
        let wall = MachineBody::new(
            "static/wall",
            Moves::Fixed,
            &box_mesh(DVec3::new(-5.0, -5.0, 10.3), DVec3::new(5.0, 5.0, 10.8)),
        );
        let scene = MachineScene::new(vec![moving, wall], &[]);
        let kin = MachineKinematics { jaw_face_z_mm: 0.0 };
        let trace = MachineTrace {
            samples: (0..20).map(|k| sample(k, 0.0, 2.0 * k as f64, 2)).collect(),
        };
        let (f, _) = machine_collisions(&scene, &kin, &trace, &RunCheckOptions::default());
        assert_eq!(f.len(), 1, "{f:#?}");
        assert!((f[0].z_mm - 10.3).abs() < 2e-3, "{:?}", f[0]);
    }

    #[test]
    fn designed_contacts_and_pairs_that_do_not_move_are_left_out() {
        let m = box_mesh(DVec3::ZERO, DVec3::ONE);
        let scene = MachineScene::new(
            vec![
                MachineBody::new("static/a", Moves::Fixed, &m),
                MachineBody::new("tailstock/b", Moves::Fixed, &m),
                MachineBody::new("carriage_z/c", Moves::CarriageZ, &m),
                MachineBody::new("carriage_z/d", Moves::CarriageZ, &m),
            ],
            &[("carriage_z/c".into(), "static/a".into())],
        );
        // c-b, d-a, d-b; not a-b (both fixed), c-d (one group), c-a (designed)
        assert_eq!(scene.pairs, vec![(3, 0), (2, 1), (3, 1)]);
        assert_eq!(scene.designed, 1);
    }

    // Reference: the ini soft limits (LinuxCNC `[AXIS_Z]MAX_LIMIT`), and the sign of the
    // commanded spindle speed (`spindle.0.speed-out`, negative for M4).
    #[test]
    fn soft_limit_and_spindle_reversal_are_found_on_the_trace() {
        use intuicam_tooling::machine::AxisLimits;
        let travel =
            Travel::from_limits(AxisLimits::new(-5.0, 75.0), AxisLimits::new(-90.0, 310.0));
        let mut s: Vec<TraceSample> = (0..10)
            .map(|k| sample(k, 10.0, 300.0 + k as f64 * 2.0, 2))
            .collect();
        for q in &mut s[7..] {
            q.spindle_rpm = -1000.0;
        }
        let f = trace_findings(&MachineTrace { samples: s }, &travel);
        assert_eq!(f.len(), 2, "{f:#?}");
        assert_eq!(f[0].kind, RunFindingKind::SoftLimit);
        assert_eq!(f[0].sample, 6); // z = 312
        assert_eq!(f[1].kind, RunFindingKind::SpindleReversal);
        assert_eq!(f[1].sample, 7);
    }
}
