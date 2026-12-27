//! Lathe profiles: what the machine can do, configured once.
//!
//! Axes per ISO 841 / DIN 66217: `Z` along the spindle, `X` radial. A value no
//! published source could be checked for is marked **unverified** where it is set.

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::centre::LiveCentre;
use crate::tailstock::Tailstock;

/// The axis a turret indexes about, relative to the machine axes (ISO 841).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IndexAxis {
    /// Parallel to `Z`: a disc or drum turret, tools on its face and rim (slant-bed
    /// lathes, the Haas Desktop Lathe).
    ParallelToZ,
    /// Perpendicular to `X` and `Z`: a toolpost-style turret on the cross slide, as on
    /// bench lathes.
    Perpendicular,
}

/// How the lathe holds its tools and changes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolChanger {
    /// An indexing turret: the program changes tools (`T`, LinuxCNC `M6`).
    Turret {
        /// Stations.
        stations: u32,
        /// The axis it indexes about.
        index_axis: IndexAxis,
    },
    /// A toolpost the operator indexes or reloads by hand: a four-way post
    /// (`positions: 4`), or a block holding one tool (`positions: 1`). Every tool
    /// change stops the program for the operator.
    Toolpost {
        /// Tools held at once.
        positions: u32,
    },
    /// A gang plate: tools side by side on the cross slide, changed by moving to them.
    Gang {
        /// Tool slots.
        slots: u32,
    },
}

impl Default for ToolChanger {
    /// An eight-station turret, the standard configuration.
    fn default() -> Self {
        Self::Turret {
            stations: 8,
            index_axis: IndexAxis::Perpendicular,
        }
    }
}

impl ToolChanger {
    /// Tools held at once.
    #[must_use]
    pub fn stations(&self) -> u32 {
        match *self {
            Self::Turret { stations, .. } => stations,
            Self::Toolpost { positions } => positions,
            Self::Gang { slots } => slots,
        }
    }

    /// `true` when the program changes tools without the operator.
    #[must_use]
    pub fn automatic(&self) -> bool {
        !matches!(self, Self::Toolpost { .. })
    }

    /// `true` for an indexing turret, whose stations a tool set can be made for
    /// ([`crate::ToolLibrary::stations`]).
    #[must_use]
    pub fn is_turret(&self) -> bool {
        matches!(self, Self::Turret { .. })
    }

    /// Display text: "6-station turret", "1-position toolpost", "5-slot gang plate".
    #[must_use]
    pub fn label(&self) -> String {
        match *self {
            Self::Turret { stations, .. } => format!("{stations}-station turret"),
            Self::Toolpost { positions } => {
                format!("{positions}-position toolpost (manual change)")
            }
            Self::Gang { slots } => format!("{slots}-slot gang plate"),
        }
    }
}

/// Machine-coordinate soft limits along one axis (mm, ISO 841).
///
/// Matches LinuxCNC's `[AXIS_X]` / `[AXIS_Z]` `MIN_LIMIT` and `MAX_LIMIT`
/// (radial for `X`, axial for `Z`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxisLimits {
    /// Minimum machine coordinate (mm).
    pub min: f64,
    /// Maximum machine coordinate (mm).
    pub max: f64,
}

impl AxisLimits {
    /// Limits `[min, max]`, ordering the two endpoints if reversed.
    #[must_use]
    pub fn new(min: f64, max: f64) -> Self {
        Self {
            min: min.min(max),
            max: min.max(max),
        }
    }

    /// Total stroke `max - min` (mm).
    #[must_use]
    pub fn stroke(self) -> f64 {
        (self.max - self.min).max(0.0)
    }

    /// `true` when `value` lies within `[min - tol, max + tol]`.
    #[must_use]
    pub fn contains(self, value: f64, tol: f64) -> bool {
        value >= self.min - tol && value <= self.max + tol
    }

    /// Distance (mm) `value` lies outside `[min, max]`, or `0.0` when inside.
    #[must_use]
    pub fn violation(self, value: f64) -> f64 {
        if value < self.min {
            self.min - value
        } else if value > self.max {
            value - self.max
        } else {
            0.0
        }
    }
}

/// Strokes of the slides (mm): `x` radial, `z` along the spindle (ISO 841).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Travel {
    /// Cross-slide stroke (mm, radial).
    pub x: f64,
    /// Carriage stroke (mm, along the spindle).
    pub z: f64,
    /// Machine-coordinate soft limits on X (radial, mm), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_limits: Option<AxisLimits>,
    /// Machine-coordinate soft limits on Z (axial, mm), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z_limits: Option<AxisLimits>,
}

impl Travel {
    /// Travel from known machine-coordinate soft limits on both axes.
    #[must_use]
    pub fn from_limits(x_limits: AxisLimits, z_limits: AxisLimits) -> Self {
        Self {
            x: x_limits.stroke(),
            z: z_limits.stroke(),
            x_limits: Some(x_limits),
            z_limits: Some(z_limits),
        }
    }
}

/// Radial projection of the turret or toolpost body relative to the active tool's
/// mount point, in the lathe half-plane `(z, r)` (ISO 841).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurretEnvelope {
    /// Closed polygon `(z, r)` (mm) of the turret or toolpost body.
    pub body: Vec<Zr>,
    /// Swept clearance radius (mm) needed around the turret axis when indexing.
    #[serde(default)]
    pub index_clearance_radius: f64,
}

/// Time of a tool change on a turret that always turns the same way, by the number of
/// stations it passes: `base_s + n · per_station_s`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolIndexing {
    /// Unlocking, lifting, seating and locking (s): what every change costs.
    pub base_s: f64,
    /// Turning on by one station (s).
    pub per_station_s: f64,
}

/// Where a turret that indexes about an axis parallel to `Z` holds its tools. Lengths in
/// mm; `z` is counted from the turret's tool plane, positive away from the chuck.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TurretGeometry {
    /// From the index axis to the cutting corner of an outside tool.
    pub tip_radius: f64,
    /// From the index axis to the axis of a bore for bars and drills.
    pub bore_radius: f64,
    /// The slot face the back of an outside tool's shank lies on.
    pub slot_floor_z: f64,
    /// The disc's front face, which the collar of a sleeve or chuck in a bore meets.
    pub face_z: f64,
}

/// A stop in a station of the turret, for setting how far the bar stands out of the chuck: a
/// pin along `Z` in a square shank, brought to a fixed place. The operator pulls the bar out
/// against it and clamps the chuck. Lengths in mm.
///
/// The tool's reference point is the middle of the pin's front face; it is set in the tool
/// table like any tool's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarStop {
    /// Its tool number.
    pub tool: u32,
    /// Its name in the program and on the screen.
    pub name: String,
    /// The station that holds it.
    pub station: u32,
    /// How far the pin's face stands in front of the turret's tool plane, towards the chuck.
    pub reach: f64,
    /// Radius of the face.
    pub face_radius: f64,
    /// Half the side of the square shank.
    pub shank_half: f64,
    /// From the outer end of the shank to the pin's axis.
    pub pin_in: f64,
    /// The shank's length.
    pub shank_length: f64,
    /// Farthest out of the jaws the slide can still stand the face, with room to back off.
    pub max_stick_out: f64,
}

/// A part that rides on the `X` slide and can come near the work: its outlines seen along
/// `Z`, slab by slab.
///
/// Frame: ISO 841, mm, slides at pose zero (tool tip on the spindle axis at `x = 0`, tool
/// plane at `z = 0`), `x` away from the spindle axis, station 1 at the work.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SlidePart {
    /// Its name in the lathe's own CAD.
    pub part: String,
    /// Whether it turns with the turret's disc: back by one station's angle about the
    /// index axis per station further.
    pub turns: bool,
    /// The slabs, in rising `z`.
    pub slabs: Vec<SlideSlab>,
}

/// One slab of a [`SlidePart`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SlideSlab {
    /// From and to.
    pub z: [f64; 2],
    /// Closed outlines `[x, y]` that hold everything of the part in the slab.
    pub outlines: Vec<Vec<[f64; 2]>>,
}

