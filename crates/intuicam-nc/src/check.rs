//! Checks a posted program against the plan it was written from.
//!
//! The program is read back with [`crate::read`], its motions are turned from the
//! programmed point into each tool's reference point with the tool table the control
//! will hold, and simulated on the plan's bar exactly as the plan's own toolpaths were
//! ([`Plan::simulate`]). What the simulation finds, and what the program does that the
//! plan never asked for (cutting with the spindle stopped, a faster spindle or feed, a
//! different thread lead), is reported as findings; the critical ones block release.
//!
//! References: LinuxCNC's lathe tool orientations (tool table `Q`): the imaginary tip of
//! orientation 2 is at `(−rε, −rε)` from the nose centre in `(z, r)`, of orientation 3
//! at `(−rε, +rε)`; 0 and 9 program the reference point itself (LinuxCNC user manual,
//! "Lathe Tool Orientation"). `G76` is expanded with [`ThreadCycle::path`], whose passes
//! are compared move for move with LinuxCNC's own `G76` in
//! `intuicam-cam/tests/threading.rs`.

use geo::{Area, BooleanOps};
use intuicam_cam::plan::{simulation_findings, COLLISION_DEPTH};
use intuicam_cam::simulate::{depth_into, Cut, Verification};
use intuicam_cam::{Finding, OperationKind, Plan, ThreadCycle, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MachineProfile, Travel};
use serde::{Deserialize, Serialize};

use crate::read::{read, Dialect, FeedMode, Motion, MotionKind, NcProgram, SpindleSpeed};

/// A tool as the control's tool table holds it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolTableEntry {
    /// Tool number.
    pub number: u32,
    /// Nose radius (mm).
    pub nose_radius: f64,
    /// LinuxCNC lathe tool orientation.
    pub orientation: u8,
}

/// What the check found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckReport {
    /// Findings; the critical ones block release.
    pub findings: Vec<Finding>,
    /// The simulation of the program read back, when it could be read.
    pub verification: Option<Verification>,
    /// Motions read.
    pub motions: usize,
    /// The material standing after the program read back, in the plan's `(z, r)` section
    /// (what [`Plan::simulate_material`] leaves); compared with the material the LinuxCNC
    /// trace leaves in [`crate::trace::simulate_trace`].
    #[serde(skip)]
    pub material: Option<geo::MultiPolygon<f64>>,
}

/// Largest sag (mm) of the chords an arc is simulated with: far below the 1 µm the
/// words are written to.
const ARC_SAG: f64 = 1e-4;

/// Relative slack on feeds and speeds compared with the plan: the words carry 4
/// decimals (feeds) and whole numbers (speeds).
const RATE_SLACK: f64 = 1e-3;

