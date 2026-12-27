//! The machining timeline: a read-back program turned into time, so that the tool pose,
//! the program line and the spindle are known at any moment of the run (machining
//! playback, phase P0; `docs/plans/machining-playback.md`).
//!
//! The timeline is built from the same model as [`estimate_cycle_time`]: every timed
//! segment and every wait it counts becomes one [`Item`], in program order, so the
//! timeline's [`Timeline::total_s`] equals the estimate's `total_s` exactly. Inside a
//! segment the tool follows the rest-to-rest trapezoidal (or triangular) velocity profile
//! the estimate timed it with: accelerate at `a`, cruise at `v`, decelerate at `a`, with
//! `a` recovered from the segment's duration, length and peak speed
//! (`T = d/v + v/a`; triangular `T = 2·√(d/a)`). Where a segment was timed otherwise
//! (`G96` facing, a feed following a ramping spindle), the tool moves at uniform speed
//! over the segment's duration. Program stops (`M0`, `M1`) are instants on the timeline;
//! the operator's wait is not modelled.
//!
//! Axes per ISO 841:2001 / DIN 66217 in the part frame of the program: `z` along the
//! spindle, `r` the radius (the program's `X` is a diameter).
//!
//! No clock, no I/O: the caller supplies the time.
//!
//! References:
//! - Rest-to-rest motion with bounded acceleration: `s(τ) = a·τ²/2` while accelerating,
//!   `s = d_a + v·(τ − t_a)` while cruising, `s = d − a·(T − τ)²/2` while braking.
//! - LinuxCNC `motion.program-line` timing on recorded runs (tests,
//!   `tests/reference/closed_loop/`, `tests/reference/linuxcnc/traces/`).

use geo::MultiPolygon;
use intuicam_cam::plan::COLLISION_DEPTH;
use intuicam_cam::simulate::{remove, Cut, Verification};
use intuicam_cam::{Plan, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MachineProfile, ToolChanger, ToolStationMap};
use serde::{Deserialize, Serialize};

use crate::check::{arc_points, reference, ToolTableEntry};
use crate::read::{MotionKind, NcProgram, StopKind};
use crate::timing::{walk, SegmentPath, Step, WaitKind};
use crate::trace::{MachineTrace, TraceSample};

/// How the tool moves along one segment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Profile {
    /// Rest to rest: accelerate at `accel` to `v_peak`, cruise, brake at `accel`.
    Trapezoid {
        /// Peak speed, mm/s.
        v_peak: f64,
        /// Acceleration, mm/s².
        accel: f64,
    },
    /// Uniform speed over the whole duration.
    Uniform,
}

/// What happens during one item.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ItemKind {
    /// The tool moves along `path`.
    Move {
        /// The path in the `(z, r)` half-plane.
        path: SegmentPath,
        /// Length, mm.
        distance_mm: f64,
        /// `true` for a rapid (`G0`).
        rapid: bool,
        /// Velocity profile.
        profile: Profile,
    },
    /// The slides stand still at `at`.
    Wait {
        /// Why.
        kind: WaitKind,
        /// Where the tool stands.
        at: Zr,
    },
}

/// One timed step of the run.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Index of the motion in [`NcProgram::motions`].
    pub motion: usize,
    /// Program line (1-based).
    pub line: usize,
    /// Tool in the toolpost.
    pub tool: Option<u32>,
    /// Start time, s from the program start.
    pub start_s: f64,
    /// Duration, s.
    pub duration_s: f64,
    /// Spindle speed at the start and the end of the item, rpm (0 when stopped).
    pub rpm: (f64, f64),
    /// Spindle revolutions turned before the item.
    pub revs_before: f64,
    /// What happens.
    pub kind: ItemKind,
}

impl Item {
    /// End time, s.
    #[must_use]
    pub fn end_s(&self) -> f64 {
        self.start_s + self.duration_s
    }
}

/// The state of the run at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlaybackPose {
    /// Time, s from the program start, clamped to `[0, total]`.
    pub t_s: f64,
    /// Tool reference point in the part frame (`z`, radius `r`), mm.
    pub tool_at: Zr,
    /// Tool in the toolpost.
    pub tool: Option<u32>,
    /// Program line (1-based; 0 before the first motion).
    pub line: usize,
    /// Index of the current item (`None` for an empty program).
    pub item: Option<usize>,
    /// Index of the current motion in [`NcProgram::motions`].
    pub motion: Option<usize>,
    /// Spindle speed, rpm.
    pub rpm: f64,
    /// Spindle revolutions since the program start.
    pub spindle_revs: f64,
    /// Path speed, mm/s.
    pub speed_mm_s: f64,
    /// `true` while a feed move (not a rapid) runs: the tool may cut.
    pub cutting: bool,
    /// Why the slides stand still, while they do.
    pub waiting: Option<WaitKind>,
}

/// A program stop on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StopMark {
    /// Program line.
    pub line: usize,
    /// When it is reached, s.
    pub t_s: f64,
    /// What it stops for.
    pub kind: StopKind,
}

