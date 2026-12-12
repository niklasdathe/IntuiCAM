//! The servo-rate run trace of a program on the virtual LinuxCNC lathe, and the
//! kinematics that turn one trace sample into the pose of the machine twin
//! (closed-loop verification, phase C1; `docs/plans/closed-loop-verification.md`).
//!
//! The trace is the CSV that `runner/run_sim.py --trace` of `niklasdathe/linuxcnc-lathe-sim`
//! writes: one row per servo period, recorded by LinuxCNC's `sampler` / `halsampler`
//! (LinuxCNC HAL manual, `man 9 sampler`, `man 1 halsampler`) from the pins listed in the
//! sim's `hal/trace.hal`. Columns are found by their header name, so added columns do not
//! break the reader; `sample`, `x_mm`, `z_mm` and `spindle_revs` are required.
//!
//! Axes per ISO 841:2001 / DIN 66217: `X` radial (the trace's `x_mm` is a radius, the
//! LinuxCNC joint 0 position), `Z` along the spindle, positive towards the tailstock.
//! The spindle angle is `2π · spindle_revs`, counter-clockwise about `+Z` seen from `+Z`
//! (the sense of `glRotatef` with a positive angle, which LinuxCNC's Vismach applies to
//! `spindle.0.revs`).
//!
//! No I/O: the caller passes the text.

use std::f64::consts::TAU;

use intuicam_tooling::assembly::MachinePose;
use thiserror::Error;

/// One servo period of the run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceSample {
    /// The sampler's sample number (consecutive unless samples were dropped).
    pub sample: u64,
    /// Time since the program started, s (0 when the column is missing).
    pub t_s: f64,
    /// Machine `X` (joint 0 feedback, radius), mm.
    pub x_mm: f64,
    /// Machine `Z` (joint 1 feedback), mm.
    pub z_mm: f64,
    /// Spindle position, revolutions (`spindle.0.revs`).
    pub spindle_revs: f64,
    /// Commanded spindle speed, rpm, signed (`spindle.0.speed-out`).
    pub spindle_rpm: f64,
    /// Trajectory speed, mm/s (`motion.current-vel`).
    pub vel_mm_s: f64,
    /// Tool in the toolpost (`iocontrol.0.tool-number`, 0 = none).
    pub tool: i32,
    /// Program line being executed (1-based, 0 = none).
    pub line: i32,
    /// `motion.motion-type`: 1 traverse, 2 feed, 3 arc, 4 tool change, 5 probe.
    pub motion_type: i32,
    /// `motion.in-position`: the trajectory planner is idle.
    pub in_position: bool,
}

/// A parsed run trace.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MachineTrace {
    /// The samples in file order.
    pub samples: Vec<TraceSample>,
}

/// Why a trace could not be read.
#[derive(Debug, Error, PartialEq)]
pub enum TraceError {
    /// The text has no header line.
    #[error("trace is empty")]
    Empty,
    /// A required column is missing from the header.
    #[error("trace has no `{0}` column")]
    MissingColumn(&'static str),
    /// A value does not parse.
    #[error("trace line {line}: column `{column}`: cannot read {value:?}")]
    BadValue {
        /// 1-based line in the text.
        line: usize,
        /// Column name.
        column: String,
        /// The text found.
        value: String,
    },
    /// A row has fewer fields than the header.
    #[error("trace line {line}: {found} fields, the header has {expected}")]
    ShortRow {
        /// 1-based line in the text.
        line: usize,
        /// Fields in the row.
        found: usize,
        /// Fields in the header.
        expected: usize,
    },
}

impl MachineTrace {
    /// Reads the CSV text of a trace (header line first, comma separated).
    ///
    /// # Errors
    ///
    /// [`TraceError`] on a missing header or required column, a short row or a value that
    /// does not parse.
    pub fn parse(text: &str) -> Result<MachineTrace, TraceError> {
        let mut lines = text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty());
        let (_, header) = lines.next().ok_or(TraceError::Empty)?;
        let names: Vec<&str> = header.split(',').map(str::trim).collect();
        let col = |name: &str| names.iter().position(|n| *n == name);
        let need = |name: &'static str| col(name).ok_or(TraceError::MissingColumn(name));
        let (c_sample, c_x, c_z, c_revs) = (
            need("sample")?,
            need("x_mm")?,
            need("z_mm")?,
            need("spindle_revs")?,
        );
        let (c_t, c_rpm, c_vel, c_tool, c_line, c_mtype, c_inpos) = (
            col("t_s"),
            col("spindle_rpm"),
            col("vel_mm_s"),
            col("tool"),
            col("line"),
            col("motion_type"),
            col("in_position"),
        );
        let mut samples = Vec::new();
        for (i, row) in lines {
            let fields: Vec<&str> = row.split(',').map(str::trim).collect();
            if fields.len() < names.len() {
                return Err(TraceError::ShortRow {
                    line: i + 1,
                    found: fields.len(),
                    expected: names.len(),
                });
            }
            let bad = |c: usize| TraceError::BadValue {
                line: i + 1,
                column: names[c].to_string(),
                value: fields[c].to_string(),
            };
            let f = |c: usize| fields[c].parse::<f64>().map_err(|_| bad(c));
            let fo = |c: Option<usize>| c.map_or(Ok(0.0), f);
            let io = |c: Option<usize>| {
                c.map_or(Ok(0), |c| fields[c].parse::<i32>().map_err(|_| bad(c)))
            };
            samples.push(TraceSample {
                sample: fields[c_sample].parse().map_err(|_| bad(c_sample))?,
                t_s: fo(c_t)?,
                x_mm: f(c_x)?,
                z_mm: f(c_z)?,
                spindle_revs: f(c_revs)?,
                spindle_rpm: fo(c_rpm)?,
                vel_mm_s: fo(c_vel)?,
                tool: io(c_tool)?,
                line: io(c_line)?,
                motion_type: io(c_mtype)?,
                in_position: io(c_inpos)? != 0,
            });
        }
        Ok(MachineTrace { samples })
    }