/// Checks `text`, posted from `plan` for `machine`, with the tool table `tools`.
#[must_use]
#[allow(clippy::too_many_lines)] // one pass over the motions, then the simulation
pub fn check(
    plan: &Plan,
    text: &str,
    dialect: Dialect,
    machine: &MachineProfile,
    tools: &[ToolTableEntry],
    deviation: f64,
) -> CheckReport {
    let program = match read(text, dialect) {
        Ok(p) => p,
        Err(e) => {
            return CheckReport {
                findings: vec![Finding::critical(format!(
                    "the posted program does not read back: {e}"
                ))],
                verification: None,
                motions: 0,
                material: None,
            }
        }
    };
    let mut findings: Vec<Finding> = Vec::new();
    let mut say = |f: Finding| {
        // one finding per kind of problem: the first line it happens on
        let head = f.message.split(" (line").next().unwrap_or("").to_string();
        if !findings
            .iter()
            .any(|g| g.message.split(" (line").next() == Some(head.as_str()))
        {
            findings.push(f);
        }
    };

    // the plan's tools, their outlines and what they were planned to do
    struct Planned<'a> {
        outline: &'a [Zr],
        holder: &'a [Vec<Zr>],
        max_feed: f64,
        leads: Vec<f64>,
        nose: f64,
    }
    let planned = |n: u32| -> Option<Planned<'_>> {
        let ops: Vec<_> = plan
            .operations
            .iter()
            .filter(|o| o.tool_number == n)
            .collect();
        let first = ops.first()?;
        let max_feed = ops
            .iter()
            .flat_map(|o| o.path.moves.iter().filter_map(|m| m.kind.per_rev()))
            .filter(|_| true)
            .fold(0.0, f64::max);
        let leads = ops
            .iter()
            .filter(|o| o.kind == OperationKind::Threading)
            .filter_map(|o| o.thread.map(|c| c.pitch))
            .collect();
        Some(Planned {
            outline: &first.outline,
            holder: &first.holder,
            max_feed,
            leads,
            nose: first.nose_radius,
        })
    };

    for &(line, n) in &program.selected_tools {
        if !tools.iter().any(|t| t.number == n) {
            say(Finding::critical(format!(
                "tool {n} is not in the tool table (line {line})"
            )));
        }
    }
    let mut cuts: Vec<Cut> = Vec::new();
    let mut current: Option<(u32, Toolpath)> = None;
    let mut centre_drilled = false;
    let mut flush = |current: &mut Option<(u32, Toolpath)>, cuts: &mut Vec<_>| {
        if let Some((n, path)) = current.take() {
            if let Some(p) = planned(n) {
                if !path.moves.is_empty() {
                    let centre = plan.centre_for_tool(n, centre_drilled);
                    centre_drilled |= plan.drills_centre(n);
                    cuts.push(Cut {
                        outline: p.outline.to_vec(),
                        holder: p.holder.to_vec(),
                        path,
                        centre,
                    });
                }
            }
        }
    };
    for m in &program.motions {
        let at = |what: &str| format!("{what} (line {})", m.line);
        let Some(n) = m.tool else {
            say(Finding::critical(at("a move before any tool is in place")));
            continue;
        };
        let Some(entry) = tools.iter().find(|t| t.number == n) else {
            say(Finding::critical(at(&format!(
                "tool {n} is not in the tool table"
            ))));
            continue;
        };
        let Some(p) = planned(n) else {
            say(Finding::critical(at(&format!(
                "tool {n} moves, but the plan has no operation for it"
            ))));
            continue;
        };
        let cuts_material = !matches!(m.kind, MotionKind::Rapid);
        spindle_findings(m, machine, cuts_material, &mut say);
        match m.kind {
            MotionKind::Linear { feed } | MotionKind::Arc { feed, .. } => {
                if m.feed_mode != FeedMode::PerRevolution {
                    say(Finding::critical(at(
                        "a feed per minute where the plan feeds per revolution",
                    )));
                } else if feed > p.max_feed * (1.0 + RATE_SLACK) + 1e-4 {
                    say(Finding::critical(at(&format!(
                        "a feed of {feed} mm/rev, above the {} mm/rev the plan gives tool {n}",
                        p.max_feed
                    ))));
                }
            }
            MotionKind::Thread { lead } => lead_finding(lead, &p.leads, n, &at, &mut say),
            MotionKind::ThreadCycle(c) => lead_finding(c.pitch, &p.leads, n, &at, &mut say),
            MotionKind::Rapid => {}
        }
        let Some(to_ref) = reference(entry) else {
            say(Finding::critical(at(&format!(
                "tool {n} has orientation {}, which this check does not read",
                entry.orientation
            ))));
            continue;
        };
        let from = to_ref(m.from);
        // X is radial, positive away from the axis (ISO 841 / DIN 66217): past the
        // axis by more than rε and the planner's overrun, the edge is on the far side
        if to_ref(m.to).r < -(p.nose + intuicam_cam::AXIS_OVERRUN) {
            say(Finding::critical(at(&format!(
                "tool {n} crosses the spindle axis"
            ))));
        }
        if current
            .as_ref()
            .is_none_or(|(t, path)| *t != n || path.end().distance(from) > 1e-9)
        {
            flush(&mut current, &mut cuts);
            current = Some((n, Toolpath::new(from)));
        }
        let path = &mut current.as_mut().expect("set above").1;
        match m.kind {
            MotionKind::Rapid => path.rapid(to_ref(m.to)),
            MotionKind::Linear { feed } => path.feed(to_ref(m.to), feed),
            MotionKind::Thread { lead } => path.thread(to_ref(m.to), lead),
            MotionKind::Arc {
                clockwise,
                centre,
                feed,
            } => {
                for q in arc_points(m.from, m.to, centre, clockwise) {
                    path.feed(to_ref(q), feed);
                }
            }
            MotionKind::ThreadCycle(c) => {
                // the cycle in programmed coordinates, then moved like every other point
                let cycle = ThreadCycle {
                    pitch: c.pitch,
                    z_start: m.from.z,
                    z_end: c.z_end,
                    drive_r: m.from.r,
                    crest_r: m.from.r + c.crest_offset,
                    depth: c.depth,
                    first_depth: c.first_depth,
                    degression: c.degression,
                    compound_deg: c.compound_deg,
                    spring_passes: c.spring_passes,
                };
                for mv in &cycle.path().moves {
                    let q = to_ref(mv.to);
                    match mv.kind {
                        intuicam_cam::MoveKind::Rapid => path.rapid(q),
                        intuicam_cam::MoveKind::Dwell { revs } => path.dwell(revs),
                        intuicam_cam::MoveKind::Feed { feed } => path.feed(q, feed),
                        intuicam_cam::MoveKind::Thread { lead } => path.thread(q, lead),
                    }
                }
            }
        }
    }
    flush(&mut current, &mut cuts);

    let (v, left) = plan.simulate_material(&cuts);
    // The program stands up to `deviation` off the plan by design (arcs fitted through
    // the planned points, words rounded): a cut that deep into the part is within the
    // post's stated tolerance, a quality matter; deeper is a gouge like any other.
    let mut within = v.clone();
    if v.gouge_depth <= COLLISION_DEPTH + deviation {
        if v.gouge_area > 1e-4 && v.gouge_depth > COLLISION_DEPTH {
            findings.push(Finding::quality(format!(
                "posted program: {:.4} mm² cut from the part, up to {:.4} mm deep, within \
                 the post's {deviation:.4} mm tolerance",
                v.gouge_area, v.gouge_depth
            )));
        }
        within.gouge_area = 0.0;
        within.gouge_depth = 0.0;
    }
    // The same tolerance holds for the holder and for rapids: the plan's own paths are
    // checked clean, and the program places them up to `deviation` off (#310). A graze
    // that shallow is a quality matter; deeper is a collision like any other.
    let graze_limit = COLLISION_DEPTH + deviation;
    if v.holder_collision_depth <= graze_limit {
        if v.holder_collision_area > 0.0 && v.holder_collision_depth > COLLISION_DEPTH {
            findings.push(Finding::quality(format!(
                "posted program: a tool holder grazes {:.4} mm² of material, up to {:.4} mm \
                 deep, within the post's {deviation:.4} mm tolerance",
                v.holder_collision_area, v.holder_collision_depth
            )));
        }
        within.holder_collision_area = 0.0;
        within.holder_collision_depth = 0.0;
    }
    if v.rapid_collision_depth <= graze_limit {
        if v.rapid_collision_area > 0.0 && v.rapid_collision_depth > COLLISION_DEPTH {
            findings.push(Finding::quality(format!(
                "posted program: a rapid grazes {:.4} mm² of material, up to {:.4} mm deep, \
                 within the post's {deviation:.4} mm tolerance",
                v.rapid_collision_area, v.rapid_collision_depth
            )));
        }
        within.rapid_collision_area = 0.0;
        within.rapid_collision_depth = 0.0;
    }
    findings.extend(simulation_findings(&within, "posted program"));
    // material the program leaves that the plan's own toolpaths remove: judged, like a
    // gouge, by its area and by how far it stands out of what the plan leaves
    let planned_left = plan.remaining_material();
    let extra = left.difference(&planned_left);
    let area = extra.unsigned_area();
    if area > 1e-3 {
        let thick = depth_into(&extra, &planned_left);
        // the same tolerance as for a cut into the part: the program stands up to
        // `deviation` off the plan by design, on either side of it
        if thick > COLLISION_DEPTH + deviation {
            findings.push(Finding::incomplete(format!(
                "the posted program leaves {area:.3} mm² that the plan removes, up to \
                 {thick:.3} mm thick"
            )));
        } else if thick > COLLISION_DEPTH {
            findings.push(Finding::quality(format!(
                "posted program: {area:.4} mm² left that the plan removes, up to \
                 {thick:.4} mm thick, within the post's {deviation:.4} mm tolerance"
            )));
        }
    }
    if let Some(t) = machine.travel {
        travel_findings(&program, t, &mut findings);
    }
    CheckReport {
        findings,
        verification: Some(v),
        motions: program.motions.len(),
        material: Some(left),
    }
}