/// Spindle motor torque–speed curve: constant torque `max_torque_nm` below
/// [`Self::base_rpm`], transitioning smoothly along `P = 2π·n·M` to constant rated
/// power above [`Self::base_rpm`], scaled by mechanical efficiency `η`.
///
/// Reference: ISO 80000-4 / DIN 1301 (`P = 2π·n·M / 60 000` with `P` in kW, `n` in rpm,
/// `M` in N·m).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpindleEnvelope {
    /// Base speed (rpm) where rated torque meets rated power.
    pub base_rpm: f64,
    /// Peak continuous spindle torque (N·m) below `base_rpm`.
    pub max_torque_nm: f64,
    /// Drive-train mechanical efficiency factor in `(0, 1]`.
    pub efficiency: f64,
}

impl SpindleEnvelope {
    /// Builds a spindle envelope from rated motor power (kW), base speed (rpm), and
    /// drive efficiency `η`.
    #[must_use]
    pub fn from_base_rpm(rated_power_kw: f64, base_rpm: f64, efficiency: f64) -> Self {
        let base = base_rpm.max(1.0);
        let max_torque_nm =
            rated_power_kw.max(0.0) * 60_000.0 / (2.0 * std::f64::consts::PI * base);
        Self {
            base_rpm: base,
            max_torque_nm,
            efficiency: efficiency.clamp(0.0, 1.0),
        }
    }

    /// Builds a spindle envelope from rated motor power (kW), peak torque (N·m), and
    /// drive efficiency `η`.
    #[must_use]
    pub fn from_max_torque(rated_power_kw: f64, max_torque_nm: f64, efficiency: f64) -> Self {
        let torque = max_torque_nm.max(1e-6);
        let base_rpm = rated_power_kw.max(0.0) * 60_000.0 / (2.0 * std::f64::consts::PI * torque);
        Self {
            base_rpm,
            max_torque_nm: torque,
            efficiency: efficiency.clamp(0.0, 1.0),
        }
    }

    /// Net cutting power (kW) available at `rpm` given `rated_power_kw`.
    #[must_use]
    pub fn available_power_kw(&self, rpm: f64, rated_power_kw: f64) -> f64 {
        if rpm <= 0.0 || !rpm.is_finite() {
            return 0.0;
        }
        let torque_limited_kw = 2.0 * std::f64::consts::PI * rpm * self.max_torque_nm / 60_000.0;
        torque_limited_kw.min(rated_power_kw.max(0.0)) * self.efficiency.clamp(0.0, 1.0)
    }

    /// Net spindle torque (N·m) available at `rpm` given `rated_power_kw`.
    #[must_use]
    pub fn available_torque_nm(&self, rpm: f64, rated_power_kw: f64) -> f64 {
        if rpm <= 0.0 || !rpm.is_finite() {
            return 0.0;
        }
        self.available_power_kw(rpm, rated_power_kw) * 60_000.0 / (2.0 * std::f64::consts::PI * rpm)
    }
}

/// Axis and trajectory kinematic limits in machine units (`mm/s` and `mm/s²`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MachineDynamics {
    /// Maximum X-axis slide velocity (`mm/s`, radial).
    pub x_max_vel_mm_s: f64,
    /// Maximum Z-axis carriage velocity (`mm/s`).
    pub z_max_vel_mm_s: f64,
    /// Maximum coordinated trajectory velocity (`mm/s`).
    pub traj_max_vel_mm_s: f64,
    /// Maximum X-axis acceleration (`mm/s²`, radial).
    pub x_max_accel_mm_s2: f64,
    /// Maximum Z-axis acceleration (`mm/s²`).
    pub z_max_accel_mm_s2: f64,
    /// Optional coordinated trajectory acceleration cap (`mm/s²`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traj_max_accel_mm_s2: Option<f64>,
    /// Optional spindle ramp rate (`rpm/s`): the spindle changes speed linearly at this
    /// rate both ways. Used by cycle-time estimation for at-speed waits and for the `G95`
    /// feed under `G96` while the spindle lags its command (issue #200). Take it from the
    /// drive datasheet (acceleration time to rated speed) where there is one; LinuxCNC has
    /// no INI key for it (the linuxcnc-lathe-sim machines set `[SPINDLE_SIM]
    /// RAMP_RPM_PER_S`, an assumed, **unverified** value).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spindle_accel_rpm_s: Option<f64>,
}

/// Work-holding chuck.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chuck {
    /// Smallest diameter the jaws clamp (mm).
    pub min_grip_diameter: f64,
    /// Largest diameter the jaws clamp (mm).
    pub max_grip_diameter: f64,
    /// Length of stock held in the jaws (mm).
    pub grip_length: f64,
    /// Axial distance kept between the jaws and any tool (mm).
    pub jaw_clearance: f64,
    /// The chuck body's radial projection (ISO 841 half-plane `(z, r)`): a closed
    /// polygon, `z = 0` at the jaws' front face, `z < 0` towards the spindle. Empty
    /// when unknown; a block 40 mm deep reaching 30 mm above the bar then stands for
    /// the chuck.
    #[serde(default)]
    pub body: Vec<Zr>,
    /// Radius of the chuck's through bore (mm), when known. [`Self::body`] stays a solid
    /// outline down to `r = 0`; consumers that need the bore open (setup 2, where the end
    /// of the part behind the gripped cylinder passes through the jaws towards the
    /// spindle) cut `r < bore_radius` out of it with [`Self::body_with_bore`]. `None`
    /// keeps the body solid: nothing may pass behind the jaws' face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bore_radius: Option<f64>,
    /// One jaw's radial projection as a closed polygon, `z = 0` at its front face and
    /// `r = 0` at its gripping face: placed at the bar's radius when it grips. Empty
    /// when unknown.
    #[serde(default)]
    pub jaw: Vec<Zr>,
    /// Width of one jaw along the circumference (mm), which bored soft top jaws for this
    /// chuck share. `None` when unknown: the check of a thin wall in soft jaws then assumes
    /// [`MachineProfile::MODULATHE_CHUCK_JAW_WIDTH`] and says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jaw_width: Option<f64>,
    /// Clamping force, jaw mass, and friction (EN 1550, VDI 3106).
    /// `None` uses conservative defaults scaled to `max_grip_diameter`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workholding: Option<crate::workholding::WorkholdingSpec>,
}

impl Chuck {
    /// [`Self::body`] with the through bore (`r < bore_radius`, over the body's whole
    /// depth) cut out: one or more closed `(z, r)` polygons. The solid body when the bore
    /// is unknown or the body is empty.
    ///
    /// Reference: closed form, a through bore removes the annulus `r < bore_radius` from
    /// a solid of revolution; for a rectangular section this leaves the rectangle
    /// `r ∈ [bore_radius, r_outer]`.
    #[must_use]
    pub fn body_with_bore(&self) -> Vec<Vec<Zr>> {
        if self.body.len() < 3 {
            return Vec::new();
        }
        let Some(rb) = self.bore_radius.filter(|r| *r > 0.0) else {
            return vec![self.body.clone()];
        };
        // clip the closed polygon to the half-plane r >= rb (Sutherland–Hodgman)
        let n = self.body.len();
        let mut out = Vec::with_capacity(n + 2);
        for i in 0..n {
            let a = self.body[i];
            let b = self.body[(i + 1) % n];
            let (ina, inb) = (a.r >= rb, b.r >= rb);
            if ina {
                out.push(a);
            }
            if ina != inb {
                let t = (rb - a.r) / (b.r - a.r);
                out.push(Zr::new(a.z + t * (b.z - a.z), rb));
            }
        }
        if out.len() < 3 {
            Vec::new()
        } else {
            vec![out]
        }
    }

