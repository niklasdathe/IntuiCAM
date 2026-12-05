//! Lathe profiles: what the machine can do, configured once.

use serde::{Deserialize, Serialize};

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
    pub tool_change_time: f64,
    /// Number of turret stations.
    pub turret_stations: u32,
    /// Chuck.
    pub chuck: Chuck,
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
            turret_stations: 12,
            chuck: Chuck {
                min_grip_diameter: 8.0,
                max_grip_diameter: 200.0,
                grip_length: 15.0,
                jaw_clearance: 3.0,
            },
            post: "fanuc".into(),
            coolant: true,
        }
    }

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
            turret_stations: 8,
            chuck: Chuck {
                min_grip_diameter: 3.0,
                max_grip_diameter: 100.0,
                grip_length: 12.0,
                jaw_clearance: 3.0,
            },
            post: "linuxcnc".into(),
            coolant: false,
        }
    }

    /// The built-in profiles.
    #[must_use]
    pub fn builtin() -> Vec<Self> {
        vec![Self::generic_fanuc(), Self::bench_linuxcnc()]
    }

    /// Spindle speed (rpm) for cutting speed `vc` (m/min) at `diameter` (mm), limited to
    /// the machine's top speed.
    #[must_use]
    pub fn rpm_for(&self, vc: f64, diameter: f64) -> f64 {
        let d = diameter.max(0.5);
        (1000.0 * vc / (std::f64::consts::PI * d)).min(self.max_rpm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: n = 1000·vc / (π·D) (Sandvik formula sheet): 200 m/min on Ø50 is
    // 1273.24 rpm.
    #[test]
    fn rpm_is_clamped() {
        let m = MachineProfile::generic_fanuc();
        assert!((m.rpm_for(200.0, 50.0) - 1273.2).abs() < 0.1);
        assert!((m.rpm_for(200.0, 1.0) - m.max_rpm).abs() < 1e-9);
    }
}