/// Each tool's moves must fit the slides' strokes. A tool's offset is fixed, so the
/// slide moves exactly as far as the programmed point: a span longer than the stroke
/// runs into a limit wherever the tool is touched off (necessary, not sufficient: where
/// the stroke lies needs the offsets, measured on the machine).
fn travel_findings(program: &NcProgram, t: Travel, findings: &mut Vec<Finding>) {
    let mut tools: Vec<u32> = program.motions.iter().filter_map(|m| m.tool).collect();
    tools.sort_unstable();
    tools.dedup();
    for n in tools {
        let pts: Vec<Zr> = program
            .motions
            .iter()
            .filter(|m| m.tool == Some(n))
            .map(|m| m.to)
            .collect();
        let span = |f: fn(&Zr) -> f64| {
            let lo = pts.iter().map(f).fold(f64::INFINITY, f64::min);
            let hi = pts.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
            hi - lo
        };
        let (dz, dx) = (span(|p| p.z), span(|p| p.r));
        for (axis, d, stroke) in [("X", dx, t.x), ("Z", dz, t.z)] {
            if d > stroke + 1e-6 {
                findings.push(Finding::critical(format!(
                    "tool {n} moves {d:.3} mm along {axis}; the slide strokes {stroke:.3} mm"
                )));
            }
        }
    }
}

