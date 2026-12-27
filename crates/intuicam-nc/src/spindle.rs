//! The spindle's load along a recorded run (issue #479): the cutting power of every feed,
//! from the material standing at that moment, against what the machine's spindle gives.
//!
//! LinuxCNC does not model torque, so a program that asks too much of the motor runs
//! through in simulation. Here the trace says where the tool went, and the program the
//! feed and speed of each line: the sim is often run at many times the programmed feed, so
//! the recorded feed is not the machine's. The cut is Kienzle's force over the edge standing
//! in material ([`intuicam_cam::load`]). Calculated for a sharp tool, not measured.
//! Threading passes are left out: their chip is a V that the outline of the tool does not
//! show.

use intuicam_cam::config::union_all;
use std::collections::HashMap;

use intuicam_cam::grid::GridOps;
use intuicam_cam::load::{Load, STEP};
use intuicam_cam::shape::real_insert;
use intuicam_cam::simulate::sweep;
use intuicam_cam::{Operation, OperationKind, Plan, Severity, Spindle};
use intuicam_geom::lathe::{simplify, Zr};
use intuicam_tooling::{MachineProfile, Material};

use crate::check::{reference, ToolTableEntry};
use crate::closed_loop::{RunFinding, RunFindingKind, SPINDLE_STOPPED_RPM};
use crate::read::{FeedMode, Motion, MotionKind, NcProgram, SpindleSpeed};
use crate::trace::{MachineTrace, TraceSample, TRACE_SIMPLIFY_MM};

/// Torque over the spindle's largest net torque beyond which the motor stalls: a polyphase
/// induction motor must stand 1.6 times its rated torque for 15 s without stalling or an
/// abrupt change of speed (IEC 60034-1, momentary excess torque; quoted, **unverified**
/// against the text). A servo motor gives more for a short time.
pub const STALL: f64 = 1.6;
/// Longest time (s) an overload below [`STALL`] may last, from the same clause.
pub const OVERLOAD_S: f64 = 15.0;
pub use intuicam_cam::load::INERTIA_S;

/// The spindle's load along a run.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpindleLoad {
    /// Largest power over the spindle's net power at that speed among the cuts; 0 without a cut.
    pub worst_ratio: f64,
}

/// A stretch of the run that needs more power than the spindle gives.
#[derive(Clone, Copy)]
struct Overload {
    seconds: f64,
    /// Seconds in a row above [`STALL`] times the largest torque so far, and the longest.
    stall: (f64, f64),
    /// The same for the power at the programmed speed.
    slow: (f64, f64),
    /// Seconds above the largest torque.
    torque_s: f64,
    ratio: f64,
    power_kw: f64,
    net_kw: f64,
    rpm: f64,
    sample: usize,
}

/// What an overload does to the spindle, the worst last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Effect {
    /// It heats the motor.
    Heats,
    /// The spindle falls to the speed at which it has the torque.
    Slows,
    /// No speed gives the torque.
    Stalls,
}

impl Overload {
    /// What it does, or `None` when the spindle carries it.
    fn effect(&self) -> Option<Effect> {
        if self.stall.1 > INERTIA_S {
            Some(Effect::Stalls)
        } else if self.slow.1 > INERTIA_S {
            Some(Effect::Slows)
        } else if self.torque_s > OVERLOAD_S {
            Some(Effect::Heats)
        } else {
            None
        }
    }
}

/// The spindle's net torque at `rpm` over the largest it has at any lower speed. Above its
/// base speed a spindle gives constant power, so its torque rises as a cut slows it down
/// (closed form, M = P/ω). 1 for a machine whose torque curve is not known.
fn torque_reserve(machine: &MachineProfile, rpm: f64) -> f64 {
    machine
        .spindle_envelope
        .map_or(1.0, |e| (e.base_rpm / rpm.max(1e-9)).min(1.0))
}

