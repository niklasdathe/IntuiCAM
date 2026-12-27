//! LinuxCNC configuration (`.ini`) and tool table (`.tbl`) readers.
//!
//! Reads the machine limits, slide velocities, tool-change position and tool offsets
//! directly from LinuxCNC configuration files so that IntuiCAM plans and verifies
//! programs against the exact limits the controller enforces.
//!
//! References:
//! - LinuxCNC Configuration documentation ("INI Configuration", `[TRAJ]`, `[AXIS_X]`,
//!   `[AXIS_Z]`, `[JOINT_n]`, `[DISPLAY]`, `[EMCIO]`, `[SPINDLE_0]`).
//! - LinuxCNC User Manual, "Lathe Configuration" (machine `X` limits are radial even
//!   when programs run in `G7` diameter mode).
//! - LinuxCNC User Manual, "Tool Table Format" (`T`, `P`, `X`, `Z`, `D`, `I`, `J`, `Q`).
//! - ISO 31-1 / NIST SP 811: `1 inch = 25.4 mm` exact.

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::machine::{
    AxisLimits, Chuck, MachineDynamics, MachineProfile, SpindleEnvelope, ToolChanger, Travel,
};

/// Exact millimetre-per-inch conversion factor (ISO 31-1 / NIST SP 811).
pub const MM_PER_INCH: f64 = 25.4;

/// Errors while reading a LinuxCNC `.ini` file or converting it to a [`MachineProfile`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IniError {
    /// Syntax error on a specific 1-indexed line.
    #[error("line {line}: {message}")]
    Syntax {
        /// 1-indexed line number.
        line: usize,
        /// What is wrong.
        message: String,
    },
    /// A required `[SECTION] KEY` is missing.
    #[error("missing [{section}] {key}")]
    MissingKey {
        /// Section name.
        section: String,
        /// Key name.
        key: String,
    },
    /// A key's value could not be parsed.
    #[error("invalid [{section}] {key} = {value:?}: {reason}")]
    InvalidValue {
        /// Section name.
        section: String,
        /// Key name.
        key: String,
        /// Raw value string.
        value: String,
        /// What is wrong.
        reason: String,
    },
}

/// A parsed LinuxCNC `.ini` file preserving section/key order and duplicate keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinuxCncIni {
    /// `(section, key, value)` entries in file order.
    entries: Vec<(String, String, String)>,
}

impl LinuxCncIni {
    /// Parses the text of a LinuxCNC `.ini` file.
    ///
    /// Follows LinuxCNC's `IniFile` conventions: `[SECTION]` headers, `KEY = VALUE`
    /// pairs, `#` and `;` comments, and case-sensitive section and key names.
    ///
    /// # Errors
    ///
    /// [`IniError::Syntax`] for malformed section headers or lines without `=`.
    pub fn parse(text: &str) -> Result<Self, IniError> {
        let mut entries = Vec::new();
        let mut section: Option<String> = None;

        for (idx, raw) in text.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = strip_comment(raw).trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix('[') {
                let Some(end) = rest.find(']') else {
                    return Err(IniError::Syntax {
                        line: line_no,
                        message: "unclosed section header".into(),
                    });
                };
                let name = rest[..end].trim();
                if name.is_empty() {
                    return Err(IniError::Syntax {
                        line: line_no,
                        message: "empty section header".into(),
                    });
                }
                if !rest[end + 1..].trim().is_empty() {
                    return Err(IniError::Syntax {
                        line: line_no,
                        message: "trailing characters after section header".into(),
                    });
                }
                section = Some(name.to_string());
                continue;
            }
            let Some(sec) = &section else {
                return Err(IniError::Syntax {
                    line: line_no,
                    message: "key-value pair before any [SECTION] header".into(),
                });
            };
            let Some((k, v)) = trimmed.split_once('=') else {
                return Err(IniError::Syntax {
                    line: line_no,
                    message: "expected KEY = VALUE".into(),
                });
            };
            let key = k.trim();
            if key.is_empty() {
                return Err(IniError::Syntax {
                    line: line_no,
                    message: "empty key name".into(),
                });
            }
            entries.push((sec.clone(), key.to_string(), v.trim().to_string()));
        }

