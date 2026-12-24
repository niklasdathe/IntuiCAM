//! Dynamic cycle-time estimation using axis velocity/acceleration limits,
//! trapezoidal/triangular velocity profiles, circular centripetal acceleration limits,
//! closed-form `G96` constant surface speed integration, and optional spindle ramps
//! (at-speed waits and the `G95` feed following a lagging spindle).
//!
//! No I/O; builds cleanly for `wasm32-unknown-unknown`.
//!
//! References:
//! - Standard rigid-body 1D point-to-point trapezoidal / triangular kinematics.
//! - Uniform circular motion centripetal acceleration limit `v ≤ √(a_max · R)`.
//! - Exact integral of constant surface speed `n(r) = 1000·vc / (2π·r)` capped at `n_max`.

use std::f64::consts::{PI, TAU};

use intuicam_cam::ThreadCycle;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MachineProfile, ToolStationMap};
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
    /// Total of the programmed dwells (`G4`), s.
    #[serde(default)]
    pub dwell_s: f64,
    /// Time feed moves stand still waiting for the spindle to reach speed, when
    /// `spindle_accel_rpm_s` is known (s). As in LinuxCNC (`spindle.N.at-speed`), a feed
    /// move waits after a spindle start or speed change, and under `G96` after a rapid;
    /// rapids do not wait, so a spin-up during them costs nothing. The slower feed while a
    /// lagging spindle follows `G96` is in `motion_s`.
    pub spindle_ramp_s: f64,
    /// Total tool-change dwell across tool switches ([`MachineProfile::tool_change_s`], s).
    pub tool_change_s: f64,
    /// Changes by hand of tools that share a turret station
    /// ([`MachineProfile::HAND_CHANGE_S`] each), s.
    #[serde(default)]
    pub hand_change_s: f64,
    /// Grand total of the times above (s).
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

/// Speed command a `G95` linear move follows: fixed rpm or `G96` constant surface speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RevCommand {
    /// `G97 S`: fixed speed (rpm).
    Rpm(f64),
    /// `G96 S`: surface speed `vc` (m/min) clamped at `max_rpm` (rpm).
    Css {
        /// Surface speed (m/min).
        vc_m_min: f64,
        /// Speed clamp (rpm).
        max_rpm: f64,
    },
}

impl RevCommand {
    fn rpm_at(self, r: f64) -> f64 {
        match self {
            Self::Rpm(n) => n.abs(),
            Self::Css { vc_m_min, max_rpm } => {
                let ra = r.abs();
                if ra > 1e-9 {
                    (1000.0 * vc_m_min / (2.0 * PI * ra)).min(max_rpm)
                } else {
                    max_rpm
                }
            }
        }
    }
}

/// Result of [`per_rev_linear_time_with_ramp`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RampedMove {
    /// Duration (s).
    pub time_s: f64,
    /// Highest feed velocity on the move (`mm/s`).
    pub peak_vel_mm_s: f64,
    /// `true` when the axis acceleration limit decides the whole move.
    pub triangular: bool,
    /// Actual spindle speed at the end of the move (rpm).
    pub end_rpm: f64,
}