/// A read-back program as a function of time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    /// Every timed step, in order, back to back from `t = 0`.
    pub items: Vec<Item>,
    /// Program stops.
    pub stops: Vec<StopMark>,
    /// Where the tool is before the first motion.
    pub start_at: Zr,
    /// Operator time left out of the run: the hand tool changes of a manual toolpost and
    /// of tools that share a turret station, done while the program stands at its `M0`
    /// (s; in the cycle time, not on the clock).
    pub operator_s: f64,
    total_s: f64,
}

impl Timeline {
    /// Builds the timeline of `program` on `machine` with the cycle-time model of
    /// [`crate::estimate_cycle_time`].
    ///
    /// On a toolpost the operator reloads by hand ([`ToolChanger::Toolpost`]) the program
    /// stops (`M0`) before each `M6`, and the controller waits there until the operator
    /// restarts it: the change takes no machine time (LinuxCNC runs `M6` at once with a
    /// manual tool changer). Its handling time stays in the cycle time but is left off the
    /// clock ([`Timeline::operator_s`]), so playback shows the machine's own time.
    #[must_use]
    pub fn from_program(program: &NcProgram, machine: &MachineProfile) -> Timeline {
        Self::from_program_at(program, machine, &ToolStationMap::default())
    }

    /// [`Self::from_program`] with the turret station of each tool known, for the time of
    /// its tool changes. Tools that share a station are changed by hand at the program's
    /// stops; that time is left off the clock too.
    #[must_use]
    pub fn from_program_at(
        program: &NcProgram,
        machine: &MachineProfile,
        stations: &ToolStationMap,
    ) -> Timeline {
        let mut steps = Vec::new();
        let report = walk(program, machine, stations, Some(&mut steps));
        let by_hand = matches!(machine.tool_changer, ToolChanger::Toolpost { .. });
        // the changes by hand in a turret station, at the program's own stops
        let mut operator_s = report.hand_change_s;
        if by_hand {
            steps.retain(|s| match s {
                Step::Wait {
                    kind: WaitKind::ToolChange,
                    secs,
                    ..
                } => {
                    operator_s += secs.max(0.0);
                    false
                }
                _ => true,
            });
        }
        let mut items = Vec::with_capacity(steps.len());
        let mut t = 0.0;
        let mut revs = 0.0;
        for step in steps {
            let item = match step {
                Step::Move {
                    motion,
                    path,
                    timing,
                    rpm,
                } => {
                    let m = &program.motions[motion];
                    Item {
                        motion,
                        line: m.line,
                        tool: m.tool,
                        start_s: t,
                        duration_s: timing.time_s,
                        rpm: (rpm, rpm),
                        revs_before: revs,
                        kind: ItemKind::Move {
                            path,
                            distance_mm: timing.distance_mm,
                            rapid: matches!(m.kind, MotionKind::Rapid),
                            profile: profile(
                                timing.distance_mm,
                                timing.time_s,
                                timing.peak_vel_mm_s,
                            ),
                        },
                    }
                }
                Step::Wait {
                    motion,
                    line,
                    kind,
                    secs,
                    rpm,
                } => {
                    let m = &program.motions[motion];
                    Item {
                        motion,
                        line,
                        tool: m.tool,
                        start_s: t,
                        duration_s: secs.max(0.0),
                        rpm,
                        revs_before: revs,
                        kind: ItemKind::Wait { kind, at: m.from },
                    }
                }
            };
            t += item.duration_s;
            revs += item.duration_s * 0.5 * (item.rpm.0 + item.rpm.1) / 60.0;
            items.push(item);
        }
        // `walk` adds its totals in another order; keep its sum as the timeline's end
        // (they agree to rounding).
        let total_s = (report.total_s - operator_s).max(t);
        let start_of_motion = |k: usize| -> f64 {
            items
                .iter()
                .find(|it| it.motion >= k)
                .map_or(total_s, |it| it.start_s)
        };
        let stops = program
            .stops
            .iter()
            .map(|s| StopMark {
                line: s.line,
                t_s: start_of_motion(s.after_motions),
                kind: s.kind,
            })
            .collect();
        Timeline {
            items,
            stops,
            start_at: program
                .motions
                .first()
                .map_or(Zr::new(0.0, 0.0), |m| m.from),
            operator_s,
            total_s,
        }
    }

    /// Length of the run, s: [`crate::CycleTimeReport::total_s`] less the operator time
    /// ([`Timeline::operator_s`]).
    #[must_use]
    pub fn total_s(&self) -> f64 {
        self.total_s
    }