        Ok(Self { entries })
    }

    /// Parses a LinuxCNC `.ini` file, recursively expanding `#INCLUDE <path>` lines via
    /// `resolve(path)` (up to depth 16).
    ///
    /// Matches LinuxCNC's INI preprocessor convention so shared machine `.inc` files work
    /// seamlessly. [`Self::parse`] remains zero-I/O for pure-string fixtures.
    ///
    /// # Errors
    ///
    /// [`IniError::Syntax`] when `#INCLUDE` fails to resolve, exceeds depth 16, or
    /// any file has invalid syntax.
    pub fn parse_with_includes<F>(text: &str, mut resolve: F) -> Result<Self, IniError>
    where
        F: FnMut(&str) -> Result<String, String>,
    {
        let mut expanded = String::new();
        expand_ini_includes(text, 0, &mut resolve, &mut expanded)?;
        Self::parse(&expanded)
    }

    /// First value for `[section] key`, matching LinuxCNC's `IniFile::Find`.
    #[must_use]
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(s, k, _)| s == section && k == key)
            .map(|(_, _, v)| v.as_str())
    }

    /// All values for `[section] key` in file order.
    #[must_use]
    pub fn get_all(&self, section: &str, key: &str) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|(s, k, _)| s == section && k == key)
            .map(|(_, _, v)| v.as_str())
            .collect()
    }

    /// Parses `[section] key` as an `f64`, if present.
    ///
    /// # Errors
    ///
    /// [`IniError::InvalidValue`] if present but not a finite floating-point number.
    pub fn get_f64(&self, section: &str, key: &str) -> Result<Option<f64>, IniError> {
        let Some(raw) = self.get(section, key) else {
            return Ok(None);
        };
        let v: f64 = raw.parse().map_err(|_| IniError::InvalidValue {
            section: section.into(),
            key: key.into(),
            value: raw.into(),
            reason: "expected a number".into(),
        })?;
        if !v.is_finite() {
            return Err(IniError::InvalidValue {
                section: section.into(),
                key: key.into(),
                value: raw.into(),
                reason: "number must be finite".into(),
            });
        }
        Ok(Some(v))
    }

    /// Millimetres per machine linear unit from `[TRAJ] LINEAR_UNITS`.
    ///
    /// # Errors
    ///
    /// [`IniError::MissingKey`] if `[TRAJ] LINEAR_UNITS` is absent, or
    /// [`IniError::InvalidValue`] if the unit name is unrecognised.
    pub fn linear_unit_mm(&self) -> Result<f64, IniError> {
        let raw = self
            .get("TRAJ", "LINEAR_UNITS")
            .ok_or_else(|| IniError::MissingKey {
                section: "TRAJ".into(),
                key: "LINEAR_UNITS".into(),
            })?;
        match raw.to_ascii_lowercase().as_str() {
            "mm" | "metric" => Ok(1.0),
            "cm" => Ok(10.0),
            "inch" | "imperial" | "in" => Ok(MM_PER_INCH),
            _ => Err(IniError::InvalidValue {
                section: "TRAJ".into(),
                key: "LINEAR_UNITS".into(),
                value: raw.into(),
                reason: "expected mm, cm, or inch".into(),
            }),
        }
    }

    /// `true` when `[DISPLAY] LATHE` is set to a truthy value (`1`, `true`, `yes`).
    #[must_use]
    pub fn is_lathe(&self) -> bool {
        self.get("DISPLAY", "LATHE").is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
    }

    /// Tool table filename from `[EMCIO] TOOL_TABLE`, if present.
    #[must_use]
    pub fn tool_table_path(&self) -> Option<&str> {
        self.get("EMCIO", "TOOL_TABLE")
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Machine name from `[EMC] MACHINE`, if present.
    #[must_use]
    pub fn machine_name(&self) -> Option<&str> {
        self.get("EMC", "MACHINE")
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Resolves the joint index for an axis letter (`'X'` or `'Z'`) from
    /// `[TRAJ] COORDINATES` (LinuxCNC 2.8+ identity kinematics).
    fn joint_for_axis(&self, axis: char) -> Option<usize> {
        let coords = self.get("TRAJ", "COORDINATES")?;
        let target = axis.to_ascii_uppercase();
        coords
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .position(|c| c.to_ascii_uppercase() == target)
    }

    /// Looks up a numeric axis parameter, checking `[AXIS_<letter>]` first, then the
    /// mapped `[JOINT_<n>]` (LinuxCNC 2.8+), then legacy LinuxCNC 2.7 `[AXIS_<n>]`.
    fn axis_f64(&self, axis: char, legacy_idx: usize, key: &str) -> Result<Option<f64>, IniError> {
        let axis_sec = format!("AXIS_{}", axis.to_ascii_uppercase());
        if let Some(v) = self.get_f64(&axis_sec, key)? {
            return Ok(Some(v));
        }
        if let Some(j) = self.joint_for_axis(axis) {
            let joint_sec = format!("JOINT_{j}");
            if let Some(v) = self.get_f64(&joint_sec, key)? {
                return Ok(Some(v));
            }
        }
        let legacy_sec = format!("AXIS_{legacy_idx}");
        self.get_f64(&legacy_sec, key)
    }

    /// Machine-coordinate soft limits (mm) for `X` (radial) and `Z` (axial).
    ///
    /// # Errors
    ///
    /// [`IniError::MissingKey`] if `MIN_LIMIT` or `MAX_LIMIT` cannot be found for `X` or `Z`,
    /// or [`IniError::InvalidValue`] if a limit is not a valid number.
    pub fn axis_limits_mm(&self) -> Result<(AxisLimits, AxisLimits), IniError> {
        let scale = self.linear_unit_mm()?;
        let read_pair = |axis: char, legacy: usize| -> Result<AxisLimits, IniError> {
            let sec = format!("AXIS_{axis}");
            let min =
                self.axis_f64(axis, legacy, "MIN_LIMIT")?
                    .ok_or_else(|| IniError::MissingKey {
                        section: sec.clone(),
                        key: "MIN_LIMIT".into(),
                    })?;
            let max =
                self.axis_f64(axis, legacy, "MAX_LIMIT")?
                    .ok_or_else(|| IniError::MissingKey {
                        section: sec,
                        key: "MAX_LIMIT".into(),
                    })?;
            Ok(AxisLimits::new(min * scale, max * scale))
        };
        Ok((read_pair('X', 0)?, read_pair('Z', 2)?))
    }

    /// Machine-coordinate tool-change position `(z, x_radial)` in mm from
    /// `[EMCIO] TOOL_CHANGE_POSITION` (`X Y Z ...`), if present.
    ///
    /// # Errors
    ///
    /// [`IniError::InvalidValue`] if the value does not contain at least three finite numbers.
    pub fn tool_change_position_mm(&self) -> Result<Option<Zr>, IniError> {
        let Some(raw) = self.get("EMCIO", "TOOL_CHANGE_POSITION") else {
            return Ok(None);
        };
        let scale = self.linear_unit_mm()?;
        let nums: Result<Vec<f64>, _> = raw.split_whitespace().map(str::parse::<f64>).collect();
        let nums = nums.map_err(|_| IniError::InvalidValue {
            section: "EMCIO".into(),
            key: "TOOL_CHANGE_POSITION".into(),
            value: raw.into(),
            reason: "expected whitespace-separated coordinates (X Y Z)".into(),
        })?;
        if nums.len() < 3 || !nums[0].is_finite() || !nums[2].is_finite() {
            return Err(IniError::InvalidValue {
                section: "EMCIO".into(),
                key: "TOOL_CHANGE_POSITION".into(),
                value: raw.into(),
                reason: "expected at least X Y Z coordinates".into(),
            });
        }
        Ok(Some(Zr::new(nums[2] * scale, nums[0] * scale)))
    }

    /// Builds a [`MachineProfile`] from this LinuxCNC lathe `.ini` configuration.
    ///
    /// Populates exact soft limits (`Travel::from_limits`), rapid and feed rates
    /// (converted from units/sec to mm/min), tool-change position, and spindle speed.
    /// Parameters not present in a LinuxCNC `.ini` file (spindle power and torque, chuck grip
    /// range, turret station count) take conservative bench-lathe defaults.
    ///
    /// # Errors
    ///
    /// [`IniError`] if linear units or X/Z soft limits are missing or malformed.
    pub fn to_machine_profile(
        &self,
        id: &str,
        name: Option<&str>,
    ) -> Result<MachineProfile, IniError> {
        let scale = self.linear_unit_mm()?;
        let (x_limits, z_limits) = self.axis_limits_mm()?;
        let travel = Travel::from_limits(x_limits, z_limits);

        // LinuxCNC velocities are in machine units per second; IntuiCAM uses mm/min.
        let vx = self
            .axis_f64('X', 0, "MAX_VELOCITY")?
            .map(|v| v * scale * 60.0);
        let vz = self
            .axis_f64('Z', 2, "MAX_VELOCITY")?
            .map(|v| v * scale * 60.0);
        let traj_v = self
            .get_f64("TRAJ", "MAX_LINEAR_VELOCITY")?
            .or(self.get_f64("TRAJ", "MAX_VELOCITY")?)
            .map(|v| v * scale * 60.0);
        let rapid_rate = traj_v
            .or_else(|| match (vx, vz) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            })
            .unwrap_or(3000.0);
        let max_feed_rate = self
            .get_f64("TRAJ", "DEFAULT_LINEAR_VELOCITY")?
            .map_or(rapid_rate, |v| (v * scale * 60.0).min(rapid_rate));

        let max_rpm = self
            .get_f64("SPINDLE_0", "MAX_FORWARD_VELOCITY")?
            .or(self.get_f64("DISPLAY", "MAX_SPINDLE_0_SPEED")?)
            .unwrap_or(2500.0);

        let tool_change_position = self.tool_change_position_mm()?;
        let dynamics = self.axis_dynamics_mm()?;
        let display_name = name
            .or_else(|| self.machine_name())
            .unwrap_or(id)
            .to_string();

        // Largest turning diameter is bounded by twice the positive X reach (or stroke).
        let max_turning_diameter = (2.0 * x_limits.max.max(0.0)).max(travel.x);

        Ok(MachineProfile {
            id: id.to_string(),
            name: display_name,
            max_rpm,
            spindle_power_kw: 1.5,
            max_turning_diameter,
            max_turning_length: travel.z,
            spindle_bore: 38.0,
            rapid_rate,
            max_feed_rate,
            tool_change_time: 5.0,
            tool_indexing: None,
            turret_geometry: None,
            tailstock: None,
            bar_stop: None,
            scanner: false,
            tool_changer: ToolChanger::default(),
            travel: Some(travel),
            chuck: Chuck {
                min_grip_diameter: 3.0,
                max_grip_diameter: max_turning_diameter.min(200.0),
                grip_length: 12.0,
                jaw_clearance: 3.0,
                body: Vec::new(),
                bore_radius: None,
                jaw: Vec::new(),
                jaw_width: None,
                workholding: None,
            },
            chuck_max_rpm: None,
            tool_change_position,
            turret_envelope: None,
            // assumed: a four-pole induction motor (1440 rpm on 50 Hz) straight on the spindle
            spindle_envelope: SpindleEnvelope::from_base_rpm(
                1.5,
                1440.0,
                MachineProfile::DRIVE_EFFICIENCY,
            ),
            dynamics,
            post: "linuxcnc".into(),
            coolant: false,
        })
    }

    /// Reads axis and trajectory velocity (`mm/s`) and acceleration (`mm/s²`) limits from
    /// `[TRAJ]`, `[AXIS_X]` / `[AXIS_Z]`, and `[JOINT_n]` (LinuxCNC 2.8+).
    ///
    /// Returns `Ok(None)` if neither axis nor `[TRAJ]` specifies acceleration limits.
    ///
    /// # Errors
    ///
    /// [`IniError`] if `[TRAJ] LINEAR_UNITS` or a present numeric key is malformed.
    pub fn axis_dynamics_mm(&self) -> Result<Option<crate::machine::MachineDynamics>, IniError> {
        let scale = self.linear_unit_mm()?;
        let traj_v = self
            .get_f64("TRAJ", "MAX_LINEAR_VELOCITY")?
            .or(self.get_f64("TRAJ", "MAX_VELOCITY")?)
            .map(|v| v * scale);
        let vx = self
            .axis_f64('X', 0, "MAX_VELOCITY")?
            .map(|v| v * scale)
            .or(traj_v);
        let vz = self
            .axis_f64('Z', 2, "MAX_VELOCITY")?
            .map(|v| v * scale)
            .or(traj_v);

        let traj_a = self
            .get_f64("TRAJ", "MAX_LINEAR_ACCELERATION")?
            .or(self.get_f64("TRAJ", "MAX_ACCELERATION")?)
            .map(|a| a * scale);
        let ax = self
            .axis_f64('X', 0, "MAX_ACCELERATION")?
            .map(|a| a * scale)
            .or(traj_a);
        let az = self
            .axis_f64('Z', 2, "MAX_ACCELERATION")?
            .map(|a| a * scale)
            .or(traj_a);

        let (Some(x_vel), Some(z_vel), Some(x_acc), Some(z_acc)) = (vx, vz, ax, az) else {
            return Ok(None);
        };
        Ok(Some(crate::machine::MachineDynamics {
            x_max_vel_mm_s: x_vel,
            z_max_vel_mm_s: z_vel,
            traj_max_vel_mm_s: traj_v.unwrap_or_else(|| x_vel.min(z_vel)),
            x_max_accel_mm_s2: x_acc,
            z_max_accel_mm_s2: z_acc,
            traj_max_accel_mm_s2: traj_a,
            spindle_accel_rpm_s: None,
        }))
    }
}