/// Duration of a straight `G95` feed move whose feed follows the **actual** spindle
/// speed, when the spindle can change speed only at `alpha_rpm_s` (rpm/s, a linear
/// ramp in both directions) and starts the move at `start_rpm`.
///
/// While the commanded speed changes no faster than `alpha_rpm_s`, the spindle tracks
/// it and the move is the constant surface speed integral of [`css_linear_time`]. Where
/// `G96` asks for more (`|dn/dt| = K·|dr/ds|·v / r²` with `K = 1000·vc/(2π)`, which
/// grows as the tool nears the axis), the spindle runs on the ramp `n(t) = n₀ ± α·t`,
/// the path follows `s(t) = f/60·(n₀·t ± α·t²/2)` (capped at `v_lim`), until the ramp
/// meets the command again. The axis acceleration term is added as in
/// [`css_linear_time`].
///
/// References: LinuxCNC `G95`/`G96` semantics (the feed per revolution is scaled by the
/// spindle speed feedback `spindle.N.speed-in`; LinuxCNC manual, G-code section `G95`,
/// and HAL `spindle` pins); the closed form of a linear speed ramp (constant angular
/// acceleration). The spindle's first-order lag (a few ms on the sim machines) is not
/// modelled.
#[must_use]
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn per_rev_linear_time_with_ramp(
    dr: f64,
    dz: f64,
    r0: f64,
    cmd: RevCommand,
    feed_mm_rev: f64,
    v_lim: f64,
    a_lim: f64,
    alpha_rpm_s: f64,
    start_rpm: f64,
) -> RampedMove {
    let dist = dr.hypot(dz);
    let r1 = r0 + dr;
    let none = RampedMove {
        time_s: 0.0,
        peak_vel_mm_s: 0.0,
        triangular: true,
        end_rpm: start_rpm,
    };
    if dist <= 1e-12 || feed_mm_rev <= 0.0 || v_lim <= 0.0 {
        return none;
    }
    let f60 = feed_mm_rev / 60.0;
    let vel = |n: f64| (f60 * n.max(0.0)).min(v_lim);
    let r_of = |s: f64| (r0 + dr * s / dist).abs();
    let n_c = |s: f64| cmd.rpm_at(r_of(s));
    let alpha = alpha_rpm_s;
    if !(alpha > 0.0 && alpha.is_finite()) {
        // instant spindle: the ideal integral
        let (t, vp, tri) = match cmd {
            RevCommand::Css { vc_m_min, max_rpm } => {
                css_linear_time(dr, dz, r0, r1, vc_m_min, max_rpm, feed_mm_rev, v_lim, a_lim)
            }
            RevCommand::Rpm(n) => trapezoidal_time(dist, vel(n), a_lim),
        };
        return RampedMove {
            time_s: t,
            peak_vel_mm_s: vp,
            triangular: tri,
            end_rpm: n_c(dist),
        };
    }
    let drds = dr.abs() / dist;
    // Rate the command asks of the spindle at radius `r` while tracking (rpm/s).
    let (k_css, cap) = match cmd {
        RevCommand::Css { vc_m_min, max_rpm } => (1000.0 * vc_m_min / (2.0 * PI), max_rpm),
        RevCommand::Rpm(n) => (0.0, n.abs()),
    };
    let r_clamp = if k_css > 0.0 {
        k_css / cap
    } else {
        f64::INFINITY
    };
    let demand = |r: f64| -> f64 {
        if k_css <= 0.0 || drds <= 1e-12 || r <= r_clamp {
            0.0
        } else {
            k_css * drds / (r * r) * vel(k_css / r)
        }
    };
    // Radius below which tracking fails (demand > alpha), above the clamp: demand falls
    // with r, so bisect.
    let r_star = if k_css > 0.0 && drds > 1e-12 && demand(r_clamp * (1.0 + 1e-12)) > alpha {
        let (mut lo, mut hi) = (r_clamp, 2.0 * r_clamp);
        while demand(hi) > alpha {
            hi *= 2.0;
        }
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if demand(mid) > alpha {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    } else {
        r_clamp
    };
    // s where the path reaches radius `r` (only meaningful when r lies on the move).
    let s_at_r = |r: f64| -> f64 {
        if dr.abs() <= 1e-15 {
            dist
        } else {
            ((r - r0.abs()) / (r1.abs() - r0.abs()) * dist).clamp(0.0, dist)
        }
    };
    let inward = r1.abs() < r0.abs();

    let mut s = 0.0_f64;
    let mut n = start_rpm.max(0.0);
    let mut t = 0.0_f64;
    let v_start = vel(n);
    let mut v_peak = v_start;
    let tol = |x: f64| 1e-9 * x.abs().max(1.0);
    for _ in 0..64 {
        if s >= dist - 1e-12 {
            break;
        }
        let nc = n_c(s);
        let r = r_of(s);
        let tracking_ok = k_css <= 0.0
            || r_star <= r_clamp
            || dr.abs() <= 1e-15
            || if inward {
                r > r_star + tol(r_star) || r <= r_clamp
            } else {
                r < r_clamp - tol(r_clamp) || r >= r_star
            };
        if (n - nc).abs() <= tol(nc) && tracking_ok {
            // tracking: up to where the demand first exceeds alpha
            let s_exit = if k_css <= 0.0 || r_star <= r_clamp || dr.abs() <= 1e-15 {
                dist
            } else if inward {
                if r >= r_star {
                    s_at_r(r_star)
                } else {
                    dist // at or below the clamp: stays clamped
                }
            } else if r <= r_clamp {
                s_at_r(r_clamp)
            } else {
                dist
            };
            let s_exit = s_exit.max(s);
            let seg = s_exit - s;
            if seg > 1e-12 {
                let dt = match cmd {
                    RevCommand::Css { vc_m_min, max_rpm } => {
                        let ra = r0 + dr * s / dist;
                        let rb = r0 + dr * s_exit / dist;
                        let k = seg / dist;
                        css_linear_time(
                            rb - ra,
                            dz * k,
                            ra,
                            rb,
                            vc_m_min,
                            max_rpm,
                            feed_mm_rev,
                            v_lim,
                            0.0,
                        )
                        .0
                    }
                    RevCommand::Rpm(_) => seg / vel(nc).max(1e-12),
                };
                t += dt;
            }
            v_peak = v_peak.max(vel(nc)).max(vel(n_c(s_exit)));
            s = s_exit;
            n = n_c(s);
            continue;
        }
        // lag regime: linear ramp towards the command
        let sigma = if (n - nc).abs() <= tol(nc) {
            // on the command where it outruns the spindle: CSS speeds up inwards
            if inward {
                1.0
            } else {
                -1.0
            }
        } else if nc > n {
            1.0
        } else {
            -1.0
        };
        let n_v = v_lim / f60; // speed at which the feed reaches v_lim
                               // distance travelled after time tau on the ramp
        let ramp_s = |tau: f64| -> f64 {
            if sigma > 0.0 {
                if n >= n_v {
                    v_lim * tau
                } else {
                    let tv = (n_v - n) / alpha;
                    if tau <= tv {
                        f60 * (n * tau + 0.5 * alpha * tau * tau)
                    } else {
                        f60 * (n * tv + 0.5 * alpha * tv * tv) + v_lim * (tau - tv)
                    }
                }
            } else if n <= n_v {
                let u = tau.min(n / alpha);
                f60 * (n * u - 0.5 * alpha * u * u)
            } else {
                let tv = (n - n_v) / alpha;
                if tau <= tv {
                    v_lim * tau
                } else {
                    let u = tau - tv;
                    v_lim * tv + f60 * (n_v * u - 0.5 * alpha * u * u)
                }
            }
        };
        // time to finish the move on the ramp (bisection on the monotone ramp_s)
        let remaining = dist - s;
        let t_max_dec = if sigma < 0.0 {
            n / alpha
        } else {
            f64::INFINITY
        };
        let mut hi = 1e-3_f64;
        while hi < t_max_dec && ramp_s(hi) < remaining && hi < 1e7 {
            hi *= 2.0;
        }
        let (mut lo_t, mut hi_t) = (0.0, hi.min(t_max_dec));
        for _ in 0..200 {
            let mid = 0.5 * (lo_t + hi_t);
            if ramp_s(mid) < remaining {
                lo_t = mid;
            } else {
                hi_t = mid;
            }
        }
        let t_end = hi_t;
        // first meeting with the command: sigma·(n_c(s(t)) − n(t)) ≤ 0
        let gap = |tau: f64| sigma * (n_c(s + ramp_s(tau)) - (n + sigma * alpha * tau));
        let steps = 512;
        let mut t_meet = None;
        let mut prev = 0.0;
        for i in 1..=steps {
            let tau = t_end * f64::from(i) / f64::from(steps);
            if gap(tau) <= 0.0 {
                let (mut a, mut b) = (prev, tau);
                for _ in 0..200 {
                    let m = 0.5 * (a + b);
                    if gap(m) <= 0.0 {
                        b = m;
                    } else {
                        a = m;
                    }
                }
                t_meet = Some(b);
                break;
            }
            prev = tau;
        }
        let tau = t_meet.unwrap_or(t_end);
        let ds = ramp_s(tau).min(remaining);
        let n_new = n + sigma * alpha * tau;
        v_peak = v_peak.max(vel(n_new));
        t += tau;
        s += ds;
        n = if t_meet.is_some() { n_c(s) } else { n_new };
        if t_meet.is_none() {
            break;
        }
    }
    let v_end = vel(n);
    if a_lim <= 0.0 || !a_lim.is_finite() {
        return RampedMove {
            time_s: t,
            peak_vel_mm_s: v_peak,
            triangular: false,
            end_rpm: n,
        };
    }
    let min_ramp_dist = 0.5 * (v_start * v_start + v_end * v_end) / a_lim;
    if dist < min_ramp_dist {
        let (tt, vp, tri) = trapezoidal_time(dist, v_peak, a_lim);
        return RampedMove {
            time_s: tt,
            peak_vel_mm_s: vp,
            triangular: tri,
            end_rpm: n,
        };
    }
    RampedMove {
        time_s: t + 0.5 * (v_start + v_end) / a_lim,
        peak_vel_mm_s: v_peak,
        triangular: false,
        end_rpm: n,
    }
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
pub fn estimate_cycle_time(program: &NcProgram, machine: &MachineProfile) -> CycleTimeReport {
    estimate_cycle_time_at(program, machine, &ToolStationMap::default())
}

/// [`estimate_cycle_time`] with the turret station of each tool known: a tool change then
/// takes as long as the stations the turret passes ([`MachineProfile::tool_change_s`]).
/// Where two tools of the program share a station, the operator changes one for the other
/// by hand ([`ToolStationMap::hand_changes`]).
#[must_use]
pub fn estimate_cycle_time_at(
    program: &NcProgram,
    machine: &MachineProfile,
    stations: &ToolStationMap,
) -> CycleTimeReport {
    walk(program, machine, stations, None)
}

/// The path of one timed segment in the `(z, r)` half-plane.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SegmentPath {
    /// A straight move.
    Line {
        /// Start.
        from: Zr,
        /// End.
        to: Zr,
    },
    /// A circular move.
    Arc {
        /// Start.
        from: Zr,
        /// End.
        to: Zr,
        /// Centre.
        centre: Zr,
        /// `G2` when `true`, as the program reads it.
        clockwise: bool,
        /// Swept angle, rad, positive.
        sweep: f64,
    },
}

impl SegmentPath {
    /// Start point.
    #[must_use]
    pub fn from(&self) -> Zr {
        match *self {
            SegmentPath::Line { from, .. } | SegmentPath::Arc { from, .. } => from,
        }
    }

    /// End point.
    #[must_use]
    pub fn to(&self) -> Zr {
        match *self {
            SegmentPath::Line { to, .. } | SegmentPath::Arc { to, .. } => to,
        }
    }

    /// The point a fraction `u ∈ [0, 1]` of the way along the path (by length).
    #[must_use]
    pub fn point_at(&self, u: f64) -> Zr {
        let u = u.clamp(0.0, 1.0);
        match *self {
            SegmentPath::Line { from, to } => {
                Zr::new(from.z + (to.z - from.z) * u, from.r + (to.r - from.r) * u)
            }
            SegmentPath::Arc {
                from,
                to,
                centre,
                clockwise,
                sweep,
            } => {
                let ra = from.distance(centre);
                let rb = to.distance(centre);
                let a0 = (from.r - centre.r).atan2(from.z - centre.z);
                let a = if clockwise {
                    a0 - sweep * u
                } else {
                    a0 + sweep * u
                };
                let rad = ra + (rb - ra) * u;
                Zr::new(centre.z + rad * a.cos(), centre.r + rad * a.sin())
            }
        }
    }
}

/// What [`walk`] reports, in program order, beside the totals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Step {
    /// One timed segment of motion `motion`.
    Move {
        motion: usize,
        path: SegmentPath,
        timing: SegmentTiming,
        /// Commanded spindle speed in the middle of the segment, rpm (0 when stopped).
        rpm: f64,
    },
    /// The slides stand still before motion `motion`.
    Wait {
        motion: usize,
        /// Program line.
        line: usize,
        kind: WaitKind,
        secs: f64,
        /// Spindle speed at the start and the end of the wait, rpm.
        rpm: (f64, f64),
    },
}