    /// Index of the item running at `t` (the last one whose start is ≤ `t`).
    #[must_use]
    pub fn item_at(&self, t: f64) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let k = self.items.partition_point(|it| it.start_s <= t);
        Some(k.saturating_sub(1))
    }

    /// When program line `line` starts, s (its first item), if it moves or waits.
    #[must_use]
    pub fn line_start_s(&self, line: usize) -> Option<f64> {
        self.items
            .iter()
            .find(|it| it.line == line)
            .map(|it| it.start_s)
    }

    /// When motion `motion` (index into [`NcProgram::motions`]) starts, s.
    #[must_use]
    pub fn motion_start_s(&self, motion: usize) -> f64 {
        self.items
            .iter()
            .find(|it| it.motion >= motion)
            .map_or(self.total_s, |it| it.start_s)
    }

    /// The state of the run at time `t` (clamped to the run).
    #[must_use]
    pub fn pose_at(&self, t: f64) -> PlaybackPose {
        let t = t.clamp(0.0, self.total_s);
        let Some(k) = self.item_at(t) else {
            return PlaybackPose {
                t_s: t,
                tool_at: self.start_at,
                tool: None,
                line: 0,
                item: None,
                motion: None,
                rpm: 0.0,
                spindle_revs: 0.0,
                speed_mm_s: 0.0,
                cutting: false,
                waiting: None,
            };
        };
        let it = &self.items[k];
        let tau = (t - it.start_s).clamp(0.0, it.duration_s);
        let u_time = if it.duration_s > 0.0 {
            tau / it.duration_s
        } else {
            1.0
        };
        let rpm = it.rpm.0 + (it.rpm.1 - it.rpm.0) * u_time;
        let spindle_revs = it.revs_before + tau * 0.5 * (it.rpm.0 + rpm) / 60.0;
        let (tool_at, speed, cutting, waiting) = match it.kind {
            ItemKind::Move {
                path,
                distance_mm,
                rapid,
                profile,
            } => {
                let (s, v) = travel(profile, distance_mm, it.duration_s, tau);
                let u = if distance_mm > 0.0 {
                    s / distance_mm
                } else {
                    1.0
                };
                (path.point_at(u), v, !rapid, None)
            }
            ItemKind::Wait { kind, at } => (at, 0.0, false, Some(kind)),
        };
        PlaybackPose {
            t_s: t,
            tool_at,
            tool: it.tool,
            line: it.line,
            item: Some(k),
            motion: Some(it.motion),
            rpm,
            spindle_revs,
            speed_mm_s: speed,
            cutting,
            waiting,
        }
    }
}

/// One tool of the run as the material simulation sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolShape {
    /// Tool number.
    pub number: u32,
    /// Insert outline about the plan's reference point.
    pub outline: Vec<Zr>,
    /// Programmed point → plan reference point (LinuxCNC tool orientation and nose
    /// radius, as the readback moves it).
    pub offset: Zr,
}

/// The bar as the run leaves it at any time: the tool outlines swept along the timeline's
/// feed moves (rapids do not cut), as the readback simulation sweeps them
/// ([`crate::check`]). States are kept at item checkpoints, so playing forward costs one
/// short sweep per frame and a seek costs at most [`MaterialRun::EVERY`] items.
#[derive(Debug, Clone)]
pub struct MaterialRun {
    stock: MultiPolygon<f64>,
    tools: Vec<ToolShape>,
    /// `(items done, material)`, sorted by items done; the first is the stock.
    checkpoints: Vec<(usize, MultiPolygon<f64>)>,
    /// The last state reached (often past the last checkpoint).
    cursor: (usize, MultiPolygon<f64>),
}

impl MaterialRun {
    /// Items between checkpoints.
    pub const EVERY: usize = 24;

    /// A run on `stock` with `tools`.
    #[must_use]
    pub fn new(stock: MultiPolygon<f64>, tools: Vec<ToolShape>) -> Self {
        Self {
            checkpoints: vec![(0, stock.clone())],
            cursor: (0, stock.clone()),
            stock,
            tools,
        }
    }

    /// The tools of `plan` (outline of the first operation with each number), moved to
    /// the programmed point with the posted tool table `table`.
    #[must_use]
    pub fn from_plan(plan: &Plan, table: &[ToolTableEntry]) -> Self {
        let mut tools = Vec::new();
        for e in table {
            let Some(shape) = plan.tool_shape(e.number) else {
                continue;
            };
            let offset = reference(e).map_or(Zr::new(0.0, 0.0), |f| f(Zr::new(0.0, 0.0)));
            tools.push(ToolShape {
                number: e.number,
                outline: shape.outline,
                offset,
            });
        }
        Self::new(plan.workpiece.stock(), tools)
    }

    /// The tools.
    #[must_use]
    pub fn tools(&self) -> &[ToolShape] {
        &self.tools
    }

    /// The raw bar.
    #[must_use]
    pub fn stock(&self) -> &MultiPolygon<f64> {
        &self.stock
    }

    /// The tool's plan reference point for programmed point `p`.
    #[must_use]
    pub fn reference_point(&self, tool: Option<u32>, p: Zr) -> Zr {
        tool.and_then(|n| self.tools.iter().find(|t| t.number == n))
            .map_or(p, |t| p + t.offset)
    }