/// Options for generating a headless virtual LinuxCNC `.ini` configuration from a
/// [`MachineProfile`].
#[derive(Debug, Clone, PartialEq)]
pub struct SimIniOptions {
    /// HAL file referenced by `[HAL] HALFILE` (default `"lathe_sim.hal"`).
    pub hal_file: String,
    /// Tool table path referenced by `[EMCIO] TOOL_TABLE` (default `"tool.tbl"`).
    pub tool_table: String,
    /// Parameter file referenced by `[RS274NGC] PARAMETER_FILE` (default `"sim.var"`).
    pub parameter_file: String,
    /// Display program referenced by `[DISPLAY] DISPLAY` (default `"dummy"`).
    pub display: String,
    /// Optional override for machine-coordinate X soft limits (radial, mm).
    pub x_limits: Option<AxisLimits>,
    /// Optional override for machine-coordinate Z soft limits (axial, mm).
    pub z_limits: Option<AxisLimits>,
    /// Linear axis acceleration (mm/s²) instead of the machine's own
    /// ([`MachineProfile::dynamics`]; 500 mm/s² for a machine without them).
    pub max_acceleration_mm_s2: Option<f64>,
}

impl Default for SimIniOptions {
    fn default() -> Self {
        Self {
            hal_file: "lathe_sim.hal".into(),
            tool_table: "tool.tbl".into(),
            parameter_file: "sim.var".into(),
            display: "dummy".into(),
            x_limits: None,
            z_limits: None,
            max_acceleration_mm_s2: None,
        }
    }
}

