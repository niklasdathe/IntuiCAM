//! Machining playback in the window (`docs/plans/machining-playback.md`): the posted
//! program read back and laid out in time ([`intuicam_nc::Timeline`]), the material
//! along the run ([`intuicam_nc::MaterialRun`]) and the clock
//! ([`intuicam_view::playback::Transport`]) that the transport bar and the keys drive.

use std::sync::Arc;

use egui::Color32;
use intuicam_cam::Plan;
use intuicam_geom::lathe::Zr;
use intuicam_geom::{DMat4, DVec3};
use intuicam_nc::{operation_starts, MaterialRun, Timeline, ToolTableEntry, WaitKind};
use intuicam_post::{Dialect, Program};
use intuicam_tooling::assembly::{MachineAssembly, MachinePose};
use intuicam_tooling::MachineProfile;
use intuicam_view::lathe::{triangulate, PlaybackFrame};
use intuicam_view::playback::{clock, Marker, Transport};
use intuicam_view::view3d::{extrude_zr, revolve_region, PartMesh, Placed};

/// The material of a frame: its time, the region and its triangles.
type Drawn = (f64, geo::MultiPolygon<f64>, Arc<Vec<[Zr; 3]>>);

/// A LinuxCNC run to play instead of the planned one (`run_sim.py --trace`, plan P5).
pub struct Recorded {
    /// The file it came from.
    pub name: String,
    /// The servo-rate samples.
    pub trace: intuicam_nc::MachineTrace,
    /// The work offset it ran with: machine `Z` of the work zero, `X` as a radius.
    pub g54: Zr,
}

impl Recorded {
    /// Reads a trace (`.csv`, or `.csv.gz` by its name). `g54` is the work offset it ran
    /// with.
    ///
    /// # Errors
    ///
    /// When the bytes are no trace.
    pub fn parse(name: &str, bytes: &[u8], g54: Zr) -> Result<Self, String> {
        let text = if name.ends_with(".gz") {
            use std::io::Read;
            let mut s = String::new();
            flate2::read::GzDecoder::new(bytes)
                .read_to_string(&mut s)
                .map_err(|e| format!("{name}: {e}"))?;
            s
        } else {
            String::from_utf8(bytes.to_vec()).map_err(|e| format!("{name}: {e}"))?
        };
        let trace = intuicam_nc::MachineTrace::parse(&text).map_err(|e| format!("{name}: {e}"))?;
        Ok(Self {
            name: name.to_string(),
            trace,
            g54,
        })
    }
}