/// The feed moves of `trace`, a run of `program`, whose cutting power is above the net
/// power of `machine` at their speed: the findings (the heaviest stretch of each tool) and the largest ratio.
///
/// Critical where the motor stalls: the cut needs more than [`STALL`] times the largest
/// torque the spindle has at or below that speed, for longer than [`INERTIA_S`]. A quality
/// finding where it has the torque at a lower speed and slows down, or where an overload
/// lasts longer than [`OVERLOAD_S`]; the others are within what a motor stands.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn spindle_load(
    plan: &Plan,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    program: &NcProgram,
    machine: &MachineProfile,
    material: &Material,
) -> (Vec<RunFinding>, SpindleLoad) {
    let aligned = trace.with_labels_aligned(trace.label_lead());
    let s = &aligned.samples;
    let feeds = |q: &TraceSample| matches!(q.motion_type, 2 | 3);
    let Some(first_line) = program.motions.first().map(|m| m.line) else {
        return (Vec::new(), SpindleLoad::default());
    };
    let line_of = |q: &TraceSample| usize::try_from(q.line).unwrap_or(0);
    let start = s
        .iter()
        .position(|q| line_of(q) > first_line)
        .unwrap_or(s.len());
    let motions: HashMap<usize, &Motion> = program
        .motions
        .iter()
        .filter(|m| feed_of(m).is_some())
        .map(|m| (m.line, m))
        .collect();
    let mut wp = plan.workpiece.stock();
    let mut done: Vec<geo::Polygon<f64>> = Vec::new(); // sweeps not yet taken off `wp`
    let mut load = SpindleLoad::default();
    let mut worst: Vec<(i32, Overload)> = Vec::new();
    let mut run: Option<Overload> = None;
    let mut i = start.max(1);
    while i < s.len() {
        // samples i−1 … j of one tool, line and kind
        let (tool, line) = (s[i].tool, s[i].line);
        let mut j = i;
        while j + 1 < s.len()
            && (s[j + 1].tool, s[j + 1].line, feeds(&s[j + 1])) == (tool, line, feeds(&s[i]))
        {
            j += 1;
        }
        let from = i - 1;
        i = j + 1;
        let op = plan
            .operations
            .iter()
            .find(|o| i64::from(o.tool_number) == i64::from(tool));
        let to_ref = tools
            .iter()
            .find(|t| i64::from(t.number) == i64::from(tool))
            .and_then(reference);
        let (true, Some(op), Some(to_ref)) = (feeds(&s[j]), op, to_ref) else {
            close(&mut run, tool, &mut worst);
            continue;
        };
        let at = |q: &TraceSample| to_ref(Zr::new(q.z_mm - work_zero.z, q.x_mm - work_zero.r));
        let raw: Vec<Zr> = s[from..=j].iter().map(at).collect();
        let edges = edges_of(op);
        let motion = motions.get(&line_of(&s[j])).copied();
        let mut a = 0; // index into `raw`
        for w in simplify(&raw, TRACE_SIMPLIFY_MM).windows(2) {
            let Some(b) = (a + 1..raw.len()).find(|&k| raw[k] == w[1]) else {
                break;
            };
            let (p, q) = (&s[from + a], &s[from + b]);
            let first = from + a;
            a = b;
            let length = w[0].distance(w[1]);
            let swept = sweep(&edges, w[0], w[1]);
            let (Some(motion), Some((mode, word))) = (motion, motion.and_then(feed_of)) else {
                done.push(swept);
                continue;
            };
            // a cut with the spindle at rest is a finding of `check_run`
            let turning = p.spindle_rpm.abs().max(q.spindle_rpm.abs()) >= SPINDLE_STOPPED_RPM;
            let spindle = speed_of(motion, machine);
            let rpm_at = |r: f64| spindle.rpm_at(r);
            let rpm = rpm_at(w[0].r.midpoint(w[1].r));
            let feed = match mode {
                FeedMode::PerRevolution => word,
                FeedMode::PerMinute => word / rpm.max(1e-9),
            };
            if op.kind == OperationKind::Threading
                || length < 1e-6
                || feed < 1e-9
                || rpm < SPINDLE_STOPPED_RPM
                || !turning
            {
                done.push(swept);
                continue;
            }
            let cut = Load {
                edges: &edges,
                material,
                machine,
                spindle,
                lips: if matches!(
                    op.kind,
                    OperationKind::Drilling | OperationKind::CentreDrilling
                ) {
                    2.0
                } else {
                    1.0
                },
                held: &|_, _| true,
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = (length / STEP).ceil().max(1.0) as usize;
            // speed and net power half-way along each step
            #[allow(clippy::cast_precision_loss)]
            let steps: Vec<(f64, f64)> = (0..n)
                .map(|k| {
                    let r = w[0].lerp(w[1], (k as f64 + 0.5) / n as f64).r;
                    let rpm = rpm_at(r);
                    (rpm, machine.available_power_kw(rpm))
                })
                .collect();
            let mut powers = cut.powers_kw(w[0], w[1], feed, n, &wp);
            // material already cut only adds load: it is taken off where that matters
            let known = load.worst_ratio.min(1.0);
            let matters = |powers: &[f64]| {
                let mut at = powers.windows(2).zip(&steps);
                at.any(|(p, s)| p[0].min(p[1]) > known * s.1)
            };
            if matters(&powers) && !done.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut done)));
                powers = cut.powers_kw(w[0], w[1], feed, n, &wp);
            }
            done.push(swept);
            #[allow(clippy::cast_precision_loss)]
            let step = length / n as f64;
            for (k, (pair, &(rpm, net))) in powers.windows(2).zip(&steps).enumerate() {
                let step_s = step / (feed * rpm / 60.0);
                let power = pair[0].min(pair[1]);
                let ratio = if net > 0.0 { power / net } else { 0.0 };
                load.worst_ratio = load.worst_ratio.max(ratio);
                if ratio <= 1.0 {
                    close(&mut run, tool, &mut worst);
                    continue;
                }
                let o = run.get_or_insert(Overload {
                    seconds: 0.0,
                    stall: (0.0, 0.0),
                    slow: (0.0, 0.0),
                    torque_s: 0.0,
                    ratio: 0.0,
                    power_kw: 0.0,
                    net_kw: 0.0,
                    rpm: 0.0,
                    sample: first,
                });
                o.seconds += step_s;
                let torque = ratio * torque_reserve(machine, rpm);
                if torque > 1.0 {
                    o.torque_s += step_s;
                }
                for (row, over) in [(&mut o.stall, torque), (&mut o.slow, ratio)] {
                    row.0 = if over > STALL { row.0 + step_s } else { 0.0 };
                    row.1 = row.1.max(row.0);
                }
                if ratio > o.ratio {
                    (o.ratio, o.power_kw, o.net_kw, o.rpm) = (ratio, power, net, rpm);
                    o.sample = first + (a - (first - from)) * k / n;
                }
            }
        }
    }
    close(&mut run, s.last().map_or(0, |q| q.tool), &mut worst);
    let findings = worst
        .into_iter()
        .map(|(tool, o)| {
            let q = &s[o.sample];
            let effect = o.effect();
            RunFinding {
                kind: RunFindingKind::SpindleLoad,
                severity: if effect == Some(Effect::Stalls) {
                    Severity::Critical
                } else {
                    Severity::Quality
                },
                sample: o.sample,
                t_s: q.t_s,
                line: q.line,
                x_mm: q.x_mm,
                z_mm: q.z_mm,
                a: format!("T{tool}"),
                b: "spindle".into(),
                value_mm: 0.0,
                point_a: None,
                point_b: None,
                message: format!(
                    "the cut needs {:.2} kW at {:.0} rpm, {:.1} times the {:.2} kW the spindle \
                     gives there, over {:.1} s: {}",
                    o.power_kw,
                    o.rpm,
                    o.ratio,
                    o.net_kw,
                    o.seconds,
                    match effect {
                        Some(Effect::Stalls) => "it stalls; take less depth or feed",
                        Some(Effect::Slows) =>
                            "it slows down; take less depth, feed or cutting speed",
                        _ => "too long for the motor; take less depth or feed",
                    }
                ),
            }
        })
        .collect();
    (findings, load)
}