/// Derives default machine-coordinate `(x_limits, z_limits)` (mm, radial X) for
/// simulating `machine` in LinuxCNC when explicit soft limits are not already set.
#[must_use]
pub fn default_sim_limits(machine: &MachineProfile) -> (AxisLimits, AxisLimits) {
    let x = machine
        .travel
        .and_then(|t| t.x_limits)
        .unwrap_or_else(|| match machine.travel {
            Some(t) => AxisLimits::new(-5.0, t.x - 5.0),
            None => AxisLimits::new(-5.0, (machine.max_turning_diameter / 2.0 + 10.0).max(50.0)),
        });
    let z = machine
        .travel
        .and_then(|t| t.z_limits)
        .unwrap_or_else(|| match machine.travel {
            Some(t) => AxisLimits::new(-(t.z - 15.0), 15.0),
            None => AxisLimits::new(-machine.max_turning_length, 30.0),
        });
    (x, z)
}

/// Generates a complete LinuxCNC 2.8+ `uspace` 2-axis lathe `.ini` file (mm units,
/// `trivkins coordinates=xz`) matching `machine`'s travel, soft limits, slide speeds,
/// spindle/chuck speed limit, and tool-change position.
#[must_use]
pub fn generate_sim_ini(machine: &MachineProfile, opts: &SimIniOptions) -> String {
    use std::fmt::Write as _;

    let (def_x, def_z) = default_sim_limits(machine);
    let x = opts.x_limits.unwrap_or(def_x);
    let z = opts.z_limits.unwrap_or(def_z);
    let v_rapid = (machine.rapid_rate / 60.0).max(1.0);
    let v_default = (machine.max_feed_rate / 60.0).min(v_rapid).max(1.0);
    let own = |f: fn(&MachineDynamics) -> f64| {
        opts.max_acceleration_mm_s2
            .or(machine.dynamics.as_ref().map(f))
            .unwrap_or(500.0)
            .max(1.0)
    };
    let (accel_x, accel_z) = (own(|d| d.x_max_accel_mm_s2), own(|d| d.z_max_accel_mm_s2));
    let accel = accel_x.max(accel_z);
    let rpm = machine.effective_max_rpm().max(1.0);

    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Virtual LinuxCNC lathe configuration for {}\n\
         # Generated from MachineProfile {:?} by IntuiCAM.\n",
        machine.name, machine.id
    );
    let _ = writeln!(out, "[EMC]");
    let _ = writeln!(out, "VERSION = 1.1");
    let _ = writeln!(out, "MACHINE = {}", machine.name);
    let _ = writeln!(out, "DEBUG = 0\n");

    let _ = writeln!(out, "[DISPLAY]");
    let _ = writeln!(out, "DISPLAY = {}", opts.display);
    let _ = writeln!(out, "LATHE = 1");
    let _ = writeln!(out, "MAX_FEED_OVERRIDE = 100.0");
    let _ = writeln!(out, "MAX_SPINDLE_0_SPEED = {rpm:.3}\n");

    let _ = writeln!(out, "[RS274NGC]");
    let _ = writeln!(out, "PARAMETER_FILE = {}", opts.parameter_file);
    let _ = writeln!(out, "RS274NGC_STARTUP_CODE = G21 G18 G90 G40 G80\n");

    let _ = writeln!(out, "[EMCMOT]");
    let _ = writeln!(out, "EMCMOT = motmod");
    let _ = writeln!(out, "COMM_TIMEOUT = 1.0");
    let _ = writeln!(out, "BASE_PERIOD = 0");
    let _ = writeln!(out, "SERVO_PERIOD = 1000000\n");

    let _ = writeln!(out, "[TASK]");
    let _ = writeln!(out, "TASK = milltask");
    let _ = writeln!(out, "CYCLE_TIME = 0.001\n");

    let _ = writeln!(out, "[HAL]");
    let _ = writeln!(out, "HALFILE = {}\n", opts.hal_file);

    let _ = writeln!(out, "[TRAJ]");
    let _ = writeln!(out, "COORDINATES = X Z");
    let _ = writeln!(out, "LINEAR_UNITS = mm");
    let _ = writeln!(out, "ANGULAR_UNITS = degree");
    let _ = writeln!(out, "DEFAULT_LINEAR_VELOCITY = {v_default:.6}");
    let _ = writeln!(out, "MAX_LINEAR_VELOCITY = {v_rapid:.6}");
    let _ = writeln!(out, "DEFAULT_LINEAR_ACCELERATION = {accel:.3}");
    let _ = writeln!(out, "MAX_LINEAR_ACCELERATION = {accel:.3}\n");

    let _ = writeln!(out, "[EMCIO]");
    let _ = writeln!(out, "CYCLE_TIME = 0.100");
    let _ = writeln!(out, "TOOL_TABLE = {}", opts.tool_table);
    if let Some(tc) = machine.tool_change_position {
        let _ = writeln!(out, "TOOL_CHANGE_POSITION = {:.6} 0.0 {:.6}", tc.r, tc.z);
    }
    let _ = writeln!(out);

    let _ = writeln!(out, "[KINS]");
    let _ = writeln!(out, "KINEMATICS = trivkins coordinates=xz");
    let _ = writeln!(out, "JOINTS = 2\n");

    let _ = writeln!(out, "[SPINDLE_0]");
    let _ = writeln!(out, "MAX_FORWARD_VELOCITY = {rpm:.3}\n");

    for (axis, joint, lim, accel) in [('X', 0, x, accel_x), ('Z', 1, z, accel_z)] {
        let _ = writeln!(out, "[AXIS_{axis}]");
        let _ = writeln!(out, "MIN_LIMIT = {:.6}", lim.min);
        let _ = writeln!(out, "MAX_LIMIT = {:.6}", lim.max);
        let _ = writeln!(out, "MAX_VELOCITY = {v_rapid:.6}");
        let _ = writeln!(out, "MAX_ACCELERATION = {accel:.3}\n");

        let _ = writeln!(out, "[JOINT_{joint}]");
        let _ = writeln!(out, "TYPE = LINEAR");
        let _ = writeln!(out, "MIN_LIMIT = {:.6}", lim.min);
        let _ = writeln!(out, "MAX_LIMIT = {:.6}", lim.max);
        let _ = writeln!(out, "MAX_VELOCITY = {v_rapid:.6}");
        let _ = writeln!(out, "MAX_ACCELERATION = {accel:.3}");
        let _ = writeln!(out, "FERROR = 50.0");
        let _ = writeln!(out, "MIN_FERROR = 10.0");
        let _ = writeln!(out, "HOME = 0.0");
        let _ = writeln!(out, "HOME_OFFSET = 0.0");
        let _ = writeln!(out, "HOME_SEARCH_VEL = 0.0");
        let _ = writeln!(out, "HOME_LATCH_VEL = 0.0");
        let _ = writeln!(out, "HOME_SEQUENCE = 0\n");
    }

    out
}