/// Playback of one posted program.
pub struct Playback {
    /// What it was made from: the setup, the program text and the recorded run's name.
    pub key: (bool, String, Option<String>),
    /// The run in time.
    pub timeline: Timeline,
    /// When each operation starts, s (index = operation).
    pub op_starts: Vec<f64>,
    /// `(line, operation)` of each `(OPn)` comment.
    op_lines: Vec<(usize, usize)>,
    material: MaterialRun,
    /// The clock.
    pub transport: Transport,
    /// Problems and program stops on the time bar.
    pub markers: Vec<Marker>,
    /// Which markers are problems (play can stop at them).
    pub problem: Vec<bool>,
    /// Wall time of the last frame (egui's `input.time`).
    last_wall: Option<f64>,
    /// Material drawn last: its time, the region and its triangles.
    drawn: Option<Drawn>,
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
        findings: &[intuicam_cam::Finding],
        theme: &intuicam_theme::Theme,
        recorded: Option<&Recorded>,
    ) -> Result<Self, String> {
        let dialect = match program.dialect {
            Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
            Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
        };
        let read = intuicam_nc::read(&program.text, dialect).map_err(|e| e.to_string())?;
        let timeline = match recorded {
            Some(r) => Timeline::from_trace(&r.trace, r.g54),
            None => Timeline::from_program(&read, machine),
        };
        if timeline.items.is_empty() {
            return Err("the run has no motion".into());
        }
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
        // where the readback's critical findings happen, its findings that name a line,
        // and the program stops
        let mut markers = Vec::new();
        let mut problem = Vec::new();
        for l in timeline.locate(plan, &table) {
            markers.push(Marker {
                t_s: l.t_s,
                color: theme.ui.error.c(),
                label: format!(
                    "CRITICAL: {} (line {}, {:.2} mm deep)",
                    l.kind.label(),
                    l.line,
                    l.depth_mm
                ),
            });
            problem.push(true);
        }
        for f in findings {
            let Some(line) = f
                .message
                .split("(line ")
                .nth(1)
                .and_then(|r| r.split(')').next())
                .and_then(|n| n.trim().parse::<usize>().ok())
            else {
                continue;
            };
            if let Some(t) = timeline.line_start_s(line) {
                markers.push(Marker {
                    t_s: t,
                    color: if f.is_critical() {
                        theme.ui.error.c()
                    } else {
                        theme.ui.warning.c()
                    },
                    label: format!("{}: {}", f.severity.label(), f.message),
                });
                problem.push(true);
            }
        }
        for s in &timeline.stops {
            markers.push(Marker {
                t_s: s.t_s,
                color: theme.view.feed.c(),
                label: format!(
                    "{} (line {}): the machine stops for the operator",
                    if s.optional { "M1" } else { "M0" },
                    s.line
                ),
            });
            problem.push(false);
        }
        Ok(Self {
            markers,
            problem,
            key: (
                setup2,
                program.text.clone(),
                recorded.map(|r| r.name.clone()),
            ),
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
    /// frame after a pause counts from itself, so a pause never jumps. With
    /// `stop_at_problems`, play pauses on each problem marker it reaches.
    pub fn tick(&mut self, now: f64, stop_at_problems: bool) {
        let dt = self.last_wall.map_or(0.0, |l| (now - l).clamp(0.0, 0.25));
        self.last_wall = self.transport.playing.then_some(now);
        let stops: Vec<f64> = if stop_at_problems {
            self.markers
                .iter()
                .zip(&self.problem)
                .filter(|(_, p)| **p)
                .map(|(m, _)| m.t_s)
                .collect()
        } else {
            Vec::new()
        };
        if self
            .transport
            .advance_with_stops(dt, self.timeline.total_s(), &stops)
            .is_some()
        {
            self.last_wall = None;
        }
    }

    /// The frame at the clock's time for `plan`.
    pub fn frame(&mut self) -> PlaybackFrame {
        let t = self.transport.t;
        let material = match &self.drawn {
            Some((dt, _, tris)) if (*dt - t).abs() < 1e-12 => tris.clone(),
            _ => {
                let region = self.material.at(&self.timeline, t);
                let tris = Arc::new(triangulate(&region));
                self.drawn = Some((t, region, tris.clone()));
                tris
            }
        };
        let pose = self.timeline.pose_at(t);
        let operation = self.operation_at(t);
        let state = match pose.waiting {
            Some(WaitKind::ToolChange) => "tool change".to_string(),
            Some(WaitKind::SpindleAtSpeed) => "spindle to speed".to_string(),
            Some(WaitKind::Standstill) => "standstill".to_string(),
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

    /// The material of the last [`Playback::frame`], and its time.
    #[must_use]
    pub fn drawn_region(&self) -> Option<(f64, &geo::MultiPolygon<f64>)> {
        self.drawn.as_ref().map(|(t, r, _)| (*t, r))
    }

    /// The tool in the toolpost and its spindle revolutions at the clock's time.
    #[must_use]
    pub fn tool_and_revs(&self) -> (Option<u32>, f64) {
        let p = self.timeline.pose_at(self.transport.t);
        (p.tool, p.spindle_revs)
    }
}

/// The spindle as drawn turns this many times slower than it runs, so the eye can follow
/// it (2000 rpm at 100 % shows as half a turn a second); the readout gives the real speed.
pub const SPINDLE_SLOWDOWN: f64 = 64.0;

/// The machine in 3D: its assembly (`intuicam_io::machine_model::assembly_for`, the
/// ModuLathe v2's B-rep envelopes for the default machine) and the tools of the program as
/// prisms of their plan outlines, with the bar as the run leaves it turned about the axis.
pub struct Machine3d {
    /// What it was made for: the machine id and the bar radius.
    pub key: (String, u64),
    headstock: PartMesh,
    chuck_body: PartMesh,
    jaws: Vec<PartMesh>,
    tailstock: Option<PartMesh>,
    carriage: PartMesh,
    cross_slide: PartMesh,
    turret: PartMesh,
    /// The assembly, for its pose transforms ([`MachineAssembly::transforms`], the
    /// clearance check's own).
    assembly: MachineAssembly,
    tools: Vec<(u32, PartMesh, PartMesh)>,
    stock: Option<(f64, PartMesh)>,
    /// Machine-part `z` of the plan's frame origin: part `z` minus the chuck face.
    chuck_face: f64,
    /// Where the view looks and how far it reaches, mm.
    pub centre: DVec3,
    /// Radius that fills the view at zoom 1, mm.
    pub radius: f64,
}

/// Half the thickness the holders and inserts are drawn with, mm: a 12 mm shank
/// (Paulimot set) and a 4.76 mm insert (ISO 1832 thickness code 04), drawn only.
const HOLDER_HALF: f64 = 6.0;
const INSERT_HALF: f64 = 2.4;

impl Machine3d {
    /// Builds the machine of `machine` for `plan` and the tools of `program`.
    ///
    /// # Errors
    ///
    /// When the machine model cannot be built.
    pub fn new(
        machine: &MachineProfile,
        plan: &Plan,
        program: &Program,
        theme: &intuicam_theme::Theme,
    ) -> Result<Self, String> {
        let w = &plan.workpiece;
        let a = intuicam_io::machine_model::assembly_for(machine, w.stock_radius, None, 0.5)
            .map_err(|e| e.to_string())?;
        let v = &theme.view;
        let frame = Color32::from_gray(150);
        let slide = Color32::from_rgb(120, 130, 145);
        let tools = program
            .tools
            .iter()
            .filter_map(|t| {
                let op = plan.operations.iter().find(|o| o.tool_number == t.number)?;
                let holder: Vec<[DVec3; 3]> = op
                    .holder
                    .iter()
                    .flat_map(|p| extrude_zr(p, HOLDER_HALF))
                    .collect();
                Some((
                    t.number,
                    PartMesh::from_tris(holder, v.holder.c()),
                    PartMesh::from_tris(extrude_zr(&op.outline, INSERT_HALF), v.insert.c()),
                ))
            })
            .collect();
        let length = (w.stock_front - w.stock_back()).max(20.0);
        let mid = 0.5 * (w.stock_front + w.stock_back()) - w.chuck_face;
        Ok(Self {
            key: (machine.id.clone(), w.stock_radius.to_bits()),
            headstock: PartMesh::new(&a.headstock, frame),
            chuck_body: PartMesh::new(&a.chuck_body, v.chuck_fill.c()),
            jaws: a
                .chuck_jaws
                .iter()
                .map(|j| PartMesh::new(j, v.jaw.c()))
                .collect(),
            tailstock: a.tailstock.as_ref().map(|t| PartMesh::new(t, frame)),
            carriage: PartMesh::new(&a.carriage, slide),
            cross_slide: PartMesh::new(&a.cross_slide, slide),
            turret: PartMesh::new(&a.turret_body, slide.gamma_multiply(0.9)),
            assembly: a.clone(),
            tools,
            stock: None,
            chuck_face: w.chuck_face,
            centre: DVec3::new(30.0, 0.0, mid),
            radius: 110.0 + 0.5 * length,
        })
    }

    /// The parts where they stand: the slides at the tool's reference point `tool_at`
    /// (part frame), the chuck turned by `revs` (shown [`SPINDLE_SLOWDOWN`] times
    /// slower), the bar `region` (part frame, made at time `t`).
    pub fn placed(
        &mut self,
        tool: Option<u32>,
        tool_at: Zr,
        revs: f64,
        t: f64,
        region: Option<&geo::MultiPolygon<f64>>,
        stock_color: Color32,
    ) -> Vec<Placed<'_>> {
        if let Some(region) = region {
            if self
                .stock
                .as_ref()
                .is_none_or(|(st, _)| (*st - t).abs() > 1e-12)
            {
                self.stock = Some((
                    t,
                    PartMesh::from_tris(revolve_region(region, 64), stock_color),
                ));
            }
        }
        let shift = DMat4::from_translation(DVec3::new(0.0, 0.0, -self.chuck_face));
        let (x, z) = (tool_at.r, tool_at.z - self.chuck_face);
        let tf = self.assembly.transforms(MachinePose {
            x,
            z,
            turret_angle_rad: 0.0,
            spindle_angle_rad: std::f64::consts::TAU * revs / SPINDLE_SLOWDOWN,
        });
        let spin = tf.spindle;
        let mut out = vec![
            Placed {
                part: &self.headstock,
                transform: DMat4::IDENTITY,
            },
            Placed {
                part: &self.chuck_body,
                transform: spin,
            },
            Placed {
                part: &self.carriage,
                transform: tf.carriage,
            },
            Placed {
                part: &self.cross_slide,
                transform: tf.cross_slide,
            },
            Placed {
                part: &self.turret,
                transform: tf.turret,
            },
        ];
        out.extend(self.jaws.iter().map(|j| Placed {
            part: j,
            transform: spin,
        }));
        if let Some(t) = &self.tailstock {
            out.push(Placed {
                part: t,
                transform: DMat4::IDENTITY,
            });
        }
        if let Some((_, s)) = &self.stock {
            out.push(Placed {
                part: s,
                transform: shift * spin,
            });
        }
        if let Some((_, holder, insert)) = tool.and_then(|n| self.tools.iter().find(|t| t.0 == n)) {
            // the tool's reference point is the pose (the cross slide's origin)
            let at = tf.cross_slide;
            out.push(Placed {
                part: holder,
                transform: at,
            });
            out.push(Placed {
                part: insert,
                transform: at,
            });
        }
        out
    }
}
