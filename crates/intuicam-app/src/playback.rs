//! Machining playback in the window (`docs/plans/machining-playback.md`): the posted
//! program read back and laid out in time ([`intuicam_nc::Timeline`]), the material
//! along the run ([`intuicam_nc::MaterialRun`]) and the clock
//! ([`intuicam_view::playback::Transport`]) that the transport bar and the keys drive.

use std::sync::Arc;

use egui::Color32;
use intuicam_cam::Plan;
use intuicam_geom::lathe::Zr;
use intuicam_geom::{DMat4, DVec3};
use intuicam_io::machine_model::exported::{ExportedGroup, ExportedMachine};
use intuicam_nc::{
    operation_starts, LocatedKind, MaterialRun, StopKind, StopMark, Timeline, ToolTableEntry,
    WaitKind,
};
use intuicam_post::{Dialect, Program};
use intuicam_tooling::assembly::{MachineAssembly, MachinePose};
use intuicam_tooling::{centre_mesh, MachineProfile, TailstockPlace};
use intuicam_view::lathe::{triangulate, PlaybackFrame};
use intuicam_view::playback::{clock, Marker, Transport};
use intuicam_view::view3d::{self, extrude_zr, revolve_region, PartMesh, Placed};

#[derive(Clone, Copy, PartialEq)]
struct Request {
    time: f64,
    // None selects the 2D section.
    color: Option<Color32>,
}

struct Drawn {
    request: Request,
    section: Arc<Vec<[Zr; 3]>>,
    solid: Option<PartMesh>,
}

/// What a stop of the program asks of the operator.
fn at_stop(kind: StopKind) -> &'static str {
    match kind {
        StopKind::Program => "M0: the machine stops here for the operator",
        StopKind::Optional => "M1: the machine stops here if the optional stop is on",
        StopKind::StartAgain => "M2: the program ends here and goes on when it is started again",
    }
}

impl Request {
    fn build(self, material: &mut MaterialRun, timeline: &Timeline) -> Drawn {
        let region = material.at(timeline, self.time);
        Drawn {
            request: self,
            section: Arc::new(if self.color.is_none() {
                triangulate(&region)
            } else {
                Vec::new()
            }),
            solid: self
                .color
                .map(|c| PartMesh::from_tris(revolve_region(&region, 128), c)),
        }
    }
}