fn spindle_findings(
    m: &Motion,
    machine: &MachineProfile,
    cutting: bool,
    say: &mut impl FnMut(Finding),
) {
    let at = |what: &str| format!("{what} (line {})", m.line);
    if cutting && !m.spindle.running {
        say(Finding::critical(at(
            "a cutting move with the spindle stopped",
        )));
    }
    if cutting && m.spindle.running && !m.spindle.clockwise {
        say(Finding::critical(at(
            "the spindle turns counter-clockwise (M4); the plan's tools cut with M3",
        )));
    }
    if !m.spindle.running {
        return;
    }
    let limit = machine.max_rpm * (1.0 + RATE_SLACK);
    match m.spindle.speed {
        Some(SpindleSpeed::Rpm(s)) if s > limit => say(Finding::critical(at(&format!(
            "{s:.0} rpm, above the machine's {:.0} rpm",
            machine.max_rpm
        )))),
        Some(SpindleSpeed::Css { max_rpm: None, .. }) => say(Finding::critical(at(
            "constant surface speed without a speed limit: the spindle runs away near the \
             axis",
        ))),
        Some(SpindleSpeed::Css {
            max_rpm: Some(d), ..
        }) if d > limit => say(Finding::critical(at(&format!(
            "a speed limit of {d:.0} rpm, above the machine's {:.0} rpm",
            machine.max_rpm
        )))),
        None => say(Finding::critical(at("the spindle runs without a speed"))),
        _ => {}
    }
}