/// Why the slides stand still.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitKind {
    /// A tool change (`MachineProfile::tool_change_s`).
    ToolChange,
    /// A feed move waits for the spindle to reach its speed (LinuxCNC `spindle.N.at-speed`).
    SpindleAtSpeed,
    /// A programmed dwell (`G4`).
    Dwell,
    /// The slides stand still in a recorded run (a stop, a tool change, a wait).
    Standstill,
}

/// [`estimate_cycle_time`], also recording every timed step into `rec`.
#[allow(clippy::too_many_lines)]
pub(crate) fn walk(
    program: &NcProgram,
    machine: &MachineProfile,
    stations: &ToolStationMap,
    mut rec: Option<&mut Vec<Step>>,
) -> CycleTimeReport {
    let k = Kinematics::from_machine(machine);
    let mut segments = Vec::new();
    let mut motion_s = 0.0;
    let mut peak_vel_mm_s: f64 = 0.0;
    let mut spindle_ramp_s = 0.0;
    let alpha = k.spindle_accel.filter(|a| *a > 0.0 && a.is_finite());
    // Actual spindle speed (rpm) and LinuxCNC's "wait for at-speed before the next feed
    // move" flag (set by a spindle start or speed change, and by a rapid under G96).
    let mut actual_rpm = 0.0_f64;
    let mut wait_next_feed = false;
    let mut last_spindle: Option<(bool, Option<SpindleSpeed>)> = None;
    let mut tool_changes = 0usize;
    let mut tool_change_s = 0.0;
    let mut last_tool: Option<u32> = None;
    #[allow(clippy::cast_precision_loss)]
    let hand_change_s = MachineProfile::HAND_CHANGE_S
        * stations
            .hand_changes(program.motions.iter().filter_map(|m| m.tool))
            .len() as f64;

    let dwell_s: f64 = program.dwells.iter().map(|d| d.seconds).sum();
    let mut dwells = program.dwells.iter().peekable();

    for (mi, m) in program.motions.iter().enumerate() {
        while let Some(d) = dwells.next_if(|d| d.after_motions <= mi) {
            if let Some(r) = rec.as_deref_mut() {
                r.push(Step::Wait {
                    motion: mi,
                    line: d.line,
                    kind: WaitKind::Dwell,
                    secs: d.seconds,
                    rpm: (actual_rpm, actual_rpm),
                });
            }
        }
        if let Some(t) = m.tool {
            if last_tool != Some(t) {
                tool_changes += 1;
                let secs = machine.tool_change_s(
                    last_tool.and_then(|l| stations.pocket_of(l)),
                    stations.pocket_of(t),
                );
                tool_change_s += secs;
                if let Some(r) = rec.as_deref_mut() {
                    r.push(Step::Wait {
                        motion: mi,
                        line: m.line,
                        kind: WaitKind::ToolChange,
                        secs,
                        rpm: (actual_rpm, actual_rpm),
                    });
                }
                last_tool = Some(t);
            }
        }
        let state = (m.spindle.running, m.spindle.speed);
        if last_spindle != Some(state) {
            wait_next_feed = true;
            last_spindle = Some(state);
        }
        let cmd_at = |r: f64| {
            if m.spindle.running {
                k.rpm_at(m.spindle.speed, r)
            } else {
                0.0
            }
        };
        let is_feed = !matches!(m.kind, MotionKind::Rapid);
        if is_feed && wait_next_feed {
            let target = cmd_at(m.from.r);
            if let Some(a) = alpha {
                spindle_ramp_s += (target - actual_rpm).abs() / a;
                if let Some(r) = rec.as_deref_mut() {
                    r.push(Step::Wait {
                        motion: mi,
                        line: m.line,
                        kind: WaitKind::SpindleAtSpeed,
                        secs: (target - actual_rpm).abs() / a,
                        rpm: (actual_rpm, target),
                    });
                }
            }
            actual_rpm = target;
            wait_next_feed = false;
        }
        if alpha.is_none() {
            actual_rpm = cmd_at(m.from.r);
        }
        let css_active = matches!(m.spindle.speed, Some(SpindleSpeed::Css { .. }));
        let start_rpm = actual_rpm;
        let mut end_rpm: Option<f64> = None;
        let mut motion_time = 0.0_f64;

        let mut push_seg =
            |path: SegmentPath, dist: f64, time_s: f64, v_peak: f64, triangular: bool| {
                motion_s += time_s;
                motion_time += time_s;
                peak_vel_mm_s = peak_vel_mm_s.max(v_peak);
                let timing = SegmentTiming {
                    line: m.line,
                    distance_mm: dist,
                    time_s,
                    peak_vel_mm_s: v_peak,
                    triangular,
                };
                segments.push(timing);
                if let Some(r) = rec.as_deref_mut() {
                    r.push(Step::Move {
                        motion: mi,
                        path,
                        timing,
                        rpm: cmd_at(0.5 * (path.from().r + path.to().r)),
                    });
                }
            };

        let mut push_linear = |from_r: f64, from_z: f64, to_r: f64, to_z: f64, kind_vel: f64| {
            let dr = to_r - from_r;
            let dz = to_z - from_z;
            let (dist, v_axis, a_lim) = k.linear_bounds(dr, dz);
            if dist <= 1e-12 {
                return;
            }
            let (t, vp, tri) = trapezoidal_time(dist, kind_vel.min(v_axis), a_lim);
            let path = SegmentPath::Line {
                from: Zr::new(from_z, from_r),
                to: Zr::new(to_z, to_r),
            };
            push_seg(path, dist, t, vp, tri);
        };

        match m.kind {
            MotionKind::Rapid => {
                let (dist, v_axis, a_lim) = k.linear_bounds(m.to.r - m.from.r, m.to.z - m.from.z);
                if dist > 1e-12 {
                    let (t, vp, tri) = trapezoidal_time(dist, v_axis, a_lim);
                    push_seg(
                        SegmentPath::Line {
                            from: m.from,
                            to: m.to,
                        },
                        dist,
                        t,
                        vp,
                        tri,
                    );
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
                            push_seg(
                                SegmentPath::Line {
                                    from: m.from,
                                    to: m.to,
                                },
                                dist,
                                t,
                                vp,
                                tri,
                            );
                        }
                        (FeedMode::PerRevolution, Some(SpindleSpeed::Css { vc, max_rpm }))
                            if m.spindle.running =>
                        {
                            let cap = max_rpm.unwrap_or(k.eff_max_rpm).min(k.eff_max_rpm);
                            let v_cap = v_axis.min(k.max_feed_mm_s);
                            if let Some(a) = alpha {
                                let rm = per_rev_linear_time_with_ramp(
                                    dr,
                                    dz,
                                    m.from.r,
                                    RevCommand::Css {
                                        vc_m_min: vc,
                                        max_rpm: cap.max(1.0),
                                    },
                                    feed,
                                    v_cap,
                                    a_lim,
                                    a,
                                    start_rpm,
                                );
                                end_rpm = Some(rm.end_rpm);
                                push_seg(
                                    SegmentPath::Line {
                                        from: m.from,
                                        to: m.to,
                                    },
                                    dist,
                                    rm.time_s,
                                    rm.peak_vel_mm_s,
                                    rm.triangular,
                                );
                            } else {
                                let (t, vp, tri) = css_linear_time(
                                    dr, dz, m.from.r, m.to.r, vc, cap, feed, v_cap, a_lim,
                                );
                                push_seg(
                                    SegmentPath::Line {
                                        from: m.from,
                                        to: m.to,
                                    },
                                    dist,
                                    t,
                                    vp,
                                    tri,
                                );
                            }
                        }
                        (FeedMode::PerRevolution, speed) => {
                            let rpm = if m.spindle.running {
                                k.rpm_at(speed, 0.5 * (m.from.r + m.to.r))
                            } else {
                                0.0
                            };
                            let v_cap = v_axis.min(k.max_feed_mm_s);
                            match alpha {
                                Some(a) if (start_rpm - rpm).abs() > 1e-9 * rpm.max(1.0) => {
                                    let rm = per_rev_linear_time_with_ramp(
                                        dr,
                                        dz,
                                        m.from.r,
                                        RevCommand::Rpm(rpm),
                                        feed,
                                        v_cap,
                                        a_lim,
                                        a,
                                        start_rpm,
                                    );
                                    end_rpm = Some(rm.end_rpm);
                                    push_seg(
                                        SegmentPath::Line {
                                            from: m.from,
                                            to: m.to,
                                        },
                                        dist,
                                        rm.time_s,
                                        rm.peak_vel_mm_s,
                                        rm.triangular,
                                    );
                                }
                                _ => {
                                    let v = (feed * rpm / 60.0).min(v_cap);
                                    let (t, vp, tri) = trapezoidal_time(dist, v, a_lim);
                                    push_seg(
                                        SegmentPath::Line {
                                            from: m.from,
                                            to: m.to,
                                        },
                                        dist,
                                        t,
                                        vp,
                                        tri,
                                    );
                                }
                            }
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
                let ang = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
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
                    let path = SegmentPath::Arc {
                        from: m.from,
                        to: m.to,
                        centre,
                        clockwise,
                        sweep,
                    };
                    push_seg(path, dist, t, vp, tri);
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
                        // (a threading cycle has none)
                        intuicam_cam::MoveKind::Dwell { .. } => {}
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

        // the spindle keeps ramping towards the command while the slides move
        let target_end = cmd_at(m.to.r);
        actual_rpm = match (alpha, end_rpm) {
            (_, Some(n)) => n,
            (Some(a), None) => {
                let step = a * motion_time;
                if target_end > start_rpm {
                    (start_rpm + step).min(target_end)
                } else {
                    (start_rpm - step).max(target_end)
                }
            }
            (None, None) => target_end,
        };
        if matches!(m.kind, MotionKind::Rapid) && css_active && m.spindle.running {
            wait_next_feed = true;
        }
    }

    CycleTimeReport {
        motion_s,
        dwell_s,
        spindle_ramp_s,
        tool_change_s,
        hand_change_s,
        total_s: motion_s + dwell_s + spindle_ramp_s + tool_change_s + hand_change_s,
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

    const K150: f64 = 1000.0 * 150.0 / (2.0 * PI);

    // Reference: closed form of a linear spindle ramp (constant angular acceleration α):
    // while tracking G96 (n = K/r, K = 1000·vc/2π) the spindle is asked for
    // |dn/dt| = f·K²/(60·r³), which exceeds α below r* = (f·K²/(60·α))^(1/3). From there
    // n(t) = n* + α·t and s(t) = f/60·(n*·t + α·t²/2) until n reaches the D clamp, then
    // the move runs at the clamp. Facing Ø40 → Ø4, vc 150 m/min, f 0.2, D2500, α 1500.
    #[test]
    fn css_facing_with_linear_spindle_ramp_matches_closed_form() {
        let (f, cap, alpha) = (0.2, 2500.0, 1500.0);
        let r_star = (f * K150 * K150 / (60.0 * alpha)).cbrt();
        let n_star = K150 / r_star;
        let r_clamp = K150 / cap;
        assert!(r_star > r_clamp); // the spindle does fall behind before the clamp
        let t_track = 60.0 * PI * (20.0 * 20.0 - r_star * r_star) / (1000.0 * 150.0 * f);
        let t_ramp = (cap - n_star) / alpha;
        let d_ramp = f / 60.0 * (n_star * t_ramp + 0.5 * alpha * t_ramp * t_ramp);
        let r_e = r_star - d_ramp;
        assert!(r_e < r_clamp && r_e > 2.0);
        let t_cap = (r_e - 2.0) / (f * cap / 60.0);
        let expected = t_track + t_ramp + t_cap;

        let cmd = RevCommand::Css {
            vc_m_min: 150.0,
            max_rpm: cap,
        };
        let rm =
            per_rev_linear_time_with_ramp(-18.0, 0.0, 20.0, cmd, f, 1e9, 0.0, alpha, K150 / 20.0);
        assert!(
            (rm.time_s - expected).abs() < 1e-9,
            "{} vs {expected}",
            rm.time_s
        );
        assert!((rm.end_rpm - cap).abs() < 1e-9);
        // the ideal spindle is faster by the lag alone
        let (ideal, _, _) = css_linear_time(-18.0, 0.0, 20.0, 2.0, 150.0, cap, f, 1e9, 0.0);
        assert!(rm.time_s > ideal);
    }

    // Reference: the same closed form outwards. From r = 2 mm at the D2500 clamp the
    // command starts to fall at r_clamp = K/2500, faster than α = 1500 rpm/s can follow;
    // the spindle runs down n(t) = 2500 − α·t over s(t) = f/60·(2500·t − α·t²/2) until
    // n(t) = K/(r_clamp + s(t)) (solved here by Newton's method on that equation alone),
    // then tracks G96 (∫ 2π·r·60/(1000·vc·f) dr) to r = 20 mm.
    #[test]
    fn css_outward_with_linear_spindle_ramp_matches_closed_form() {
        let (f, cap, alpha) = (0.2, 2500.0, 1500.0);
        let r_c = K150 / cap;
        let s_of = |t: f64| f / 60.0 * (cap * t - 0.5 * alpha * t * t);
        let g = |t: f64| (cap - alpha * t) * (r_c + s_of(t)) - K150;
        let dg =
            |t: f64| -alpha * (r_c + s_of(t)) + (cap - alpha * t) * f / 60.0 * (cap - alpha * t);
        let mut tm = 0.4; // the root past t = 0 (g changes sign between 0.35 s and 0.4 s)
        for _ in 0..100 {
            tm -= g(tm) / dg(tm);
        }
        assert!(g(tm).abs() < 1e-9 && tm > 0.3);
        let r_m = r_c + s_of(tm);
        assert!(r_m < 20.0);
        let expected = (r_c - 2.0) / (f * cap / 60.0)
            + tm
            + 60.0 * PI * (20.0 * 20.0 - r_m * r_m) / (1000.0 * 150.0 * f);
        let rm = per_rev_linear_time_with_ramp(
            18.0,
            0.0,
            2.0,
            RevCommand::Css {
                vc_m_min: 150.0,
                max_rpm: cap,
            },
            f,
            1e9,
            0.0,
            alpha,
            cap,
        );
        assert!(
            (rm.time_s - expected).abs() < 1e-9,
            "{} vs {expected}",
            rm.time_s
        );
        assert!((rm.end_rpm - K150 / 20.0).abs() < 1e-6);
    }

    // Reference: LinuxCNC HAL pin `spindle.N.at-speed` (LinuxCNC manual, motion
    // component): motion waits for it before the first feed move after a spindle start
    // or speed change, and under CSS at every rapid-to-feed transition; rapids do not
    // wait, so a spin-up overlaps them. Linear ramp: 0 → 1000 rpm at 2000 rpm/s = 0.5 s.
    #[test]
    fn spindle_ramp_waits_before_feed_but_overlaps_rapids() {
        let m = test_machine();
        let direct = "G21 G18 G90 G7 G95\nT1 M6\nG0 X20 Z1\nM3 S1000\nG1 Z-10 F0.1\nM2\n";
        let rep = estimate_cycle_time(&read(direct, Dialect::LinuxCnc).unwrap(), &m);
        assert!((rep.spindle_ramp_s - 0.5).abs() < 1e-12);
        // a 100 mm rapid (2.1 s) after M3 hides the 0.5 s spin-up
        let hidden =
            "G21 G18 G90 G7 G95\nT1 M6\nG0 X20 Z1\nM3 S1000\nG0 Z101\nG0 Z1\nG1 Z-10 F0.1\nM2\n";
        let rep = estimate_cycle_time(&read(hidden, Dialect::LinuxCnc).unwrap(), &m);
        assert!(rep.spindle_ramp_s.abs() < 1e-12);
        // G96: a rapid to Ø10 asks for 4775 rpm (capped 2500) and the feed waits for the rest
        let css = "G21 G18 G90 G7 G95\nT1 M6\nG0 X40 Z1\nG96 S150 D2500 M3\nG1 Z0 F0.1\nG0 X10\nG1 Z-1\nM2\n";
        let rep = estimate_cycle_time(&read(css, Dialect::LinuxCnc).unwrap(), &m);
        let start = K150 / 20.0;
        // first feed: 0 -> start; the rapid (15 mm, 0.6 s) ramps by 1200 rpm, the rest waits
        let rapid_t = trapezoidal_time(15.0, 50.0, 500.0).0;
        let after_rapid = (start + 2000.0 * rapid_t).min(2500.0);
        let expected = start / 2000.0 + (2500.0 - after_rapid) / 2000.0;
        assert!(
            (rep.spindle_ramp_s - expected).abs() < 1e-9,
            "{} vs {expected}",
            rep.spindle_ramp_s
        );
    }
}
