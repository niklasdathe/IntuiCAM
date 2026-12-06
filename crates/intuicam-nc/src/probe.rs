//! Lathe probing (`G38.2`–`G38.5`), `#5061`/`#5063`/`#5070` readback, workpiece &
//! tool-setter cycle generation, and ISO 230-10 repeatability statistics.
//!
//! No I/O; builds cleanly for `wasm32-unknown-unknown`.
//!
//! References:
//! - LinuxCNC G-code Reference, "G38.x Straight Probe" (`G38.2`–`G38.5` contact/miss and
//!   already-in-state error semantics; `#5061` X, `#5063` Z in active CS, `#5070` result).
//! - ISO 230-10:2022 §6.2 ("Measuring performance of probing systems of numerically
//!   controlled machine tools" — unidirectional repeatability and bias).

use intuicam_geom::lathe::Zr;
use intuicam_tooling::MachineProfile;
use serde::{Deserialize, Serialize};

/// Straight probe motion kind (LinuxCNC / RS274NGC `G38.2`–`G38.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProbeKind {
    /// `G38.2`: probe toward workpiece, stop on contact, error if failure.
    G38_2,
    /// `G38.3`: probe toward workpiece, stop on contact, no error if failure.
    G38_3,
    /// `G38.4`: probe away from workpiece, stop on loss of contact, error if failure.
    G38_4,
    /// `G38.5`: probe away from workpiece, stop on loss of contact, no error if failure.
    G38_5,
}

impl ProbeKind {
    /// G-code word (`"G38.2"` … `"G38.5"`).
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::G38_2 => "G38.2",
            Self::G38_3 => "G38.3",
            Self::G38_4 => "G38.4",
            Self::G38_5 => "G38.5",
        }
    }

    /// `true` for probe-toward-contact cycles (`G38.2`, `G38.3`); `false` for probe-away
    /// (`G38.4`, `G38.5`).
    #[must_use]
    pub fn toward_contact(self) -> bool {
        matches!(self, Self::G38_2 | Self::G38_3)
    }

    /// `true` when failing to reach the requested transition signals a controller error
    /// (`G38.2`, `G38.4`).
    #[must_use]
    pub fn error_on_fail(self) -> bool {
        matches!(self, Self::G38_2 | Self::G38_4)
    }
}

/// Physical contact geometry in machine coordinates `(z, x_radial)` (mm) against which a
/// virtual probe is triggered.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ProbeSurface {
    /// Half-space bounded by `Z = z` (`solid_below`: solid for `Z ≤ z`, else `Z ≥ z`).
    ZPlane {
        /// Boundary `Z` position in machine coordinates (mm).
        z: f64,
        /// `true` if material lies on `Z ≤ z` (e.g. workpiece front face looking from `+Z`).
        solid_below: bool,
    },
    /// Cylindrical/planar radial boundary at `X = r` (`solid_below`: solid for `r ≤ r_bound`).
    XRadius {
        /// Radial boundary `X` in machine coordinates (mm).
        r: f64,
        /// `true` if material lies on `r ≤ r_bound` (e.g. OD cylinder probed inward).
        solid_below: bool,
    },
    /// Axis-aligned rectangle `[z_min, z_max] × [r_min, r_max]` in machine coordinates (mm),
    /// inflated outward by `stylus_radius` (Minkowski sum with stylus disc).
    Box {
        /// Minimum `Z` (mm).
        z_min: f64,
        /// Maximum `Z` (mm).
        z_max: f64,
        /// Minimum radial `X` (mm).
        r_min: f64,
        /// Maximum radial `X` (mm).
        r_max: f64,
    },
}

impl ProbeSurface {
    /// `true` when probe centre `p` makes contact (accounting for `stylus_radius`).
    #[must_use]
    pub fn contains(self, p: Zr, stylus_radius: f64) -> bool {
        let rad = stylus_radius.max(0.0);
        match self {
            Self::ZPlane { z, solid_below } => {
                if solid_below {
                    p.z <= z + rad
                } else {
                    p.z >= z - rad
                }
            }
            Self::XRadius { r, solid_below } => {
                if solid_below {
                    p.r <= r + rad
                } else {
                    p.r >= r - rad
                }
            }
            Self::Box {
                z_min,
                z_max,
                r_min,
                r_max,
            } => {
                p.z >= z_min - rad && p.z <= z_max + rad && p.r >= r_min - rad && p.r <= r_max + rad
            }
        }
    }

