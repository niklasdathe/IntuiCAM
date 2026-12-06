//! Dynamic cycle-time estimation using axis velocity/acceleration limits,
//! trapezoidal/triangular velocity profiles, circular centripetal acceleration limits,
//! closed-form `G96` constant surface speed integration, and optional spindle ramps.
//!
//! No I/O; builds cleanly for `wasm32-unknown-unknown`.
//!
//! References:
//! - Standard rigid-body 1D point-to-point trapezoidal / triangular kinematics.
//! - Uniform circular motion centripetal acceleration limit `v ≤ √(a_max · R)`.
//! - Exact integral of constant surface speed `n(r) = 1000·vc / (2π·r)` capped at `n_max`.

use std::f64::consts::{PI, TAU};

use intuicam_cam::ThreadCycle;
use intuicam_tooling::MachineProfile;
use serde::{Deserialize, Serialize};

use crate::read::{FeedMode, MotionKind, NcProgram, SpindleSpeed};

/// Dynamic timing of one motion block (or expanded threading pass).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SegmentTiming {
    /// Source G-code line (1-indexed).
    pub line: usize,
    /// Path length along the segment in the `(z, r)` half-plane (mm).
    pub distance_mm: f64,
    /// Estimated execution duration including acceleration/deceleration (s).
    pub time_s: f64,
    /// Peak tangential feed/rapid velocity reached on this segment (`mm/s`).
    pub peak_vel_mm_s: f64,
    /// `true` when the segment is acceleration-limited and never reaches its cruise speed.
    pub triangular: bool,
}

/// Whole-program dynamic cycle-time breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CycleTimeReport {
    /// Total slide motion duration across all segments (s).
    pub motion_s: f64,
    /// Additional spindle speed-ramp duration when `spindle_accel_rpm_s` is known (s).
    pub spindle_ramp_s: f64,
    /// Total tool-change dwell across tool switches (`tool_changes * tool_change_time`, s).
    pub tool_change_s: f64,
    /// Grand total `motion_s + spindle_ramp_s + tool_change_s` (s).
    pub total_s: f64,
    /// Highest tangential velocity reached on any segment (`mm/s`).
    pub peak_vel_mm_s: f64,
    /// Number of tool selections observed across motions.
    pub tool_changes: usize,
    /// Per-segment timing breakdown.
    pub segments: Vec<SegmentTiming>,
}

/// Exact duration, peak velocity, and triangular flag `(time_s, v_peak, is_triangular)`
/// for a point-to-point move of length `distance_mm` starting and ending at rest under
/// velocity bound `max_vel_mm_s` (`mm/s`) and symmetric acceleration bound `accel_mm_s2`
/// (`mm/s²`).
///
/// If `accel_mm_s2` is non-positive or infinite, falls back to unaccelerated `d / v`.
#[must_use]
pub fn trapezoidal_time(distance_mm: f64, max_vel_mm_s: f64, accel_mm_s2: f64) -> (f64, f64, bool) {
    if distance_mm <= 1e-12 {
        return (0.0, 0.0, true);
    }
    if max_vel_mm_s <= 0.0 || !max_vel_mm_s.is_finite() {
        return (0.0, 0.0, false);
    }
    if accel_mm_s2 <= 0.0 || !accel_mm_s2.is_finite() {
        return (distance_mm / max_vel_mm_s, max_vel_mm_s, false);
    }
    let crit_d = max_vel_mm_s * max_vel_mm_s / accel_mm_s2;
    if distance_mm <= crit_d {
        let v_peak = (accel_mm_s2 * distance_mm).sqrt();
        let time_s = 2.0 * (distance_mm / accel_mm_s2).sqrt();
        (time_s, v_peak, true)
    } else {
        let time_s = distance_mm / max_vel_mm_s + max_vel_mm_s / accel_mm_s2;
        (time_s, max_vel_mm_s, false)
    }
}

