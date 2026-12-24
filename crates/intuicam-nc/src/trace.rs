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

use geo::MultiPolygon;
use intuicam_cam::simulate::{Cut, Verification};
use intuicam_cam::{Plan, Toolpath};
use intuicam_geom::lathe::{simplify, Zr};
use intuicam_tooling::assembly::MachinePose;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::check::{reference, ToolTableEntry};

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

    /// Servo periods by which the trajectory planner's labels of a sample
    /// (`motion.current-vel`, `motion.program-line`, `motion.motion-type`) lead its
    /// position (`joint.N.pos-fb`): LinuxCNC interpolates the planner's points to the
    /// joints (cubic interpolation) and the joints feed back a period later, so the
    /// position reaches where the planner was a few periods afterwards (3 on the sim's
    /// configs at 1 kHz). Found as the shift that best matches the planner's speed to
    /// the speed of the positions (least squares, 0 to 10 periods; 0 when the trace has
    /// no speed). Without it the last periods of a move are labelled with the next move:
    /// the end of a plunge as the rapid that retracts (issue #286).
    #[must_use]
    pub fn label_lead(&self) -> usize {
        let s = &self.samples;
        if s.len() < 20 || s.iter().all(|q| q.vel_mm_s == 0.0) {
            return 0;
        }
        let speed: Vec<f64> = s
            .windows(2)
            .map(|w| {
                let dt = w[1].t_s - w[0].t_s;
                if dt > 0.0 {
                    (w[1].x_mm - w[0].x_mm).hypot(w[1].z_mm - w[0].z_mm) / dt
                } else {
                    0.0
                }
            })
            .collect();
        let cost = |k: usize| -> f64 {
            // speed[i - 1] is the speed into sample i
            (11..s.len())
                .map(|i| (s[i - k].vel_mm_s.abs() - speed[i - 1]).powi(2))
                .sum()
        };
        (0..=10)
            .min_by(|&a, &b| cost(a).total_cmp(&cost(b)))
            .unwrap_or(0)
    }

    /// The trace with each sample's program line and motion type taken from `lead`
    /// periods earlier ([`MachineTrace::label_lead`]), so that they name the move the
    /// position belongs to. The first `lead` samples keep their own.
    #[must_use]
    pub fn with_labels_aligned(&self, lead: usize) -> MachineTrace {
        let mut out = self.clone();
        for i in lead..out.samples.len() {
            out.samples[i].line = self.samples[i - lead].line;
            out.samples[i].motion_type = self.samples[i - lead].motion_type;
        }
        out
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

    /// The Intui lathe of `niklasdathe/linuxcnc-lathe-sim` (`configs/intui_lathe/machine.inc`):
    /// machine zero 100 mm in front of the jaw face, the length of the longest part held in
    /// the chuck alone.
    pub const INTUI_LATHE_SIM: MachineKinematics = MachineKinematics {
        jaw_face_z_mm: -100.0,
    };

    /// The simulated machine with this [`MachineProfile`](intuicam_tooling::MachineProfile)
    /// id; the ModuLathe's figures for a machine without its own.
    #[must_use]
    pub fn for_machine(id: &str) -> Self {
        match id {
            "intui-lathe" => Self::INTUI_LATHE_SIM,
            _ => Self::MODULATHE_V2_SIM,
        }
    }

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

/// Largest distance (mm) a simplified trace may stand off the recorded samples: far below
/// the 1 µm the program's words are written to, so the
/// removal swept along it differs from the one swept along every sample by at most this.
pub const TRACE_SIMPLIFY_MM: f64 = 0.0005;

/// How the trace was turned into cuts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TraceCuts {
    /// The cuts, in run order: one per stretch of one tool.
    #[serde(skip)]
    pub cuts: Vec<Cut>,
    /// The tool of each cut.
    #[serde(skip)]
    pub tools: Vec<u32>,
    /// Samples read (all of them, tool 0 included).
    pub samples: usize,
    /// Points kept after simplification, over all cuts.
    pub points: usize,
    /// Leading samples left out (the move from the start position to the program's first
    /// point).
    pub skipped_leading_samples: usize,
    /// Samples taken while no tool was in place, or with a tool the tool table or the plan
    /// does not hold (left out of the removal).
    pub unknown_tool_samples: usize,
    /// Of those, the ones where the slides moved: a tool the removal does not know moved
    /// (before the first tool change the machine stands at its start position).
    pub unknown_tool_samples_moving: usize,
    /// Samples of spindle-synchronised motion are not told apart in the trace (LinuxCNC
    /// reports them as feed); a thread pass is swept like a feed, at the depth it
    /// reached, as the readback sweeps `G76` at its root (C6 treats threads exactly).
    pub note: String,
}