/// Errors while reading a LinuxCNC `.tbl` tool table file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolTableError {
    /// Syntax or value error on a specific 1-indexed line.
    #[error("line {line}: {message}")]
    Line {
        /// 1-indexed line number.
        line: usize,
        /// What is wrong.
        message: String,
    },
}

/// One row of a LinuxCNC `.tbl` tool table, with linear values converted to mm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinuxCncToolEntry {
    /// Tool number (`T`).
    pub tool: u32,
    /// Pocket number (`P`).
    pub pocket: u32,
    /// Radial tool offset (`X`, mm).
    pub x: f64,
    /// Axial tool offset (`Z`, mm).
    pub z: f64,
    /// Tool nose diameter (`D`, mm; `2 * rε` for lathe inserts).
    pub diameter: f64,
    /// Front angle (`I`, degrees).
    pub front_angle: f64,
    /// Back angle (`J`, degrees).
    pub back_angle: f64,
    /// Lathe tool orientation (`Q`, 0–9).
    pub orientation: u8,
    /// Optional comment after `;`.
    pub comment: String,
}

impl LinuxCncToolEntry {
    /// Tool nose radius `D / 2` (mm).
    #[must_use]
    pub fn nose_radius(&self) -> f64 {
        self.diameter / 2.0
    }
}

