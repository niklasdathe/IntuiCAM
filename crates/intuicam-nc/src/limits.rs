//! Machine-limit verification for two-axis lathe programs.
//!
//! Checks a parsed NC program against a [`MachineProfile`]'s physical limits:
//!
//! * exact per-tool motion envelopes, including the cardinal extrema of `G02`/`G03`
//!   arcs and the expanded passes of `G76` threading cycles;
//! * slide strokes (`Travel`) and machine-coordinate soft limits (`MIN_LIMIT` /
//!   `MAX_LIMIT`, as enforced by LinuxCNC);
//! * feasible `G54` work-zero placement windows across all tools and their offsets;
//! * tool-change position containment within the soft limits;
//! * spindle and chuck maximum RPM (`MachineProfile::effective_max_rpm`).
//!
//! References:
//! - LinuxCNC User Manual, "Homing Configuration" / "INI Configuration" (soft limits
//!   `MIN_LIMIT` / `MAX_LIMIT` in machine coordinates; radial `X` on lathes).
//! - Closed form for the bounding box of a circular arc: endpoints plus any cardinal
//!   angle `0, π/2, π, 3π/2` lying inside the swept angular interval.
//! - DIN 6350 / ISO 3442: chuck rotational speed limits.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use intuicam_cam::{Finding, ThreadCycle};
use intuicam_geom::{lathe::Zr, TriMesh};
use intuicam_tooling::{
    AxisLimits, LinuxCncToolEntry, MachineAssembly, MachinePose, MachineProfile,
};
use serde::{Deserialize, Serialize};

use crate::read::{Motion, MotionKind, NcProgram, SpindleSpeed};

/// Tolerance (mm) on soft-limit comparisons, matching 1 µm G-code rounding.
const LIMIT_TOL: f64 = 1e-6;

/// Relative slack on spindle speed comparisons (matches `crate::check`).
const RATE_SLACK: f64 = 1e-3;

/// Radial and axial tool offsets (mm) from the controller's tool table.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolOffset {
    /// Tool number (`T`).
    pub tool: u32,
    /// Radial tool offset (`X`, mm).
    pub x: f64,
    /// Axial tool offset (`Z`, mm).
    pub z: f64,
}

impl From<&LinuxCncToolEntry> for ToolOffset {
    fn from(e: &LinuxCncToolEntry) -> Self {
        Self {
            tool: e.tool,
            x: e.x,
            z: e.z,
        }
    }
}

/// Machine setup: where work zero (`G54`) sits in machine coordinates and each tool's
/// measured offset.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MachineSetup {
    /// Work coordinate zero `(z, x_radial)` in machine coordinates (mm).
    pub work_zero: Zr,
    /// Tool offsets (`X`, `Z`) loaded in the controller's tool table.
    pub tool_offsets: Vec<ToolOffset>,
}

impl MachineSetup {
    /// Looks up the offset for `tool`, defaulting to `(0, 0)` when absent.
    #[must_use]
    pub fn offset_for(&self, tool: u32) -> (f64, f64) {
        self.tool_offsets
            .iter()
            .find(|o| o.tool == tool)
            .map_or((0.0, 0.0), |o| (o.x, o.z))
    }
}

/// Exact programmed-coordinate bounding box of all motions made by one tool (mm).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolEnvelope {
    /// Tool number.
    pub tool: u32,
    /// Minimum programmed `Z` (mm).
    pub z_min: f64,
    /// Maximum programmed `Z` (mm).
    pub z_max: f64,
    /// Minimum programmed `X` radius (mm).
    pub r_min: f64,
    /// Maximum programmed `X` radius (mm).
    pub r_max: f64,
}

impl ToolEnvelope {
    /// Axial span `z_max - z_min` (mm).
    #[must_use]
    pub fn z_span(self) -> f64 {
        (self.z_max - self.z_min).max(0.0)
    }

    /// Radial span `r_max - r_min` (mm).
    #[must_use]
    pub fn r_span(self) -> f64 {
        (self.r_max - self.r_min).max(0.0)
    }
}

/// Result of checking a program against a machine's limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitsReport {
    /// Findings; critical findings block release.
    pub findings: Vec<Finding>,
    /// Exact programmed bounding box of each tool used in the program.
    pub tool_envelopes: Vec<ToolEnvelope>,
    /// Feasible `G54 X` (radial, mm) window keeping all tools within `x_limits`.
    pub feasible_x_zero: Option<AxisLimits>,
    /// Feasible `G54 Z` (axial, mm) window keeping all tools within `z_limits`.
    pub feasible_z_zero: Option<AxisLimits>,
}