// One outstanding request. On completion the next UI pass submits only the current
// position. A replacement program owns fresh channels so results cannot cross jobs.
#[cfg(not(target_arch = "wasm32"))]
struct Worker {
    tx: std::sync::mpsc::SyncSender<(Request, egui::Context)>,
    rx: std::sync::mpsc::Receiver<Drawn>,
    busy: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Worker {
    fn start(mut material: MaterialRun, timeline: Arc<Timeline>) -> Option<Self> {
        let (tx, requests) = std::sync::mpsc::sync_channel::<(Request, egui::Context)>(1);
        let (results, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("stock preview".into())
            .spawn(move || {
                while let Ok((request, ctx)) = requests.recv() {
                    if results
                        .send(request.build(&mut material, &timeline))
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok()?;
        Some(Self {
            tx,
            rx,
            busy: false,
        })
    }

    fn poll(
        &mut self,
        ctx: &egui::Context,
        request: Request,
        drawn: &mut Option<Drawn>,
        playing: bool,
    ) -> bool {
        use std::sync::mpsc::TryRecvError;
        match self.rx.try_recv() {
            Ok(result) => {
                self.busy = false;
                if result.request == request
                    || (playing
                        && result.request.color == request.color
                        && result.request.time <= request.time)
                {
                    *drawn = Some(result);
                }
            }
            Err(TryRecvError::Disconnected) => return false,
            Err(TryRecvError::Empty) => {}
        }
        if !self.busy && drawn.as_ref().is_none_or(|d| d.request != request) {
            self.busy = self.tx.try_send((request, ctx.clone())).is_ok();
            if !self.busy {
                return false;
            }
        }
        if self.busy {
            // Also recover if the worker exits before sending its repaint.
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        true
    }
}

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
    pub timeline: Arc<Timeline>,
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
    problem_times: Vec<f64>,
    /// Wall time of the last frame (egui's `input.time`).
    last_wall: Option<f64>,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<Worker>,
    /// Material drawn last, tagged with its exact timestamp and view.
    drawn: Option<Drawn>,
}

impl Playback {
    /// Reads `program` back and lays it out on `machine`; the tools come from `plan`.
    /// `deviation` is what the post may stand off the plan, as for [`intuicam_nc::check()`].
    ///
    /// # Errors
    ///
    /// When the program does not read back.
    #[allow(clippy::too_many_arguments)] // one call, from the app
    pub fn new(
        program: &Program,
        plan: &Plan,
        machine: &MachineProfile,
        tools: &intuicam_tooling::ToolLibrary,
        setup2: bool,
        readback: Option<&intuicam_nc::CheckReport>,
        deviation: f64,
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
            None => Timeline::from_program_at(
                &read,
                machine,
                &intuicam_cam::stations::plan_stations(&plan.operations, tools, machine)
                    .with_swaps(),
            ),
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
        // the readback has simulated the planned run: only a problem it met needs a search
        let clean = recorded.is_none()
            && readback
                .and_then(|r| r.verification.as_ref())
                .is_some_and(|v| !LocatedKind::any_in(v, deviation));
        let located = if clean {
            Vec::new()
        } else {
            timeline.locate(plan, &table, deviation)
        };
        for l in located {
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
        for f in readback.iter().flat_map(|r| &r.findings) {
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
                label: format!("{} (line {})", at_stop(s.kind), s.line),
            });
            problem.push(false);
        }
        let mut problem_times: Vec<_> = markers
            .iter()
            .zip(&problem)
            .filter_map(|(m, p)| p.then_some(m.t_s))
            .collect();
        problem_times.sort_by(f64::total_cmp);
        let material = MaterialRun::from_plan(plan, &table);
        let timeline = Arc::new(timeline);
        Ok(Self {
            #[cfg(not(target_arch = "wasm32"))]
            worker: Worker::start(material.clone(), timeline.clone()),
            markers,
            problem,
            problem_times,
            key: (
                setup2,
                program.text.clone(),
                recorded.map(|r| r.name.clone()),
            ),
            material,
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
        let end = self.op_lines.partition_point(|(l, _)| *l <= line);
        self.op_lines[..end].last().map(|&(_, op)| op)
    }

    /// Advances the clock by the wall time since the last frame (`now`, s). The first
    /// frame after a pause counts from itself, so a pause never jumps. With
    /// `stop_at_problems`, play pauses on each problem marker it reaches.
    pub fn tick(&mut self, now: f64, stop_at_problems: bool) {
        let dt = self.last_wall.map_or(0.0, |l| (now - l).clamp(0.0, 0.25));
        self.last_wall = self.transport.playing.then_some(now);
        let stops = if stop_at_problems {
            let i = self
                .problem_times
                .partition_point(|&s| s <= self.transport.t);
            &self.problem_times[i..(i + 1).min(self.problem_times.len())]
        } else {
            &[]
        };
        if self
            .transport
            .advance_with_stops(dt, self.timeline.total_s(), stops)
            .is_some()
        {
            self.last_wall = None;
        }
    }

    /// The frame at the clock's time for `plan`.
    pub fn frame(&mut self, _ctx: &egui::Context, color: Option<Color32>) -> PlaybackFrame {
        let t = self.transport.t;
        // A dwell or tool change has no swept volume. Reuse its first section.
        let time = self.timeline.item_at(t).map_or(t, |k| {
            let item = &self.timeline.items[k];
            if matches!(item.kind, intuicam_nc::playback::ItemKind::Wait { .. }) {
                item.start_s
            } else {
                t
            }
        });
        let request = Request { time, color };
        #[cfg(not(target_arch = "wasm32"))]
        let asynchronous = {
            if self.worker.as_mut().is_some_and(|worker| {
                !worker.poll(_ctx, request, &mut self.drawn, self.transport.playing)
            }) {
                self.worker = None;
            }
            self.worker.is_some()
        };
        #[cfg(target_arch = "wasm32")]
        let asynchronous = false;
        if !asynchronous && self.drawn.as_ref().is_none_or(|d| d.request != request) {
            self.drawn = Some(request.build(&mut self.material, &self.timeline));
        }
        // Never show a later cut after a rewind, or a stale result on a paused seek.
        if self.drawn.as_ref().is_some_and(|d| {
            d.request.color != color
                || d.request.time > time
                || (!self.transport.playing && d.request != request)
        }) {
            self.drawn = None;
        }
        let material = self
            .drawn
            .as_ref()
            .map(|d| d.section.clone())
            .unwrap_or_default();
        let pose = self.timeline.pose_at(t);
        let operation = self.operation_at(t);
        let state = match pose.waiting {
            Some(WaitKind::ToolChange) => "tool change".to_string(),
            Some(WaitKind::SpindleAtSpeed) => "spindle to speed".to_string(),
            Some(WaitKind::Dwell) => "dwell".to_string(),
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
        match &self.drawn {
            None => readout.push("Stock updating".into()),
            Some(d) if d.request != request => {
                readout.push(format!("Stock at {:.3} s", d.request.time))
            }
            _ => {}
        }
        let here = |s: &&StopMark| (s.t_s - t).abs() < 0.05;
        if let Some(s) = self.timeline.stops.iter().find(here) {
            readout.push(at_stop(s.kind).to_string());
        }
        PlaybackFrame {
            material,
            operation,
            tool_at: self.material.reference_point(pose.tool, pose.tool_at),
            readout,
        }
    }

    /// Stock for the current 3D frame, if ready.
    pub fn solid(&self) -> Option<&PartMesh> {
        self.drawn.as_ref()?.solid.as_ref()
    }

    /// Current tool and spindle turns.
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
    envelopes: Envelopes,
    /// The machine's and the tools' solids, on their way from the kernel worker.
    #[cfg(target_arch = "wasm32")]
    solids: Option<crate::kernel::Reply<MachineAssembly>>,
    #[cfg(target_arch = "wasm32")]
    replacements: Vec<(
        u32,
        crate::kernel::Reply<intuicam_io::tool_model::ToolSolids>,
    )>,
    tools: Vec<(u32, PartMesh, PartMesh)>,
    /// The live centre of a plan that uses the tailstock, in part coordinates.
    live_centre: Option<PartMesh>,
    /// The machine's own tailstock and where the plan has it, when both are known.
    tailstock: Option<(intuicam_tooling::Tailstock, TailstockPlace)>,
    #[cfg(not(target_arch = "wasm32"))]
    replacements: std::sync::mpsc::Receiver<(u32, PartMesh, PartMesh)>,
    /// The ModuLathe from exact B-rep, once read (it takes a few seconds, in the
    /// background).
    brep: Option<BrepParts>,
    /// The machine exported from its own CAD (the Intui lathe), once read.
    exported: Option<ExportedParts>,
    /// The turret station of each tool of the program.
    stations: intuicam_tooling::ToolStationMap,
    /// The real machine's read under way, and where from.
    #[cfg(not(target_arch = "wasm32"))]
    loading: Option<(String, LoadSlot)>,
    /// What the 3D view draws the machine from, for the caption.
    pub source: String,
    /// Whether the machine's real geometry can be read from a sim checkout and is not yet.
    #[cfg(not(target_arch = "wasm32"))]
    pub simplified: bool,
    /// How the machine stands at rest.
    pub upright: view3d::Upright,
    /// Machine-part `z` of the plan's frame origin: part `z` minus the chuck face.
    chuck_face: f64,
    /// Where the view looks and how far it reaches, mm.
    pub centre: DVec3,
    /// Radius that fills the view at zoom 1, mm.
    pub radius: f64,
}

/// Where the background read leaves the B-rep machine.
#[cfg(not(target_arch = "wasm32"))]
type LoadSlot = Arc<std::sync::Mutex<Option<Result<crate::machine_brep::RealMachine, String>>>>;

/// The machine's B-rep parts as drawn: mesh and kinematic group.
struct BrepParts {
    parts: Vec<(PartMesh, intuicam_io::machine_model::full::Group)>,
    model_pose: MachinePose,
}

/// The parts of a machine exported from its own CAD as drawn; without the lid, which hides
/// the rest.
struct ExportedParts {
    machine: ExportedMachine,
    /// Mesh and index into `machine.parts`.
    parts: Vec<(PartMesh, usize)>,
    /// As `machine.bellows`.
    bellows: Vec<PartMesh>,
}

/// A part of a real machine, drawn from its exact B-rep: `surface` gives what is seen of it to
/// a chord. The view asks again, finer, when the part is seen larger.
#[cfg(not(target_arch = "wasm32"))]
fn exact_part(
    color: Color32,
    surface: impl Fn(f64) -> Result<intuicam_geom::SurfaceMesh, String> + Send + Sync + 'static,
) -> PartMesh {
    let chord = crate::machine_brep::MACHINE_CHORD;
    let mesh = surface(chord).unwrap_or_else(|e| {
        log::warn!("a machine part is not drawn: {e}");
        intuicam_geom::SurfaceMesh::default()
    });
    PartMesh::from_surface(&mesh, color).refined_by(chord, move |c| surface(c).ok())
}

/// What stands between the eye and the machine room, or is of no use in this view.
#[cfg(not(target_arch = "wasm32"))]
fn hides_the_work(p: &intuicam_io::machine_model::exported::ExportedPart) -> bool {
    p.group == ExportedGroup::Lid
        || (p.group == ExportedGroup::Static && p.name.starts_with("display"))
}

/// The machines whose real geometry a `linuxcnc-lathe-sim` checkout has.
#[cfg(not(target_arch = "wasm32"))]
const REAL_MACHINES: [&str; 2] = ["modulathe-v2", "intui-lathe"];

/// Half the thickness the holders and inserts are drawn with, mm: a 12 mm shank
/// (Paulimot set) and a 4.76 mm insert (ISO 1832 thickness code 04), drawn only.
const HOLDER_HALF: f64 = 6.0;
const INSERT_HALF: f64 = 2.4;

/// Chord the machine's clearance envelopes are tessellated with, mm.
const ENVELOPE_CHORD: f64 = 0.5;

/// The machine's clearance envelopes as drawn.
struct Envelopes {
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
}

impl Envelopes {
    fn new(a: MachineAssembly, theme: &intuicam_theme::Theme) -> Self {
        let v = &theme.view;
        let frame = Color32::from_gray(150);
        let slide = Color32::from_rgb(120, 130, 145);
        Self {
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
            assembly: a,
        }
    }
}

impl Machine3d {
    /// Puts the machine's tailstock where `plan` has it.
    pub fn set_tailstock(&mut self, machine: &MachineProfile, plan: &Plan) {
        self.tailstock = machine.tailstock.clone().zip(plan.tailstock);
    }

    /// Builds the machine of `machine` for `plan` and the tools of `program`.
    ///
    /// # Errors
    ///
    /// When the machine model cannot be built.
    pub fn new(
        machine: &MachineProfile,
        plan: &Plan,
        program: &Program,
        library: &intuicam_tooling::ToolLibrary,
        theme: &intuicam_theme::Theme,
        #[cfg(target_arch = "wasm32")] ctx: &egui::Context,
    ) -> Result<Self, String> {
        let w = &plan.workpiece;
        #[cfg(not(target_arch = "wasm32"))]
        let a =
            intuicam_io::machine_model::assembly_for(machine, w.stock_radius, None, ENVELOPE_CHORD)
                .map_err(|e| e.to_string())?;
        // the profile's plain shapes, until (or unless) the kernel worker makes the solids
        #[cfg(target_arch = "wasm32")]
        let a = MachineAssembly::from_profile(machine, w.stock_radius, None);
        #[cfg(target_arch = "wasm32")]
        let solids = crate::kernel::ask(
            ctx,
            &intuicam_kernel_web::Request::Machine {
                machine: Box::new(machine.clone()),
                bar_radius: w.stock_radius,
                chord: ENVELOPE_CHORD,
            },
            &[],
        );
        let v = &theme.view;
        let mut exact = Vec::new();
        let tools = program
            .tools
            .iter()
            .filter_map(|t| {
                let shape = plan.tool_shape(t.number)?;
                // the bar stop has no operation, and no model but this shape
                let op = plan.operations.iter().find(|o| o.tool_number == t.number);
                // On desktop show the same plan outline immediately and refine off-thread.
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(step) = op.and_then(|o| intuicam_io::tool_model::tool_step(&o.tool_id))
                {
                    exact.push((t.number, step, shape.outline.clone(), shape.holder.clone()));
                }
                #[cfg(target_arch = "wasm32")]
                if let Some(op) = op {
                    exact.push((
                        t.number,
                        crate::kernel::ask(
                            ctx,
                            &intuicam_kernel_web::Request::Tool {
                                id: op.tool_id.clone(),
                                outline: op.outline.clone(),
                                holder: op.holder.clone(),
                            },
                            &[],
                        ),
                    ));
                }
                let holder: Vec<[DVec3; 3]> = shape
                    .holder
                    .iter()
                    .flat_map(|p| extrude_zr(p, HOLDER_HALF))
                    .collect();
                Some((
                    t.number,
                    PartMesh::from_tris(holder, v.holder.c()),
                    PartMesh::from_tris(extrude_zr(&shape.outline, INSERT_HALF), v.insert.c()),
                ))
            })
            .collect();
        #[cfg(not(target_arch = "wasm32"))]
        let replacements = {
            let (send, recv) = std::sync::mpsc::sync_channel(1);
            let colors = (v.holder.c(), v.insert.c());
            if !exact.is_empty() {
                let _ = std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .name("tool meshes".into())
                    .spawn(move || {
                        for (number, step, outline, holder) in exact {
                            let Ok(solids) =
                                intuicam_io::tool_model::tool_solids(step, &outline, &holder)
                            else {
                                continue;
                            };
                            if solids.fit_mm < intuicam_io::tool_model::MAX_FIT {
                                log::info!(
                                    "T{number}: insert fit {:.3} mm, holder {:.3} mm",
                                    solids.fit_mm,
                                    solids.holder_mm
                                );
                                if send
                                    .send((
                                        number,
                                        PartMesh::new(&solids.holder, colors.0),
                                        PartMesh::new(&solids.insert, colors.1),
                                    ))
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    });
            }
            recv
        };
        let length = (w.stock_front - w.stock_back()).max(20.0);
        let mid = 0.5 * (w.stock_front + w.stock_back()) - w.chuck_face;
        Ok(Self {
            key: (machine.id.clone(), w.stock_radius.to_bits()),
            envelopes: Envelopes::new(a, theme),
            #[cfg(target_arch = "wasm32")]
            solids: Some(solids),
            #[cfg(target_arch = "wasm32")]
            replacements: exact,
            #[cfg(not(target_arch = "wasm32"))]
            replacements,
            tools,
            live_centre: plan
                .operations
                .iter()
                .find(|o| !o.centre.is_empty())
                .map(|o| PartMesh::new(&centre_mesh(&o.centre), Color32::from_gray(150))),
            tailstock: None,
            brep: None,
            exported: None,
            stations: intuicam_tooling::ToolStationMap::of_library(library, machine),
            #[cfg(not(target_arch = "wasm32"))]
            loading: None,
            source: "simplified machine model (clearance envelopes)".into(),
            #[cfg(not(target_arch = "wasm32"))]
            simplified: REAL_MACHINES.contains(&machine.id.as_str()),
            upright: view3d::Upright::MACHINE,
            chuck_face: w.chuck_face,
            centre: DVec3::new(30.0, 0.0, mid),
            radius: 110.0 + 0.5 * length,
        })
    }

    /// Starts reading the machine's real geometry from a checkout of `linuxcnc-lathe-sim` at
    /// `sim`, in the background; the clearance envelopes stand in until it is read. Only for
    /// the machines a checkout has ([`REAL_MACHINES`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_real(&mut self, sim: &std::path::Path, grip_radius: f64) {
        let id = self.key.0.clone();
        if !REAL_MACHINES.contains(&id.as_str()) {
            return;
        }
        let slot = Arc::new(std::sync::Mutex::new(None));
        let (out, sim_dir) = (slot.clone(), sim.to_path_buf());
        std::thread::spawn(move || {
            let r =
                std::panic::catch_unwind(|| crate::machine_brep::load(&sim_dir, &id, grip_radius))
                    .unwrap_or_else(|_| Err("the reader stopped on a part (panic)".into()));
            *out.lock().expect("load slot") = Some(r);
        });
        self.source = format!("reading the machine from {} …", sim.display());
        self.simplified = false;
        self.loading = Some((sim.display().to_string(), slot));
    }

    /// Takes the B-rep over once read. `true` while it is still being read.
    pub fn poll(&mut self, theme: &intuicam_theme::Theme) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let refining = loop {
                match self.replacements.try_recv() {
                    Ok(tool) => {
                        if let Some(old) = self.tools.iter_mut().find(|t| t.0 == tool.0) {
                            *old = tool;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break true,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
                }
            };
            let Some((from, slot)) = &self.loading else {
                return refining;
            };
            let Some(done) = slot.lock().expect("load slot").take() else {
                return true;
            };
            let from = from.clone();
            self.loading = None;
            match done {
                Ok(crate::machine_brep::RealMachine::Exported(machine)) => {
                    let color = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
                    let parts: Vec<(PartMesh, usize)> = machine
                        .parts
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| !hides_the_work(p))
                        .map(|(i, p)| {
                            let p = p.clone();
                            (exact_part(color(p.color), move |c| p.surface(c)), i)
                        })
                        .collect();
                    self.source = format!(
                        "the machine from its exact CAD solids, lid left out ({from}, {} parts)",
                        parts.len()
                    );
                    self.upright = view3d::Upright::SLANT_BED;
                    self.exported = Some(ExportedParts {
                        bellows: machine
                            .bellows
                            .iter()
                            .map(|b| {
                                let b = b.clone();
                                exact_part(color(b.color), move |c| b.surface(c))
                            })
                            .collect(),
                        parts,
                        machine,
                    });
                }
                Ok(crate::machine_brep::RealMachine::Brep(m)) => {
                    use intuicam_io::machine_model::full::Group;
                    let v = &theme.view;
                    let frame = Color32::from_gray(150);
                    let slide = Color32::from_rgb(120, 130, 145);
                    let parts: Vec<(PartMesh, Group)> = m
                        .parts
                        .iter()
                        .map(|(label, g, solid)| {
                            let c = match g {
                                _ if label.starts_with("chuck_jaw") => v.jaw.c(),
                                Group::Static | Group::Tailstock => frame,
                                Group::Spindle => v.chuck_fill.c(),
                                Group::CarriageZ | Group::CrossSlideX => slide,
                            };
                            let solid = solid.clone();
                            (exact_part(c, move |chord| solid.surface(chord)), *g)
                        })
                        .collect();
                    self.source = format!(
                        "ModuLathe v2 from exact B-rep ({from}, {} parts)",
                        parts.len()
                    );
                    self.brep = Some(BrepParts {
                        parts,
                        model_pose: m.model_pose,
                    });
                }
                Err(e) => {
                    self.source =
                        format!("simplified machine model: the real one could not be read ({e})");
                    self.simplified = true;
                }
            }
            refining
        }
        #[cfg(target_arch = "wasm32")]
        {
            // the kernel worker asks for a repaint with every answer
            match self.solids.as_ref().and_then(crate::kernel::Reply::take) {
                Some(Ok(a)) => {
                    self.envelopes = Envelopes::new(a, theme);
                    self.solids = None;
                }
                Some(Err(e)) => {
                    log::warn!("machine solids: {e}");
                    self.solids = None;
                }
                None => {}
            }
            let (tools, v) = (&mut self.tools, &theme.view);
            self.replacements.retain(|(number, reply)| {
                let Some(solids) = reply.take() else {
                    return true;
                };
                if let (Ok(s), Some(tool)) = (solids, tools.iter_mut().find(|t| t.0 == *number)) {
                    if s.fit_mm < intuicam_io::tool_model::MAX_FIT {
                        *tool = (
                            *number,
                            PartMesh::new(&s.holder, v.holder.c()),
                            PartMesh::new(&s.insert, v.insert.c()),
                        );
                    }
                }
                false
            });
            false
        }
    }

    /// Whether the kernel worker is still making the machine's solids. Until then there is
    /// only the profile's plain shapes, which stay if the worker fails.
    #[cfg(target_arch = "wasm32")]
    pub fn preparing(&self) -> bool {
        self.solids.is_some()
    }

    /// The parts where they stand: the slides at the tool's reference point `tool_at`
    /// (part frame), the chuck turned by `revs` (shown [`SPINDLE_SLOWDOWN`] times
    /// slower), the live centre when it is in (`centre_in`), and the optional
    /// background-built stock.
    pub fn placed<'a>(
        &'a self,
        tool: Option<u32>,
        tool_at: Zr,
        revs: f64,
        centre_in: bool,
        stock: Option<&'a PartMesh>,
    ) -> Vec<Placed<'a>> {
        let shift = DMat4::from_translation(DVec3::new(0.0, 0.0, -self.chuck_face));
        let live = self.live_centre.as_ref().filter(|_| centre_in);
        let (x, z) = (tool_at.r, tool_at.z - self.chuck_face);
        let tf = self.envelopes.assembly.transforms(MachinePose {
            x,
            z,
            turret_angle_rad: 0.0,
            spindle_angle_rad: std::f64::consts::TAU * revs / SPINDLE_SLOWDOWN,
        });
        let spin = tf.spindle;
        let tool_at3 = DMat4::from_translation(DVec3::new(x, 0.0, z));
        if let Some(e) = &self.exported {
            // the disc with the tool's station at the work; without a tool, station 1
            let station = tool.and_then(|n| self.stations.pocket_of(n)).unwrap_or(1);
            let pose = MachinePose {
                x,
                z,
                turret_angle_rad: e.machine.station_angle(station),
                spindle_angle_rad: std::f64::consts::TAU * revs / SPINDLE_SLOWDOWN,
            };
            // the program's own tool stands for the CAD's at that station
            let at_work = tool.map(|_| format!("station_{station}"));
            let mut out: Vec<Placed<'_>> = e
                .parts
                .iter()
                .map(|(part, i)| (part, &e.machine.parts[*i]))
                .filter(|(_, p)| {
                    p.group != ExportedGroup::TurretTools || Some(&p.name) != at_work.as_ref()
                })
                .map(|(part, p)| Placed {
                    part,
                    transform: match (p.group, &self.tailstock) {
                        (ExportedGroup::Tailstock, Some((t, place))) => {
                            // parked while it is not needed, its quill back
                            let (at, out) = if centre_in || !place.supports {
                                (place.reading, place.quill_out)
                            } else {
                                (t.parked, t.quill_out[0])
                            };
                            ExportedMachine::slid(p, at, t.parked, out, t.quill_out[0])
                        }
                        _ => e.machine.motion(p.group, &pose, 0.0),
                    },
                })
                .collect();
            out.extend(
                e.bellows
                    .iter()
                    .zip(&e.machine.bellows)
                    .map(|(part, b)| Placed {
                        part,
                        transform: e.machine.stretched(b, &pose),
                    }),
            );
            self.add_work(
                &mut out,
                tool,
                tool_at3,
                live.filter(|_| self.tailstock.is_none()),
                shift,
                stock.map(|s| (s, shift * spin)),
            );
            return out;
        }
        if let Some(b) = &self.brep {
            use intuicam_io::machine_model::full::group_motion;
            let pose = MachinePose {
                x,
                z,
                turret_angle_rad: 0.0,
                spindle_angle_rad: std::f64::consts::TAU * revs / SPINDLE_SLOWDOWN,
            };
            let mut out: Vec<Placed<'_>> = b
                .parts
                .iter()
                .map(|(part, g)| Placed {
                    part,
                    transform: DMat4::from_cols_array_2d(&group_motion(*g, &b.model_pose, &pose)),
                })
                .collect();
            self.add_work(
                &mut out,
                tool,
                tool_at3,
                live,
                shift,
                stock.map(|s| (s, shift * spin)),
            );
            return out;
        }
        let mut out = vec![
            Placed {
                part: &self.envelopes.headstock,
                transform: DMat4::IDENTITY,
            },
            Placed {
                part: &self.envelopes.chuck_body,
                transform: spin,
            },
            Placed {
                part: &self.envelopes.carriage,
                transform: tf.carriage,
            },
            Placed {
                part: &self.envelopes.cross_slide,
                transform: tf.cross_slide,
            },
            Placed {
                part: &self.envelopes.turret,
                transform: tf.turret,
            },
        ];
        out.extend(self.envelopes.jaws.iter().map(|j| Placed {
            part: j,
            transform: spin,
        }));
        if let Some(t) = &self.envelopes.tailstock {
            out.push(Placed {
                part: t,
                transform: DMat4::IDENTITY,
            });
        }
        // the tool's reference point is the pose (the cross slide's origin)
        self.add_work(
            &mut out,
            tool,
            tf.cross_slide,
            live,
            shift,
            stock.map(|s| (s, shift * spin)),
        );
        out
    }

    /// Adds what the program works with: the live centre, the stock and the tool at `at`.
    fn add_work<'a>(
        &'a self,
        out: &mut Vec<Placed<'a>>,
        tool: Option<u32>,
        at: DMat4,
        live: Option<&'a PartMesh>,
        shift: DMat4,
        stock: Option<(&'a PartMesh, DMat4)>,
    ) {
        out.extend(live.map(|part| Placed {
            part,
            transform: shift,
        }));
        out.extend(stock.map(|(part, transform)| Placed { part, transform }));
        if let Some((_, holder, insert)) = tool.and_then(|n| self.tools.iter().find(|t| t.0 == n)) {
            for part in [holder, insert] {
                out.push(Placed {
                    part,
                    transform: at,
                });
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod stock_tests {
    use super::*;
    use std::sync::mpsc::sync_channel;

    #[test]
    fn paused_seek_discards_superseded_work_and_requests_only_latest_position() {
        let (tx, requests) = sync_channel(1);
        let (results, rx) = sync_channel(1);
        let mut worker = Worker {
            tx,
            rx,
            busy: false,
        };
        let ctx = egui::Context::default();
        let mut drawn = None;
        let old = Request {
            time: 9.,
            color: None,
        };
        let latest = Request {
            time: 2.,
            color: Some(Color32::GRAY),
        };
        for request in [
            old,
            Request {
                time: 5.,
                color: None,
            },
            latest,
        ] {
            assert!(worker.poll(&ctx, request, &mut drawn, false));
        }
        assert_eq!(requests.try_recv().unwrap().0.time, 9.);
        assert!(requests.try_recv().is_err());
        let mut run = MaterialRun::new(geo::MultiPolygon(vec![]), vec![]);
        results
            .send(old.build(&mut run, &Timeline::default()))
            .unwrap();
        assert!(worker.poll(&ctx, latest, &mut drawn, false));
        assert!(drawn.is_none());
        let sent = requests.try_recv().unwrap().0;
        assert!(sent == latest);
        results
            .send(sent.build(&mut run, &Timeline::default()))
            .unwrap();
        assert!(worker.poll(&ctx, latest, &mut drawn, false));
        assert!(drawn.unwrap().solid.is_some());
        assert!(requests.try_recv().is_err());
        drop(results);
        assert!(!worker.poll(&ctx, old, &mut None, true));
    }
}