    /// Returns [`Self::workholding`] when configured, or typical catalog defaults calibrated
    /// to [`Self::max_grip_diameter`] (**unverified** shop estimates).
    #[must_use]
    pub fn workholding_or_default(&self) -> crate::workholding::WorkholdingSpec {
        if let Some(w) = self.workholding {
            return w;
        }
        use crate::workholding::{ClampingMode, JawType, WorkholdingSpec};
        if self.max_grip_diameter <= 60.0 {
            WorkholdingSpec {
                jaw_count: 3,
                jaw_type: JawType::HardSerrated,
                clamping_mode: ClampingMode::ExternalOd,
                static_clamping_force_n: 4_500.0,
                jaw_mass_kg: 0.06,
                jaw_cg_radial_offset_mm: 10.0,
                gripped_surface: crate::workholding::GrippedSurface::default(),
                friction_coeff: None,
            }
        } else if self.max_grip_diameter <= 130.0 {
            WorkholdingSpec {
                jaw_count: 3,
                jaw_type: JawType::HardSerrated,
                clamping_mode: ClampingMode::ExternalOd,
                static_clamping_force_n: 14_000.0,
                jaw_mass_kg: 0.18,
                jaw_cg_radial_offset_mm: 16.0,
                gripped_surface: crate::workholding::GrippedSurface::default(),
                friction_coeff: None,
            }
        } else {
            WorkholdingSpec {
                jaw_count: 3,
                jaw_type: JawType::HardSerrated,
                clamping_mode: ClampingMode::ExternalOd,
                static_clamping_force_n: 36_000.0,
                jaw_mass_kg: 0.45,
                jaw_cg_radial_offset_mm: 24.0,
                gripped_surface: crate::workholding::GrippedSurface::default(),
                friction_coeff: None,
            }
        }
    }
}

/// A polygon from `(z, r)` pairs.
fn poly(pts: &[(f64, f64)]) -> Vec<Zr> {
    pts.iter().map(|&(z, r)| Zr::new(z, r)).collect()
}

/// A lathe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineProfile {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Highest spindle speed (rpm).
    pub max_rpm: f64,
    /// Spindle power (kW).
    pub spindle_power_kw: f64,
    /// Largest turning diameter (mm).
    pub max_turning_diameter: f64,
    /// Longest turning length (mm).
    pub max_turning_length: f64,
    /// Spindle bore: largest bar that feeds through (mm).
    pub spindle_bore: f64,
    /// Rapid traverse rate (mm/min).
    pub rapid_rate: f64,
    /// Highest cutting feed rate (mm/min).
    pub max_feed_rate: f64,
    /// Time for one tool change (s).
    ///
    /// The time by number of stations is in [`Self::tool_indexing`], when known; this
    /// value then stands for a change between stations nobody named.
    pub tool_change_time: f64,
    /// How the time of a tool change grows with the stations passed, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_indexing: Option<ToolIndexing>,
    /// Where the turret holds its tools, when known: lets the plan check the tools that
    /// stand beside the cutting one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turret_geometry: Option<TurretGeometry>,
    /// A tailstock slid by hand whose places are known. `None`: nothing is known of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailstock: Option<Tailstock>,
    /// A stop to pull the bar against, when the machine has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_stop: Option<BarStop>,
    /// It measures the finished part on its bar with an optical scanner (IntuiSCAN), so the
    /// part is cut off in a program of its own unless the user wants it otherwise (#678).
    #[serde(default)]
    pub scanner: bool,
    /// How tools are held and changed (a turret unless configured otherwise).
    #[serde(default)]
    pub tool_changer: ToolChanger,
    /// Slide strokes and optional soft limits, when known.
    #[serde(default)]
    pub travel: Option<Travel>,
    /// Chuck.
    pub chuck: Chuck,
    /// Maximum permissible speed of the mounted chuck (rpm, DIN 6350 / ISO 3442).
    /// When set and lower than [`Self::max_rpm`], caps the spindle speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chuck_max_rpm: Option<f64>,
    /// Safe tool-change position `(z, x_radial)` in machine coordinates (mm),
    /// e.g. from LinuxCNC `[EMCIO] TOOL_CHANGE_POSITION`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_change_position: Option<Zr>,
    /// Turret or toolpost clearance envelope, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turret_envelope: Option<TurretEnvelope>,
    /// Torque of the spindle over its speed. Where the maker publishes none it is an
    /// assumption, stated beside the machine's data.
    pub spindle_envelope: SpindleEnvelope,
    /// Axis and trajectory velocity/acceleration limits, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamics: Option<MachineDynamics>,
    /// Identifier of the post-processor that writes this machine's G-code.
    pub post: String,
    /// `true` when the machine has flood coolant.
    pub coolant: bool,
}

impl MachineProfile {
    /// A generic Fanuc-style two-axis slant-bed lathe with an 8" chuck.
    #[must_use]
    pub fn generic_fanuc() -> Self {
        Self {
            id: "generic-fanuc".into(),
            name: "Generic 2-axis CNC lathe (Fanuc-style)".into(),
            max_rpm: 4000.0,
            spindle_power_kw: 11.0,
            max_turning_diameter: 300.0,
            max_turning_length: 500.0,
            spindle_bore: 52.0,
            rapid_rate: 20000.0,
            max_feed_rate: 5000.0,
            tool_change_time: 1.5,
            tool_indexing: None,
            turret_geometry: None,
            tailstock: None,
            bar_stop: None,
            scanner: false,
            tool_changer: ToolChanger::Turret {
                stations: 12,
                index_axis: IndexAxis::ParallelToZ,
            },
            travel: None,
            chuck: Chuck {
                min_grip_diameter: 8.0,
                max_grip_diameter: 200.0,
                grip_length: 15.0,
                jaw_clearance: 3.0,
                body: Vec::new(),
                bore_radius: None,
                jaw: Vec::new(),
                // Soft jaws SJ08037E for 8" (210 mm) Kitagawa-type chucks, 95 × 35 × 37 mm:
                // Cutwel, "Kitagawa power chucks" catalogue sheet (read 2026-12-27)
                jaw_width: Some(35.0),
                // Representative 8" hydraulic 3-jaw power chuck (e.g. ~57–58 kN static class).
                workholding: Some(crate::workholding::WorkholdingSpec {
                    jaw_count: 3,
                    jaw_type: crate::workholding::JawType::HardSerrated,
                    clamping_mode: crate::workholding::ClampingMode::ExternalOd,
                    static_clamping_force_n: 58_000.0,
                    jaw_mass_kg: 0.45,
                    jaw_cg_radial_offset_mm: 28.0,
                    gripped_surface: crate::workholding::GrippedSurface::default(),
                    friction_coeff: None,
                }),
            },
            chuck_max_rpm: None,
            tool_change_position: None,
            turret_envelope: None,
            // Assumed, no maker: rated from 1500 rpm, as the main motors of turning centres of
            // this size are. The Haas ST-10 (11.2 kW) states 102 N·m at 1300 rpm, a peak.
            spindle_envelope: SpindleEnvelope::from_base_rpm(11.0, 1500.0, Self::DRIVE_EFFICIENCY),
            dynamics: None,
            post: "fanuc".into(),
            coolant: true,
        }
    }

    /// Share of the motor's power that reaches the cut on machines whose drive losses are not
    /// known: 0.8, the usual rule for lathes with gears or belts. An assumption.
    pub const DRIVE_EFFICIENCY: f64 = 0.8;

    /// A small bench lathe converted to CNC, controlled by LinuxCNC.
    #[must_use]
    pub fn bench_linuxcnc() -> Self {
        Self {
            id: "bench-linuxcnc".into(),
            name: "Bench CNC lathe (LinuxCNC)".into(),
            max_rpm: 2500.0,
            spindle_power_kw: 1.1,
            max_turning_diameter: 180.0,
            max_turning_length: 300.0,
            spindle_bore: 38.0,
            rapid_rate: 3000.0,
            max_feed_rate: 1500.0,
            tool_change_time: 5.0,
            tool_indexing: None,
            turret_geometry: None,
            tailstock: None,
            bar_stop: None,
            scanner: false,
            tool_changer: ToolChanger::default(),
            travel: None,
            chuck: Chuck {
                min_grip_diameter: 3.0,
                max_grip_diameter: 100.0,
                grip_length: 12.0,
                jaw_clearance: 3.0,
                body: Vec::new(),
                bore_radius: None,
                jaw: Vec::new(),
                jaw_width: None,
                workholding: None,
            },
            chuck_max_rpm: None,
            tool_change_position: None,
            turret_envelope: None,
            // Assumed, no maker: a four-pole induction motor (1440 rpm on 50 Hz) straight on the
            // spindle, on a frequency inverter
            spindle_envelope: SpindleEnvelope::from_base_rpm(1.1, 1440.0, Self::DRIVE_EFFICIENCY),
            dynamics: None,
            post: "linuxcnc".into(),
            coolant: false,
        }
    }