    /// Closed-form segment intersection `[t_enter, t_exit] ⊆ [0, 1]` along `from → to`.
    #[must_use]
    pub fn ray_interval(self, from: Zr, to: Zr, stylus_radius: f64) -> Option<(f64, f64)> {
        let rad = stylus_radius.max(0.0);
        match self {
            Self::ZPlane { z, solid_below } => {
                let bound = if solid_below { z + rad } else { z - rad };
                slab_1d_halfspace(from.z, to.z, bound, solid_below)
            }
            Self::XRadius { r, solid_below } => {
                let bound = if solid_below { r + rad } else { r - rad };
                slab_1d_halfspace(from.r, to.r, bound, solid_below)
            }
            Self::Box {
                z_min,
                z_max,
                r_min,
                r_max,
            } => {
                let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
                clip_slab(from.z, to.z, z_min - rad, z_max + rad, &mut t0, &mut t1)?;
                clip_slab(from.r, to.r, r_min - rad, r_max + rad, &mut t0, &mut t1)?;
                (t0 <= t1 + 1e-12).then_some((t0.clamp(0.0, 1.0), t1.clamp(0.0, 1.0)))
            }
        }
    }
}

fn slab_1d_halfspace(a: f64, b: f64, bound: f64, solid_below: bool) -> Option<(f64, f64)> {
    let d = b - a;
    if d.abs() <= 1e-12 {
        let inside = if solid_below { a <= bound } else { a >= bound };
        return inside.then_some((0.0, 1.0));
    }
    let t = (bound - a) / d;
    let (lo, hi) = if solid_below {
        if d > 0.0 {
            (0.0, t)
        } else {
            (t, 1.0)
        }
    } else if d > 0.0 {
        (t, 1.0)
    } else {
        (0.0, t)
    };
    let c0 = lo.max(0.0);
    let c1 = hi.min(1.0);
    (c0 <= c1 + 1e-12).then_some((c0.clamp(0.0, 1.0), c1.clamp(0.0, 1.0)))
}

fn clip_slab(a: f64, b: f64, lo: f64, hi: f64, t0: &mut f64, t1: &mut f64) -> Option<()> {
    let d = b - a;
    if d.abs() <= 1e-12 {
        if a < lo || a > hi {
            return None;
        }
        return Some(());
    }
    let u0 = (lo - a) / d;
    let u1 = (hi - a) / d;
    let (s0, s1) = if u0 <= u1 { (u0, u1) } else { (u1, u0) };
    *t0 = t0.max(s0);
    *t1 = t1.min(s1);
    (*t0 <= *t1 + 1e-12).then_some(())
}

/// Collection of contact surfaces and probe hardware parameters.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeWorld {
    /// Contact targets in machine coordinates.
    pub surfaces: Vec<ProbeSurface>,
    /// Effective probe tip/stylus radius (mm, added outward to every surface).
    #[serde(default)]
    pub stylus_radius: f64,
    /// Optional safe stopping overtravel allowance (mm) before probe damage occurs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_overtravel_mm: Option<f64>,
}

impl ProbeWorld {
    /// `true` when probe centre `machine_pos` contacts any surface in the world.
    #[must_use]
    pub fn is_tripped(&self, machine_pos: Zr) -> bool {
        self.surfaces
            .iter()
            .any(|s| s.contains(machine_pos, self.stylus_radius))
    }

    /// Disjoint sorted parametric contact intervals `[t_lo, t_hi] ⊆ [0, 1]` along
    /// `from → to`.
    #[must_use]
    pub fn contact_intervals(&self, from: Zr, to: Zr) -> Vec<(f64, f64)> {
        let mut raw: Vec<(f64, f64)> = self
            .surfaces
            .iter()
            .filter_map(|s| s.ray_interval(from, to, self.stylus_radius))
            .collect();
        raw.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut merged: Vec<(f64, f64)> = Vec::with_capacity(raw.len());
        for (lo, hi) in raw {
            if let Some(last) = merged.last_mut() {
                if lo <= last.1 + 1e-12 {
                    last.1 = last.1.max(hi);
                    continue;
                }
            }
            merged.push((lo, hi));
        }
        merged
    }
}