/// The feed of a cutting motion (not of a rapid or a thread) and how it is read.
fn feed_of(m: &Motion) -> Option<(FeedMode, f64)> {
    match m.kind {
        MotionKind::Linear { feed } | MotionKind::Arc { feed, .. } => Some((m.feed_mode, feed)),
        _ => None,
    }
}

/// The spindle speed a motion runs at, within what `machine` turns.
fn speed_of(m: &Motion, machine: &MachineProfile) -> Spindle {
    match m.spindle.speed.filter(|_| m.spindle.running) {
        Some(SpindleSpeed::Rpm(rpm)) => Spindle::Fixed {
            rpm: rpm.min(machine.max_rpm),
        },
        Some(SpindleSpeed::Css { vc, max_rpm }) => Spindle::ConstantSurfaceSpeed {
            vc,
            max_rpm: max_rpm.unwrap_or(f64::INFINITY).min(machine.max_rpm),
        },
        None => Spindle::Fixed { rpm: 0.0 },
    }
}

/// The cutting edges of `op`'s tool at their real angles.
fn edges_of(op: &Operation) -> Vec<Zr> {
    use OperationKind as K;
    match op.kind {
        K::Drilling
        | K::CentreDrilling
        | K::Grooving
        | K::FaceGrooving
        | K::PartingOff
        | K::Threading => op.outline.clone(),
        _ => real_insert(&op.outline, op.nose_radius),
    }
}

/// Ends the overload `run` and keeps it as `tool`'s worst when it is one to report.
fn close(run: &mut Option<Overload>, tool: i32, worst: &mut Vec<(i32, Overload)>) {
    let Some(o) = run.take() else { return };
    if o.effect().is_none() {
        return;
    }
    match worst.iter_mut().find(|w| w.0 == tool) {
        Some(w) if (w.1.effect(), w.1.ratio) < (o.effect(), o.ratio) => w.1 = o,
        Some(_) => {}
        None => worst.push((tool, o)),
    }
}