/// Parses a LinuxCNC tool table (`.tbl`), scaling linear words (`X`, `Z`, `D`) by
/// `linear_unit_mm` (1.0 for mm, 25.4 for inches).
///
/// Follows LinuxCNC's `tooldata_read` format: `T<n> P<p> [X..] [Z..] [D..] [I..] [J..] [Q..] [;comment]`.
///
/// # Errors
///
/// [`ToolTableError::Line`] if a non-blank, non-comment line is missing `T` or `P` or
/// contains a malformed word.
pub fn parse_tool_table(
    text: &str,
    linear_unit_mm: f64,
) -> Result<Vec<LinuxCncToolEntry>, ToolTableError> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let (body, comment) = match raw.split_once(';') {
            Some((b, c)) => (b.trim(), c.trim().to_string()),
            None => (raw.trim(), String::new()),
        };
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let mut tool: Option<u32> = None;
        let mut pocket: Option<u32> = None;
        let mut x = 0.0;
        let mut z = 0.0;
        let mut diameter = 0.0;
        let mut front_angle = 0.0;
        let mut back_angle = 0.0;
        let mut orientation: u8 = 0;

        for token in body.split_whitespace() {
            let mut chars = token.chars();
            let Some(letter) = chars.next() else {
                continue;
            };
            let rest = chars.as_str();
            let err = |msg: &str| ToolTableError::Line {
                line: line_no,
                message: format!("{token:?}: {msg}"),
            };
            match letter.to_ascii_uppercase() {
                'T' => {
                    tool = Some(rest.parse().map_err(|_| err("invalid tool number"))?);
                }
                'P' => {
                    pocket = Some(rest.parse().map_err(|_| err("invalid pocket number"))?);
                }
                'X' => {
                    x = parse_finite(rest).ok_or_else(|| err("invalid X offset"))? * linear_unit_mm;
                }
                'Z' => {
                    z = parse_finite(rest).ok_or_else(|| err("invalid Z offset"))? * linear_unit_mm;
                }
                'D' => {
                    diameter = parse_finite(rest).ok_or_else(|| err("invalid D diameter"))?
                        * linear_unit_mm;
                }
                'I' => {
                    front_angle = parse_finite(rest).ok_or_else(|| err("invalid I angle"))?;
                }
                'J' => {
                    back_angle = parse_finite(rest).ok_or_else(|| err("invalid J angle"))?;
                }
                'Q' => {
                    let q: u8 = rest.parse().map_err(|_| err("invalid Q orientation"))?;
                    if q > 9 {
                        return Err(err("orientation Q must be 0..=9"));
                    }
                    orientation = q;
                }
                // Other LinuxCNC axes (Y, A, B, C, U, V, W) are parsed and validated
                // even though two-axis turning does not use them.
                'Y' | 'A' | 'B' | 'C' | 'U' | 'V' | 'W' => {
                    let _ = parse_finite(rest).ok_or_else(|| err("invalid axis offset"))?;
                }
                _ => return Err(err("unknown tool table word")),
            }
        }

        let tool = tool.ok_or_else(|| ToolTableError::Line {
            line: line_no,
            message: "missing T tool number".into(),
        })?;
        let pocket = pocket.ok_or_else(|| ToolTableError::Line {
            line: line_no,
            message: "missing P pocket number".into(),
        })?;
        out.push(LinuxCncToolEntry {
            tool,
            pocket,
            x,
            z,
            diameter,
            front_angle,
            back_angle,
            orientation,
            comment,
        });
    }
    Ok(out)
}