/// Controller probe parameter state (`#5061`, `#5063`, `#5070`) and active offsets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProbeState {
    /// Current machine position `(z, x_radial)` (mm).
    pub machine_pos: Zr,
    /// Active work-coordinate offset `G54` `(z, x_radial)` in machine coordinates (mm).
    pub work_zero: Zr,
    /// Active tool offset `(z, x_radial)` in machine coordinates (mm).
    pub tool_offset: Zr,
    /// LinuxCNC parameter `#5061`: last probed `X` radial coordinate in active CS (mm).
    pub x_5061: f64,
    /// LinuxCNC parameter `#5063`: last probed `Z` coordinate in active CS (mm).
    pub z_5063: f64,
    /// LinuxCNC parameter `#5070`: `true` if the last probe cycle succeeded (`1`), `false` (`0`).
    pub tripped_5070: bool,
    /// Last latched machine coordinate where transition occurred.
    pub probed_machine_pos: Option<Zr>,
}

impl ProbeState {
    /// Initialises probe state at `machine_pos` under `work_zero` and `tool_offset`.
    #[must_use]
    pub fn new(machine_pos: Zr, work_zero: Zr, tool_offset: Zr) -> Self {
        Self {
            machine_pos,
            work_zero,
            tool_offset,
            x_5061: 0.0,
            z_5063: 0.0,
            tripped_5070: false,
            probed_machine_pos: None,
        }
    }

    /// Current programmed work-coordinate position `(z, x_radial)` (mm).
    #[must_use]
    pub fn work_pos(&self) -> Zr {
        self.machine_pos - self.work_zero - self.tool_offset
    }
}

/// Failure condition matching LinuxCNC `G38.x` alarm semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProbeError {
    /// Probe input was already active at start of `G38.2`.
    #[error("{} started with probe already tripped", .0.code())]
    AlreadyTripped(ProbeKind),
    /// Probe input was already clear at start of `G38.4`.
    #[error("{} started with probe already open", .0.code())]
    AlreadyClear(ProbeKind),
    /// `G38.2` reached the target without contacting any surface.
    #[error("G38.2 probe failed to make contact")]
    NoContact,
    /// `G38.4` reached the target without losing contact.
    #[error("G38.4 probe failed to break contact")]
    NoLossOfContact,
    /// Zero or negative probe feed rate.
    #[error("probe move requires positive feed")]
    ZeroFeed,
    /// Zero-length probe move.
    #[error("probe target coincides with start position")]
    ZeroDistance,
}

/// Outcome of executing a single straight probe block.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProbeStepResult {
    /// Cycle executed (`G38.2`–`G38.5`).
    pub kind: ProbeKind,
    /// `true` when the transition occurred (`#5070 = 1`); `false` on non-failing miss (`#5070 = 0`).
    pub tripped: bool,
    /// Latched / stopping position in machine coordinates (mm).
    pub stop_machine_pos: Zr,
    /// Latched point in programmed work coordinates (`#5063`, `#5061`) when triggered.
    pub probed_work_pos: Option<Zr>,
    /// Kinematic deceleration stopping distance `v² / (2·a_lim)` (mm) past trigger.
    pub overtravel_mm: f64,
    /// `true` when `overtravel_mm` exceeds `ProbeWorld::max_overtravel_mm`.
    pub overtravel_exceeded: bool,
}