/// Exact axis-aligned bounding box `(z_min, z_max, r_min, r_max)` of a circular arc
/// from `from` to `to` about `centre` (clockwise when `clockwise` is `true`, in the
/// `(z, r)` plane with `+Z` right and `+X` up).
///
/// An arc whose end coincides with its start is a full circle (LinuxCNC convention).
#[must_use]
pub fn arc_bounds(from: Zr, to: Zr, centre: Zr, clockwise: bool) -> (f64, f64, f64, f64) {
    let ra = from.distance(centre);
    let rb = to.distance(centre);
    let mut z_min = from.z.min(to.z);
    let mut z_max = from.z.max(to.z);
    let mut r_min = from.r.min(to.r);
    let mut r_max = from.r.max(to.r);

    let ang = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
    let a0 = ang(from);
    let a1 = ang(to);
    let full = from.distance(to) < 1e-12;
    let sweep = if full {
        TAU
    } else if clockwise {
        let s = (a0 - a1).rem_euclid(TAU);
        if s < 1e-12 {
            TAU
        } else {
            s
        }
    } else {
        let s = (a1 - a0).rem_euclid(TAU);
        if s < 1e-12 {
            TAU
        } else {
            s
        }
    };

    for theta in [0.0, FRAC_PI_2, PI, 3.0 * FRAC_PI_2] {
        let delta = if clockwise {
            (a0 - theta).rem_euclid(TAU)
        } else {
            (theta - a0).rem_euclid(TAU)
        };
        if full || delta <= sweep + 1e-12 {
            let t = if sweep > 0.0 {
                (delta / sweep).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let rad = ra + (rb - ra) * t;
            let z = centre.z + rad * theta.cos();
            let r = centre.r + rad * theta.sin();
            z_min = z_min.min(z);
            z_max = z_max.max(z);
            r_min = r_min.min(r);
            r_max = r_max.max(r);
        }
    }

    (z_min, z_max, r_min, r_max)
}

/// Exact programmed bounding box `(z_min, z_max, r_min, r_max)` of one motion.
fn motion_bounds(m: &Motion) -> (f64, f64, f64, f64) {
    match m.kind {
        MotionKind::Rapid | MotionKind::Linear { .. } | MotionKind::Thread { .. } => (
            m.from.z.min(m.to.z),
            m.from.z.max(m.to.z),
            m.from.r.min(m.to.r),
            m.from.r.max(m.to.r),
        ),
        MotionKind::Arc {
            clockwise, centre, ..
        } => arc_bounds(m.from, m.to, centre, clockwise),
        MotionKind::ThreadCycle(c) => {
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
            let path = cycle.path();
            let mut z_min = path.start.z;
            let mut z_max = path.start.z;
            let mut r_min = path.start.r;
            let mut r_max = path.start.r;
            for mv in &path.moves {
                z_min = z_min.min(mv.to.z);
                z_max = z_max.max(mv.to.z);
                r_min = r_min.min(mv.to.r);
                r_max = r_max.max(mv.to.r);
            }
            (z_min, z_max, r_min, r_max)
        }
    }
}

/// Computes the exact programmed bounding box for each tool used in `program`.
#[must_use]
pub fn tool_envelopes(program: &NcProgram) -> Vec<ToolEnvelope> {
    let mut tools: Vec<u32> = program.motions.iter().filter_map(|m| m.tool).collect();
    tools.sort_unstable();
    tools.dedup();
    tools
        .into_iter()
        .filter_map(|tool| {
            let mut z_min = f64::INFINITY;
            let mut z_max = f64::NEG_INFINITY;
            let mut r_min = f64::INFINITY;
            let mut r_max = f64::NEG_INFINITY;
            let mut any = false;
            // a G53 move's radius is no part coordinate; the move before it gave its start
            let moves = program.motions.iter().filter(|m| m.tool == Some(tool));
            for m in moves.filter(|m| !m.machine_x) {
                let (z0, z1, r0, r1) = motion_bounds(m);
                z_min = z_min.min(z0);
                z_max = z_max.max(z1);
                r_min = r_min.min(r0);
                r_max = r_max.max(r1);
                any = true;
            }
            any.then_some(ToolEnvelope {
                tool,
                z_min,
                z_max,
                r_min,
                r_max,
            })
        })
        .collect()
}

/// Checks `program` against `machine`'s travel strokes, soft limits, tool-change
/// position, and effective (spindle + chuck) speed limit.
///
/// When `setup` is `Some`, every motion is mapped to machine coordinates using
/// `work_zero` (`G54`) and each tool's `(X, Z)` offset and verified against the
/// machine's `MIN_LIMIT` / `MAX_LIMIT`. When `setup` is `None`, strokes and the
/// feasible `G54` work-zero window are checked.
#[must_use]
pub fn check_limits(
    program: &NcProgram,
    machine: &MachineProfile,
    setup: Option<&MachineSetup>,
) -> LimitsReport {
    let envelopes = tool_envelopes(program);
    let mut findings = Vec::new();
    let mut feasible_x_zero = None;
    let mut feasible_z_zero = None;

    if let Some(travel) = machine.travel {
        // 1. Per-tool stroke check (independent of G54 or tool offsets).
        for env in &envelopes {
            if env.r_span() > travel.x + LIMIT_TOL {
                findings.push(Finding::critical(format!(
                    "tool {} spans {:.3} mm along X; the slide strokes {:.3} mm",
                    env.tool,
                    env.r_span(),
                    travel.x
                )));
            }
            if env.z_span() > travel.z + LIMIT_TOL {
                findings.push(Finding::critical(format!(
                    "tool {} spans {:.3} mm along Z; the slide strokes {:.3} mm",
                    env.tool,
                    env.z_span(),
                    travel.z
                )));
            }
        }

        // 2. Feasible G54 work-zero window when machine soft limits are known.
        if let Some(xl) = travel.x_limits {
            if !envelopes.is_empty() {
                let (lo, hi) = feasible_window(
                    &envelopes,
                    xl,
                    |e, s| {
                        let ox = s.map_or(0.0, |st| st.offset_for(e.tool).0);
                        (e.r_min + ox, e.r_max + ox)
                    },
                    setup,
                );
                if lo <= hi + LIMIT_TOL {
                    feasible_x_zero = Some(AxisLimits::new(lo, hi.max(lo)));
                } else {
                    findings.push(Finding::critical(format!(
                        "no G54 X work-zero keeps all tools within the X soft limits [{:.3}, {:.3}] mm",
                        xl.min, xl.max
                    )));
                }
            }
        }
        if let Some(zl) = travel.z_limits {
            if !envelopes.is_empty() {
                let (lo, hi) = feasible_window(
                    &envelopes,
                    zl,
                    |e, s| {
                        let oz = s.map_or(0.0, |st| st.offset_for(e.tool).1);
                        (e.z_min + oz, e.z_max + oz)
                    },
                    setup,
                );
                if lo <= hi + LIMIT_TOL {
                    feasible_z_zero = Some(AxisLimits::new(lo, hi.max(lo)));
                } else {
                    findings.push(Finding::critical(format!(
                        "no G54 Z work-zero keeps all tools within the Z soft limits [{:.3}, {:.3}] mm",
                        zl.min, zl.max
                    )));
                }
            }
        }

        // 3. Exact machine-coordinate soft-limit check when G54 + offsets are supplied.
        if let Some(st) = setup {
            check_soft_limits(program, travel.x_limits, travel.z_limits, st, &mut findings);
        }

        // 4. Tool-change position within soft limits.
        if let Some(tc) = machine.tool_change_position {
            if let Some(xl) = travel.x_limits {
                if !xl.contains(tc.r, LIMIT_TOL) {
                    findings.push(Finding::critical(format!(
                        "tool-change position X={:.3} mm lies outside X soft limits [{:.3}, {:.3}] mm",
                        tc.r, xl.min, xl.max
                    )));
                }
            }
            if let Some(zl) = travel.z_limits {
                if !zl.contains(tc.z, LIMIT_TOL) {
                    findings.push(Finding::critical(format!(
                        "tool-change position Z={:.3} mm lies outside Z soft limits [{:.3}, {:.3}] mm",
                        tc.z, zl.min, zl.max
                    )));
                }
            }
        }
    }

    // 5. Effective spindle / chuck RPM limit.
    check_rpm_limits(program, machine, &mut findings);

    LimitsReport {
        findings,
        tool_envelopes: envelopes,
        feasible_x_zero,
        feasible_z_zero,
    }
}

fn feasible_window(
    envelopes: &[ToolEnvelope],
    limits: AxisLimits,
    span_fn: impl Fn(&ToolEnvelope, Option<&MachineSetup>) -> (f64, f64),
    setup: Option<&MachineSetup>,
) -> (f64, f64) {
    let mut lo = f64::NEG_INFINITY;
    let mut hi = f64::INFINITY;
    for env in envelopes {
        let (p_min, p_max) = span_fn(env, setup);
        lo = lo.max(limits.min - p_min);
        hi = hi.min(limits.max - p_max);
    }
    (lo, hi)
}

fn check_soft_limits(
    program: &NcProgram,
    x_limits: Option<AxisLimits>,
    z_limits: Option<AxisLimits>,
    setup: &MachineSetup,
    findings: &mut Vec<Finding>,
) {
    let mut reported: Vec<(u32, char, bool)> = Vec::new();
    let mut report_once = |tool: u32, axis: char, is_max: bool, msg: String| {
        let key = (tool, axis, is_max);
        if !reported.contains(&key) {
            reported.push(key);
            findings.push(Finding::critical(msg));
        }
    };

    for m in &program.motions {
        let Some(tool) = m.tool else {
            continue;
        };
        let (ox, oz) = setup.offset_for(tool);
        let (z0, z1, r0, r1) = motion_bounds(m);
        if let Some(xl) = x_limits {
            let x_lo = setup.work_zero.r + r0 + ox;
            let x_hi = setup.work_zero.r + r1 + ox;
            let (x_lo, x_hi) = if m.machine_x {
                (m.to.r, m.to.r)
            } else {
                (x_lo, x_hi)
            };
            if x_lo < xl.min - LIMIT_TOL {
                report_once(
                    tool,
                    'X',
                    false,
                    format!(
                        "tool {tool} reaches machine X={x_lo:.3} mm, below soft limit {:.3} mm (line {})",
                        xl.min, m.line
                    ),
                );
            }
            if x_hi > xl.max + LIMIT_TOL {
                report_once(
                    tool,
                    'X',
                    true,
                    format!(
                        "tool {tool} reaches machine X={x_hi:.3} mm, above soft limit {:.3} mm (line {})",
                        xl.max, m.line
                    ),
                );
            }
        }
        if let Some(zl) = z_limits {
            let z_lo = setup.work_zero.z + z0 + oz;
            let z_hi = setup.work_zero.z + z1 + oz;
            if z_lo < zl.min - LIMIT_TOL {
                report_once(
                    tool,
                    'Z',
                    false,
                    format!(
                        "tool {tool} reaches machine Z={z_lo:.3} mm, below soft limit {:.3} mm (line {})",
                        zl.min, m.line
                    ),
                );
            }
            if z_hi > zl.max + LIMIT_TOL {
                report_once(
                    tool,
                    'Z',
                    true,
                    format!(
                        "tool {tool} reaches machine Z={z_hi:.3} mm, above soft limit {:.3} mm (line {})",
                        zl.max, m.line
                    ),
                );
            }
        }
    }
}

fn check_rpm_limits(program: &NcProgram, machine: &MachineProfile, findings: &mut Vec<Finding>) {
    let eff = machine.effective_max_rpm();
    let limit = eff * (1.0 + RATE_SLACK);
    let chuck_capped = machine.chuck_max_rpm.is_some_and(|c| c < machine.max_rpm);
    let source = if chuck_capped {
        "the chuck's maximum speed"
    } else {
        "the machine's maximum speed"
    };
    let mut warned = false;
    for m in &program.motions {
        if warned || !m.spindle.running {
            continue;
        }
        let speed = match m.spindle.speed {
            Some(SpindleSpeed::Rpm(s)) => Some(s),
            Some(SpindleSpeed::Css {
                max_rpm: Some(d), ..
            }) => Some(d),
            _ => None,
        };
        if let Some(s) = speed {
            if s > limit {
                findings.push(Finding::critical(format!(
                    "{s:.0} rpm exceeds {source}, {eff:.0} rpm (line {})",
                    m.line
                )));
                warned = true;
            }
        }
    }
}

/// Checks an NC program against a 3D [`MachineAssembly`] for turret-index swing collisions
/// at tool changes and 3D machine/chuck/tailstock clearances at motion endpoints (ISO 841).
///
/// During cutting blocks (`G01`/`G02`/`G03`/`G76`), active cutting-tool-vs-workpiece contact
/// is excluded so normal material removal does not produce false positives, while turret
/// body, slides, inactive stations, chuck jaws, headstock, and tailstock are checked
/// continuously. Rapid (`G00`) moves check all components including active tool vs
/// workpiece, and tool switches check a full 360° turret-index sweep at the pre-change
/// slide pose.
#[must_use]
pub fn check_program_3d_clearance(
    program: &NcProgram,
    assembly: &MachineAssembly,
    setup: &MachineSetup,
    workpiece: Option<&TriMesh>,
    min_margin_mm: f64,
    index_steps: usize,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut prev_tool: Option<u32> = None;
    let mut prev_end: Option<Zr> = None;
    let mut prev_machine_x = false;
    let mut index_warned = false;
    let mut move_warned = false;

    for m in &program.motions {
        let Some(tool) = m.tool else {
            continue;
        };

        if let Some(prev) = prev_tool {
            if prev != tool && !index_warned {
                let (ox, oz) = setup.offset_for(prev);
                let tc_prog = prev_end.unwrap_or(m.from);
                let tc_mach_x = if prev_machine_x {
                    tc_prog.r
                } else {
                    setup.work_zero.r + tc_prog.r + ox
                };
                let tc_mach_z = setup.work_zero.z + tc_prog.z + oz;
                let rep = assembly.check_turret_index(
                    tc_mach_x,
                    tc_mach_z,
                    0.0,
                    TAU,
                    index_steps.max(12),
                    workpiece,
                    3,
                );
                if rep.has_collision(min_margin_mm) {
                    let detail = rep.worst_pair().map_or_else(
                        || "turret index collision".to_string(),
                        |p| {
                            format!(
                                "{} comes within {:.3} mm of {} (min {:.3} mm) at turret {:.1}°",
                                p.moving.label(),
                                p.distance_mm,
                                p.fixed.label(),
                                min_margin_mm,
                                rep.worst_turret_angle_rad.to_degrees(),
                            )
                        },
                    );
                    findings.push(Finding::critical(format!(
                        "unsafe turret index T{prev} -> T{tool} at machine X={tc_mach_x:.3}, Z={tc_mach_z:.3} mm: {detail} (line {})",
                        m.line
                    )));
                    index_warned = true;
                }
            }
        }
        prev_tool = Some(tool);
        prev_end = Some(m.to);
        prev_machine_x = m.machine_x;

        if move_warned {
            continue;
        }
        let (ox, oz) = setup.offset_for(tool);
        let mach_x = setup.work_zero.r + m.to.r + ox;
        let mach_z = setup.work_zero.z + m.to.z + oz;
        let turret_angle_rad = assembly
            .turret_stations
            .iter()
            .find(|s| s.station == tool)
            .map_or(0.0, |s| -s.angle_rad);
        let active_station = if matches!(m.kind, MotionKind::Rapid) {
            None
        } else {
            Some(tool)
        };
        let pose = MachinePose {
            x: mach_x,
            z: mach_z,
            turret_angle_rad,
            spindle_angle_rad: 0.0,
        };
        let rep = assembly.check_pose_filtered(pose, workpiece, active_station);
        if rep.has_collision(min_margin_mm) {
            let detail = rep.worst_pair().map_or_else(
                || "3D collision".to_string(),
                |p| {
                    format!(
                        "{} comes within {:.3} mm of {} (min {:.3} mm)",
                        p.moving.label(),
                        p.distance_mm,
                        p.fixed.label(),
                        min_margin_mm,
                    )
                },
            );
            findings.push(Finding::critical(format!(
                "3D clearance violation with T{tool} at machine X={mach_x:.3}, Z={mach_z:.3} mm: {detail} (line {})",
                m.line
            )));
            move_warned = true;
        }
    }

    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: closed form for the bounding box of a circle / circular arc.
    // A semicircle of radius 10 centred at (0, 0) from (0, -10) to (0, 10) CCW passes
    // through (+10, 0), so z_max = +10; CW passes through (-10, 0), so z_min = -10.
    #[test]
    fn arc_bounds_finds_cardinal_extrema() {
        let c = Zr::new(0.0, 0.0);
        let (z0, z1, r0, r1) = arc_bounds(Zr::new(0.0, -10.0), Zr::new(0.0, 10.0), c, false);
        assert!((z0 - 0.0).abs() < 1e-12);
        assert!((z1 - 10.0).abs() < 1e-12);
        assert!((r0 - (-10.0)).abs() < 1e-12);
        assert!((r1 - 10.0).abs() < 1e-12);

        let (z0, z1, r0, r1) = arc_bounds(Zr::new(0.0, -10.0), Zr::new(0.0, 10.0), c, true);
        assert!((z0 - (-10.0)).abs() < 1e-12);
        assert!((z1 - 0.0).abs() < 1e-12);
        assert!((r0 - (-10.0)).abs() < 1e-12);
        assert!((r1 - 10.0).abs() < 1e-12);

        // Full circle (from == to)
        let (z0, z1, r0, r1) = arc_bounds(Zr::new(10.0, 0.0), Zr::new(10.0, 0.0), c, false);
        assert!((z0 - (-10.0)).abs() < 1e-12);
        assert!((z1 - 10.0).abs() < 1e-12);
        assert!((r0 - (-10.0)).abs() < 1e-12);
        assert!((r1 - 10.0).abs() < 1e-12);
    }
}