/// Exact analytical duration and peak velocity `(time_s, v_peak)` for a straight lathe
/// move `(dr, dz)` from radius `r0` to `r1` under `G96` constant surface speed
/// (`vc_m_min`, capped at `max_rpm`) and `G95` feed `feed_mm_rev`, respecting axis speed
/// cap `v_lim` (`mm/s`) and acceleration cap `a_lim` (`mm/s²`).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn css_linear_time(
    dr: f64,
    dz: f64,
    r0: f64,
    r1: f64,
    vc_m_min: f64,
    max_rpm: f64,
    feed_mm_rev: f64,
    v_lim: f64,
    a_lim: f64,
) -> (f64, f64, bool) {
    let dist = dr.hypot(dz);
    if dist <= 1e-12 || feed_mm_rev <= 0.0 || vc_m_min <= 0.0 || v_lim <= 0.0 {
        return (0.0, 0.0, true);
    }
    let rpm_cap = if max_rpm > 0.0 && max_rpm.is_finite() {
        max_rpm
    } else {
        1e9
    };
    let speed_at = |r: f64| -> f64 {
        let ra = r.abs();
        let rpm = if ra > 1e-9 {
            (1000.0 * vc_m_min / (2.0 * PI * ra)).min(rpm_cap)
        } else {
            rpm_cap
        };
        (feed_mm_rev * rpm / 60.0).min(v_lim)
    };

    let ra = r0.abs();
    let rb = r1.abs();
    if (ra - rb).abs() <= 1e-9 {
        return trapezoidal_time(dist, speed_at(0.5 * (ra + rb)), a_lim);
    }

    let r_lo = ra.min(rb);
    let r_hi = ra.max(rb);
    let slope = dist / (r_hi - r_lo);
    let r_clamp = 1000.0 * vc_m_min / (2.0 * PI * rpm_cap);
    let r_vlim = 1000.0 * vc_m_min * feed_mm_rev / (120.0 * PI * v_lim);
    let r_split = r_clamp.max(r_vlim);
    let v_cap = (feed_mm_rev * rpm_cap / 60.0).min(v_lim);

    let mut t_cruise = 0.0;
    if r_lo < r_split {
        let hi = r_hi.min(r_split);
        t_cruise += slope * (hi - r_lo) / v_cap;
    }
    if r_hi > r_split {
        let lo = r_lo.max(r_split);
        t_cruise += slope * 60.0 * PI * (r_hi * r_hi - lo * lo) / (1000.0 * vc_m_min * feed_mm_rev);
    }

    let v_start = speed_at(ra);
    let v_end = speed_at(rb);
    let v_peak = v_start.max(v_end);
    if a_lim <= 0.0 || !a_lim.is_finite() {
        return (t_cruise, v_peak, false);
    }
    let min_ramp_dist = 0.5 * (v_start * v_start + v_end * v_end) / a_lim;
    if dist < min_ramp_dist {
        return trapezoidal_time(dist, v_peak, a_lim);
    }
    let t = t_cruise + 0.5 * (v_start + v_end) / a_lim;
    (t, v_peak, false)
}

#[derive(Debug, Clone, Copy)]
struct Kinematics {
    vx: f64,
    vz: f64,
    traj_v: f64,
    ax: f64,
    az: f64,
    traj_a: f64,
    max_feed_mm_s: f64,
    eff_max_rpm: f64,
    spindle_accel: Option<f64>,
}

impl Kinematics {
    fn from_machine(machine: &MachineProfile) -> Self {
        let rapid_v = (machine.rapid_rate / 60.0).max(1e-6);
        let fallback_feed = if machine.max_feed_rate > 0.0 {
            (machine.max_feed_rate / 60.0).min(rapid_v)
        } else {
            rapid_v
        };
        let (vx, vz, traj_v, ax, az, traj_a, max_feed_mm_s, spindle_accel) = match machine.dynamics
        {
            Some(d) => (
                d.x_max_vel_mm_s.max(1e-6),
                d.z_max_vel_mm_s.max(1e-6),
                d.traj_max_vel_mm_s.max(1e-6),
                d.x_max_accel_mm_s2.max(1e-6),
                d.z_max_accel_mm_s2.max(1e-6),
                d.traj_max_accel_mm_s2.unwrap_or(f64::INFINITY),
                f64::INFINITY,
                d.spindle_accel_rpm_s,
            ),
            None => (
                rapid_v,
                rapid_v,
                rapid_v,
                f64::INFINITY,
                f64::INFINITY,
                f64::INFINITY,
                fallback_feed,
                None,
            ),
        };
        Self {
            vx,
            vz,
            traj_v,
            ax,
            az,
            traj_a,
            max_feed_mm_s,
            eff_max_rpm: machine.effective_max_rpm().max(1.0),
            spindle_accel,
        }
    }