/// Executes one straight probe move (`G38.2`–`G38.5`) to `target_work` at `feed_mm_min`,
/// updating `state` (`machine_pos`, `#5061`, `#5063`, `#5070`, `probed_machine_pos`).
///
/// # Errors
///
/// [`ProbeError`] matching LinuxCNC's RS274NGC `G38.x` error conditions (`AlreadyTripped`,
/// `AlreadyClear`, `NoContact`, `NoLossOfContact`, `ZeroFeed`, `ZeroDistance`).
pub fn simulate_probe(
    state: &mut ProbeState,
    kind: ProbeKind,
    target_work: Zr,
    feed_mm_min: f64,
    world: &ProbeWorld,
    machine: &MachineProfile,
) -> Result<ProbeStepResult, ProbeError> {
    if feed_mm_min <= 0.0 || !feed_mm_min.is_finite() {
        return Err(ProbeError::ZeroFeed);
    }
    let from = state.machine_pos;
    let to = target_work + state.work_zero + state.tool_offset;
    let delta = to - from;
    let dist = delta.r.hypot(delta.z);
    if dist <= 1e-9 {
        return Err(ProbeError::ZeroDistance);
    }

    let start_tripped = world.is_tripped(from);
    if (kind.toward_contact() && start_tripped) || (!kind.toward_contact() && !start_tripped) {
        if kind.error_on_fail() {
            return Err(if kind.toward_contact() {
                ProbeError::AlreadyTripped(kind)
            } else {
                ProbeError::AlreadyClear(kind)
            });
        }
        // LinuxCNC `G38.3` when already tripped and `G38.5` when already clear suppress
        // the start error, end without moving on the first servo tick, latch the start
        // position into `#5061`/`#5063`, and set `#5070 = 1`.
        let from_w = state.work_pos();
        state.x_5061 = from_w.r;
        state.z_5063 = from_w.z;
        state.tripped_5070 = true;
        state.probed_machine_pos = Some(from);
        return Ok(ProbeStepResult {
            kind,
            tripped: true,
            stop_machine_pos: from,
            probed_work_pos: Some(from_w),
            overtravel_mm: 0.0,
            overtravel_exceeded: false,
        });
    }

    let intervals = world.contact_intervals(from, to);
    let t_hit = if kind.toward_contact() {
        intervals.first().map(|&(lo, _)| lo)
    } else {
        intervals
            .first()
            .and_then(|&(_, hi)| (hi < 1.0 - 1e-12 || !world.is_tripped(to)).then_some(hi.min(1.0)))
    };

    if let Some(t) = t_hit {
        let hit_m = from + delta * t;
        let hit_w = hit_m - state.work_zero - state.tool_offset;
        let overtravel_mm = stopping_overtravel_mm(delta, dist, feed_mm_min / 60.0, machine);
        let overtravel_exceeded = world.max_overtravel_mm.is_some_and(|m| overtravel_mm > m);

        state.machine_pos = hit_m;
        state.x_5061 = hit_w.r;
        state.z_5063 = hit_w.z;
        state.tripped_5070 = true;
        state.probed_machine_pos = Some(hit_m);

        Ok(ProbeStepResult {
            kind,
            tripped: true,
            stop_machine_pos: hit_m,
            probed_work_pos: Some(hit_w),
            overtravel_mm,
            overtravel_exceeded,
        })
    } else {
        state.machine_pos = to;
        state.tripped_5070 = false;
        if kind.error_on_fail() {
            Err(if kind.toward_contact() {
                ProbeError::NoContact
            } else {
                ProbeError::NoLossOfContact
            })
        } else {
            Ok(ProbeStepResult {
                kind,
                tripped: false,
                stop_machine_pos: to,
                probed_work_pos: None,
                overtravel_mm: 0.0,
                overtravel_exceeded: false,
            })
        }
    }
}

fn stopping_overtravel_mm(delta: Zr, dist: f64, vel_mm_s: f64, machine: &MachineProfile) -> f64 {
    let Some(d) = machine.dynamics else {
        return 0.0;
    };
    let ux = delta.r.abs() / dist;
    let uz = delta.z.abs() / dist;
    let mut a_lim = d.traj_max_accel_mm_s2.unwrap_or(f64::INFINITY);
    if ux > 1e-12 {
        a_lim = a_lim.min(d.x_max_accel_mm_s2.max(1e-6) / ux);
    }
    if uz > 1e-12 {
        a_lim = a_lim.min(d.z_max_accel_mm_s2.max(1e-6) / uz);
    }
    if a_lim <= 0.0 || !a_lim.is_finite() {
        0.0
    } else {
        vel_mm_s * vel_mm_s / (2.0 * a_lim)
    }
}

/// ISO 230-10:2022 probe repeatability and systematic bias summary across repeated
/// touch-trigger measurements.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProbePerformance {
    /// Number of samples evaluated (`≥ 2`).
    pub count: usize,
    /// Sample mean (mm).
    pub mean_mm: f64,
    /// Minimum measured value (mm).
    pub min_mm: f64,
    /// Maximum measured value (mm).
    pub max_mm: f64,
    /// Observed range `max - min` (mm).
    pub range_mm: f64,
    /// Unbiased sample standard deviation `s` (mm).
    pub std_dev_mm: f64,
    /// Unidirectional expanded repeatability `2·s` (ISO 230-10:2022 §6.2, mm).
    pub expanded_repeatability_mm: f64,
    /// Signed systematic bias `mean - true_value` (mm), when reference truth is given.
    pub bias_mm: Option<f64>,
}

