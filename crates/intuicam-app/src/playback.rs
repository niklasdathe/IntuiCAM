//! Machining playback in the window (`docs/plans/machining-playback.md`): the posted
//! program read back and laid out in time ([`intuicam_nc::Timeline`]), the material
//! along the run ([`intuicam_nc::MaterialRun`]) and the clock
//! ([`intuicam_view::playback::Transport`]) that the transport bar and the keys drive.

use std::sync::Arc;

use intuicam_cam::Plan;
use intuicam_geom::lathe::Zr;
use intuicam_nc::{operation_starts, MaterialRun, Timeline, ToolTableEntry, WaitKind};
use intuicam_post::{Dialect, Program};
use intuicam_tooling::MachineProfile;
use intuicam_view::lathe::{triangulate, PlaybackFrame};
use intuicam_view::playback::{clock, Transport};

/// Playback of one posted program.
pub struct Playback {
    /// What it was made from: the program text and the setup.
    pub key: (bool, String),
    /// The run in time.
    pub timeline: Timeline,
    /// When each operation starts, s (index = operation).
    pub op_starts: Vec<f64>,
    /// `(line, operation)` of each `(OPn)` comment.
    op_lines: Vec<(usize, usize)>,
    material: MaterialRun,
    /// The clock.
    pub transport: Transport,
    /// Wall time of the last frame (egui's `input.time`).
    last_wall: Option<f64>,
    /// Material drawn last, and its time.
    drawn: Option<(f64, Arc<Vec<[Zr; 3]>>)>,
}

impl Playback {
    /// Reads `program` back and lays it out on `machine`; the tools come from `plan`.
    ///
    /// # Errors
    ///
    /// When the program does not read back.
    pub fn new(
        program: &Program,
        plan: &Plan,
        machine: &MachineProfile,
        setup2: bool,
    ) -> Result<Self, String> {
        let dialect = match program.dialect {
            Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
            Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
        };
        let read = intuicam_nc::read(&program.text, dialect).map_err(|e| e.to_string())?;
        let timeline = Timeline::from_program(&read, machine);
        let op_lines = operation_starts(&program.text);
        let mut op_starts = vec![timeline.total_s(); plan.operations.len()];
        for &(line, op) in &op_lines {
            if let Some(slot) = op_starts.get_mut(op) {
                *slot = timeline
                    .items
                    .iter()
                    .find(|it| it.line > line)
                    .map_or(timeline.total_s(), |it| it.start_s);
            }
        }
        let table: Vec<ToolTableEntry> = program
            .tools
            .iter()
            .map(|t| ToolTableEntry {
                number: t.number,
                nose_radius: t.nose_radius,
                orientation: t.orientation,
            })
            .collect();
        Ok(Self {
            key: (setup2, program.text.clone()),
            material: MaterialRun::from_plan(plan, &table),
            timeline,
            op_starts,
            op_lines,
            transport: Transport::default(),
            last_wall: None,
            drawn: None,
        })
    }

    /// The operation running at time `t` (the last `(OPn)` at or before its line).
    #[must_use]
    pub fn operation_at(&self, t: f64) -> Option<usize> {
        let line = self.timeline.pose_at(t).line;
        self.op_lines
            .iter()
            .rev()
            .find(|(l, _)| *l <= line)
            .map(|&(_, op)| op)
    }

    /// Advances the clock by the wall time since the last frame (`now`, s). The first
    /// frame after a pause counts from itself, so a pause never jumps.
    pub fn tick(&mut self, now: f64) {
        let dt = self.last_wall.map_or(0.0, |l| (now - l).clamp(0.0, 0.25));
        self.last_wall = self.transport.playing.then_some(now);
        self.transport.advance(dt, self.timeline.total_s());
    }

    /// The frame at the clock's time for `plan`.
    pub fn frame(&mut self) -> PlaybackFrame {
        let t = self.transport.t;
        let material = match &self.drawn {
            Some((dt, tris)) if (*dt - t).abs() < 1e-12 => tris.clone(),
            _ => {
                let region = self.material.at(&self.timeline, t);
                let tris = Arc::new(triangulate(&region));
                self.drawn = Some((t, tris.clone()));
                tris
            }
        };
        let pose = self.timeline.pose_at(t);
        let operation = self.operation_at(t);
        let state = match pose.waiting {
            Some(WaitKind::ToolChange) => "tool change".to_string(),
            Some(WaitKind::SpindleAtSpeed) => "spindle to speed".to_string(),
            None if pose.cutting => format!("feed {:.1} mm/s", pose.speed_mm_s),
            None => format!("rapid {:.0} mm/s", pose.speed_mm_s),
        };
        let readout = vec![
            format!(
                "{} / {}   {:.0} %",
                clock(t),
                clock(self.timeline.total_s()),
                self.transport.rate() * 100.0
            ),
            format!(
                "line {}  T{}  S {:.0} rpm  {state}",
                pose.line,
                pose.tool.map_or("-".to_string(), |n| n.to_string()),
                pose.rpm
            ),
            format!("X {:.3}  Z {:.3}", 2.0 * pose.tool_at.r, pose.tool_at.z),
        ];
        let mut readout = readout;
        if self.timeline.stops.iter().any(|s| (s.t_s - t).abs() < 0.05) {
            readout.push("M0: the machine stops here for the operator".to_string());
        }
        PlaybackFrame {
            material,
            operation,
            tool_at: self.material.reference_point(pose.tool, pose.tool_at),
            readout,
        }
    }
}