    /// The material at time `t` of `timeline`.
    pub fn at(&mut self, timeline: &Timeline, t: f64) -> MultiPolygon<f64> {
        let Some(k) = timeline.item_at(t.clamp(0.0, timeline.total_s())) else {
            return self.stock.clone();
        };
        // whole items 0..k, then item k up to t
        let base = if self.cursor.0 <= k {
            self.cursor.clone()
        } else {
            let i = self.checkpoints.partition_point(|c| c.0 <= k) - 1;
            self.checkpoints[i].clone()
        };
        let mut state = base;
        while state.0 < k {
            let next = ((state.0 / Self::EVERY + 1) * Self::EVERY).min(k);
            state.1 = self.sweep(&state.1, timeline, state.0..next, None);
            state.0 = next;
            if next % Self::EVERY == 0 && self.checkpoints.last().is_some_and(|c| c.0 < next) {
                self.checkpoints.push(state.clone());
            }
        }
        self.cursor = state.clone();
        let it = &timeline.items[k];
        let u = if it.duration_s > 0.0 {
            ((t - it.start_s) / it.duration_s).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if u <= 0.0 {
            return state.1;
        }
        let pose = timeline.pose_at(t);
        self.sweep(&state.1, timeline, k..k + 1, Some(pose.tool_at))
    }

    /// `material` with items `range` swept; the last one only up to `end` when given.
    fn sweep(
        &self,
        material: &MultiPolygon<f64>,
        timeline: &Timeline,
        range: std::ops::Range<usize>,
        end: Option<Zr>,
    ) -> MultiPolygon<f64> {
        let mut cuts: Vec<(Vec<Zr>, Toolpath)> = Vec::new();
        let last = range.end.saturating_sub(1);
        for k in range {
            let it = &timeline.items[k];
            let ItemKind::Move { path, rapid, .. } = it.kind else {
                continue;
            };
            let Some(shape) = it
                .tool
                .and_then(|n| self.tools.iter().find(|t| t.number == n))
            else {
                continue;
            };
            let off = shape.offset;
            let from = path.from() + off;
            let joined = cuts
                .last()
                .is_some_and(|(o, p)| *o == shape.outline && p.end().distance(from) < 1e-9);
            if !joined {
                cuts.push((shape.outline.clone(), Toolpath::new(from)));
            }
            let tp = &mut cuts.last_mut().expect("pushed above").1;
            let partial = if k == last { end } else { None };
            let mut points: Vec<Zr> = match (path, partial) {
                (SegmentPath::Line { to, .. }, None) => vec![to],
                (SegmentPath::Line { .. }, Some(e)) => vec![e],
                (
                    SegmentPath::Arc {
                        from: a,
                        to: b,
                        centre,
                        clockwise,
                        ..
                    },
                    None,
                ) => arc_points(a, b, centre, clockwise),
                (SegmentPath::Arc { sweep, .. }, Some(e)) => {
                    // chords of at most 2° up to the tool
                    let s = timeline_fraction(&path, e);
                    let n = ((sweep * s).to_degrees() / 2.0).ceil().max(1.0) as usize;
                    (1..=n)
                        .map(|i| path.point_at(s * i as f64 / n as f64))
                        .collect()
                }
            };
            for q in points.drain(..) {
                if rapid {
                    tp.rapid(q + off);
                } else {
                    tp.feed(q + off, 0.0);
                }
            }
        }
        if cuts.is_empty() {
            return material.clone();
        }
        remove(material, &cuts)
    }
}

/// The fraction of an arc's sweep at which point `p` (on the arc) lies.
fn timeline_fraction(path: &SegmentPath, p: Zr) -> f64 {
    match *path {
        SegmentPath::Line { .. } => 1.0,
        SegmentPath::Arc {
            from,
            centre,
            clockwise,
            sweep,
            ..
        } => {
            let a0 = (from.r - centre.r).atan2(from.z - centre.z);
            let a = (p.r - centre.r).atan2(p.z - centre.z);
            let d = if clockwise { a0 - a } else { a - a0 };
            if sweep <= 0.0 {
                1.0
            } else {
                (d.rem_euclid(std::f64::consts::TAU) / sweep).clamp(0.0, 1.0)
            }
        }
    }
}

impl Timeline {
    /// A recorded LinuxCNC run as a timeline, in the part frame of work zero `g54`
    /// (machine `Z`, `X` as a radius; tool offsets zero, as IntuiCAM's tool tables have
    /// them): the trace's samples joined into straight items while they stay within
    /// 1 µm of the chord, on one line, tool and motion type, at a steady speed (±5 %),
    /// for at most 0.25 s. The labels are aligned first ([`MachineTrace::label_lead`]); the
    /// samples before the first programmed line are left out.
    /// The spindle's revolutions and speed are the run's own.
    #[must_use]
    pub fn from_trace(trace: &MachineTrace, g54: Zr) -> Timeline {
        let trace = trace.with_labels_aligned(trace.label_lead());
        // the run starts at its first programmed line: before it the machine stands at
        // its home, which a real work offset puts inside the bar (C2, SOURCE.md)
        let begin = trace
            .samples
            .iter()
            .position(|q| q.line > 0)
            .unwrap_or(trace.samples.len());
        let s = &trace.samples[begin..];
        let mut items: Vec<Item> = Vec::new();
        let Some(first) = s.first() else {
            return Timeline::default();
        };
        let t0 = first.t_s;
        let rev0 = first.spindle_revs;
        let at = |q: &TraceSample| Zr::new(q.z_mm - g54.z, q.x_mm - g54.r);
        let mut start = 0usize;
        while start + 1 < s.len() {
            let a = &s[start];
            let pa = at(a);
            let mut end = start + 1;
            // extend while the samples stay on the chord and the labels hold
            while end + 1 < s.len() {
                let b = &s[end + 1];
                if b.line != a.line
                    || b.tool != a.tool
                    || b.motion_type != a.motion_type
                    || b.t_s - a.t_s > 0.25
                {
                    break;
                }
                let v0 = s[start + 1].vel_mm_s.abs();
                if (b.vel_mm_s.abs() - v0).abs() > 0.05 * v0.max(0.5) {
                    break;
                }
                let pb = at(b);
                let ok = s[start + 1..=end + 1].iter().all(|q| {
                    let p = at(q);
                    let d = pb - pa;
                    let len = d.length();
                    if len < 1e-12 {
                        p.distance(pa) < 1e-3
                    } else {
                        ((p.z - pa.z) * d.r - (p.r - pa.r) * d.z).abs() / len < 1e-3
                    }
                });
                if !ok {
                    break;
                }
                end += 1;
            }
            let b = &s[end];
            let (pa, pb) = (at(a), at(b));
            let duration = b.t_s - a.t_s;
            let still = pa.distance(pb) < 1e-6;
            let kind = if still {
                ItemKind::Wait {
                    kind: WaitKind::Standstill,
                    at: pa,
                }
            } else {
                ItemKind::Move {
                    path: SegmentPath::Line { from: pa, to: pb },
                    distance_mm: pa.distance(pb),
                    // only feeds (2) and arcs (3) cut; traverses, tool changes and the
                    // move to the first line (motion type 0) do not
                    rapid: !matches!(a.motion_type, 2 | 3),
                    profile: Profile::Uniform,
                }
            };
            let line = usize::try_from(b.line.max(a.line)).unwrap_or(0);
            items.push(Item {
                motion: items.len(),
                line,
                tool: u32::try_from(a.tool).ok().filter(|n| *n > 0),
                start_s: a.t_s - t0,
                duration_s: duration,
                rpm: (a.spindle_rpm.abs(), b.spindle_rpm.abs()),
                revs_before: a.spindle_revs - rev0,
                kind,
            });
            start = end;
        }
        let total_s = s.last().map_or(0.0, |q| q.t_s - t0);
        Timeline {
            items,
            stops: Vec::new(),
            start_at: at(first),
            operator_s: 0.0,
            total_s,
        }
    }
}

/// What a located finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocatedKind {
    /// A cutting move removes part of the finished part.
    Gouge,
    /// A rapid move runs through material.
    RapidThroughMaterial,
    /// A holder runs through material.
    HolderThroughMaterial,
    /// A tool or its holder runs into the chuck.
    IntoChuck,
}