    /// Samples missing between the first and the last (gaps in the sample numbers): a
    /// real-time run that missed servo periods.
    #[must_use]
    pub fn dropped_samples(&self) -> u64 {
        self.samples
            .windows(2)
            .map(|w| w[1].sample.saturating_sub(w[0].sample).saturating_sub(1))
            .sum()
    }
}

/// Binds LinuxCNC machine coordinates to the machine twin's frame.
///
/// The twin (the full ModuLathe v2 assembly, `intuicam-io::machine_model::full`) has the
/// chuck jaw front face at `z = 0` and its pose is the tool-tip reference point; LinuxCNC's
/// machine zero is the tool tip on the spindle axis at the stock's front face. Both use
/// ISO 841 axes, so the map is a shift along `Z` by the jaw face's machine `Z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineKinematics {
    /// Machine `Z` of the jaw front face, mm (negative: the stock sticks out towards `+Z`).
    pub jaw_face_z_mm: f64,
}

impl MachineKinematics {
    /// The ModuLathe v2 of `niklasdathe/linuxcnc-lathe-sim` (sim PR 9,
    /// `vismach/modulathe_v2_gui.py`): 40 mm stock stick-out, so the jaw face is at machine
    /// `Z = -40`. A simulation choice, not from the ModuLathe drawings (**unverified**);
    /// the Vismach gate (`intuicam-io/tests/vismach_twin.rs`) pins it to the sim.
    pub const MODULATHE_V2_SIM: MachineKinematics = MachineKinematics {
        jaw_face_z_mm: -40.0,
    };

    /// The twin's pose for machine coordinates `x`, `z` (mm) and the spindle at `revs`.
    #[must_use]
    pub fn pose_at(&self, x: f64, z: f64, revs: f64) -> MachinePose {
        MachinePose {
            x,
            z: z - self.jaw_face_z_mm,
            turret_angle_rad: 0.0,
            spindle_angle_rad: TAU * revs,
        }
    }

    /// The twin's pose at one trace sample.
    #[must_use]
    pub fn pose(&self, s: &TraceSample) -> MachinePose {
        self.pose_at(s.x_mm, s.z_mm, s.spindle_revs)
    }

    /// A point of the twin's frame in LinuxCNC machine coordinates.
    #[must_use]
    pub fn to_machine(&self, p: [f64; 3]) -> [f64; 3] {
        [p[0], p[1], p[2] + self.jaw_face_z_mm]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: none outside; the header and values are the first rows of the sim's
    // recorded trace `tests/reference/linuxcnc/01_facing_and_od_turn_g64p0.001.trace.csv.gz`
    // (sim commit e7f80b1). Regression test of the reader.
    const HEAD: &str = "sample,t_s,x_mm,z_mm,spindle_revs,spindle_deg,spindle_rpm,vel_mm_s,tool,line,motion_type,in_position\n";

    #[test]
    fn reads_rows_by_header_name() {
        let text = format!(
            "{HEAD}0,0.000,0.000000,0.000000,0.000000,0.0000,0.000,0.000000,0,0,0,1\n\
             1,0.001,1.5,-2.25,0.5,180.0,1200.0,3.3,2,14,2,0\n\
             3,0.003,1.5,-2.25,0.5,180.0,1200.0,3.3,2,14,2,0\n"
        );
        let t = MachineTrace::parse(&text).unwrap();
        assert_eq!(t.samples.len(), 3);
        let s = t.samples[1];
        assert_eq!((s.x_mm, s.z_mm, s.spindle_revs), (1.5, -2.25, 0.5));
        assert_eq!(
            (s.tool, s.line, s.motion_type, s.in_position),
            (2, 14, 2, false)
        );
        assert!(t.samples[0].in_position);
        assert_eq!(t.dropped_samples(), 1);
    }

    #[test]
    fn missing_column_and_bad_value_are_reported() {
        assert_eq!(
            MachineTrace::parse("sample,x_mm,z_mm\n0,1,2\n"),
            Err(TraceError::MissingColumn("spindle_revs"))
        );
        assert!(matches!(
            MachineTrace::parse("sample,x_mm,z_mm,spindle_revs\n0,1,x,2\n"),
            Err(TraceError::BadValue { line: 2, .. })
        ));
        assert!(matches!(
            MachineTrace::parse("sample,x_mm,z_mm,spindle_revs\n0,1\n"),
            Err(TraceError::ShortRow { line: 2, .. })
        ));
    }

    #[test]
    fn modulathe_pose_shifts_z_by_the_stick_out() {
        let k = MachineKinematics::MODULATHE_V2_SIM;
        let p = k.pose_at(12.0, -5.0, 0.25);
        assert_eq!((p.x, p.z), (12.0, 35.0));
        assert!((p.spindle_angle_rad - TAU / 4.0).abs() < 1e-15);
        assert_eq!(k.to_machine([1.0, 2.0, 35.0]), [1.0, 2.0, -5.0]);
    }
}