/// Computes ISO 230-10:2022 unidirectional probing repeatability (`2·s` and range) and
/// optional bias across `samples`. Returns `None` if fewer than 2 finite samples are given.
#[must_use]
pub fn evaluate_repeatability(
    samples: &[f64],
    true_value: Option<f64>,
) -> Option<ProbePerformance> {
    if samples.len() < 2 || samples.iter().any(|x| !x.is_finite()) {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = samples.len() as f64;
    let sum: f64 = samples.iter().sum();
    let mean_mm = sum / n;
    let min_mm = samples.iter().copied().fold(f64::INFINITY, f64::min);
    let max_mm = samples.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let var = samples
        .iter()
        .map(|&x| (x - mean_mm) * (x - mean_mm))
        .sum::<f64>()
        / (n - 1.0);
    let std_dev_mm = var.sqrt();
    Some(ProbePerformance {
        count: samples.len(),
        mean_mm,
        min_mm,
        max_mm,
        range_mm: max_mm - min_mm,
        std_dev_mm,
        expanded_repeatability_mm: 2.0 * std_dev_mm,
        bias_mm: true_value.map(|t| mean_mm - t),
    })
}

/// Two-touch `G38.2` cycle probing the workpiece front face (`Z` datum).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WorkpieceZProbe {
    /// Radial clear position `X` (radius, mm) where the probe hits the workpiece face.
    pub probe_r: f64,
    /// Safe start `Z` ahead of the face (mm, active CS).
    pub start_z: f64,
    /// Maximum travel target `Z` behind the expected face (mm, active CS).
    pub target_z: f64,
    /// Approach probe feed rate (mm/min).
    pub rough_feed: f64,
    /// Final precision probe feed rate (mm/min).
    pub fine_feed: f64,
    /// Incremental retract distance `+Z` between rough and fine touches (mm).
    pub retract_mm: f64,
}

impl WorkpieceZProbe {
    /// Emits LinuxCNC RS274NGC G-code (`G21 G18 G90 G7 G94`).
    #[must_use]
    pub fn to_linuxcnc_gcode(&self, emit_debug: bool) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        writeln!(s, "G21 G18 G90 G7 G94").unwrap();
        writeln!(s, "G0 X{:.3} Z{:.3}", 2.0 * self.probe_r, self.start_z).unwrap();
        writeln!(s, "G38.2 Z{:.3} F{:.1}", self.target_z, self.rough_feed).unwrap();
        writeln!(s, "G91 G0 Z{:.3}", self.retract_mm.abs()).unwrap();
        writeln!(s, "G90").unwrap();
        writeln!(s, "G38.2 Z{:.3} F{:.1}", self.target_z, self.fine_feed).unwrap();
        if emit_debug {
            writeln!(s, "(DEBUG, PROBE_RESULT #5061 #5063 #5070)").unwrap();
        }
        writeln!(s, "M2").unwrap();
        s
    }
}

/// Two-touch `G38.2` cycle probing an external cylinder OD (`X`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WorkpieceOdProbe {
    /// Axial `Z` position along the cylinder (mm, active CS).
    pub probe_z: f64,
    /// Safe start diameter above the bar (`X` diameter, mm).
    pub start_x_diam: f64,
    /// Maximum inward search diameter (`X` diameter, mm).
    pub target_x_diam: f64,
    /// Approach probe feed rate (mm/min).
    pub rough_feed: f64,
    /// Final precision probe feed rate (mm/min).
    pub fine_feed: f64,
    /// Incremental radial retract `+r` between rough and fine touches (mm).
    pub retract_mm: f64,
}