impl LocatedKind {
    const ALL: [Self; 4] = [
        Self::Gouge,
        Self::RapidThroughMaterial,
        Self::HolderThroughMaterial,
        Self::IntoChuck,
    ];

    /// How deep `v` found this, mm, if it is deeper than the readback accepts: a cut, a
    /// rapid or a holder within the post's `deviation` is a quality matter there.
    fn found_in(self, v: &Verification, deviation: f64) -> Option<f64> {
        let (area, least_area, depth) = match self {
            Self::Gouge => (v.gouge_area, 1e-4, v.gouge_depth),
            Self::RapidThroughMaterial => (v.rapid_collision_area, 1e-6, v.rapid_collision_depth),
            Self::HolderThroughMaterial => {
                (v.holder_collision_area, 1e-6, v.holder_collision_depth)
            }
            Self::IntoChuck => (v.fixture_collision_area, 1e-6, v.fixture_collision_depth),
        };
        let accepted = match self {
            Self::IntoChuck => COLLISION_DEPTH,
            _ => COLLISION_DEPTH + deviation,
        };
        (area > least_area && depth > accepted).then_some(depth)
    }

    /// Whether [`Timeline::locate`] has anything to find in a program whose simulation
    /// gave `v` ([`crate::CheckReport::verification`]): it simulates the whole program
    /// again to know. `deviation` as for [`crate::check()`].
    #[must_use]
    pub fn any_in(v: &Verification, deviation: f64) -> bool {
        Self::ALL.iter().any(|k| k.found_in(v, deviation).is_some())
    }

    /// A short description.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            LocatedKind::Gouge => "cuts into the part",
            LocatedKind::RapidThroughMaterial => "rapid move through material",
            LocatedKind::HolderThroughMaterial => "tool holder through material",
            LocatedKind::IntoChuck => "tool or holder into the chuck",
        }
    }
}