/// The run of `trace` as cuts on `plan`'s bar.
///
/// Each sample's machine position becomes the programmed point in work coordinates,
/// `(z, r) = (z_mm, x_mm) − work_zero` (`work_zero` is the `G54` origin in machine
/// coordinates, X as a radius; IntuiCAM's tool tables carry no length offsets, `X0 Z0`),
/// then the tool's reference point by the tool table's orientation, exactly as
/// [`crate::check`] moves the program it reads back. Consecutive samples of one tool and
/// one kind (traverse: `motion_type` 1 and 4, otherwise feed) are simplified by
/// Douglas–Peucker within [`TRACE_SIMPLIFY_MM`].
///
/// The leading samples up to the end of program line `first_line` (the program's first
/// move, as `motion.program-line` reports it) are left out: they carry the machine from
/// wherever it stood when the program started, which the program does not say and the
/// readback does not know. Where it stood is the setup's matter (closed loop C3).
#[must_use]
pub fn trace_cuts(
    plan: &Plan,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    first_line: i32,
) -> TraceCuts {
    trace_cuts_by(plan, trace, tools, work_zero, first_line, |s| {
        matches!(s.motion_type, 1 | 4)
    })
}

/// [`trace_cuts`] with the rule that tells which samples must not cut (swept as rapids,
/// so material they meet is reported as a rapid collision). [`trace_cuts`] uses the
/// motion type alone; the collision check of the run ([`crate::closed_loop`]) adds feeds
/// with the spindle stopped.
#[must_use]
pub fn trace_cuts_by(
    plan: &Plan,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    first_line: i32,
    must_not_cut: impl Fn(&TraceSample) -> bool,
) -> TraceCuts {
    let mut out = TraceCuts {
        samples: trace.samples.len(),
        note: "spindle-synchronised moves are swept as feeds".into(),
        ..TraceCuts::default()
    };
    // runs of (tool, rapid?, points in work coordinates)
    let mut runs: Vec<(i32, bool, Vec<Zr>)> = Vec::new();
    let start = trace
        .samples
        .iter()
        .position(|s| s.line > first_line)
        .unwrap_or(trace.samples.len());
    // the first kept move starts where the skipped one ended
    out.skipped_leading_samples = start.saturating_sub(1);
    for s in &trace.samples[start.saturating_sub(1)..] {
        let p = Zr::new(s.z_mm - work_zero.z, s.x_mm - work_zero.r);
        let rapid = must_not_cut(s);
        match runs.last_mut() {
            Some((t, r, pts)) if *t == s.tool && *r == rapid => pts.push(p),
            Some((t, _, pts)) if *t == s.tool => {
                // a new kind starts where the last one ended
                let last = *pts.last().expect("runs are never empty");
                runs.push((s.tool, rapid, vec![last, p]));
            }
            _ => runs.push((s.tool, rapid, vec![p])),
        }
    }
    let mut current: Option<(i32, Toolpath)> = None;
    let mut centre_drilled = false;
    let mut flush = |current: &mut Option<(i32, Toolpath)>, out: &mut TraceCuts| {
        if let Some((n, path)) = current.take() {
            let op = plan
                .operations
                .iter()
                .find(|o| i64::from(o.tool_number) == i64::from(n));
            if let Some(op) = op {
                // a stretch of rapids only is kept too: it removes nothing, but what it
                // runs into is a collision
                if !path.moves.is_empty() {
                    let centre = plan.centre_for_tool(op.tool_number, centre_drilled);
                    centre_drilled |= plan.drills_centre(op.tool_number);
                    out.tools.push(op.tool_number);
                    out.cuts.push(Cut {
                        outline: op.outline.clone(),
                        holder: op.holder.clone(),
                        path,
                        centre,
                    });
                }
            }
        }
    };
    for (tool, rapid, pts) in runs {
        let entry = u32::try_from(tool)
            .ok()
            .filter(|&n| n > 0)
            .and_then(|n| tools.iter().find(|t| t.number == n))
            .filter(|_| {
                plan.operations
                    .iter()
                    .any(|o| i64::from(o.tool_number) == i64::from(tool))
            });
        let Some(to_ref) = entry.and_then(reference) else {
            out.unknown_tool_samples += pts.len();
            if pts.windows(2).any(|w| w[0].distance(w[1]) > 1e-9) {
                out.unknown_tool_samples_moving += pts.len();
            }
            continue;
        };
        let pts: Vec<Zr> = simplify(&pts, TRACE_SIMPLIFY_MM)
            .into_iter()
            .map(&to_ref)
            .collect();
        out.points += pts.len();
        if current
            .as_ref()
            .is_none_or(|(t, p)| *t != tool || p.end().distance(pts[0]) > 1e-9)
        {
            flush(&mut current, &mut out);
            current = Some((tool, Toolpath::new(pts[0])));
        }
        let path = &mut current.as_mut().expect("set above").1;
        for &q in &pts[1..] {
            if rapid {
                path.rapid(q);
            } else {
                // the feed value only labels the move here; the removal is geometric
                path.feed(q, 0.0);
            }
        }
    }
    flush(&mut current, &mut out);
    out
}