impl WorkpieceOdProbe {
    /// Emits LinuxCNC RS274NGC G-code (`G21 G18 G90 G7 G94`).
    #[must_use]
    pub fn to_linuxcnc_gcode(&self, emit_debug: bool) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        writeln!(s, "G21 G18 G90 G7 G94").unwrap();
        writeln!(s, "G0 X{:.3} Z{:.3}", self.start_x_diam, self.probe_z).unwrap();
        writeln!(
            s,
            "G38.2 X{:.3} F{:.1}",
            self.target_x_diam, self.rough_feed
        )
        .unwrap();
        writeln!(s, "G91 G0 X{:.3}", 2.0 * self.retract_mm.abs()).unwrap();
        writeln!(s, "G90").unwrap();
        writeln!(s, "G38.2 X{:.3} F{:.1}", self.target_x_diam, self.fine_feed).unwrap();
        if emit_debug {
            writeln!(s, "(DEBUG, PROBE_RESULT #5061 #5063 #5070)").unwrap();
        }
        writeln!(s, "M2").unwrap();
        s
    }

    /// Converts latched radial probe centre `#5061` to workpiece OD diameter (mm).
    #[must_use]
    pub fn measured_diameter(x_5061: f64, stylus_radius: f64) -> f64 {
        2.0 * (x_5061 - stylus_radius.max(0.0))
    }
}

/// Tool-setter touch-off cycle (`Z` face then `X` diameter) in machine coordinates (`G53`
/// positioning / clear CS).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolSetterProbe {
    /// Clear `Z` ahead of tool-setter Z pad (mm).
    pub z_approach: f64,
    /// Target `Z` beyond Z pad (mm).
    pub z_target: f64,
    /// Clear radial `X` aligned with tool-setter Z pad (mm).
    pub z_probe_r: f64,
    /// Clear `X` diameter above tool-setter X pad (mm).
    pub x_approach_diam: f64,
    /// Target `X` diameter beyond X pad (mm).
    pub x_target_diam: f64,
    /// Clear `Z` aligned with tool-setter X pad (mm).
    pub x_probe_z: f64,
    /// Probe feed rate (mm/min).
    pub feed: f64,
}