/// Where in the run a critical finding of the readback simulation first happens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Located {
    /// What.
    pub kind: LocatedKind,
    /// The item it happens in.
    pub item: usize,
    /// Its program line.
    pub line: usize,
    /// When the item starts, s.
    pub t_s: f64,
    /// How deep, mm, over the whole run.
    pub depth_mm: f64,
}

impl Timeline {
    /// The plan's cuts for items `0..n` (programmed points moved to the reference point
    /// with `table`, outlines and holders from the first operation of each tool), as the
    /// readback simulation builds them from the program.
    fn cuts_until(&self, plan: &Plan, table: &[ToolTableEntry], n: usize) -> Vec<Cut> {
        let mut cuts: Vec<(u32, Cut)> = Vec::new();
        for it in &self.items[..n.min(self.items.len())] {
            let ItemKind::Move { path, rapid, .. } = it.kind else {
                continue;
            };
            let Some(tool) = it.tool else { continue };
            let Some(shape) = plan.tool_shape(tool) else {
                continue;
            };
            let off = table
                .iter()
                .find(|e| e.number == tool)
                .and_then(reference)
                .map_or(Zr::new(0.0, 0.0), |f| f(Zr::new(0.0, 0.0)));
            let from = path.from() + off;
            if !cuts
                .last()
                .is_some_and(|(t, c)| *t == tool && c.path.end().distance(from) < 1e-9)
            {
                let centre_drilled = cuts.iter().any(|(t, _)| plan.drills_centre(*t));
                cuts.push((
                    tool,
                    Cut {
                        outline: shape.outline,
                        holder: shape.holder,
                        bar: shape.bar,
                        path: Toolpath::new(from),
                        centre: plan.centre_for_tool(tool, centre_drilled),
                    },
                ));
            }
            let tp = &mut cuts.last_mut().expect("pushed above").1.path;
            let points = match path {
                SegmentPath::Line { to, .. } => vec![to],
                SegmentPath::Arc {
                    from: a,
                    to: b,
                    centre,
                    clockwise,
                    ..
                } => arc_points(a, b, centre, clockwise),
            };
            for q in points {
                if rapid {
                    tp.rapid(q + off);
                } else {
                    tp.feed(q + off, 0.0);
                }
            }
        }
        cuts.into_iter().map(|(_, c)| c).collect()
    }

    /// Where the critical findings of the readback simulation ([`crate::check`]: a gouge,
    /// a rapid or a holder through material, a tool in the chuck) first happen: the same
    /// simulation run on the program cut short after `k` items, `k` found by bisection
    /// (each measure only grows with `k`). The thresholds are the readback's, with the
    /// post's `deviation` as for [`crate::check()`].
    #[must_use]
    pub fn locate(&self, plan: &Plan, table: &[ToolTableEntry], deviation: f64) -> Vec<Located> {
        let n = self.items.len();
        let run = |k: usize| plan.simulate_material(&self.cuts_until(plan, table, k)).0;
        let whole = run(n);
        let mut out = Vec::new();
        for kind in LocatedKind::ALL {
            let Some(depth_mm) = kind.found_in(&whole, deviation) else {
                continue;
            };
            // smallest k with the finding: it happens in item k − 1
            let (mut lo, mut hi) = (0, n);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if kind.found_in(&run(mid), deviation).is_some() {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let it = &self.items[hi - 1];
            out.push(Located {
                kind,
                item: hi - 1,
                line: it.line,
                t_s: it.start_s,
                depth_mm,
            });
        }
        out
    }
}

/// The operations of a posted IntuiCAM program: `(line, operation index)` of each
/// `(OPn ...)` comment the post writes before operation `n` (1-based in the comment).
/// Empty when the program was posted without comments.
#[must_use]
pub fn operation_starts(text: &str) -> Vec<(usize, usize)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let rest = l.trim_start().strip_prefix("(OP")?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let n: usize = digits.parse().ok()?;
            rest[digits.len()..]
                .starts_with(' ')
                .then_some((i + 1, n.checked_sub(1)?))
        })
        .collect()
}

/// The profile that times a segment of length `d` in `time` with peak speed `v`: the
/// acceleration of a rest-to-rest trapezoid, if one fits; otherwise uniform speed.
fn profile(d: f64, time: f64, v: f64) -> Profile {
    if d <= 0.0 || time <= 0.0 || v <= 0.0 {
        return Profile::Uniform;
    }
    // trapezoid: T = d/v + v/a  →  a = v / (T − d/v); needs v·T ∈ (d, 2d]
    let cruise = time - d / v;
    if cruise > 1e-12 && v * time <= 2.0 * d * (1.0 + 1e-9) {
        let accel = v / cruise;
        if accel.is_finite() && accel > 0.0 {
            return Profile::Trapezoid { v_peak: v, accel };
        }
    }
    Profile::Uniform
}