    /// The parts of the `X` slide that can come near the work (turret disc, housing, sheet),
    /// where they are known: for a machine with the Intui lathe's turret, from its CAD
    /// (`assets/machines/README.md`). Empty for any other.
    ///
    /// # Panics
    ///
    /// Never: the built-in file is read by a test.
    #[must_use]
    pub fn slide_parts(&self) -> &'static [SlidePart] {
        static INTUI: std::sync::OnceLock<Vec<SlidePart>> = std::sync::OnceLock::new();
        if self.turret_geometry != Some(Self::INTUI_TURRET) {
            return &[];
        }
        INTUI.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../assets/machines/intui-lathe-clearance.json"
            ))
            .expect("the built-in outlines")
        })
    }

    /// Where the Intui lathe's turret holds its tools (IntuiLATHE `params/turret.yaml`).
    pub const INTUI_TURRET: TurretGeometry = TurretGeometry {
        tip_radius: 90.0,
        bore_radius: 58.0,
        slot_floor_z: 16.0,
        face_z: 8.0,
    };

    /// Room (mm) between the bar stop and the bar's front while it moves in `X`.
    pub const BAR_STOP_BACK_OFF: f64 = 5.0;

    /// The Intui lathe's bar stop (IntuiLATHE issue #199): an M8 x 60 socket screw, its head
    /// (ISO 4762: Ø13) towards the chuck, in a 12 x 12 bar in the slot that no tool of the
    /// standard set needs. A design: it is not made yet. Its face stands 7 mm in front of the
    /// longest drill of the set. The slide goes to machine `Z` 160.5, the jaws stand at -100.
    fn intui_bar_stop() -> BarStop {
        let reach = 46.0;
        BarStop {
            tool: 9,
            name: "Bar stop".into(),
            station: 5,
            reach,
            face_radius: 6.5,
            shank_half: 6.0,
            pin_in: 6.5,
            shank_length: 64.0,
            max_stick_out: 260.5 - reach - Self::BAR_STOP_BACK_OFF,
        }
    }

    /// Rated power (kW) of the Intui lathe's spindle motor, StepperOnline
    /// A6M100-1500H2A1-M17 (maker's datasheet, drawing A5981).
    pub const INTUI_MOTOR_KW: f64 = 1.5;
    /// Rated torque (N·m) of that motor, held up to its rated 3000 rpm (same datasheet).
    pub const INTUI_MOTOR_NM: f64 = 4.78;
    /// Share of the rated figures left for a motor with an oil seal ("must be derated by
    /// 10% during use", A6-RS servo drive manual §10.6). This motor is IP67, which the
    /// manual gives only with an oil seal (§10.5.1).
    pub const INTUI_MOTOR_OIL_SEAL: f64 = 0.9;
    /// Belt reduction, motor turns per spindle turn: 30 and 45 teeth (IntuiLATHE design).
    pub const INTUI_BELT_RATIO: f64 = 1.5;
    /// Efficiency of belt and spindle bearings: assumed, **unverified**.
    pub const INTUI_BELT_EFFICIENCY: f64 = 0.95;

    /// The Intui lathe, the owner's own design (`github.com/niklasdathe/IntuiLATHE`): a
    /// slant-bed lathe with a 100 mm chuck, an eight-station turret and a 1.5 kW servo
    /// spindle on a belt. It is not built yet: every value is a design value.
    ///
    /// Spindle: the motor's rated (continuous) figures, less 10 % for its oil seal, through
    /// the belt: 6.13 N·m up to 2000 rpm and 1.28 kW from there on. The maker publishes no
    /// torque curve for this motor. Constant power above the rated speed is on the safe
    /// side of the curves of its four smaller sisters (A6-RS manual §10.8: 61-63 % of the
    /// rated torque left at motor 5250 rpm, constant power 57 %). The 14.34 N·m peak is not
    /// used: the drive's overload curve (§10.5.2) allows it for seconds only.
    #[must_use]
    pub fn intui_lathe() -> Self {
        Self {
            id: "intui-lathe".into(),
            name: "Intui lathe (1.5 kW servo spindle)".into(),
            // the chuck's limit (seller's figure); the motor then turns 5250 of 6000 rpm
            max_rpm: 3500.0,
            spindle_power_kw: Self::INTUI_MOTOR_KW * Self::INTUI_MOTOR_OIL_SEAL,
            // IntuiLATHE requirement R10: Ø100 x 100 in the chuck, Ø40 x 200 with a centre
            max_turning_diameter: 100.0,
            max_turning_length: 200.0,
            // the spindle passes Ø27; the chuck's own bore is not published: Ø22, usual for
            // this size (IntuiLATHE `params/spindle.yaml`), **unverified**
            spindle_bore: 22.0,
            // IntuiLATHE `mechanics/design/motion.json` (calculated, not measured), as are the
            // travel, the accelerations and the spindle ramp below: 5 mm ball screws at
            // 2000 rpm, below the 2500 rpm the Z nut allows
            rapid_rate: 10_000.0,
            max_feed_rate: 3000.0,
            // the mean of one to seven stations
            tool_change_time: 8.42,
            // IntuiLATHE `mechanics/turret` (calculated there, not measured): `calc.times`,
            // and `params/turret.yaml` with `model.tip`
            tool_indexing: Some(ToolIndexing {
                base_s: 6.50,
                per_station_s: 0.48,
            }),
            turret_geometry: Some(Self::INTUI_TURRET),
            // IntuiLATHE `mechanics/params/tailstock.yaml` 0.2.0 (a design, nothing is
            // measured); the scale counts from the spindle nose
            tailstock: Some(Tailstock {
                jaw_face: 74.5,
                travel: [190.0, 440.0],
                parked: 440.0,
                quill_out: [4.0, 32.0],
                quill_work: 23.0,
                centre: LiveCentre {
                    tip_diameter: 16.0,
                    neck_angle_deg: 0.0,
                    point_length: 24.0,
                    head_diameter: 35.0,
                    head_length: 0.0,
                },
                head: poly(&[(0.0, 34.0), (60.0, 39.0), (70.0, 0.0)]),
                column: 36.0,
            }),
            bar_stop: Some(Self::intui_bar_stop()),
            scanner: true,
            tool_changer: ToolChanger::Turret {
                stations: 8,
                index_axis: IndexAxis::ParallelToZ,
            },
            // tool tip X -35 .. 65 (a drill in an axial bore stands on the spindle axis at
            // -32); Z leaves room for the end stops of the slide. Machine zero lies 100 mm in
            // front of the jaw face (linuxcnc-lathe-sim configs/intui_lathe), so the jaw face
            // is at Z -100.
            travel: Some(Travel::from_limits(
                AxisLimits::new(-35.0, 65.0),
                AxisLimits::new(-97.5, 160.5),
            )),
            // Paulimot 4031, Ø100 three-jaw chuck: clamps 2-90 mm, 3500 rpm, body 55 mm deep,
            // 74.5 mm with the jaws (seller's page, depths from K11-100 tables, IntuiLATHE
            // `params/spindle.yaml`), through bore Ø22 (seller's page, read 2026-12-26).
            // Jaws: the two steps of the lathe's CAD (IntuiLATHE `mechanics/design/spindle.py`),
            // **assumed** until the real jaws are measured (IntuiLATHE issue #215). Grip
            // length and jaw clearance as on the ModuLathe: **unverified**.
            chuck: Chuck {
                min_grip_diameter: 2.0,
                max_grip_diameter: 90.0,
                grip_length: 12.0,
                jaw_clearance: 3.0,
                body: poly(&[(-74.5, 0.0), (-19.5, 0.0), (-19.5, 50.0), (-74.5, 50.0)]),
                bore_radius: Some(11.0),
                jaw: poly(&[
                    (-19.5, 0.0),
                    (0.0, 0.0),
                    (0.0, 13.5),
                    (-9.0, 13.5),
                    (-9.0, 27.5),
                    (-19.5, 27.5),
                ]),
                jaw_width: None,
                workholding: None,
            },
            chuck_max_rpm: Some(3500.0),
            // X: the disc turns only from machine X 52 outwards (linuxcnc-lathe-sim
            // `[TURRET]SAFE_X`: the largest part's radius of 50 and room for the corners).
            // The position is `toolchange_gui.inc`'s `TOOL_CHANGE_POSITION = 60 0 120`
            tool_change_position: Some(Zr::new(120.0, 60.0)),
            turret_envelope: None,
            spindle_envelope: SpindleEnvelope::from_max_torque(
                Self::INTUI_MOTOR_KW * Self::INTUI_MOTOR_OIL_SEAL,
                Self::INTUI_MOTOR_NM * Self::INTUI_MOTOR_OIL_SEAL * Self::INTUI_BELT_RATIO,
                Self::INTUI_BELT_EFFICIENCY,
            ),
            // an axis needs at most 0.51 of its motor's rated 1.27 N·m for this. The spindle
            // ramp is what 6.13 N·m still give at 3500 rpm with a Ø100 x 100 steel bar.
            dynamics: Some(MachineDynamics {
                x_max_vel_mm_s: 10_000.0 / 60.0,
                z_max_vel_mm_s: 10_000.0 / 60.0,
                traj_max_vel_mm_s: 10_000.0 / 60.0,
                x_max_accel_mm_s2: 2000.0,
                z_max_accel_mm_s2: 2000.0,
                traj_max_accel_mm_s2: Some(2000.0),
                spindle_accel_rpm_s: Some(2000.0),
            }),
            post: "linuxcnc".into(),
            coolant: true,
        }
    }

    /// The machine X (radius, mm) a program moves to before each tool change:
    /// [`Self::tool_change_position`]'s, for a LinuxCNC machine and only where that is not
    /// nearer to the axis than `clear_r`, the radius the tool already stands at. Z stays:
    /// how far in front of the part the slide may go depends on the work zero.
    #[must_use]
    pub fn tool_change_x(&self, clear_r: f64) -> Option<f64> {
        self.tool_change_position
            .filter(|_| self.post == "linuxcnc")
            .map(|p| p.r)
            .filter(|&r| r >= clear_r)
    }

    /// Time (s) for the operator to change one tool for another by hand while the program
    /// stands. Assumed, no outside reference.
    pub const HAND_CHANGE_S: f64 = 60.0;

    /// Time (s) of a tool change from the turret station `from` to `to` (pocket numbers).
    ///
    /// With [`Self::tool_indexing`] the turret always turns the same way, towards higher
    /// station numbers: from station 3 to station 2 of eight it passes seven. Where a
    /// station is not known, or the tool is changed by hand in the same station, it is
    /// [`Self::tool_change_time`].
    #[must_use]
    pub fn tool_change_s(&self, from: Option<u32>, to: Option<u32>) -> f64 {
        let n = self.tool_changer.stations();
        let indexing = self.tool_indexing.filter(|_| self.tool_changer.is_turret());
        match (indexing, from, to) {
            (Some(i), Some(a), Some(b))
                if a != b && (1..=n).contains(&a) && (1..=n).contains(&b) =>
            {
                i.base_s + i.per_station_s * f64::from((b + n - a) % n)
            }
            _ => self.tool_change_time,
        }
    }

    /// The Haas Desktop Lathe, a benchtop teaching lathe for plastics, wax and soft
    /// metals, with a six-station drum turret (three OD, three ID stations).
    ///
    /// Sources: Haas's published specification table (as summarised by a web search
    /// on 2026-12-05; the pages themselves could not be read from here, so every value
    /// from it is **unverified**), and Haas's machine model `10000261263 Desktop lathe
    /// Master Assembly` (STEP AP203, 2024-04-19), measured with two independent STEP
    /// readers (see `tests/reference/machines/SOURCE.md`).
    #[must_use]
    pub fn haas_desktop_lathe() -> Self {
        Self {
            id: "haas-desktop-lathe".into(),
            name: "Haas Desktop Lathe".into(),
            // 3000 rpm, 1.5 hp: unverified
            max_rpm: 3000.0,
            spindle_power_kw: 1.1,
            // 0.75 in largest cutting diameter: unverified
            max_turning_diameter: 19.05,
            // the Z travel, 2.75 in: unverified
            max_turning_length: 69.85,
            // the chuck's through hole in the model: Ø10.0
            spindle_bore: 10.0,
            // not published where it could be read: unverified
            rapid_rate: 2500.0,
            max_feed_rate: 1000.0,
            tool_change_time: 2.0,
            tool_indexing: None,
            turret_geometry: None,
            tailstock: None,
            bar_stop: None,
            scanner: false,
            tool_changer: ToolChanger::Turret {
                stations: 6,
                // the model's drum indexes about an axis parallel to the spindle, at
                // the spindle's height
                index_axis: IndexAxis::ParallelToZ,
            },
            // 2.70 in × 2.75 in: unverified
            travel: Some(Travel {
                x: 68.58,
                z: 69.85,
                x_limits: None,
                z_limits: None,
            }),
            // 2.5 in three-jaw chuck; body Ø66.55 in the model. Grip range: unverified.
            chuck: Chuck {
                min_grip_diameter: 2.0,
                max_grip_diameter: 50.0,
                grip_length: 8.0,
                jaw_clearance: 2.0,
                body: Self::haas_chuck_body(),
                // the body's through hole is not in the measured envelope: unknown
                bore_radius: None,
                jaw: Self::haas_chuck_jaw(),
                jaw_width: None,
                workholding: None,
            },
            chuck_max_rpm: None,
            tool_change_position: None,
            turret_envelope: None,
            // Haas states no torque. Assumed: the rated power is reached at the top speed only,
            // the least torque this power allows
            spindle_envelope: SpindleEnvelope::from_base_rpm(1.1, 3000.0, Self::DRIVE_EFFICIENCY),
            dynamics: None,
            // Haas controls read Fanuc-style ISO 6983 G-code (system A): unverified
            post: "fanuc".into(),
            coolant: false,
        }
    }

    /// ModuLathe v2, the open-source concrete-bed lathe by Maxim Kachurovskiy (MIT):
    /// 125 mm K11-type three-jaw chuck (through bore Ø30, so the largest bar that
    /// feeds through is Ø30, not the MT5 spindle's 38 mm hole), 136 mm cross-slide travel,
    /// 300 mm largest turning diameter, 800 mm bed with 600 mm rails, 1.1 kW spindle
    /// motor. Tools sit in a 60 mm tool-holder block that holds one tool, changed by
    /// hand.
    ///
    /// Source: `github.com/kachurovskiy/modulathe`, `v2/README.md` and the FreeCAD
    /// assembly `v2/freecad/Assembly.FCStd` (see `tests/reference/machines/SOURCE.md`).
    /// Spindle speed and feed rates are not published: **unverified**. The chuck is
    /// Ø125 (Hare & Forbes Machineryhouse code C202, see [`Self::modulathe_chuck_body`]).
    #[must_use]
    pub fn modulathe_v2() -> Self {
        Self {
            id: "modulathe-v2".into(),
            name: "ModuLathe v2".into(),
            // not published: unverified
            max_rpm: 2000.0,
            // Motor1100w in the assembly
            spindle_power_kw: 1.1,
            max_turning_diameter: 300.0,
            // Z stroke: **unverified**. The FreeCAD assembly has HGR20 rails 600 mm long
            // and a carriage (MiddlePlate) 160 mm long along Z, so the rail-limited
            // stroke is at most 600 - 160 = 440 mm; 400 mm keeps a margin.
            max_turning_length: 400.0,
            // Largest bar that feeds through: the chuck's through bore D3 = Ø30
            // (Machineryhouse C202), smaller than the spindle's 38.5-44.4 mm MT5 bore.
            spindle_bore: 30.0,
            // NEMA 23 on 5 mm and 4 mm lead ball screws: unverified
            rapid_rate: 3000.0,
            max_feed_rate: 1500.0,
            // the operator swaps the tool
            tool_change_time: Self::HAND_CHANGE_S,
            tool_indexing: None,
            turret_geometry: None,
            tailstock: None,
            bar_stop: None,
            scanner: false,
            tool_changer: ToolChanger::Toolpost { positions: 1 },
            // Soft limits of the virtual machine (linuxcnc-lathe-sim configs/modulathe_v2,
            // machine zero = tool tip on the axis at the stock face, jaw face at Z -40):
            // inside the mechanical travel measured on the assembly model with the machine
            // twin (linuxcnc-lathe-sim#11). The X screw with BF10, HM10-57 and the X motor
            // rides on the cross slide, the X nut in its mount on the carriage (issue #260);
            // the slide's hard stops are HM10-57 at the end of its MiddlePlate pocket (X +77)
            // and the short top-plate guard on the X rail blocks (X -45), with the toolpost
            // bolted 40 mm out from the upstream position on the TopPlate's grid (#260). The
            // Z nut meets its fixed bearing block at Z -125 and the rear stop at Z +307, so
            // X -5 .. 67, Z -120 .. 280 (with the tool tip in the toolpost's chuck-side face,
            // issue #234; 30 mm less than with the tip on its centre). The README's 136 mm
            // cross-slide stroke (kept in `x`) is 122 mm in the upstream model; the soft
            // limits hold 72 mm of it, none behind the axis, which no rear tool uses here.
            travel: Some(Travel {
                x: 136.0,
                z: 400.0,
                x_limits: Some(AxisLimits {
                    min: -5.0,
                    max: 67.0,
                }),
                z_limits: Some(AxisLimits {
                    min: -120.0,
                    max: 280.0,
                }),
            }),
            // Sanou 125 mm K11-type three-jaw chuck (ModuLathe v2 README), Machineryhouse
            // C202: outside-jaw clamping 2.5-40 mm, reversed (inside) jaws 38-110 mm.
            // grip_length and jaw_clearance are not on the sheet: unverified.
            chuck: Chuck {
                min_grip_diameter: 2.5,
                max_grip_diameter: 110.0,
                grip_length: 12.0,
                jaw_clearance: 3.0,
                body: Self::modulathe_chuck_body(),
                // D3 = Ø30 on the C202 sheet, r 15.0 measured on the VEVOR model
                bore_radius: Some(Self::MODULATHE_CHUCK_BORE_RADIUS),
                jaw: Self::modulathe_chuck_jaw(),
                jaw_width: Some(Self::MODULATHE_CHUCK_JAW_WIDTH),
                workholding: None,
            },
            // C202 sheet: maximum speed 3000 rpm (above the 2000 rpm spindle figure)
            chuck_max_rpm: Some(3000.0),
            // `tool_change_position` is in machine coordinates (LinuxCNC
            // `[EMCIO] TOOL_CHANGE_POSITION`), which depend on the owner's home switches:
            // not known. The start pose in the part frame is `MODULATHE_START_Z/_X`.
            tool_change_position: None,
            turret_envelope: None,
            // 1100 W brushless motors for small lathes are rated 3.55 N·m (VXB, "1100W Permanent
            // Magnet Brushless Servo Motor", read 2026-12-27), so 1100 W at 2959 rpm; that this
            // one is such a motor is assumed. The assembly's pulleys, 30 and 60 teeth, halve
            // the speed and double the torque.
            spindle_envelope: SpindleEnvelope::from_max_torque(
                1.1,
                3.55 * 60.0 / 30.0,
                Self::DRIVE_EFFICIENCY,
            ),
            dynamics: None,
            // run from a PC: LinuxCNC
            post: "linuxcnc".into(),
            coolant: false,
        }
    }

    /// The Haas Desktop Lathe's chuck body, the radial projection of the solid in
    /// Haas's model, stepped outward to whole 0.01 mm (a conservative envelope): Ø66.55
    /// from 14 mm behind the jaw faces to 37 mm, a Ø30 boss behind it to 47.5 mm.
    /// Measured with Open CASCADE and IntuiCAM's reader alike
    /// (`tests/reference/SOURCE.md`).
    #[must_use]
    pub fn haas_chuck_body() -> Vec<Zr> {
        poly(&[
            (-47.5, 0.0),
            (-13.95, 0.0),
            (-13.95, 33.28),
            (-37.0, 33.28),
            (-37.0, 15.0),
            (-47.5, 15.0),
        ])
    }

    /// One jaw of the Haas Desktop Lathe's chuck, above its gripping face (r 5.0092 mm in
    /// the model), stepped outward: 10.06 mm high over its front 4.8 mm, 18.0 mm to 9.8 mm
    /// back, and its 25.01 mm base, which runs back into the body's slot, to 25.56 mm. The
    /// radial projection of the solid in Haas's model, measured with Open CASCADE over
    /// 0.25 mm bins (steps on the bins' edges, a conservative envelope) and checked against
    /// IntuiCAM's reader (`tests/reference/SOURCE.md`).
    #[must_use]
    pub fn haas_chuck_jaw() -> Vec<Zr> {
        poly(&[
            (-25.56, 0.0),
            (0.0, 0.0),
            (0.0, 10.06),
            (-4.8, 10.06),
            (-4.8, 18.0),
            (-9.8, 18.0),
            (-9.8, 25.01),
            (-25.56, 25.01),
        ])
    }

    /// Radius of the ModuLathe v2 chuck's through bore (mm): D3 = Ø30 on the Hare & Forbes
    /// C202 sheet, r = 15.0 measured on the owner's VEVOR 125 mm chuck STEP model with
    /// Open CASCADE (`tests/reference/machines/modulathe_v2/chuck125_vevor_occt.json`).
    pub const MODULATHE_CHUCK_BORE_RADIUS: f64 = 15.0;

    /// Width of one ModuLathe v2 chuck jaw and of its slot in the body (mm): 16.0 on the
    /// owner's VEVOR 125 mm chuck STEP model (Open CASCADE box of a jaw, same file as
    /// [`Self::MODULATHE_CHUCK_BORE_RADIUS`]).
    pub const MODULATHE_CHUCK_JAW_WIDTH: f64 = 16.0;

    /// ModuLathe v2 start / tool-change pose, tool-tip `Z` (mm; the tool block's centre
    /// stands there, the block spans `Z ± 30`). **Unverified** (the owner's LinuxCNC home
    /// is not known): chosen so the 60 mm tool block clears the chuck's jaw front face
    /// (`z = 0`) by 30 mm, i.e. the block's back face is at `Z = 30`, and the
    /// cross slide and carriage (`Z ± 80` about the block) are likewise past the chuck.
    pub const MODULATHE_START_Z: f64 = 60.0;
    /// ModuLathe v2 start / tool-change pose, tool-tip `X` radius (mm). **Unverified**:
    /// the tool tip stands 10 mm outside the largest gripped bar (C202 sheet: Ø40, r 20)
    /// at r 30; the block's face is 20 mm further out. Reachable on the 136 mm cross-slide
    /// travel (README). The upstream assembly puts the cross slide's top face 80 mm from
    /// the spindle axis (assembly `y = -65` against the axis at `y = 15`), matching the
    /// README's "80 mm between cross slide and centerline".
    pub const MODULATHE_START_X: f64 = 30.0;

    /// The ModuLathe v2 chuck body (Ø125 K11-type three-jaw chuck), the radial
    /// projection with z = 0 at the jaws' front face: Ø125 from z = -26.0 back to
    /// z = -83.3 (a 57.3 mm deep body, jaws 26.0 mm proud).
    ///
    /// Measured with Open CASCADE on the owner's VEVOR 125 mm chuck STEP model
    /// (`klauw 125 vevor v4.step`, not in the repository; tests read it from
    /// `INTUICAM_CHUCK125_STEP`), and in agreement with the Hare & Forbes C202 sheet
    /// for the same chuck (H1 58, H 84, D3 30) and with the TOS Svitavy 125 model
    /// (body Ø125 × 58). See `tests/reference/SOURCE.md`.
    ///
    /// The inner edge is r = 0, as in [`Self::haas_chuck_body`]: the 3D revolve in
    /// `MachineAssembly` and setup 1's placed fixture, where the bar fills the bore, use
    /// the solid outline. The Ø30 bore is [`Chuck::bore_radius`]
    /// ([`Self::MODULATHE_CHUCK_BORE_RADIUS`]); setup 2, where the end of the part
    /// behind the grip passes into it, cuts it out with [`Chuck::body_with_bore`] (grip
    /// check and `Workpiece::place_chuck_with_open_bore`)
    /// (issue #315). The native B-rep model (`intuicam_io::machine_model`) has the bore
    /// and the three jaw slots.
    #[must_use]
    pub fn modulathe_chuck_body() -> Vec<Zr> {
        poly(&[(-83.3, 0.0), (-26.0, 0.0), (-26.0, 62.5), (-83.3, 62.5)])
    }

    /// One stepped hard jaw of the ModuLathe v2 chuck, above its gripping face
    /// (r = 0 at the serration tips), z = 0 at the front face: steps 18.6, 38.0 and
    /// 56.0 mm high, the first two 9.0 mm long, the third running back 27.0 mm into
    /// the body's slot (to z = -45.0). 16 mm wide.
    ///
    /// Measured with Open CASCADE on the owner's VEVOR 125 mm chuck STEP model (section
    /// through the jaw's mid-plane; see [`Self::modulathe_chuck_body`] and
    /// `tests/reference/SOURCE.md`). The jaw serrations (1.5 mm deep) are left out:
    /// the envelope starts at their tips.
    #[must_use]
    pub fn modulathe_chuck_jaw() -> Vec<Zr> {
        poly(&[
            (-45.0, 0.0),
            (0.0, 0.0),
            (0.0, 18.6),
            (-9.0, 18.6),
            (-9.0, 38.0),
            (-18.0, 38.0),
            (-18.0, 56.0),
            (-45.0, 56.0),
        ])
    }

    /// The built-in profiles. New parts start on [`Self::intui_lathe`].
    #[must_use]
    pub fn builtin() -> Vec<Self> {
        vec![
            Self::modulathe_v2(),
            Self::intui_lathe(),
            Self::generic_fanuc(),
            Self::bench_linuxcnc(),
            Self::haas_desktop_lathe(),
        ]
    }

    /// Effective top spindle speed (rpm): the lesser of the spindle's [`Self::max_rpm`]
    /// and the mounted chuck's [`Self::chuck_max_rpm`] (when set).
    #[must_use]
    pub fn effective_max_rpm(&self) -> f64 {
        self.chuck_max_rpm
            .map_or(self.max_rpm, |c| self.max_rpm.min(c))
    }

    /// Spindle speed (rpm) for cutting speed `vc` (m/min) at `diameter` (mm), limited to
    /// the machine's effective top speed (spindle and chuck).
    #[must_use]
    pub fn rpm_for(&self, vc: f64, diameter: f64) -> f64 {
        let d = diameter.max(0.5);
        (1000.0 * vc / (std::f64::consts::PI * d)).min(self.effective_max_rpm())
    }

    /// Net cutting power (kW) available at `rpm`.
    #[must_use]
    pub fn available_power_kw(&self, rpm: f64) -> f64 {
        self.spindle_envelope
            .available_power_kw(rpm, self.spindle_power_kw)
    }

    /// Net spindle torque (N·m) available at `rpm` (0 when stopped).
    #[must_use]
    pub fn available_torque_nm(&self, rpm: f64) -> f64 {
        self.spindle_envelope
            .available_torque_nm(rpm, self.spindle_power_kw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: n = 1000·vc / (π·D) (Sandvik formula sheet): 200 m/min on Ø50 is
    // 1273.24 rpm.
    // No outside reference: a regression test of the stored form. A profile saved
    // before the tool changer existed (with `turret_stations`) still opens, with the
    // standard turret; every changer survives a JSON round trip.
    #[test]
    fn tool_changer_is_stored_and_old_profiles_open() {
        let mut v = serde_json::to_value(MachineProfile::bench_linuxcnc()).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("tool_changer");
        o.remove("travel");
        o.insert("turret_stations".into(), 8.into());
        let old: MachineProfile = serde_json::from_value(v).unwrap();
        assert_eq!(old.tool_changer, ToolChanger::default());
        assert_eq!(old.travel, None);
        for m in MachineProfile::builtin() {
            let back: MachineProfile =
                serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
            assert_eq!(back, m);
        }
        assert!(MachineProfile::haas_desktop_lathe()
            .tool_changer
            .automatic());
        assert!(!MachineProfile::modulathe_v2().tool_changer.automatic());
        assert_eq!(
            MachineProfile::haas_desktop_lathe().tool_changer.label(),
            "6-station turret"
        );
    }

    // Reference: the makers' published figures, converted from inches by the exact
    // 25.4 mm/in (ISO 31-1 / NIST SP 811): Haas Desktop Lathe X 2.70 in, Z 2.75 in,
    // largest cutting diameter 0.75 in (values unverified, see the profile);
    // ModuLathe v2 README: 136 mm cross slide, 125 mm chuck, 38 mm through hole;
    // Hare & Forbes C202 sheet: the chuck's D3 30 bore.
    #[test]
    fn machine_figures_follow_their_sources() {
        let h = MachineProfile::haas_desktop_lathe();
        let t = h.travel.unwrap();
        assert!((t.x - 2.70 * 25.4).abs() < 1e-9);
        assert!((t.z - 2.75 * 25.4).abs() < 1e-9);
        assert!((h.max_turning_diameter - 0.75 * 25.4).abs() < 1e-9);
        let m = MachineProfile::modulathe_v2();
        assert_eq!(m.travel.unwrap().x, 136.0);
        // the bar feeds through the spindle's 38 mm hole and the chuck's Ø30 bore
        // (C202 D3): the chuck limits it
        assert_eq!(m.spindle_bore, 30.0_f64.min(38.0));
        assert_eq!(m.max_turning_diameter, 300.0);
    }

    #[test]
    fn rpm_is_clamped() {
        let m = MachineProfile::generic_fanuc();
        assert!((m.rpm_for(200.0, 50.0) - 1273.2).abs() < 0.1);
        assert!((m.rpm_for(200.0, 1.0) - m.max_rpm).abs() < 1e-9);
    }

    // Reference: DIN 6350 / ISO 3442 chuck speed rating caps the spindle speed when
    // lower than the spindle motor's own limit; closed form for interval containment.
    #[test]
    fn chuck_max_rpm_and_axis_limits() {
        let mut m = MachineProfile::generic_fanuc();
        assert_eq!(m.effective_max_rpm(), 4000.0);
        m.chuck_max_rpm = Some(2800.0);
        assert_eq!(m.effective_max_rpm(), 2800.0);
        assert!((m.rpm_for(200.0, 1.0) - 2800.0).abs() < 1e-9);
        // chuck rated higher than the spindle does not raise the spindle's limit
        m.chuck_max_rpm = Some(6000.0);
        assert_eq!(m.effective_max_rpm(), 4000.0);

        let lim = AxisLimits::new(-10.0, 50.0);
        assert_eq!(lim.stroke(), 60.0);
        assert!(lim.contains(-10.0, 1e-9));
        assert!(lim.contains(50.0, 1e-9));
        assert!(!lim.contains(50.01, 1e-6));
        assert!((lim.violation(52.5) - 2.5).abs() < 1e-12);
        assert!((lim.violation(-13.0) - 3.0).abs() < 1e-12);
        assert_eq!(lim.violation(0.0), 0.0);

        let t = Travel::from_limits(AxisLimits::new(-1.0, 10.0), AxisLimits::new(-18.0, 2.0));
        assert!((t.x - 11.0).abs() < 1e-12);
        assert!((t.z - 20.0).abs() < 1e-12);
        assert_eq!(t.x_limits, Some(AxisLimits::new(-1.0, 10.0)));
        assert_eq!(t.z_limits, Some(AxisLimits::new(-18.0, 2.0)));
    }

    // Reference: ISO 80000-4 (`P = 2π·n·M`): 1.5 kW at 1440 rpm equals 9.94718 N·m and
    // 11 kW at 1500 rpm equals 70.02817 N·m; below base RPM power drops linearly at
    // constant torque, above base RPM power stays constant at rated_power * η.
    #[test]
    fn spindle_torque_speed_envelope_follows_power_law() {
        let e1 = SpindleEnvelope::from_base_rpm(1.5, 1440.0, 0.8);
        assert!((e1.max_torque_nm - 9.947183943).abs() < 1e-5);
        let e2 = SpindleEnvelope::from_base_rpm(11.0, 1500.0, 0.85);
        assert!((e2.max_torque_nm - 70.02817496).abs() < 1e-5);
        let roundtrip = SpindleEnvelope::from_max_torque(11.0, e2.max_torque_nm, 0.85);
        assert!((roundtrip.base_rpm - 1500.0).abs() < 1e-9);

        let mut m = MachineProfile::bench_linuxcnc();
        m.spindle_power_kw = 1.5;
        m.spindle_envelope = e1;
        assert_eq!(m.available_power_kw(0.0), 0.0);
        // Half of base RPM -> half of net rated power (0.5 * 1.5 * 0.8 = 0.6 kW), full net torque.
        assert!((m.available_power_kw(720.0) - 0.6).abs() < 1e-9);
        assert!((m.available_torque_nm(720.0) - e1.max_torque_nm * 0.8).abs() < 1e-9);
        // Above base RPM -> constant net power (1.5 * 0.8 = 1.2 kW) and inversely falling torque.
        assert!((m.available_power_kw(2880.0) - 1.2).abs() < 1e-9);
        assert!((m.available_torque_nm(2880.0) - 0.5 * e1.max_torque_nm * 0.8).abs() < 1e-9);

        // a profile without the curve is refused
        let mut json = serde_json::to_value(&m).unwrap();
        json.as_object_mut().unwrap().remove("spindle_envelope");
        assert!(serde_json::from_value::<MachineProfile>(json).is_err());
    }

    // Reference: ISO 80000-4 (`P = 2π·n·M`), the pulleys of the ModuLathe v2 assembly (30 and
    // 60 teeth) and the 3.55 N·m its maker states for a 1100 W brushless lathe motor (VXB):
    // below its base speed no machine gives more than its largest torque (issue #728: 1.1 kW
    // gave 168 N·m at 50 rpm).
    #[test]
    fn no_machine_has_unlimited_torque_at_low_speed() {
        for m in MachineProfile::builtin() {
            let e = m.spindle_envelope;
            let rated = e.max_torque_nm * e.base_rpm * 2.0 * std::f64::consts::PI / 60_000.0;
            assert!(
                (rated / m.spindle_power_kw - 1.0).abs() < 0.12,
                "{}: {rated} kW",
                m.id
            );
            assert!(e.base_rpm <= m.effective_max_rpm(), "{}", m.id);
            let slow = m.available_torque_nm(50.0);
            assert!(
                (slow - e.max_torque_nm * e.efficiency).abs() < 1e-9,
                "{}: {slow}",
                m.id
            );
        }
        let modulathe = MachineProfile::modulathe_v2();
        assert!((modulathe.available_torque_nm(50.0) - 0.8 * 2.0 * 3.55).abs() < 1e-9);
    }

    // Reference: StepperOnline datasheet A6M100-1500H2A1-M17 (drawing A5981): 1500 W,
    // 4.78 N·m, 3000 rpm rated, 6000 rpm peak; A6-RS servo drive manual §10.6: 10 % less for
    // a motor with an oil seal. ISO 80000-4 (`P = 2π·n·M`) and the ideal
    // reduction (torque times ratio, speed over ratio) carry them to the spindle.
    #[test]
    fn intui_lathe_carries_its_motor_to_the_spindle() {
        let m = MachineProfile::intui_lathe();
        let ratio = MachineProfile::INTUI_BELT_RATIO;
        let eta = MachineProfile::INTUI_BELT_EFFICIENCY;
        let e = m.spindle_envelope;
        // rated power and torque meet at the motor's rated speed
        assert!((e.base_rpm * ratio - 3000.0).abs() < 5.0, "{}", e.base_rpm);
        for rpm in [100.0, 1000.0, 1900.0] {
            assert!((m.available_torque_nm(rpm) - 0.9 * 4.78 * ratio * eta).abs() < 1e-9);
        }
        for rpm in [2100.0, 3500.0] {
            assert!((m.available_power_kw(rpm) - 0.9 * 1.5 * eta).abs() < 1e-9);
        }
        assert!(m.effective_max_rpm() * ratio <= 6000.0, "motor's top speed");
        // no fallback to a share of the rated power at low speed: 100 rpm gives 64 W
        assert!(m.available_power_kw(100.0) < 0.065);
    }

    // Reference: IntuiLATHE `mechanics/turret/README.md`, results table (calculated by
    // `turret.calc.times`): 7.0 s to the next station, 9.9 s seven stations on, the disc
    // always turning the same way.
    #[test]
    fn a_tool_change_takes_as_long_as_the_stations_it_passes() {
        let m = MachineProfile::intui_lathe();
        let t = |a, b| m.tool_change_s(Some(a), Some(b));
        assert!((t(1, 2) - 7.0).abs() < 0.05, "{}", t(1, 2));
        assert!((t(8, 1) - 7.0).abs() < 0.05);
        assert!((t(2, 1) - 9.9).abs() < 0.05, "{}", t(2, 1));
        // unknown stations: the single value, between the two
        assert_eq!(m.tool_change_s(None, Some(1)), m.tool_change_time);
        assert!(t(1, 2) < m.tool_change_time && m.tool_change_time < t(2, 1));
        // a machine without the figures keeps its single value
        let b = MachineProfile::bench_linuxcnc();
        assert_eq!(b.tool_change_s(Some(1), Some(2)), b.tool_change_time);
    }

    // Reference: IntuiLATHE `mechanics/design/motion.json` (27279ff): travel, chuck, rapids,
    // accelerations and spindle ramp of the design, calculated or read there. Requirement
    // R10 of the same repository: Ø100 x 100 in the chuck, Ø40 x 200 with the centre.
    #[test]
    fn intui_lathe_moves_as_its_design_says() {
        let m = MachineProfile::intui_lathe();
        let t = m.travel.unwrap();
        assert_eq!(t.x_limits, Some(AxisLimits::new(-35.0, 65.0)));
        assert_eq!(t.z_limits, Some(AxisLimits::new(-97.5, 160.5)));
        let d = m.dynamics.unwrap();
        for v in [d.x_max_vel_mm_s, d.z_max_vel_mm_s, d.traj_max_vel_mm_s] {
            assert!((v * 60.0 - 10_000.0).abs() < 1e-6 && (m.rapid_rate - 10_000.0).abs() < 1e-6);
        }
        assert_eq!((d.x_max_accel_mm_s2, d.z_max_accel_mm_s2), (2000.0, 2000.0));
        assert_eq!(d.spindle_accel_rpm_s, Some(2000.0));
        // body 55 deep behind jaws that stand 19.5 proud, Ø100
        let (back, front) = m
            .chuck
            .body
            .iter()
            .fold((0.0_f64, f64::MIN), |(b, f), p| (b.min(p.z), f.max(p.z)));
        assert_eq!((back, front), (-74.5, -19.5));
        assert!(m.chuck.body.iter().all(|p| p.r <= 50.0));
        assert_eq!(
            (m.max_turning_diameter, m.max_turning_length),
            (100.0, 200.0)
        );
    }

    // Reference: Hare & Forbes Machineryhouse product sheet, code C202 (Ø125 three-jaw
    // chuck): D3 30 bore, H 84, H1 58, Ø125, 3000 rpm, clamping 2.5-40 / 38-110.
    // The jaw steps are not on the sheet: see `modulathe_chuck_jaw`.
    #[test]
    fn modulathe_chuck_matches_the_c202_sheet() {
        let m = MachineProfile::modulathe_v2();
        let ext = |p: &[Zr]| {
            let f = |g: fn(&Zr) -> f64, init: f64, op: fn(f64, f64) -> f64| {
                p.iter().map(g).fold(init, op)
            };
            (
                f(|q| q.z, f64::INFINITY, f64::min),
                f(|q| q.z, f64::NEG_INFINITY, f64::max),
                f(|q| q.r, 0.0, f64::max),
            )
        };
        let (zmin, zmax, rmax) = ext(&m.chuck.body);
        assert_eq!(2.0 * rmax, 125.0, "Ø125");
        // the sheet rounds to whole millimetres; the profile holds the VEVOR model's
        // 57.3 / 83.3 (checked against the STEP in intuicam-io's tests)
        assert!((zmax - zmin - 58.0).abs() <= 1.0, "H1");
        assert!(
            (-zmin - 84.0).abs() <= 1.0,
            "H: back of the body behind the jaw faces"
        );
        assert_eq!(-zmax, 26.0, "jaws stand H - H1 proud");
        let (jmin, jmax, _) = ext(&m.chuck.jaw);
        assert_eq!(jmax, 0.0, "jaw front face at z = 0");
        assert!(jmin >= zmin, "jaw base stays inside the body");
        assert_eq!(m.spindle_bore, 30.0, "D3");
        assert_eq!(m.chuck_max_rpm, Some(3000.0));
        assert_eq!(m.effective_max_rpm(), 2000.0);
        assert_eq!(m.chuck.min_grip_diameter, 2.5);
        assert_eq!(m.chuck.max_grip_diameter, 110.0);
    }
}