fn parse_finite(s: &str) -> Option<f64> {
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

fn strip_comment(line: &str) -> &str {
    let mut end = line.len();
    for (i, ch) in line.char_indices() {
        if ch == '#' || ch == ';' {
            end = i;
            break;
        }
    }
    &line[..end]
}

fn expand_ini_includes<F>(
    text: &str,
    depth: usize,
    resolve: &mut F,
    out: &mut String,
) -> Result<(), IniError>
where
    F: FnMut(&str) -> Result<String, String>,
{
    if depth > 16 {
        return Err(IniError::Syntax {
            line: 1,
            message: "#INCLUDE recursion depth exceeded 16".into(),
        });
    }
    for (idx, raw) in text.lines().enumerate() {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("#include") {
            let valid_sep = rest.is_empty() || rest.starts_with(char::is_whitespace);
            if valid_sep {
                let arg = trimmed["#include".len()..].trim();
                let path = arg.trim_matches('"').trim_matches('\'').trim();
                if path.is_empty() {
                    return Err(IniError::Syntax {
                        line: idx + 1,
                        message: "empty #INCLUDE path".into(),
                    });
                }
                let inc = resolve(path).map_err(|msg| IniError::Syntax {
                    line: idx + 1,
                    message: format!("#INCLUDE {path}: {msg}"),
                })?;
                expand_ini_includes(&inc, depth + 1, resolve, out)?;
                continue;
            }
        }
        out.push_str(raw);
        out.push('\n');
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: LinuxCNC `configs/sim/axis/lathe.ini` conventions (inch units,
    // `[TRAJ] LINEAR_UNITS = inch`, `[DISPLAY] LATHE = 1`, `[AXIS_X]` / `[AXIS_Z]`
    // limits, `[EMCIO] TOOL_CHANGE_POSITION = 2 0 1`), converted with the exact
    // 25.4 mm/in factor (ISO 31-1 / NIST SP 811).
    #[test]
    fn parses_inch_lathe_ini_to_mm_profile() {
        let ini_text = r#"
# Simulated inch lathe configuration
[EMC]
MACHINE = Sim-Lathe-Inch

[DISPLAY]
LATHE = 1

[TRAJ]
COORDINATES = X Z
LINEAR_UNITS = inch
MAX_LINEAR_VELOCITY = 2.0
MAX_LINEAR_ACCELERATION = 20.0

[EMCIO]
TOOL_TABLE = lathe.tbl
TOOL_CHANGE_POSITION = 2.0 0.0 1.0

[SPINDLE_0]
MAX_FORWARD_VELOCITY = 3000

[AXIS_X]
MIN_LIMIT = -1.0
MAX_LIMIT = 10.0
MAX_VELOCITY = 1.5
MAX_ACCELERATION = 15.0

[AXIS_Z]
MIN_LIMIT = -18.0
MAX_LIMIT = 2.0
MAX_VELOCITY = 1.5
MAX_ACCELERATION = 18.0
"#;
        let ini = LinuxCncIni::parse(ini_text).unwrap();
        assert!(ini.is_lathe());
        assert_eq!(ini.tool_table_path(), Some("lathe.tbl"));
        assert!((ini.linear_unit_mm().unwrap() - 25.4).abs() < 1e-12);

        let m = ini.to_machine_profile("sim-lathe", None).unwrap();
        assert_eq!(m.name, "Sim-Lathe-Inch");
        assert_eq!(m.post, "linuxcnc");
        assert_eq!(m.max_rpm, 3000.0);
        // 2.0 in/s * 25.4 mm/in * 60 s/min = 3048.0 mm/min
        assert!((m.rapid_rate - 3048.0).abs() < 1e-9);

        let dyn_lim = m.dynamics.expect("dynamics populated");
        assert!((dyn_lim.x_max_vel_mm_s - 1.5 * 25.4).abs() < 1e-9);
        assert!((dyn_lim.z_max_vel_mm_s - 1.5 * 25.4).abs() < 1e-9);
        assert!((dyn_lim.traj_max_vel_mm_s - 2.0 * 25.4).abs() < 1e-9);
        assert!((dyn_lim.x_max_accel_mm_s2 - 15.0 * 25.4).abs() < 1e-9);
        assert!((dyn_lim.z_max_accel_mm_s2 - 18.0 * 25.4).abs() < 1e-9);
        assert!((dyn_lim.traj_max_accel_mm_s2.unwrap() - 20.0 * 25.4).abs() < 1e-9);

        let t = m.travel.unwrap();
        let xl = t.x_limits.unwrap();
        let zl = t.z_limits.unwrap();
        assert!((xl.min - (-25.4)).abs() < 1e-9);
        assert!((xl.max - 254.0).abs() < 1e-9);
        assert!((t.x - 11.0 * 25.4).abs() < 1e-9);
        assert!((zl.min - (-18.0 * 25.4)).abs() < 1e-9);
        assert!((zl.max - (2.0 * 25.4)).abs() < 1e-9);
        assert!((t.z - 20.0 * 25.4).abs() < 1e-9);

        let tc = m.tool_change_position.unwrap();
        assert!((tc.r - 2.0 * 25.4).abs() < 1e-9);
        assert!((tc.z - 1.0 * 25.4).abs() < 1e-9);
    }

    // Reference: LinuxCNC 2.8+ identity-kinematics joint fallback (`[TRAJ] COORDINATES = X Z`
    // maps X -> JOINT_0 and Z -> JOINT_1) when `[AXIS_X]` / `[AXIS_Z]` omit limits.
    #[test]
    fn falls_back_to_joint_sections_and_mm_units() {
        let ini_text = r#"
[TRAJ]
COORDINATES = X Z
LINEAR_UNITS = mm

[JOINT_0]
MIN_LIMIT = -5.0
MAX_LIMIT = 120.0
MAX_VELOCITY = 25.0

[JOINT_1]
MIN_LIMIT = -300.0
MAX_LIMIT = 20.0
MAX_VELOCITY = 50.0
"#;
        let ini = LinuxCncIni::parse(ini_text).unwrap();
        let m = ini
            .to_machine_profile("mm-lathe", Some("Metric Lathe"))
            .unwrap();
        assert_eq!(m.name, "Metric Lathe");
        assert_eq!(m.dynamics, None);
        let t = m.travel.unwrap();
        assert_eq!(t.x_limits, Some(AxisLimits::new(-5.0, 120.0)));
        assert_eq!(t.z_limits, Some(AxisLimits::new(-300.0, 20.0)));
        // min(25, 50) mm/s * 60 = 1500 mm/min
        assert!((m.rapid_rate - 1500.0).abs() < 1e-9);
    }

    // Reference: LinuxCNC User Manual, "Tool Table Format" (`T`, `P`, `X`, `Z`, `D`, `I`, `J`, `Q`).
    #[test]
    fn parses_linuxcnc_tool_table() {
        let tbl = r#"
; Lathe tool table in inches
T1 P1 X0.5 Z-1.0 D0.03125 I95 J5 Q2 ; OD roughing CNMG
T2 P2 X-0.25 Z-1.5 D0.015625 I93 J32 Q3 ; Boring bar
T5 P5 Z-2.0 D0 Q9 ; Drill
"#;
        let entries = parse_tool_table(tbl, MM_PER_INCH).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].tool, 1);
        assert_eq!(entries[0].pocket, 1);
        assert!((entries[0].x - 12.7).abs() < 1e-9);
        assert!((entries[0].z - (-25.4)).abs() < 1e-9);
        assert!((entries[0].nose_radius() - 0.03125 * 25.4 / 2.0).abs() < 1e-9);
        assert_eq!(entries[0].orientation, 2);
        assert_eq!(entries[0].comment, "OD roughing CNMG");

        assert_eq!(entries[1].orientation, 3);
        assert_eq!(entries[2].tool, 5);
        assert_eq!(entries[2].orientation, 9);
    }

    #[test]
    fn rejects_malformed_ini_and_tool_table() {
        assert!(LinuxCncIni::parse("KEY = 1").is_err());
        assert!(LinuxCncIni::parse("[TRAJ\nLINEAR_UNITS = mm").is_err());
        assert!(LinuxCncIni::parse("[TRAJ]\nNO_EQUALS").is_err());
        assert!(parse_tool_table("T1 X1.0", 1.0).is_err()); // missing P
        assert!(parse_tool_table("T1 P1 Q10", 1.0).is_err()); // Q > 9
    }

    // Reference: LinuxCNC INI configuration conventions (`[TRAJ]`, `[AXIS_X]`,
    // `[AXIS_Z]`, `[JOINT_0]`, `[JOINT_1]`, `[KINS]`, `[SPINDLE_0]`): every built-in
    // MachineProfile generates a valid lathe INI whose limits, travel strokes, rapid
    // speed, and effective max RPM round-trip identically through LinuxCncIni::parse.
    #[test]
    fn generates_and_round_trips_builtin_sim_inis() {
        for mut m in MachineProfile::builtin() {
            if m.id == "generic-fanuc" {
                m.chuck_max_rpm = Some(2800.0);
                m.tool_change_position = Some(Zr::new(25.0, 140.0));
            }
            let ini_text = generate_sim_ini(&m, &SimIniOptions::default());
            let parsed = LinuxCncIni::parse(&ini_text).unwrap();
            assert!(parsed.is_lathe(), "{}", m.id);
            assert!((parsed.linear_unit_mm().unwrap() - 1.0).abs() < 1e-12);

            let (want_x, want_z) = default_sim_limits(&m);
            let rt = parsed.to_machine_profile(&m.id, Some(&m.name)).unwrap();
            let travel = rt.travel.expect("travel populated");
            let got_x = travel.x_limits.expect("x_limits");
            let got_z = travel.z_limits.expect("z_limits");
            assert!((got_x.min - want_x.min).abs() < 1e-5, "{}", m.id);
            assert!((got_x.max - want_x.max).abs() < 1e-5, "{}", m.id);
            assert!((got_z.min - want_z.min).abs() < 1e-5, "{}", m.id);
            assert!((got_z.max - want_z.max).abs() < 1e-5, "{}", m.id);
            assert!((travel.x - want_x.stroke()).abs() < 1e-5, "{}", m.id);
            assert!((travel.z - want_z.stroke()).abs() < 1e-5, "{}", m.id);
            assert!((rt.rapid_rate - m.rapid_rate).abs() < 1e-2, "{}", m.id);
            assert!(
                (rt.effective_max_rpm() - m.effective_max_rpm()).abs() < 1e-2,
                "{}",
                m.id
            );
            assert_eq!(rt.tool_change_position, m.tool_change_position, "{}", m.id);
            let dyn_lim = rt.dynamics.expect("dynamics populated in sim ini");
            assert!((dyn_lim.traj_max_vel_mm_s - m.rapid_rate / 60.0).abs() < 1e-3);
            assert!(dyn_lim.x_max_accel_mm_s2 > 0.0 && dyn_lim.z_max_accel_mm_s2 > 0.0);
        }
    }

    // Reference: LinuxCNC INI `#INCLUDE` preprocessor directive loads shared `.inc`
    // sections recursively up to depth 16 and detects cycles.
    #[test]
    fn parses_ini_with_includes() {
        let top = "[EMC]\nMACHINE = Included Lathe\n#INCLUDE base.inc\n";
        let base = "[DISPLAY]\nLATHE = 1\n[TRAJ]\nCOORDINATES = X Z\nLINEAR_UNITS = mm\n[AXIS_X]\nMIN_LIMIT = -5\nMAX_LIMIT = 120\n[AXIS_Z]\nMIN_LIMIT = -300\nMAX_LIMIT = 15\n";
        let ini = LinuxCncIni::parse_with_includes(top, |p| match p {
            "base.inc" => Ok(base.to_string()),
            _ => Err("not found".into()),
        })
        .unwrap();
        let prof = ini.to_machine_profile("inc-test", None).unwrap();
        assert_eq!(prof.name, "Included Lathe");
        assert_eq!(prof.travel.unwrap().x, 125.0);

        let cyclic = "#INCLUDE self.inc\n";
        assert!(LinuxCncIni::parse_with_includes(cyclic, |_| Ok(cyclic.to_string())).is_err());
    }
}