/// Distance covered and speed at time `tau` into a segment of length `d` and duration `time`.
fn travel(p: Profile, d: f64, time: f64, tau: f64) -> (f64, f64) {
    if time <= 0.0 {
        return (d, 0.0);
    }
    match p {
        Profile::Uniform => (d * tau / time, d / time),
        Profile::Trapezoid { v_peak, accel } => {
            let t_a = (v_peak / accel).min(0.5 * time);
            let v = accel * t_a;
            if tau <= t_a {
                (0.5 * accel * tau * tau, accel * tau)
            } else if tau >= time - t_a {
                let rest = time - tau;
                (d - 0.5 * accel * rest * rest, accel * rest)
            } else {
                (0.5 * accel * t_a * t_a + v * (tau - t_a), v)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::{read, Dialect};
    use crate::timing::estimate_cycle_time;
    use intuicam_tooling::MachineDynamics;

    // Regression (#662), no outside reference: what the readback accepts as the post's
    // tolerance (a quality finding) is no problem on the time bar either; into the chuck
    // nothing is accepted.
    #[test]
    fn a_cut_within_the_post_tolerance_is_no_problem() {
        let v = |depth: f64| Verification {
            gouge_area: 0.0095,
            gouge_depth: depth,
            ..Verification::default()
        };
        assert!(LocatedKind::any_in(&v(0.0016), 0.0));
        assert!(!LocatedKind::any_in(&v(0.0016), 0.0035));
        assert!(LocatedKind::any_in(&v(0.0050), 0.0035));
        let chuck = Verification {
            fixture_collision_area: 0.0095,
            fixture_collision_depth: 0.0016,
            ..Verification::default()
        };
        assert!(LocatedKind::any_in(&chuck, 0.0035));
    }

    fn machine() -> MachineProfile {
        let mut m = MachineProfile::bench_linuxcnc();
        m.tool_change_time = 2.0;
        m.dynamics = Some(MachineDynamics {
            x_max_vel_mm_s: 50.0,
            z_max_vel_mm_s: 50.0,
            traj_max_vel_mm_s: 50.0,
            x_max_accel_mm_s2: 500.0,
            z_max_accel_mm_s2: 500.0,
            traj_max_accel_mm_s2: Some(500.0),
            spindle_accel_rpm_s: Some(2000.0),
        });
        m
    }

    const HEAD: &str = "G7 G18 G21 G40 G80 G90 G94\nT1 M06 G43\n";

    // Reference: rest-to-rest kinematics, v = 50 mm/s, a = 500 mm/s², d = 100 mm:
    // t_a = 0.1 s, d_a = 2.5 mm, T = d/v + v/a = 2.1 s. At τ = 0.05 s: s = a·τ²/2 =
    // 0.625 mm; at τ = 1.05 s (cruise): s = 2.5 + 50·0.95 = 50 mm (the middle, by
    // symmetry); at τ = 2.05 s: s = 100 − 0.625.
    #[test]
    fn trapezoid_rapid_closed_form() {
        let prog = read(
            &format!("{HEAD}G0 X0 Z0\nG0 X0 Z-100\nM2\n"),
            Dialect::LinuxCnc,
        )
        .unwrap();
        let mut m = machine();
        m.tool_change_time = 0.0;
        let tl = Timeline::from_program(&prog, &m);
        let est = estimate_cycle_time(&prog, &m);
        assert!((tl.total_s() - est.total_s).abs() < 1e-12);
        assert!((tl.total_s() - 2.1).abs() < 1e-9, "{}", tl.total_s());
        for (tau, s, v) in [
            (0.05, 0.625, 25.0),
            (1.05, 50.0, 50.0),
            (2.05, 100.0 - 0.625, 25.0),
        ] {
            let p = tl.pose_at(tau);
            assert!((p.tool_at.z + s).abs() < 1e-9, "τ {tau}: z {}", p.tool_at.z);
            assert!(
                (p.speed_mm_s - v).abs() < 1e-9,
                "τ {tau}: v {}",
                p.speed_mm_s
            );
            assert!(!p.cutting);
        }
        assert_eq!(tl.pose_at(10.0).tool_at, Zr::new(-100.0, 0.0));
    }

    // Reference: IntuiLATHE `mechanics/turret/README.md`: 7.0 s to the next station, 9.9 s
    // seven stations on, always the same way round. T1 stands in station 1, T2 in 2.
    #[test]
    fn a_tool_change_takes_the_time_of_its_stations() {
        use intuicam_tooling::StationAssignment;
        let prog = read(
            "G7 G18 G21 G40 G80 G90 G94\nT1 M06 G43\nG0 X10 Z5\nT2 M06 G43\nG0 X20 Z5\nT1 M06 G43\nG0 X10 Z5\nM2\n",
            Dialect::LinuxCnc,
        )
        .unwrap();
        let m = MachineProfile::intui_lathe();
        let at = |tool| StationAssignment { tool, pocket: tool };
        let map = ToolStationMap {
            assignments: vec![at(1), at(2)],
        };
        let changes: Vec<f64> = Timeline::from_program_at(&prog, &m, &map)
            .items
            .iter()
            .filter(|i| {
                matches!(
                    i.kind,
                    ItemKind::Wait {
                        kind: WaitKind::ToolChange,
                        ..
                    }
                )
            })
            .map(|i| i.duration_s)
            .collect();
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!((changes[1] - 7.0).abs() < 0.05, "{changes:?}");
        assert!((changes[2] - 9.9).abs() < 0.05, "{changes:?}");
        let est = crate::timing::estimate_cycle_time_at(&prog, &m, &map);
        assert!((est.tool_change_s - changes.iter().sum::<f64>()).abs() < 1e-9);
    }

    // Reference: triangular rest-to-rest motion, d = 4 mm < v²/a = 5 mm: T = 2·√(d/a) =
    // 0.178885 s, peak at T/2 with s = d/2 and v = √(a·d) = 44.7214 mm/s.
    #[test]
    fn triangular_closed_form() {
        let prog = read(
            &format!("{HEAD}G0 X0 Z0\nG0 X8 Z0\nM2\n"),
            Dialect::LinuxCnc,
        )
        .unwrap();
        let mut m = machine();
        m.tool_change_time = 0.0;
        let tl = Timeline::from_program(&prog, &m);
        let t = 2.0 * (4.0_f64 / 500.0).sqrt();
        assert!((tl.total_s() - t).abs() < 1e-12);
        let p = tl.pose_at(0.5 * t);
        assert!((p.tool_at.r - 2.0).abs() < 1e-9);
        assert!((p.speed_mm_s - 2000.0_f64.sqrt()).abs() < 1e-9);
    }

    // Reference: the timeline is the cycle-time model laid out in time: its total equals
    // `estimate_cycle_time` (tool change 2 s, M3 S2000 ramp 1 s at 2000 rpm/s, G2 arc), and
    // every motion ends exactly at its programmed end point.
    #[test]
    fn total_and_block_ends_match_the_program() {
        let src = format!(
            "{HEAD}G0 X20 Z2\nM3 S2000\nG95 G1 Z-10 F0.1\nG2 X24 Z-12 I0 K-2\nG1 X30\nT2 M06 G43\nG0 X40 Z5\nM2\n"
        );
        let prog = read(&src, Dialect::LinuxCnc).unwrap();
        let m = machine();
        let tl = Timeline::from_program(&prog, &m);
        let est = estimate_cycle_time(&prog, &m);
        assert!(
            (tl.total_s() - est.total_s).abs() < 1e-9,
            "{} vs {}",
            tl.total_s(),
            est.total_s
        );
        assert_eq!(
            tl.items
                .iter()
                .filter(|i| matches!(
                    i.kind,
                    ItemKind::Wait {
                        kind: WaitKind::ToolChange,
                        ..
                    }
                ))
                .count(),
            2
        );
        for (k, mo) in prog.motions.iter().enumerate() {
            let end = tl
                .items
                .iter()
                .rfind(|i| i.motion == k)
                .map(|i| i.end_s())
                .unwrap();
            let p = tl.pose_at(end - 1e-12);
            assert!(
                p.tool_at.distance(mo.to) < 1e-6,
                "motion {k}: {:?} vs {:?}",
                p.tool_at,
                mo.to
            );
        }
        // the arc's middle lies on the arc
        let arc = tl
            .items
            .iter()
            .find(|i| {
                matches!(
                    i.kind,
                    ItemKind::Move {
                        path: SegmentPath::Arc { .. },
                        ..
                    }
                )
            })
            .unwrap();
        let mid = tl.pose_at(arc.start_s + 0.5 * arc.duration_s);
        if let ItemKind::Move {
            path: SegmentPath::Arc { centre, .. },
            ..
        } = arc.kind
        {
            assert!((mid.tool_at.distance(centre) - 2.0).abs() < 1e-9);
        }
        assert!(mid.cutting);
        // spindle: 1 s ramp 0 → 2000 rpm is 1000/60 rev
        let ramp = tl
            .items
            .iter()
            .find(|i| {
                matches!(
                    i.kind,
                    ItemKind::Wait {
                        kind: WaitKind::SpindleAtSpeed,
                        ..
                    }
                )
            })
            .unwrap();
        assert!((ramp.duration_s - 1.0).abs() < 1e-12);
        let after = tl.pose_at(ramp.end_s());
        assert!((after.spindle_revs - ramp.revs_before - 1000.0 / 60.0).abs() < 1e-9);
    }

    // Reference: M0 has no duration in the model; it sits at the start of the next motion.
    #[test]
    fn stops_are_instants() {
        let prog = read(
            &format!("{HEAD}G0 X0 Z0\nG0 X0 Z-10\nM0\nG0 X0 Z0\nM2\n"),
            Dialect::LinuxCnc,
        )
        .unwrap();
        let tl = Timeline::from_program(&prog, &machine());
        assert_eq!(tl.stops.len(), 1);
        let s = tl.stops[0];
        assert_eq!(s.line, 5);
        let k = prog.motions.iter().position(|m| m.line == 6).unwrap();
        assert!((s.t_s - tl.motion_start_s(k)).abs() < 1e-12);
    }
}