    fn linear_bounds(&self, dr: f64, dz: f64) -> (f64, f64, f64) {
        let dist = dr.hypot(dz);
        if dist <= 1e-12 {
            return (0.0, 0.0, f64::INFINITY);
        }
        let ux = dr.abs() / dist;
        let uz = dz.abs() / dist;
        let mut v_lim = self.traj_v;
        if ux > 1e-12 {
            v_lim = v_lim.min(self.vx / ux);
        }
        if uz > 1e-12 {
            v_lim = v_lim.min(self.vz / uz);
        }
        let mut a_lim = self.traj_a;
        if ux > 1e-12 && self.ax.is_finite() {
            a_lim = a_lim.min(self.ax / ux);
        }
        if uz > 1e-12 && self.az.is_finite() {
            a_lim = a_lim.min(self.az / uz);
        }
        (dist, v_lim, a_lim)
    }

    fn rpm_at(&self, speed: Option<SpindleSpeed>, r_mm: f64) -> f64 {
        match speed {
            Some(SpindleSpeed::Rpm(rpm)) => rpm.abs().min(self.eff_max_rpm),
            Some(SpindleSpeed::Css { vc, max_rpm }) => {
                let cap = max_rpm
                    .unwrap_or(self.eff_max_rpm)
                    .min(self.eff_max_rpm)
                    .max(1.0);
                let ra = r_mm.abs();
                if ra > 1e-9 {
                    (1000.0 * vc / (2.0 * PI * ra)).min(cap)
                } else {
                    cap
                }
            }
            None => 0.0,
        }
    }
}