fn lead_finding(
    lead: f64,
    leads: &[f64],
    n: u32,
    at: &impl Fn(&str) -> String,
    say: &mut impl FnMut(Finding),
) {
    if !leads.iter().any(|l| (l - lead).abs() <= 1e-4) {
        say(Finding::critical(at(&format!(
            "tool {n} cuts a thread of lead {lead} mm, which the plan does not ({leads:?})"
        ))));
    }
}

/// The map from the programmed point to the tool's reference point (the nose centre of
/// an insert, the tip of a drill), for the tool table's orientation.
pub(crate) fn reference(t: &ToolTableEntry) -> Option<impl Fn(Zr) -> Zr> {
    let r = t.nose_radius;
    let d = match t.orientation {
        0 | 9 => Zr::new(0.0, 0.0),
        1 => Zr::new(-r, r),
        2 => Zr::new(r, r),
        3 => Zr::new(r, -r),
        _ => return None,
    };
    Some(move |p: Zr| p + d)
}

/// Points along an arc from `a` to `b` about `c` (the end included), close enough for
/// chords of at most [`ARC_SAG`]. An arc that ends where it starts is a full circle.
pub(crate) fn arc_points(a: Zr, b: Zr, c: Zr, clockwise: bool) -> Vec<Zr> {
    use std::f64::consts::TAU;
    let (ra, rb) = (a.distance(c), b.distance(c));
    let ang = |p: Zr| (p.r - c.r).atan2(p.z - c.z);
    let (a0, a1) = (ang(a), ang(b));
    let mut sweep = if clockwise {
        -(a0 - a1).rem_euclid(TAU)
    } else {
        (a1 - a0).rem_euclid(TAU)
    };
    if sweep.abs() < 1e-12 {
        sweep = if clockwise { -TAU } else { TAU };
    }
    let r = ra.max(rb);
    let step = if r > ARC_SAG {
        2.0 * (1.0 - ARC_SAG / r).acos()
    } else {
        TAU
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((sweep.abs() / step).ceil() as usize).clamp(1, 100_000);
    (1..=n)
        .map(|i| {
            if i == n {
                return b;
            }
            #[allow(clippy::cast_precision_loss)]
            let t = i as f64 / n as f64;
            let th = a0 + sweep * t;
            let rr = ra + (rb - ra) * t;
            Zr::new(c.z + rr * th.cos(), c.r + rr * th.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: closed form. A quarter circle of radius 10 from (10, 0) to (0, 10)
    // about the origin, counter-clockwise, passes (7.071, 7.071); every chord's sag
    // stays below ARC_SAG; the same end and start makes a full circle (LinuxCNC).
    #[test]
    fn arcs_are_followed() {
        let c = Zr::new(0.0, 0.0);
        let pts = arc_points(Zr::new(10.0, 0.0), Zr::new(0.0, 10.0), c, false);
        let mid = pts[pts.len() / 2 - 1];
        assert!((mid.distance(c) - 10.0).abs() < 1e-9);
        assert!((mid.z - mid.r).abs() < 0.05);
        assert_eq!(*pts.last().unwrap(), Zr::new(0.0, 10.0));
        let step = pts[0].distance(pts[1]);
        let sag = 10.0 - (100.0 - step * step / 4.0).sqrt();
        assert!(sag <= ARC_SAG * 1.0001, "{sag}");
        // clockwise the long way round: three quarters
        let cw = arc_points(Zr::new(10.0, 0.0), Zr::new(0.0, 10.0), c, true);
        assert!(cw.len() > 2 * pts.len());
        assert!(cw.iter().any(|p| p.r < -9.99));
        let full = arc_points(Zr::new(10.0, 0.0), Zr::new(10.0, 0.0), c, false);
        assert!(full.iter().any(|p| p.z < -9.99));
    }
}