/// Simulates the run of `trace` on `plan`'s bar ([`Plan::simulate_material`]): the
/// verification and the material left, with how the trace was turned into cuts.
#[must_use]
pub fn simulate_trace(
    plan: &Plan,
    trace: &MachineTrace,
    tools: &[ToolTableEntry],
    work_zero: Zr,
    first_line: i32,
) -> (Verification, MultiPolygon<f64>, TraceCuts) {
    let cuts = trace_cuts(plan, trace, tools, work_zero, first_line);
    let (v, left) = plan.simulate_material(&cuts.cuts);
    (v, left, cuts)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: linuxcnc-lathe-sim e83179d, `configs/intui_lathe/machine.inc` (jaw face at
    // Z -100) and `configs/modulathe_v2` (Z -40), the machines the traces come from.
    #[test]
    fn every_simulated_machine_has_its_own_jaw_face() {
        let jaw = |id| MachineKinematics::for_machine(id).jaw_face_z_mm;
        assert_eq!(jaw("intui-lathe"), -100.0);
        assert_eq!(jaw("modulathe-v2"), -40.0);
    }

    // Reference: none outside; the header and values are the first rows of the sim's
    // recorded trace `tests/reference/linuxcnc/01_facing_and_od_turn_g64p0.001.trace.csv.gz`
    // (sim commit e7f80b1). Regression test of the reader.
    const HEAD: &str = "sample,t_s,x_mm,z_mm,spindle_revs,spindle_deg,spindle_rpm,vel_mm_s,tool,line,motion_type,in_position\n";

    // Reference: closed form. A move along Z whose planner speed ramps 0 → 5 → 0 mm/s
    // (1 mm/s per period) and whose position follows the planner `k` periods late: the
    // shift that matches the speeds is `k`, and after alignment the sample where the
    // position stops carries the move's own line.
    #[test]
    fn label_lead_finds_a_known_lag() {
        for k in [0usize, 1, 3, 5] {
            let n = 60;
            #[allow(clippy::cast_precision_loss)]
            let v: Vec<f64> = (0..n)
                .map(|i| {
                    let i = i as f64;
                    if !(10.0..=20.0).contains(&i) {
                        0.0
                    } else {
                        5.0 - (i - 15.0).abs()
                    }
                })
                .collect();
            // planner position: integral of v; joints k periods late
            let mut p = vec![0.0; n];
            for i in 1..n {
                p[i] = p[i - 1] + v[i] * 0.001;
            }
            #[allow(clippy::cast_precision_loss)]
            let samples: Vec<TraceSample> = (0..n)
                .map(|i| TraceSample {
                    sample: i as u64,
                    t_s: i as f64 * 0.001,
                    x_mm: 0.0,
                    z_mm: if i >= k { p[i - k] } else { 0.0 },
                    spindle_revs: 0.0,
                    spindle_rpm: 0.0,
                    vel_mm_s: v[i],
                    tool: 1,
                    line: if i <= 20 { 7 } else { 8 },
                    motion_type: if i <= 20 { 2 } else { 1 },
                    in_position: false,
                })
                .collect();
            let t = MachineTrace { samples };
            assert_eq!(t.label_lead(), k);
            let a = t.with_labels_aligned(k);
            assert_eq!(a.samples[20 + k].line, 7);
            assert_eq!(a.samples[20 + k].motion_type, 2);
            assert_eq!(a.samples[21 + k].line, 8);
        }
    }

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