impl ToolSetterProbe {
    /// Emits LinuxCNC G-code probing first `Z`, then `X`.
    #[must_use]
    pub fn to_linuxcnc_gcode(&self, emit_debug: bool) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        writeln!(s, "G21 G18 G90 G7 G94").unwrap();
        writeln!(s, "G0 X{:.3} Z{:.3}", 2.0 * self.z_probe_r, self.z_approach).unwrap();
        writeln!(s, "G38.2 Z{:.3} F{:.1}", self.z_target, self.feed).unwrap();
        if emit_debug {
            writeln!(s, "(DEBUG, PROBE_Z #5061 #5063 #5070)").unwrap();
        }
        writeln!(s, "G0 Z{:.3}", self.z_approach).unwrap();
        writeln!(s, "G0 X{:.3} Z{:.3}", self.x_approach_diam, self.x_probe_z).unwrap();
        writeln!(s, "G38.2 X{:.3} F{:.1}", self.x_target_diam, self.feed).unwrap();
        if emit_debug {
            writeln!(s, "(DEBUG, PROBE_X #5061 #5063 #5070)").unwrap();
        }
        writeln!(s, "G0 X{:.3}", self.x_approach_diam).unwrap();
        writeln!(s, "M2").unwrap();
        s
    }

    /// Computes tool offset `(z_off, x_off)` from latched contact coordinate and known pad
    /// location in machine coordinates.
    #[must_use]
    pub fn compute_tool_offset(hit_machine: Zr, pad_machine: Zr) -> Zr {
        hit_machine - pad_machine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_tooling::MachineDynamics;

    fn test_machine() -> MachineProfile {
        let mut m = MachineProfile::bench_linuxcnc();
        m.dynamics = Some(MachineDynamics {
            x_max_vel_mm_s: 50.0,
            z_max_vel_mm_s: 50.0,
            traj_max_vel_mm_s: 50.0,
            x_max_accel_mm_s2: 500.0,
            z_max_accel_mm_s2: 500.0,
            traj_max_accel_mm_s2: Some(500.0),
            spindle_accel_rpm_s: None,
        });
        m
    }

    // Reference: LinuxCNC G-code Reference ("G38.2–G38.5 Straight Probe"): all 12
    // combinations of {G38.2, G38.3, G38.4, G38.5} × {already in target state, transition
    // occurs during move, transition never occurs}.
    #[test]
    fn g38_2_through_g38_5_all_twelve_outcomes() {
        let m = test_machine();
        let world = ProbeWorld {
            surfaces: vec![ProbeSurface::ZPlane {
                z: -10.0,
                solid_below: true,
            }],
            stylus_radius: 0.0,
            max_overtravel_mm: None,
        };

        // 1-2: G38.2 already tripped -> Err(AlreadyTripped); G38.3 -> ends at start, #5070 = true.
        let mut st2 = ProbeState::new(Zr::new(-12.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        assert_eq!(
            simulate_probe(
                &mut st2,
                ProbeKind::G38_2,
                Zr::new(-20.0, 5.0),
                60.0,
                &world,
                &m
            ),
            Err(ProbeError::AlreadyTripped(ProbeKind::G38_2))
        );
        let mut st3_at = ProbeState::new(Zr::new(-12.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        let r3_at = simulate_probe(
            &mut st3_at,
            ProbeKind::G38_3,
            Zr::new(-20.0, 5.0),
            60.0,
            &world,
            &m,
        )
        .unwrap();
        assert!(r3_at.tripped && st3_at.tripped_5070);
        assert!((r3_at.stop_machine_pos.z - (-12.0)).abs() < 1e-12);
        assert!((st3_at.z_5063 - (-12.0)).abs() < 1e-12);
        assert!((r3_at.overtravel_mm).abs() < 1e-12);

        // 3-4: G38.2 / G38.3 hit mid-move -> latch at z = -10.0, #5070 = true.
        for kind in [ProbeKind::G38_2, ProbeKind::G38_3] {
            let mut st = ProbeState::new(Zr::new(0.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
            let res = simulate_probe(&mut st, kind, Zr::new(-20.0, 5.0), 60.0, &world, &m).unwrap();
            assert!(res.tripped && st.tripped_5070);
            assert!((st.z_5063 - (-10.0)).abs() < 1e-12);
            assert!((st.x_5061 - 5.0).abs() < 1e-12);
        }

        // 5-6: G38.2 misses -> Err(NoContact); G38.3 misses -> Ok(tripped: false), #5070 = false.
        let mut st = ProbeState::new(Zr::new(0.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        assert_eq!(
            simulate_probe(
                &mut st,
                ProbeKind::G38_2,
                Zr::new(-5.0, 5.0),
                60.0,
                &world,
                &m
            ),
            Err(ProbeError::NoContact)
        );
        let mut st3 = ProbeState::new(Zr::new(0.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        let r3 = simulate_probe(
            &mut st3,
            ProbeKind::G38_3,
            Zr::new(-5.0, 5.0),
            60.0,
            &world,
            &m,
        )
        .unwrap();
        assert!(!r3.tripped && !st3.tripped_5070);
        assert!((st3.machine_pos.z - (-5.0)).abs() < 1e-12);

        // 7-8: G38.4 already clear -> Err(AlreadyClear); G38.5 -> ends at start, #5070 = true.
        let mut st4_clr = ProbeState::new(Zr::new(0.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        assert_eq!(
            simulate_probe(
                &mut st4_clr,
                ProbeKind::G38_4,
                Zr::new(5.0, 5.0),
                60.0,
                &world,
                &m
            ),
            Err(ProbeError::AlreadyClear(ProbeKind::G38_4))
        );
        let mut st5_clr = ProbeState::new(Zr::new(0.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        let r5_clr = simulate_probe(
            &mut st5_clr,
            ProbeKind::G38_5,
            Zr::new(5.0, 5.0),
            60.0,
            &world,
            &m,
        )
        .unwrap();
        assert!(r5_clr.tripped && st5_clr.tripped_5070);
        assert!((r5_clr.stop_machine_pos.z - 0.0).abs() < 1e-12);
        assert!((st5_clr.z_5063 - 0.0).abs() < 1e-12);
        assert!((r5_clr.overtravel_mm).abs() < 1e-12);

        // 9-10: G38.4 / G38.5 lose contact mid-move -> latch at z = -10.0, #5070 = true.
        for kind in [ProbeKind::G38_4, ProbeKind::G38_5] {
            let mut st = ProbeState::new(Zr::new(-15.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
            let res = simulate_probe(&mut st, kind, Zr::new(0.0, 5.0), 60.0, &world, &m).unwrap();
            assert!(res.tripped && st.tripped_5070);
            assert!((st.z_5063 - (-10.0)).abs() < 1e-12);
        }

        // 11-12: G38.4 never loses contact -> Err(NoLossOfContact); G38.5 -> Ok(tripped: false).
        let mut st4 = ProbeState::new(Zr::new(-20.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        assert_eq!(
            simulate_probe(
                &mut st4,
                ProbeKind::G38_4,
                Zr::new(-12.0, 5.0),
                60.0,
                &world,
                &m
            ),
            Err(ProbeError::NoLossOfContact)
        );
        let mut st5 = ProbeState::new(Zr::new(-20.0, 5.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
        let r5 = simulate_probe(
            &mut st5,
            ProbeKind::G38_5,
            Zr::new(-12.0, 5.0),
            60.0,
            &world,
            &m,
        )
        .unwrap();
        assert!(!r5.tripped && !st5.tripped_5070);
        assert!((st5.machine_pos.z - (-12.0)).abs() < 1e-12);
    }

    // Reference: closed-form box slab intersection + stylus radius inflation + stopping
    // overtravel v^2/(2a) (for feed 6000 mm/min = 100 mm/s, a = 500 mm/s^2 -> 10 mm).
    #[test]
    fn stylus_radius_box_offset_and_overtravel_safety() {
        let m = test_machine();
        let world = ProbeWorld {
            surfaces: vec![ProbeSurface::Box {
                z_min: -80.0,
                z_max: -50.0,
                r_min: 0.0,
                r_max: 15.0,
            }],
            stylus_radius: 1.5,
            max_overtravel_mm: Some(0.5),
        };
        let work_zero = Zr::new(-50.0, 0.0);
        let mut st = ProbeState::new(Zr::new(-30.0, 10.0), work_zero, Zr::new(0.0, 0.0));
        // Slow touch F60 (1 mm/s): overtravel = 1 / 1000 = 0.001 mm <= 0.5 mm.
        // Hits Z = -50 + 1.5 = -48.5 machine = +1.5 work Z.
        let slow = simulate_probe(
            &mut st,
            ProbeKind::G38_2,
            Zr::new(-10.0, 10.0),
            60.0,
            &world,
            &m,
        )
        .unwrap();
        assert!((slow.stop_machine_pos.z - (-48.5)).abs() < 1e-12);
        assert!((st.z_5063 - 1.5).abs() < 1e-12);
        assert!((slow.overtravel_mm - 0.001).abs() < 1e-9);
        assert!(!slow.overtravel_exceeded);

        // Fast touch F6000 (100 mm/s): overtravel = 100^2 / (2*500) = 10.0 mm > 0.5 mm!
        let mut fast_st = ProbeState::new(Zr::new(-30.0, 10.0), work_zero, Zr::new(0.0, 0.0));
        let fast = simulate_probe(
            &mut fast_st,
            ProbeKind::G38_2,
            Zr::new(-10.0, 10.0),
            6000.0,
            &world,
            &m,
        )
        .unwrap();
        assert!((fast.overtravel_mm - 10.0).abs() < 1e-9);
        assert!(fast.overtravel_exceeded);
    }

    // Reference: ISO 230-10:2022 §6.2 sample standard deviation s and unidirectional
    // repeatability 2·s verified against exact closed-form statistics on symmetric data
    // [19.998, 19.999, 20.000, 20.001, 20.002] (mean 20.000, s = sqrt(2.5e-6) = sqrt(10)/2 µm).
    #[test]
    fn iso_230_10_repeatability_and_bias_closed_form() {
        let samples = [19.998, 19.999, 20.000, 20.001, 20.002];
        let perf = evaluate_repeatability(&samples, Some(20.000)).unwrap();
        assert_eq!(perf.count, 5);
        assert!((perf.mean_mm - 20.0).abs() < 1e-12);
        assert!((perf.range_mm - 0.004).abs() < 1e-12);
        let expected_s = (2.5e-6_f64).sqrt();
        assert!((perf.std_dev_mm - expected_s).abs() < 1e-12);
        assert!((perf.expanded_repeatability_mm - 2.0 * expected_s).abs() < 1e-12);
        assert!(perf.bias_mm.unwrap().abs() < 1e-12);
        assert!(evaluate_repeatability(&[20.0], None).is_none());
    }
}