/// Estimates dynamic cycle time across all motions in `program` against `machine`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn estimate_cycle_time(program: &NcProgram, machine: &MachineProfile) -> CycleTimeReport {
    let k = Kinematics::from_machine(machine);
    let mut segments = Vec::new();
    let mut motion_s = 0.0;
    let mut peak_vel_mm_s: f64 = 0.0;
    let mut spindle_ramp_s = 0.0;
    let mut prev_rpm = 0.0;
    let mut tool_changes = 0usize;
    let mut last_tool: Option<u32> = None;

    for m in &program.motions {
        if let Some(t) = m.tool {
            if last_tool != Some(t) {
                tool_changes += 1;
                last_tool = Some(t);
            }
        }
        let target_rpm = if m.spindle.running {
            k.rpm_at(m.spindle.speed, m.from.r)
        } else {
            0.0
        };
        if let Some(alpha) = k.spindle_accel {
            if alpha > 0.0 && alpha.is_finite() {
                spindle_ramp_s += (target_rpm - prev_rpm).abs() / alpha;
            }
        }
        prev_rpm = target_rpm;

        let mut push_seg = |dist: f64, time_s: f64, v_peak: f64, triangular: bool| {
            motion_s += time_s;
            peak_vel_mm_s = peak_vel_mm_s.max(v_peak);
            segments.push(SegmentTiming {
                line: m.line,
                distance_mm: dist,
                time_s,
                peak_vel_mm_s: v_peak,
                triangular,
            });
        };

        let mut push_linear = |from_r: f64, from_z: f64, to_r: f64, to_z: f64, kind_vel: f64| {
            let dr = to_r - from_r;
            let dz = to_z - from_z;
            let (dist, v_axis, a_lim) = k.linear_bounds(dr, dz);
            if dist <= 1e-12 {
                return;
            }
            let (t, vp, tri) = trapezoidal_time(dist, kind_vel.min(v_axis), a_lim);
            push_seg(dist, t, vp, tri);
        };

        match m.kind {
            MotionKind::Rapid => {
                let (dist, v_axis, a_lim) = k.linear_bounds(m.to.r - m.from.r, m.to.z - m.from.z);
                if dist > 1e-12 {
                    let (t, vp, tri) = trapezoidal_time(dist, v_axis, a_lim);
                    push_seg(dist, t, vp, tri);
                }
            }
            MotionKind::Linear { feed } => {
                let dr = m.to.r - m.from.r;
                let dz = m.to.z - m.from.z;
                let (dist, v_axis, a_lim) = k.linear_bounds(dr, dz);
                if dist > 1e-12 {
                    match (m.feed_mode, m.spindle.speed) {
                        (FeedMode::PerMinute, _) => {
                            let v = (feed / 60.0).min(k.max_feed_mm_s).min(v_axis);
                            let (t, vp, tri) = trapezoidal_time(dist, v, a_lim);
                            push_seg(dist, t, vp, tri);
                        }
                        (FeedMode::PerRevolution, Some(SpindleSpeed::Css { vc, max_rpm })) => {
                            let cap = max_rpm.unwrap_or(k.eff_max_rpm).min(k.eff_max_rpm);
                            let v_cap = v_axis.min(k.max_feed_mm_s);
                            let (t, vp, tri) = css_linear_time(
                                dr, dz, m.from.r, m.to.r, vc, cap, feed, v_cap, a_lim,
                            );
                            push_seg(dist, t, vp, tri);
                        }
                        (FeedMode::PerRevolution, speed) => {
                            let rpm = k.rpm_at(speed, 0.5 * (m.from.r + m.to.r));
                            let v = (feed * rpm / 60.0).min(k.max_feed_mm_s).min(v_axis);
                            let (t, vp, tri) = trapezoidal_time(dist, v, a_lim);
                            push_seg(dist, t, vp, tri);
                        }
                    }
                }
            }
            MotionKind::Arc {
                clockwise,
                centre,
                feed,
            } => {
                let ra = m.from.distance(centre);
                let rb = m.to.distance(centre);
                let radius = 0.5 * (ra + rb);
                let ang = |p: intuicam_geom::lathe::Zr| (p.r - centre.r).atan2(p.z - centre.z);
                let a0 = ang(m.from);
                let a1 = ang(m.to);
                let full = m.from.distance(m.to) < 1e-12;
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
                let dist = radius * sweep;
                if dist > 1e-12 {
                    let a_lim = k.traj_a.min(k.ax).min(k.az);
                    let a_axis_min = k.ax.min(k.az);
                    let v_cent = if a_axis_min.is_finite() {
                        (a_axis_min * radius).sqrt()
                    } else {
                        f64::INFINITY
                    };
                    let v_axis = k.traj_v.min(k.vx).min(k.vz).min(v_cent);
                    let v_prog = match (m.feed_mode, m.spindle.speed) {
                        (FeedMode::PerMinute, _) => (feed / 60.0).min(k.max_feed_mm_s),
                        (FeedMode::PerRevolution, speed) => {
                            let rpm = k.rpm_at(speed, 0.5 * (m.from.r + m.to.r));
                            (feed * rpm / 60.0).min(k.max_feed_mm_s)
                        }
                    };
                    let (t, vp, tri) = trapezoidal_time(dist, v_prog.min(v_axis), a_lim);
                    push_seg(dist, t, vp, tri);
                }
            }
            MotionKind::Thread { lead } => {
                let rpm = k.rpm_at(m.spindle.speed, 0.5 * (m.from.r + m.to.r));
                let v = (lead * rpm / 60.0).min(k.max_feed_mm_s);
                push_linear(m.from.r, m.from.z, m.to.r, m.to.z, v);
            }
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
                let mut cur = path.start;
                for mv in &path.moves {
                    match mv.kind {
                        intuicam_cam::MoveKind::Rapid => {
                            push_linear(cur.r, cur.z, mv.to.r, mv.to.z, k.traj_v);
                        }
                        intuicam_cam::MoveKind::Feed { feed } => {
                            let rpm = k.rpm_at(m.spindle.speed, 0.5 * (cur.r + mv.to.r));
                            let v = (feed * rpm / 60.0).min(k.max_feed_mm_s);
                            push_linear(cur.r, cur.z, mv.to.r, mv.to.z, v);
                        }
                        intuicam_cam::MoveKind::Thread { lead } => {
                            let rpm = k.rpm_at(m.spindle.speed, 0.5 * (cur.r + mv.to.r));
                            let v = (lead * rpm / 60.0).min(k.max_feed_mm_s);
                            push_linear(cur.r, cur.z, mv.to.r, mv.to.z, v);
                        }
                    }
                    cur = mv.to;
                }
            }
        }
    }

    let tool_change_s = (tool_changes as f64) * machine.tool_change_time;
    CycleTimeReport {
        motion_s,
        spindle_ramp_s,
        tool_change_s,
        total_s: motion_s + spindle_ramp_s + tool_change_s,
        peak_vel_mm_s,
        tool_changes,
        segments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::{read, Dialect};
    use intuicam_tooling::MachineDynamics;

    fn test_machine() -> MachineProfile {
        let mut m = MachineProfile::bench_linuxcnc();
        m.tool_change_time = 0.0;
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

    // Reference: elementary rigid-body kinematics for rest-to-rest trapezoidal and
    // triangular motion: d_crit = v²/a = 2500/500 = 5.0 mm; d = 100 mm -> t = d/v + v/a
    // = 2.10 s; d = 4.0 mm < 5.0 mm -> triangular t = 2√(d/a) = 0.178885 s, v_peak = √(a·d)
    // = 44.7214 mm/s.
    #[test]
    fn trapezoidal_and_triangular_closed_forms() {
        let (t_trap, vp_trap, tri_trap) = trapezoidal_time(100.0, 50.0, 500.0);
        assert!(!tri_trap);
        assert!((vp_trap - 50.0).abs() < 1e-12);
        assert!((t_trap - 2.10).abs() < 1e-12);

        let (t_tri, vp_tri, tri_tri) = trapezoidal_time(4.0, 50.0, 500.0);
        assert!(tri_tri);
        assert!((vp_tri - (2000.0_f64).sqrt()).abs() < 1e-12);
        assert!((t_tri - 2.0 * (4.0_f64 / 500.0).sqrt()).abs() < 1e-12);
    }

    // Reference: closed-form integral ∫ dr / (f·min(n_max, 1000·vc/(2π·r)) / 60):
    // facing from r = 20 mm to r = 10 mm at vc = 150 m/min, f = 0.2 mm/rev, D = 2500 rpm
    // stays entirely above r_clamp = 9.5493 mm, giving cruise integral 0.6π = 1.884956 s.
    #[test]
    fn css_facing_integral_matches_closed_form() {
        let (t_unaccel, vp, _) =
            css_linear_time(-10.0, 0.0, 20.0, 10.0, 150.0, 2500.0, 0.2, 50.0, 0.0);
        assert!((t_unaccel - 0.6 * PI).abs() < 1e-9, "got {t_unaccel}");
        assert!((vp - (0.2 * 1000.0 * 150.0 / (120.0 * PI * 10.0))).abs() < 1e-9);

        // Crossing r_clamp = 9.5493 mm down to r = 2 mm switches to constant 2500 rpm (8.333 mm/s).
        let r_c = 1000.0 * 150.0 / (2.0 * PI * 2500.0);
        let expected_cruise = (r_c - 2.0) / (0.2 * 2500.0 / 60.0)
            + 60.0 * PI * (20.0 * 20.0 - r_c * r_c) / (1000.0 * 150.0 * 0.2);
        let (t_cross, _, _) = css_linear_time(-18.0, 0.0, 20.0, 2.0, 150.0, 2500.0, 0.2, 50.0, 0.0);
        assert!((t_cross - expected_cruise).abs() < 1e-9);
    }

    // Reference: uniform circular motion centripetal bound v_max = √(a·R) and spindle ramp
    // time Δn / α: on R = 2 mm and a = 500 mm/s², v_max = √1000 = 31.6228 mm/s caps a
    // commanded 40 mm/s (F2400) G2 semicircle; M3 S2000 adds 1.0 s at α = 2000 rpm/s.
    #[test]
    fn arc_centripetal_cap_and_spindle_ramp() {
        let ngc = "\
G21 G18 G90 G7 G94
T1 M6 G43
G0 X0.0 Z0.0
M3 S2000
G1 X4.0 Z-2.0 F2400
G2 X4.0 Z-6.0 I0.0 K-2.0 F2400
M5
M2
";
        let prog = read(ngc, Dialect::LinuxCnc).unwrap();
        let m = test_machine();
        let rep = estimate_cycle_time(&prog, &m);
        // arc segment is index 1 (line 6, semicircle R=2, len=2π)
        let arc_seg = rep.segments[1];
        assert!((arc_seg.distance_mm - 2.0 * PI).abs() < 1e-9);
        assert!((arc_seg.peak_vel_mm_s - (1000.0_f64).sqrt()).abs() < 1e-6);
        // S0 -> S2000 at 2000 rpm/s takes 1.0 s
        assert!((rep.spindle_ramp_s - 1.0).abs() < 1e-9);
    }
}
