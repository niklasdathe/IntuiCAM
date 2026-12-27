//! One verdict for a part on its machine: closed-loop phase C5
//! (`docs/plans/closed-loop-verification.md`).
//!
//! [`verify`] takes a [`Job`], the program as it was run and LinuxCNC's servo-rate trace of
//! that run ([`intuicam_nc::trace`]) and walks five stages:
//!
//! | Stage | What it checks | Built in |
//! |---|---|---|
//! | [`StageId::Plan`] | the plan's own findings | planner |
//! | [`StageId::Program`] | the program as run, read back and simulated | readback |
//! | [`StageId::Run`] | the trace: present, complete (every motion line reached), no missed servo period, no LinuxCNC error | C0 |
//! | [`StageId::Machine`] | the machine, 3D (slides against chuck, headstock, tailstock), the tool and holder against bar and chuck (2D), the soft limits, the spindle's turning and its load ([`intuicam_nc::spindle`]) along the trace | C3 |
//! | [`StageId::Part`] | the part cut from the trace against the exact B-rep section (face deviations) and the PMI and general tolerances (ISO 14405-1 two-point size, ISO 14253-1:2017 decisions) | C2, C4 |
//!
//! Every finding carries the program line LinuxCNC was executing (`motion.program-line`,
//! counted from 1 over the file's lines), the block's text, the machine time and the
//! machine `X`/`Z` where the trace locates it. A finding on the part is located at the
//! last feed sample that passed the spot.
//!
//! **Verdict** ([`Verdict`]), strongest first:
//!
//! * **refused**: a critical finding in any stage (a collision, a soft limit, a gouge, a
//!   size proved out of tolerance per ISO 14253-1:2017 §5.2, an error of LinuxCNC);
//! * **not verified**: a stage could not run or not to its end (no trace, an incomplete or
//!   gapped trace, no machine meshes for the 3D check);
//! * **proven with findings**: every stage ran, nothing critical, but quality or
//!   incomplete findings stand (a size in the ISO 14253-1 uncertainty zone, a feature the
//!   plan leaves unmachined);
//! * **proven**: every stage ran and found nothing above information.
//!
//! No I/O and no clocks (core crate rules): the front end reads the files, runs LinuxCNC
//! and passes a clock for the stage times.

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_cam::config::{polygon, rect};
use intuicam_cam::deviation::Station;
use intuicam_cam::multi_setup::{flip_material_op1_to_op2, multipolygon_to_rings};
use intuicam_cam::{
    apply_feed_marks, face_deviations, polygon_section, verify_dimensions, verify_plan_dimensions,
    Decision, DeviationOptions, DeviationReport, DimensionOptions, DimensionalReport,
    FaceDeviation, Finding, FitRequest, MultiSetupPlan, Plan, Severity,
};
use intuicam_geom::lathe::Zr;
use intuicam_nc::trace::TRACE_SIMPLIFY_MM;
use intuicam_nc::{
    check_run, simulate_trace, spindle_load, turret_collisions, MachineKinematics, MachineScene,
    MachineTrace, NcProgram, RunCheckOptions, RunFinding, RunFindingKind, ToolTableEntry,
};
use intuicam_post::Program;
use serde::{Deserialize, Serialize};

use crate::{read_back, Job};

/// The verdict of a verification, strongest first in [`Verdict::combine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Every stage ran and found nothing above information.
    Proven,
    /// Every stage ran; quality or incomplete findings stand, nothing critical.
    ProvenWithFindings,
    /// A stage could not run, or not to its end.
    NotVerified,
    /// A critical finding: the program must not run.
    Refused,
}

impl Verdict {
    /// The stronger of the two.
    #[must_use]
    pub fn combine(self, other: Verdict) -> Verdict {
        self.max(other)
    }

    /// For people.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Proven => "proven",
            Verdict::ProvenWithFindings => "proven with findings",
            Verdict::NotVerified => "not verified",
            Verdict::Refused => "refused",
        }
    }
}

/// The stages, in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageId {
    /// The plan's own findings.
    Plan,
    /// The program as run, read back and simulated.
    Program,
    /// The recorded run: present, complete, no missed servo periods.
    Run,
    /// Collisions, soft limits and the spindle along the run (C3).
    Machine,
    /// The part cut in the run against the model and its tolerances (C4).
    Part,
}

impl StageId {
    /// For people.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            StageId::Plan => "plan",
            StageId::Program => "program read back",
            StageId::Run => "run on the machine",
            StageId::Machine => "machine and collisions",
            StageId::Part => "part against model",
        }
    }
}

/// One stage's result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    /// Which.
    pub id: StageId,
    /// Its verdict alone.
    pub verdict: Verdict,
    /// What it did, for people.
    pub summary: String,
    /// Wall time (s) by the front end's clock.
    pub time_s: f64,
}

/// One finding, located on the program and the run where it can be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyFinding {
    /// Setup index in multi-setup verification (`Some(1)` or `Some(2)`); `None` in
    /// single-setup verification or for part-wide findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<u8>,
    /// The stage that found it.
    pub stage: StageId,
    /// How much it weighs.
    pub severity: Severity,
    /// What kind (`machine_contact`, `size`, `face`, `soft_limit`, `plan`, …).
    pub kind: String,
    /// For people.
    pub message: String,
    /// Program line (1-based over the file's lines), where known.
    pub line: Option<i32>,
    /// That line's text.
    pub block: Option<String>,
    /// Machine time (s) in the run.
    pub t_s: Option<f64>,
    /// Trace sample index.
    pub sample: Option<usize>,
    /// Machine `X` (radius) and `Z` (mm) at that moment.
    pub machine_xz: Option<[f64; 2]>,
    /// The spot on the part, setup `(z, r)` (part findings).
    pub at: Option<Zr>,
    /// The run finding behind it (machine stage).
    pub run: Option<RunFinding>,
}

/// A run to verify.
pub struct RunInput<'a> {
    /// The program as LinuxCNC ran it (the job's posted program, or another one on the same
    /// plan and tools).
    pub program: &'a Program,
    /// The run's trace (CSV, `intuicam_nc::trace`); `None` when nothing was run.
    pub trace: Option<&'a str>,
    /// Errors LinuxCNC reported during the run (from the runner).
    pub run_errors: &'a [String],
    /// Highest load on the spindle motor (% of the torque it holds at that speed) the
    /// simulator estimated in the run; `None` where it estimates none.
    pub load_peak_percent: Option<f64>,
    /// The setup the program ran with: `G54` (setup `z` of the work zero in machine `Z`,
    /// work `X0` as a machine radius).
    pub work_zero: Zr,
    /// How the trace drives the machine twin.
    pub kinematics: MachineKinematics,
    /// The twin's meshes for the 3D check; `None` skips it (the verdict is then not
    /// verified).
    pub scene: Option<&'a MachineScene>,
}

/// Thresholds.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VerifyOptions {
    /// Run check (C3).
    pub run: RunCheckOptions,
    /// Face deviation (C4).
    pub deviation: DeviationOptions,
}

/// The whole result.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerifyReport {
    /// The verdict.
    pub verdict: Option<Verdict>,
    /// Number of setups verified (`Some(1)` or `Some(2)` from [`verify_multi_setup`];
    /// `None` from single-setup [`verify`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setups: Option<u8>,
    /// Every stage that ran, in order.
    pub stages: Vec<Stage>,
    /// Every finding: by stage, then machine time.
    pub findings: Vec<VerifyFinding>,
    /// Face deviations of the part cut in the run (C4).
    pub faces: Vec<FaceDeviation>,
    /// Faces the section cannot see.
    pub faces_not_verified: Vec<usize>,
    /// The size decisions on the part cut in the run (C4).
    pub sizes: Option<DimensionalReport>,
    /// Trace samples read.
    pub samples: usize,
    /// Machine time of the run (s).
    pub run_time_s: f64,
    /// Highest load on the spindle motor (% of its rated torque) the simulator estimated in
    /// a live run with the bar in the chuck; `None` where it estimates none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spindle_load_peak_percent: Option<f64>,
    /// Deviation stations, for maps and renders.
    #[serde(skip)]
    pub stations: Vec<Station>,
    /// The material the run leaves, setup `(z, r)` section, for renders.
    #[serde(skip)]
    pub material: Option<MultiPolygon<f64>>,
    /// The nominal section, for renders.
    #[serde(skip)]
    pub nominal: Vec<Zr>,
    /// The trace, for renders.
    #[serde(skip)]
    pub trace: Option<MachineTrace>,
    /// The material setup 2's run leaves, setup 2 `(z, r)` section, for renders.
    #[serde(skip)]
    pub setup2_material: Option<MultiPolygon<f64>>,
    /// Setup 2's nominal section, for renders.
    #[serde(skip)]
    pub setup2_nominal: Vec<Zr>,
    /// Setup 2's trace, for renders.
    #[serde(skip)]
    pub setup2_trace: Option<MachineTrace>,
}

impl VerifyReport {
    /// The verdict (not verified before any stage ran).
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        self.verdict.unwrap_or(Verdict::NotVerified)
    }

    /// The critical findings.
    pub fn critical(&self) -> impl Iterator<Item = &VerifyFinding> {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Critical)
    }

    fn stage(&mut self, id: StageId, ran: bool, summary: String, t0: f64, t1: f64) {
        let mut v = if ran {
            Verdict::Proven
        } else {
            Verdict::NotVerified
        };
        for f in self.findings.iter().filter(|f| f.stage == id) {
            v = v.combine(match f.severity {
                Severity::Info => Verdict::Proven,
                Severity::Quality | Severity::Incomplete => Verdict::ProvenWithFindings,
                Severity::Critical => Verdict::Refused,
            });
        }
        self.verdict = Some(self.verdict.map_or(v, |w| w.combine(v)));
        self.stages.push(Stage {
            id,
            verdict: v,
            summary,
            time_s: (t1 - t0).max(0.0),
        });
    }
}

fn plain(stage: StageId, kind: &str, f: &Finding) -> VerifyFinding {
    plain_setup(stage, kind, f, None)
}

fn plain_setup(stage: StageId, kind: &str, f: &Finding, setup: Option<u8>) -> VerifyFinding {
    VerifyFinding {
        setup,
        stage,
        severity: f.severity,
        kind: kind.into(),
        message: f.message.clone(),
        line: None,
        block: None,
        t_s: None,
        sample: None,
        machine_xz: None,
        at: None,
        run: None,
    }
}

fn run_kind(k: RunFindingKind) -> &'static str {
    match k {
        RunFindingKind::MachineContact => "machine_contact",
        RunFindingKind::MachineClearance => "machine_clearance",
        RunFindingKind::Fixture => "fixture",
        RunFindingKind::Holder => "holder",
        RunFindingKind::Turret => "turret",
        RunFindingKind::RapidIntoMaterial => "rapid_into_material",
        RunFindingKind::CutSpindleStopped => "cut_spindle_stopped",
        RunFindingKind::SoftLimit => "soft_limit",
        RunFindingKind::SpindleReversal => "spindle_reversal",
        RunFindingKind::SpindleLoad => "spindle_load",
    }
}

/// Two lists of run findings as one, in machine time.
fn in_time<'a>(a: &'a [RunFinding], b: &'a [RunFinding]) -> Vec<&'a RunFinding> {
    let mut all: Vec<&RunFinding> = a.iter().chain(b).collect();
    all.sort_by(|p, q| p.t_s.total_cmp(&q.t_s));
    all
}

/// The spindle's part of the machine stage's summary.
fn spindle_summary(ratio: f64) -> String {
    let percent = 100.0 * ratio;
    let moment = if ratio > 1.0 { " for a moment" } else { "" };
    format!("spindle load up to {percent:.0} % of what the motor holds{moment}")
}

/// How far the simulator's estimate of the spindle's load may stand above this check's own.
/// Both use Kienzle's law with the same values, but the simulator takes a sharp corner and a
/// profile in steps of 0.1 mm. An assumption, no standard.
const LOAD_TOLERANCE: f64 = 1.25;

/// The simulator says that the motor is overloaded and this check (`ratio`) does not: one of
/// them is wrong about a cut, so neither proves it.
fn load_disagreement(setup: Option<u8>, peak: Option<f64>, ratio: f64) -> Option<VerifyFinding> {
    let peak = peak.filter(|p| *p > 100.0 && *p > 100.0 * ratio * LOAD_TOLERANCE)?;
    Some(VerifyFinding {
        setup,
        stage: StageId::Machine,
        severity: Severity::Quality,
        kind: "spindle_load".into(),
        message: format!(
            "the simulator estimates a cut at {peak:.0} % of the torque the spindle motor holds, \
             this check finds {:.0} % at most: the load on the spindle is not proven",
            100.0 * ratio
        ),
        line: None,
        block: None,
        t_s: None,
        sample: None,
        machine_xz: None,
        at: None,
        run: None,
    })
}

/// The text of program line `line` (1-based).
fn block(text: &str, line: i32) -> Option<String> {
    let k = usize::try_from(line).ok()?.checked_sub(1)?;
    text.lines().nth(k).map(|l| l.trim().to_string())
}

/// The tool table of a program.
#[must_use]
pub fn tool_table(program: &Program) -> Vec<ToolTableEntry> {
    program
        .tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect()
}

/// The setup the ModuLathe v2 twin stands for (C3): the plan's chuck face on the twin's
/// jaw face, work `X0` on the spindle axis.
#[must_use]
pub fn twin_work_zero(kin: &MachineKinematics, chuck_face: f64) -> Zr {
    Zr::new(kin.jaw_face_z_mm - chuck_face, 0.0)
}

/// Expanded uncertainty `U` (ISO 14253-1:2017 §3.13) of a size measured on the part cut from
/// a trace: the trace is LinuxCNC's own servo-rate position, so the simulated surface stands
/// off the executed path only by the Douglas–Peucker simplification on each side (C4).
#[must_use]
pub fn trace_uncertainty() -> f64 {
    2.0 * TRACE_SIMPLIFY_MM
}

/// The last feed sample whose tool reference point passes within reach of `at` (setup
/// coordinates): the cut that made that spot. `None` if no feed comes within 2 mm.
fn last_cut_near(trace: &MachineTrace, work_zero: Zr, at: Zr) -> Option<usize> {
    let d = |s: &intuicam_nc::TraceSample| {
        (s.z_mm - work_zero.z - at.z).hypot(s.x_mm - work_zero.r - at.r)
    };
    let feeds = || {
        trace
            .samples
            .iter()
            .enumerate()
            .filter(|(_, s)| matches!(s.motion_type, 2 | 3) && s.tool > 0)
    };
    let best = feeds().map(|(_, s)| d(s)).fold(f64::INFINITY, f64::min);
    if best > 2.0 {
        return None;
    }
    // the tool's own nose radius around the closest approach
    feeds()
        .filter(|(_, s)| d(s) <= best + 0.05)
        .map(|(k, _)| k)
        .next_back()
}

/// `program` read back; empty when it does not read, which the program stage reports.
fn read_program(program: &Program) -> NcProgram {
    let dialect = match program.dialect {
        intuicam_post::Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
        intuicam_post::Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
    };
    intuicam_nc::read(&program.text, dialect).unwrap_or_default()
}

fn program_line_bounds(program: &Program) -> (i32, i32) {
    let nc = read_program(program);
    let first_line = nc
        .motions
        .first()
        .and_then(|m| i32::try_from(m.line).ok())
        .unwrap_or(1);
    let last_line = nc
        .motions
        .last()
        .and_then(|m| i32::try_from(m.line).ok())
        .unwrap_or(first_line);
    (first_line, last_line)
}

struct ValidatedRun {
    trace: MachineTrace,
    first_line: i32,
    last_line: i32,
    reached: i32,
    complete: bool,
    time_s: f64,
}

fn validate_trace_run(
    input: &RunInput<'_>,
    setup: Option<u8>,
    r: &mut VerifyReport,
) -> Result<ValidatedRun, &'static str> {
    let text = input.program.text.as_str();
    let (first_line, last_line) = program_line_bounds(input.program);
    let push_run_errors =
        |r: &mut VerifyReport, trace: Option<&MachineTrace>, reached: Option<i32>| {
            for e in input.run_errors {
                r.findings.push(VerifyFinding {
                    setup,
                    stage: StageId::Run,
                    severity: Severity::Critical,
                    kind: "linuxcnc_error".into(),
                    message: format!("LinuxCNC: {e}"),
                    line: reached,
                    block: reached.and_then(|l| block(text, l)),
                    t_s: trace.and_then(|t| t.samples.last().map(|s| s.t_s)),
                    sample: trace.map(|t| t.samples.len() - 1),
                    machine_xz: trace.and_then(|t| t.samples.last().map(|s| [s.x_mm, s.z_mm])),
                    at: None,
                    run: None,
                });
            }
        };
    let Some(csv) = input.trace else {
        push_run_errors(r, None, None);
        return Err("no run: nothing recorded");
    };
    let trace = match MachineTrace::parse(csv) {
        Ok(t) if !t.samples.is_empty() => t,
        Ok(_) | Err(_) => {
            push_run_errors(r, None, None);
            return Err("the trace does not read");
        }
    };
    let reached = trace.samples.iter().map(|s| s.line).max().unwrap_or(0);
    let dropped = trace.dropped_samples();
    let mut complete = true;
    push_run_errors(r, Some(&trace), Some(reached));
    if reached < last_line {
        complete = false;
        r.findings.push(VerifyFinding {
            setup,
            stage: StageId::Run,
            severity: Severity::Quality,
            kind: "run_incomplete".into(),
            message: format!(
                "the run stops at line {reached}; the program's last motion is on line {last_line}"
            ),
            line: Some(reached),
            block: block(text, reached),
            t_s: trace.samples.last().map(|s| s.t_s),
            sample: Some(trace.samples.len() - 1),
            machine_xz: trace.samples.last().map(|s| [s.x_mm, s.z_mm]),
            at: None,
            run: None,
        });
    }
    if dropped > 0 {
        complete = false;
        r.findings.push(VerifyFinding {
            setup,
            stage: StageId::Run,
            severity: Severity::Quality,
            kind: "trace_gap".into(),
            message: format!("the trace misses {dropped} servo periods"),
            line: None,
            block: None,
            t_s: None,
            sample: None,
            machine_xz: None,
            at: None,
            run: None,
        });
    }
    let time_s = trace.samples.last().map_or(0.0, |s| s.t_s) - trace.samples[0].t_s;
    Ok(ValidatedRun {
        trace,
        first_line,
        last_line,
        reached,
        complete,
        time_s,
    })
}

/// Runs every stage on `job` and `input` (module docs). `clock` gives the wall time (s).
///
/// # Panics
///
/// Never on valid input; the stages report what they cannot do.
pub fn verify(
    job: &mut Job,
    input: &RunInput<'_>,
    opts: &VerifyOptions,
    clock: &mut dyn FnMut() -> f64,
) -> VerifyReport {
    let t0 = clock();
    let plan = job.plan().cloned().map_err(|e| e.to_string());
    verify_plan(job, plan, t0, input, opts, clock, None)
}

/// Whether `at` (setup coordinates of `plan`) is on the front face where the plan drills
/// the hole for a tailstock centre.
fn in_centre_hole(plan: &Plan, at: Zr, corner: f64) -> bool {
    plan.workpiece
        .centre_hole
        .is_some_and(|h| at.z.abs() < 1e-6 && at.r < h.diameter / 2.0 + corner)
}

#[allow(clippy::too_many_lines)] // one stage after the other
fn verify_plan(
    job: &mut Job,
    plan_res: Result<Plan, String>,
    plan_t0: f64,
    input: &RunInput<'_>,
    opts: &VerifyOptions,
    clock: &mut dyn FnMut() -> f64,
    setups: Option<u8>,
) -> VerifyReport {
    let mut r = VerifyReport {
        setups,
        ..VerifyReport::default()
    };
    let text = input.program.text.as_str();

    // ---- plan
    let plan = match plan_res {
        Ok(p) => p,
        Err(e) => {
            r.findings.push(VerifyFinding {
                setup: None,
                stage: StageId::Plan,
                severity: Severity::Critical,
                kind: "plan".into(),
                message: format!("no plan: {e}"),
                line: None,
                block: None,
                t_s: None,
                sample: None,
                machine_xz: None,
                at: None,
                run: None,
            });
            let t1 = clock();
            r.stage(
                StageId::Plan,
                false,
                "the part could not be planned".into(),
                plan_t0,
                t1,
            );
            return r;
        }
    };
    for f in &plan.warnings {
        r.findings.push(plain(StageId::Plan, "plan", f));
    }
    let t1 = clock();
    r.stage(
        StageId::Plan,
        true,
        format!(
            "{} operations, {} findings",
            plan.operations.len(),
            plan.warnings.len()
        ),
        plan_t0,
        t1,
    );

    // ---- program
    let t0 = clock();
    let machine = job.settings.machine.clone();
    let deviation = job.settings.post.deviation();
    let readback = read_back(&plan, input.program, &machine, deviation);
    for f in &readback.findings {
        r.findings.push(plain(StageId::Program, "readback", f));
    }
    let t1 = clock();
    r.stage(
        StageId::Program,
        readback.verification.is_some(),
        format!(
            "{} motions read back, {} findings",
            readback.motions,
            readback.findings.len()
        ),
        t0,
        t1,
    );

    // ---- run
    let t0 = clock();
    let run_trace = match validate_trace_run(input, None, &mut r) {
        Ok(v) => v,
        Err(msg) => {
            let t1 = clock();
            r.stage(StageId::Run, false, msg.into(), t0, t1);
            return r;
        }
    };
    let trace = run_trace.trace;
    let first_line = run_trace.first_line;
    r.samples = trace.samples.len();
    r.run_time_s = run_trace.time_s;
    let t1 = clock();
    r.stage(
        StageId::Run,
        run_trace.complete,
        format!(
            "{} samples, {:.1} s machine time, lines {first_line}…{} of {}",
            r.samples, r.run_time_s, run_trace.reached, run_trace.last_line
        ),
        t0,
        t1,
    );

    // ---- machine
    let t0 = clock();
    let tools = tool_table(input.program);
    let travel = machine.travel.unwrap_or(intuicam_tooling::Travel {
        x: f64::INFINITY,
        z: f64::INFINITY,
        x_limits: None,
        z_limits: None,
    });
    let run = check_run(
        input.scene,
        &input.kinematics,
        &plan,
        &trace,
        &tools,
        input.work_zero,
        first_line,
        &travel,
        &opts.run,
    );
    let (mut load, peak) = spindle_load(
        &plan,
        &trace,
        &tools,
        input.work_zero,
        &read_program(input.program),
        &machine,
        &job.settings.material,
    );
    load.extend(turret_collisions(
        &plan,
        &machine,
        &job.settings.tools,
        &trace,
        &tools,
        input.work_zero,
        first_line,
    ));
    for f in in_time(&run.findings, &load) {
        r.findings.push(VerifyFinding {
            setup: None,
            stage: StageId::Machine,
            severity: f.severity,
            kind: run_kind(f.kind).into(),
            message: f.message.clone(),
            line: Some(f.line),
            block: block(text, f.line),
            t_s: Some(f.t_s),
            sample: Some(f.sample),
            machine_xz: Some([f.x_mm, f.z_mm]),
            at: None,
            run: Some(f.clone()),
        });
    }
    r.spindle_load_peak_percent = input.load_peak_percent;
    r.findings.extend(load_disagreement(
        None,
        input.load_peak_percent,
        peak.worst_ratio,
    ));
    let t1 = clock();
    let summary = match &run.machine {
        Some(m) => format!(
            "3D: {} part pairs over {} samples ({} designed contacts left out); tool, holder, turret and chuck in 2D; soft limits",
            m.pairs, m.samples, m.designed
        ),
        None => "3D check skipped: no machine meshes; tool, holder, turret and chuck in 2D; soft limits"
            .into(),
    };
    let summary = format!("{summary}; {}", spindle_summary(peak.worst_ratio));
    r.stage(StageId::Machine, run.machine.is_some(), summary, t0, t1);

    // ---- part
    let t0 = clock();
    let analysis = match job.analysis() {
        Ok(a) => a.clone(),
        Err(_) => {
            let t1 = clock();
            r.stage(StageId::Part, false, "no analysis".into(), t0, t1);
            return r;
        }
    };
    let (_, material, cuts) = simulate_trace(&plan, &trace, &tools, input.work_zero, first_line);
    // the finished part, a bore that opens at the back included (#436)
    let nominal = analysis.profile.finished_section();
    let features = analysis.all_features();
    let section = analysis
        .exact
        .clone()
        .unwrap_or_else(|| polygon_section(&nominal));
    let faces = face_deviations(&material, &section, &nominal, &opts.deviation);
    let fits: Vec<FitRequest> = crate::resolve_fits(&job.settings.fits, &analysis);
    let quality = job.settings.quality;
    let size_opts = DimensionOptions {
        uncertainty_mm: trace_uncertainty(),
        ..DimensionOptions::default()
    };
    let mut sizes = verify_dimensions(
        &material,
        &plan.workpiece,
        &features,
        &fits,
        &plan.thread_zones,
        quality,
        size_opts,
    );
    apply_feed_marks(&mut sizes, &plan.operations);
    // the same decisions on the plan's own simulation: a size the plan already fails (a
    // bore it cannot open, a part left on the bar) is the plan's finding, not the run's
    let planned = Some(verify_plan_dimensions(
        &plan, &features, &fits, quality, size_opts,
    ));
    let planned_mat = plan.remaining_material();
    let planned_faces = face_deviations(&planned_mat, &section, &nominal, &opts.deviation);
    let locate = |at: Zr| {
        last_cut_near(&trace, input.work_zero, at).map(|k| {
            let s = &trace.samples[k];
            (k, s)
        })
    };
    let mut part_findings = Vec::new();
    if cuts.unknown_tool_samples_moving > 0 {
        part_findings.push(VerifyFinding {
            setup: None,
            stage: StageId::Part,
            severity: Severity::Quality,
            kind: "unknown_tool".into(),
            message: format!(
                "{} moving samples with a tool the program's table does not hold were left out of the cut",
                cuts.unknown_tool_samples_moving
            ),
            line: None,
            block: None,
            t_s: None,
            sample: None,
            machine_xz: None,
            at: None,
            run: None,
        });
    }
    for (i, c) in sizes.checks.iter().enumerate() {
        let occurrence = sizes.checks[..i]
            .iter()
            .filter(|o| o.label == c.label)
            .count();
        let (severity, what) = match c.decision {
            Decision::Conform => continue,
            Decision::Indeterminate => (
                Severity::Quality,
                "in the uncertainty zone (ISO 14253-1:2017 §5): neither conformance nor non-conformance is proven",
            ),
            Decision::NonConform => {
                let known = planned.as_ref().is_some_and(|p| {
                    p.checks
                        .iter()
                        .any(|p| p.label == c.label && p.decision != Decision::Conform)
                });
                if known {
                    (
                        Severity::Incomplete,
                        "proven out of tolerance (ISO 14253-1:2017 §5.2), as the plan's own simulation finds: the plan leaves it unmachined",
                    )
                } else {
                    (
                        Severity::Critical,
                        "proven out of tolerance (ISO 14253-1:2017 §5.2)",
                    )
                }
            }
            Decision::Unmeasured => (Severity::Incomplete, "not measured on the part cut"),
        };
        let range = match (c.measured_min_mm, c.measured_max_mm) {
            (Some(lo), Some(hi)) => format!(", measured {lo:.4}…{hi:.4}"),
            _ => String::new(),
        };
        // the spot: the feature's mid station on the nominal profile
        let at = sizes_spot(c, &nominal, occurrence);
        let loc = at.and_then(&locate);
        part_findings.push(VerifyFinding {
            setup: None,
            stage: StageId::Part,
            severity,
            kind: "size".into(),
            message: format!("{}{range}: {what}", c.label),
            line: loc.map(|(_, s)| s.line),
            block: loc.and_then(|(_, s)| block(text, s.line)),
            t_s: loc.map(|(_, s)| s.t_s),
            sample: loc.map(|(k, _)| k),
            machine_xz: loc.map(|(_, s)| [s.x_mm, s.z_mm]),
            at,
            run: None,
        });
    }
    // faces beyond their general tolerance (ISO 2768-1, or the job's tighter one), away
    // from their corners and the parting web the plan leaves
    let web = plan
        .partial_parting
        .as_ref()
        .map(|w| (w.cut_z, w.web_diameter / 2.0));
    // outside grooves no blade reaches stay whole, as the plan's own Incomplete finding
    // says (#207, #277): their faces are not held to a tolerance the plan never aimed at
    let corner = opts.deviation.corner_zone_mm;
    let uncut = |at: Zr| {
        plan.uncut_grooves.iter().any(|g| {
            at.z > g[0] - corner
                && at.z < g[1] + corner
                && at.r > g[2] - corner
                && at.r < g[3] + corner
        })
    };
    // a thread is drawn as its cylinder (ISO 6410-1), so the flanks the run cuts lie inside
    // the nominal section by up to the thread depth: the plan's thread zones are not held
    // to the face tolerance, as the plan's own simulation leaves them out
    let in_thread = |at: Zr| {
        plan.thread_zones.iter().any(|t| {
            at.z > t[0].min(t[1]) - corner
                && at.z < t[0].max(t[1]) + corner
                && at.r > t[2].min(t[3]) - corner
                && at.r < t[2].max(t[3]) + corner
        })
    };
    // the hole a tailstock centre runs in is not in the model
    let in_centre = |at: Zr| in_centre_hole(&plan, at, corner);
    for f in &faces.faces {
        let tol = quality.tolerance_at(2.0 * f.from.r.max(f.to.r));
        let mut worst_critical: Option<&Station> = None;
        let mut worst_known: Option<&Station> = None;
        for s in faces
            .stations
            .iter()
            .filter(|s| s.face_index == f.face_index)
        {
            let near_end =
                s.at.distance(f.from).min(s.at.distance(f.to)) < opts.deviation.corner_zone_mm;
            let in_web = web.is_some_and(|(z, rw)| {
                (s.at.z - z).abs() < 1e-6 && s.at.r < rw + opts.deviation.corner_zone_mm
            });
            if near_end || in_web || uncut(s.at) || in_thread(s.at) || in_centre(s.at) {
                continue;
            }
            let Some(d) = s.deviation_mm else { continue };
            if d.abs() <= tol {
                continue;
            }
            let known_planned_leftover = d > 0.0
                && planned_face_leftover(&planned_faces, f.face_index, s.at)
                    .is_some_and(|pd| pd > tol && d <= pd + 0.05);
            if known_planned_leftover {
                if worst_known.is_none_or(|w| w.deviation_mm.unwrap_or(0.0).abs() < d.abs()) {
                    worst_known = Some(s);
                }
            } else if worst_critical.is_none_or(|w| w.deviation_mm.unwrap_or(0.0).abs() < d.abs()) {
                worst_critical = Some(s);
            }
        }
        let chosen = worst_critical
            .map(|s| (s, Severity::Critical, ""))
            .or_else(|| {
                worst_known.map(|s| {
                    (
                        s,
                        Severity::Incomplete,
                        ", as the plan's own simulation finds: the plan leaves it unmachined",
                    )
                })
            });
        if let Some((s, severity, suffix)) = chosen {
            let d = s.deviation_mm.unwrap_or(0.0);
            let loc = locate(s.at);
            part_findings.push(VerifyFinding {
                setup: None,
                stage: StageId::Part,
                severity,
                kind: "face".into(),
                message: format!(
                    "face {} ({}) {} by {:.4} mm at z {:.3} r {:.3}, beyond its ±{tol:.3} mm{suffix}",
                    f.face_index,
                    f.shape,
                    if d < 0.0 { "gouged" } else { "left over" },
                    d.abs(),
                    s.at.z,
                    s.at.r
                ),
                line: loc.map(|(_, q)| q.line),
                block: loc.and_then(|(_, q)| block(text, q.line)),
                t_s: loc.map(|(_, q)| q.t_s),
                sample: loc.map(|(k, _)| k),
                machine_xz: loc.map(|(_, q)| [q.x_mm, q.z_mm]),
                at: Some(s.at),
                run: None,
            });
        }
    }
    r.findings.extend(part_findings);
    r.faces = faces.faces.clone();
    r.faces_not_verified = faces.not_verified.clone();
    r.stations = faces.stations;
    let n_sizes = sizes.checks.len();
    r.sizes = Some(sizes);
    r.material = Some(material);
    r.nominal = nominal;
    let t1 = clock();
    let core =
        r.faces
            .iter()
            .filter(|f| f.core.stations > 0)
            .fold(None, |acc: Option<(f64, f64)>, f| {
                Some(acc.map_or((f.core.min_mm, f.core.max_mm), |(a, b)| {
                    (a.min(f.core.min_mm), b.max(f.core.max_mm))
                }))
            });
    let summary = format!(
        "{} faces ({} not visible in the section), core deviation {}, {} sizes",
        r.faces.len(),
        r.faces_not_verified.len(),
        core.map_or("none".into(), |(a, b)| format!("{:+.4}…{:+.4} mm", a, b)),
        n_sizes
    );
    r.stage(StageId::Part, true, summary, t0, t1);
    r.trace = Some(trace);
    r
}

/// Runs every stage on a single- or two-setup [`MultiSetupPlan`] (issue #389), carrying Op1's
/// traced blank across the 180° flip into Op2 (`G55`) and verifying the final cut part against
/// the B-rep and tolerances.
///
/// # Panics
///
/// Never on valid input; the stages report what they cannot do.
#[allow(clippy::too_many_lines)] // one stage after the other
pub fn verify_multi_setup(
    job: &mut Job,
    multi: &MultiSetupPlan,
    op1: &RunInput<'_>,
    op2: Option<&RunInput<'_>>,
    opts: &VerifyOptions,
    clock: &mut dyn FnMut() -> f64,
) -> VerifyReport {
    let Some(s2) = &multi.op2 else {
        let t0 = clock();
        return verify_plan(
            job,
            Ok(multi.op1.plan.clone()),
            t0,
            op1,
            opts,
            clock,
            Some(1),
        );
    };

    let mut r = VerifyReport {
        setups: Some(2),
        ..VerifyReport::default()
    };
    let text1 = op1.program.text.as_str();

    // ---- plan
    let t0 = clock();
    let mut plan_findings = 0usize;
    for f in &multi.op1.plan.warnings {
        r.findings
            .push(plain_setup(StageId::Plan, "plan", f, Some(1)));
        plan_findings += 1;
    }
    for f in &s2.plan.warnings {
        r.findings
            .push(plain_setup(StageId::Plan, "plan", f, Some(2)));
        plan_findings += 1;
    }
    for f in &multi.warnings {
        let dup = multi.op1.plan.warnings.contains(f) || s2.plan.warnings.contains(f);
        if !dup {
            r.findings.push(plain_setup(StageId::Plan, "plan", f, None));
            plan_findings += 1;
        }
    }
    let t1 = clock();
    r.stage(
        StageId::Plan,
        true,
        format!(
            "setup 1: {} operations, setup 2: {} operations, {plan_findings} findings",
            multi.op1.plan.operations.len(),
            s2.plan.operations.len()
        ),
        t0,
        t1,
    );

    // ---- program
    let t0 = clock();
    let machine = job.settings.machine.clone();
    let deviation = job.settings.post.deviation();
    let rb1 = read_back(&multi.op1.plan, op1.program, &machine, deviation);
    let mut prog_findings = 0usize;
    for f in &rb1.findings {
        r.findings
            .push(plain_setup(StageId::Program, "readback", f, Some(1)));
        prog_findings += 1;
    }
    let rb2 = op2.map(|op2_in| {
        let mut op2_machine = machine.clone();
        if let Some(dt) = &multi.datum_transfer {
            op2_machine.chuck = dt.op2_chuck.clone();
        }
        let rb = read_back(&s2.plan, op2_in.program, &op2_machine, deviation);
        for f in &rb.findings {
            r.findings
                .push(plain_setup(StageId::Program, "readback", f, Some(2)));
            prog_findings += 1;
        }
        rb
    });
    let prog_ran =
        rb1.verification.is_some() && rb2.as_ref().is_some_and(|rb| rb.verification.is_some());
    let prog_summary = match &rb2 {
        Some(rb2) => format!(
            "setup 1: {} motions, setup 2: {} motions, {prog_findings} findings",
            rb1.motions, rb2.motions
        ),
        None => format!(
            "setup 1: {} motions, setup 2 program missing, {prog_findings} findings",
            rb1.motions
        ),
    };
    let t1 = clock();
    r.stage(StageId::Program, prog_ran, prog_summary, t0, t1);

    // ---- run
    let t0 = clock();
    let res1 = validate_trace_run(op1, Some(1), &mut r);
    let res2 = match op2 {
        Some(op2_in) => validate_trace_run(op2_in, Some(2), &mut r),
        None => Err("no run: nothing recorded"),
    };
    if let Ok(t1_run) = &res1 {
        r.samples += t1_run.trace.samples.len();
        r.run_time_s += t1_run.time_s;
    }
    if let Ok(t2_run) = &res2 {
        r.samples += t2_run.trace.samples.len();
        r.run_time_s += t2_run.time_s;
    }
    let (t1_run, t2_run, op2_in) = match (res1, res2, op2) {
        (Ok(t1_run), Ok(t2_run), Some(op2_in)) => (t1_run, t2_run, op2_in),
        (Err(e1), Err(e2), _) => {
            let t1 = clock();
            r.stage(
                StageId::Run,
                false,
                format!("setup 1: {e1}; setup 2: {e2}"),
                t0,
                t1,
            );
            return r;
        }
        (Ok(_), Err(e2), _) => {
            let t1 = clock();
            r.stage(StageId::Run, false, format!("setup 2: {e2}"), t0, t1);
            return r;
        }
        (Err(e1), Ok(_), _) => {
            let t1 = clock();
            r.stage(StageId::Run, false, format!("setup 1: {e1}"), t0, t1);
            return r;
        }
        (_, _, None) => {
            let t1 = clock();
            r.stage(
                StageId::Run,
                false,
                "setup 2: no run: nothing recorded".into(),
                t0,
                t1,
            );
            return r;
        }
    };
    let text2 = op2_in.program.text.as_str();
    let t1 = clock();
    r.stage(
        StageId::Run,
        t1_run.complete && t2_run.complete,
        format!(
            "{} samples, {:.1} s machine time (setup 1 lines {}…{} of {}, setup 2 lines {}…{} of {})",
            r.samples,
            r.run_time_s,
            t1_run.first_line,
            t1_run.reached,
            t1_run.last_line,
            t2_run.first_line,
            t2_run.reached,
            t2_run.last_line
        ),
        t0,
        t1,
    );

    // Carry Op1's traced material across the 180° flip into Op2.
    let part_l = multi.op1.plan.workpiece.length;
    let tools1 = tool_table(op1.program);
    let tools2 = tool_table(op2_in.program);
    let (_, mat1, cuts1) = simulate_trace(
        &multi.op1.plan,
        &t1_run.trace,
        &tools1,
        op1.work_zero,
        t1_run.first_line,
    );
    let parted_window = MultiPolygon(vec![rect(
        multi.op1.plan.workpiece.parting_cut_z() - 0.1,
        multi.op1.plan.workpiece.stock_front + 1.0,
        0.0,
        multi.op1.plan.workpiece.stock_radius + 1.0,
    )]);
    let parted_blank_op1 = mat1.intersection(&parted_window);
    let carried_mp = flip_material_op1_to_op2(&parted_blank_op1, part_l);
    let carried_rings = multipolygon_to_rings(&carried_mp);
    let mut op2_actual_plan = s2.plan.clone();
    op2_actual_plan.workpiece.initial_stock = Some(carried_rings);

    // ---- machine
    let t0 = clock();
    let travel = machine.travel.unwrap_or(intuicam_tooling::Travel {
        x: f64::INFINITY,
        z: f64::INFINITY,
        x_limits: None,
        z_limits: None,
    });
    let run1 = check_run(
        op1.scene,
        &op1.kinematics,
        &multi.op1.plan,
        &t1_run.trace,
        &tools1,
        op1.work_zero,
        t1_run.first_line,
        &travel,
        &opts.run,
    );
    let (mut load1, peak1) = spindle_load(
        &multi.op1.plan,
        &t1_run.trace,
        &tools1,
        op1.work_zero,
        &read_program(op1.program),
        &machine,
        &job.settings.material,
    );
    load1.extend(turret_collisions(
        &multi.op1.plan,
        &machine,
        &job.settings.tools,
        &t1_run.trace,
        &tools1,
        op1.work_zero,
        t1_run.first_line,
    ));
    for f in in_time(&run1.findings, &load1) {
        r.findings.push(VerifyFinding {
            setup: Some(1),
            stage: StageId::Machine,
            severity: f.severity,
            kind: run_kind(f.kind).into(),
            message: f.message.clone(),
            line: Some(f.line),
            block: block(text1, f.line),
            t_s: Some(f.t_s),
            sample: Some(f.sample),
            machine_xz: Some([f.x_mm, f.z_mm]),
            at: None,
            run: Some(f.clone()),
        });
    }
    let run2 = check_run(
        op2_in.scene,
        &op2_in.kinematics,
        &op2_actual_plan,
        &t2_run.trace,
        &tools2,
        op2_in.work_zero,
        t2_run.first_line,
        &travel,
        &opts.run,
    );
    let (mut load2, peak2) = spindle_load(
        &op2_actual_plan,
        &t2_run.trace,
        &tools2,
        op2_in.work_zero,
        &read_program(op2_in.program),
        &machine,
        &job.settings.material,
    );
    load2.extend(turret_collisions(
        &op2_actual_plan,
        &machine,
        &job.settings.tools,
        &t2_run.trace,
        &tools2,
        op2_in.work_zero,
        t2_run.first_line,
    ));
    for f in in_time(&run2.findings, &load2) {
        r.findings.push(VerifyFinding {
            setup: Some(2),
            stage: StageId::Machine,
            severity: f.severity,
            kind: run_kind(f.kind).into(),
            message: f.message.clone(),
            line: Some(f.line),
            block: block(text2, f.line),
            t_s: Some(f.t_s),
            sample: Some(f.sample),
            machine_xz: Some([f.x_mm, f.z_mm]),
            at: None,
            run: Some(f.clone()),
        });
    }
    // the simulator knows the round bar of the first setup only
    r.spindle_load_peak_percent = op1.load_peak_percent;
    r.findings.extend(load_disagreement(
        Some(1),
        op1.load_peak_percent,
        peak1.worst_ratio,
    ));
    let t1 = clock();
    let machine_ran = run1.machine.is_some() && run2.machine.is_some();
    let summary = match (&run1.machine, &run2.machine) {
        (Some(m1), Some(m2)) => format!(
            "3D: setup 1 {} pairs / {} samples, setup 2 {} pairs / {} samples ({} designed contacts left out); tool, holder, turret and chuck in 2D; soft limits",
            m1.pairs, m1.samples, m2.pairs, m2.samples, m1.designed
        ),
        _ => "3D check skipped: no machine meshes; tool, holder, turret and chuck in 2D; soft limits"
            .into(),
    };
    let peak = peak1.worst_ratio.max(peak2.worst_ratio);
    let summary = format!("{summary}; {}", spindle_summary(peak));
    r.stage(StageId::Machine, machine_ran, summary, t0, t1);

    // ---- part
    let t0 = clock();
    let analysis = match job.analysis() {
        Ok(a) => a.clone(),
        Err(_) => {
            let t1 = clock();
            r.stage(StageId::Part, false, "no analysis".into(), t0, t1);
            return r;
        }
    };
    let (_, mat2, cuts2) = simulate_trace(
        &op2_actual_plan,
        &t2_run.trace,
        &tools2,
        op2_in.work_zero,
        t2_run.first_line,
    );
    let final_material = flip_material_op1_to_op2(&mat2, part_l);
    // the finished part, a bore that opens at the back included (#436)
    let nominal = analysis.profile.finished_section();
    let features = analysis.all_features();
    let section = analysis
        .exact
        .clone()
        .unwrap_or_else(|| polygon_section(&nominal));
    let faces = face_deviations(&final_material, &section, &nominal, &opts.deviation);
    let fits: Vec<FitRequest> = crate::resolve_fits(&job.settings.fits, &analysis);
    let quality = job.settings.quality;
    let size_opts = DimensionOptions {
        uncertainty_mm: trace_uncertainty(),
        ..DimensionOptions::default()
    };

    let flip_box = |b: &[f64; 4]| -> [f64; 4] {
        let z0 = -part_l - b[0];
        let z1 = -part_l - b[1];
        [z0.min(z1), z0.max(z1), b[2].min(b[3]), b[2].max(b[3])]
    };
    let mut thread_zones = multi.op1.plan.thread_zones.clone();
    thread_zones.extend(s2.plan.thread_zones.iter().map(flip_box));

    let nom_poly = MultiPolygon(vec![polygon(&nominal)]);
    let leftover = final_material.difference(&nom_poly);
    let uncut_grooves: Vec<[f64; 4]> = multi
        .op1
        .plan
        .uncut_grooves
        .iter()
        .copied()
        .chain(s2.plan.uncut_grooves.iter().map(flip_box))
        .filter(|g| {
            let box_poly = MultiPolygon(vec![rect(
                g[0].min(g[1]),
                g[0].max(g[1]),
                g[2].min(g[3]),
                g[2].max(g[3]),
            )]);
            let box_area = box_poly.unsigned_area();
            if box_area <= 1e-9 {
                return false;
            }
            leftover.intersection(&box_poly).unsigned_area() > 0.2 * box_area
        })
        .collect();

    // the finishing passes of both setups, whose feed marks stand on the toleranced sizes
    let both: Vec<_> = [&multi.op1.plan, &s2.plan]
        .into_iter()
        .flat_map(|p| p.operations.iter().cloned())
        .collect();
    let mut sizes = verify_dimensions(
        &final_material,
        &multi.op1.plan.workpiece,
        &features,
        &fits,
        &thread_zones,
        quality,
        size_opts,
    );
    apply_feed_marks(&mut sizes, &both);
    let planned_mat = flip_material_op1_to_op2(&s2.plan.remaining_material(), part_l);
    let mut planned = verify_dimensions(
        &planned_mat,
        &multi.op1.plan.workpiece,
        &features,
        &fits,
        &thread_zones,
        quality,
        size_opts,
    );
    apply_feed_marks(&mut planned, &both);
    let planned = Some(planned);
    let planned_faces = face_deviations(&planned_mat, &section, &nominal, &opts.deviation);

    type LocatedSample<'a> = (
        Option<u8>,
        Zr,
        Option<(usize, &'a intuicam_nc::TraceSample, &'a str)>,
    );
    let locate = |at: Zr| -> LocatedSample<'_> {
        let at2 = Zr::new(-part_l - at.z, at.r);
        if let Some(k2) = last_cut_near(&t2_run.trace, op2_in.work_zero, at2) {
            return (Some(2), at2, Some((k2, &t2_run.trace.samples[k2], text2)));
        }
        if let Some(k1) = last_cut_near(&t1_run.trace, op1.work_zero, at) {
            return (Some(1), at, Some((k1, &t1_run.trace.samples[k1], text1)));
        }
        (None, at, None)
    };

    let mut part_findings = Vec::new();
    for (setup_num, cuts) in [(1u8, &cuts1), (2u8, &cuts2)] {
        if cuts.unknown_tool_samples_moving > 0 {
            part_findings.push(VerifyFinding {
                setup: Some(setup_num),
                stage: StageId::Part,
                severity: Severity::Quality,
                kind: "unknown_tool".into(),
                message: format!(
                    "{} moving samples with a tool the program's table does not hold were left out of the cut",
                    cuts.unknown_tool_samples_moving
                ),
                line: None,
                block: None,
                t_s: None,
                sample: None,
                machine_xz: None,
                at: None,
                run: None,
            });
        }
    }

    for (i, c) in sizes.checks.iter().enumerate() {
        let occurrence = sizes.checks[..i]
            .iter()
            .filter(|o| o.label == c.label)
            .count();
        let (severity, what) = match c.decision {
            Decision::Conform => continue,
            Decision::Indeterminate => (
                Severity::Quality,
                "in the uncertainty zone (ISO 14253-1:2017 §5): neither conformance nor non-conformance is proven",
            ),
            Decision::NonConform => {
                let known = planned.as_ref().is_some_and(|p| {
                    p.checks
                        .iter()
                        .any(|p| p.label == c.label && p.decision != Decision::Conform)
                });
                if known {
                    (
                        Severity::Incomplete,
                        "proven out of tolerance (ISO 14253-1:2017 §5.2), as the plan's own simulation finds: the plan leaves it unmachined",
                    )
                } else {
                    (
                        Severity::Critical,
                        "proven out of tolerance (ISO 14253-1:2017 §5.2)",
                    )
                }
            }
            Decision::Unmeasured => (Severity::Incomplete, "not measured on the part cut"),
        };
        let range = match (c.measured_min_mm, c.measured_max_mm) {
            (Some(lo), Some(hi)) => format!(", measured {lo:.4}…{hi:.4}"),
            _ => String::new(),
        };
        let at = sizes_spot(c, &nominal, occurrence);
        let located = at.map(&locate);
        let setup = located.as_ref().and_then(|(s, _, _)| *s);
        let at_setup = located.as_ref().map(|(_, p, _)| *p);
        let loc = located.as_ref().and_then(|(_, _, l)| *l);
        part_findings.push(VerifyFinding {
            setup,
            stage: StageId::Part,
            severity,
            kind: "size".into(),
            message: format!("{}{range}: {what}", c.label),
            line: loc.map(|(_, s, _)| s.line),
            block: loc.and_then(|(_, s, txt)| block(txt, s.line)),
            t_s: loc.map(|(_, s, _)| s.t_s),
            sample: loc.map(|(k, _, _)| k),
            machine_xz: loc.map(|(_, s, _)| [s.x_mm, s.z_mm]),
            at: at_setup,
            run: None,
        });
    }

    let corner = opts.deviation.corner_zone_mm;
    let uncut = |at: Zr| {
        uncut_grooves.iter().any(|g| {
            at.z > g[0] - corner
                && at.z < g[1] + corner
                && at.r > g[2] - corner
                && at.r < g[3] + corner
        })
    };
    let in_thread = |at: Zr| {
        thread_zones.iter().any(|t| {
            at.z > t[0].min(t[1]) - corner
                && at.z < t[0].max(t[1]) + corner
                && at.r > t[2].min(t[3]) - corner
                && at.r < t[2].max(t[3]) + corner
        })
    };
    // the holes a tailstock centre runs in are not in the model
    let in_centre = |at: Zr| {
        in_centre_hole(&multi.op1.plan, at, corner)
            || in_centre_hole(&s2.plan, Zr::new(-part_l - at.z, at.r), corner)
    };
    for f in &faces.faces {
        let tol = quality.tolerance_at(2.0 * f.from.r.max(f.to.r));
        let mut worst_critical: Option<&Station> = None;
        let mut worst_known: Option<&Station> = None;
        for s in faces
            .stations
            .iter()
            .filter(|s| s.face_index == f.face_index)
        {
            let near_end =
                s.at.distance(f.from).min(s.at.distance(f.to)) < opts.deviation.corner_zone_mm;
            if near_end || uncut(s.at) || in_thread(s.at) || in_centre(s.at) {
                continue;
            }
            let Some(d) = s.deviation_mm else { continue };
            if d.abs() <= tol {
                continue;
            }
            let known_planned_leftover = d > 0.0
                && planned_face_leftover(&planned_faces, f.face_index, s.at)
                    .is_some_and(|pd| pd > tol && d <= pd + 0.05);
            if known_planned_leftover {
                if worst_known.is_none_or(|w| w.deviation_mm.unwrap_or(0.0).abs() < d.abs()) {
                    worst_known = Some(s);
                }
            } else if worst_critical.is_none_or(|w| w.deviation_mm.unwrap_or(0.0).abs() < d.abs()) {
                worst_critical = Some(s);
            }
        }
        let chosen = worst_critical
            .map(|s| (s, Severity::Critical, ""))
            .or_else(|| {
                worst_known.map(|s| {
                    (
                        s,
                        Severity::Incomplete,
                        ", as the plan's own simulation finds: the plan leaves it unmachined",
                    )
                })
            });
        if let Some((s, severity, suffix)) = chosen {
            let d = s.deviation_mm.unwrap_or(0.0);
            let (setup, at_setup, loc) = locate(s.at);
            part_findings.push(VerifyFinding {
                setup,
                stage: StageId::Part,
                severity,
                kind: "face".into(),
                message: format!(
                    "face {} ({}) {} by {:.4} mm at z {:.3} r {:.3}, beyond its ±{tol:.3} mm{suffix}",
                    f.face_index,
                    f.shape,
                    if d < 0.0 { "gouged" } else { "left over" },
                    d.abs(),
                    at_setup.z,
                    at_setup.r
                ),
                line: loc.map(|(_, q, _)| q.line),
                block: loc.and_then(|(_, q, txt)| block(txt, q.line)),
                t_s: loc.map(|(_, q, _)| q.t_s),
                sample: loc.map(|(k, _, _)| k),
                machine_xz: loc.map(|(_, q, _)| [q.x_mm, q.z_mm]),
                at: Some(at_setup),
                run: None,
            });
        }
    }

    r.findings.extend(part_findings);
    r.faces = faces.faces.clone();
    r.faces_not_verified = faces.not_verified.clone();
    r.stations = faces.stations;
    let n_sizes = sizes.checks.len();
    r.sizes = Some(sizes);
    r.material = Some(final_material);
    r.nominal = nominal;
    r.trace = Some(t1_run.trace);
    r.setup2_material = Some(mat2);
    r.setup2_nominal = s2.plan.workpiece.section.clone();
    r.setup2_trace = Some(t2_run.trace);
    let t1 = clock();
    let core =
        r.faces
            .iter()
            .filter(|f| f.core.stations > 0)
            .fold(None, |acc: Option<(f64, f64)>, f| {
                Some(acc.map_or((f.core.min_mm, f.core.max_mm), |(a, b)| {
                    (a.min(f.core.min_mm), b.max(f.core.max_mm))
                }))
            });
    let summary = format!(
        "{} faces ({} not visible in the section), core deviation {}, {} sizes",
        r.faces.len(),
        r.faces_not_verified.len(),
        core.map_or("none".into(), |(a, b)| format!("{:+.4}…{:+.4} mm", a, b)),
        n_sizes
    );
    r.stage(StageId::Part, true, summary, t0, t1);
    r
}

fn planned_face_leftover(
    planned_faces: &DeviationReport,
    face_index: usize,
    at: Zr,
) -> Option<f64> {
    planned_faces
        .stations
        .iter()
        .filter(|s| s.face_index == face_index && s.at.distance(at) < 0.25)
        .min_by(|a, b| a.at.distance(at).total_cmp(&b.at.distance(at)))
        .and_then(|s| s.deviation_mm)
}

/// A spot on the nominal profile for a size check: the middle of the `occurrence`-th
/// cylinder (front first, the order of the analysis's features) of the diameter its label
/// names (`Ø20.000 h6`, `bore Ø12.000 H7`).
fn sizes_spot(c: &intuicam_cam::DimensionCheck, nominal: &[Zr], occurrence: usize) -> Option<Zr> {
    let d: f64 = c
        .label
        .split('Ø')
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let r = d / 2.0;
    let n = nominal.len();
    let mut pieces: Vec<(Zr, Zr)> = (0..n)
        .map(|i| (nominal[i], nominal[(i + 1) % n]))
        .filter(|(a, b)| (a.r - r).abs() < 0.05 && (b.r - r).abs() < 0.05 && a.distance(*b) > 0.1)
        .collect();
    pieces.sort_by(|p, q| (q.0.z + q.1.z).total_cmp(&(p.0.z + p.1.z)));
    let (a, b) = pieces.get(occurrence.min(pieces.len().checked_sub(1)?))?;
    Some(Zr::new(0.5 * (a.z + b.z), r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts_order_strongest_last() {
        use Verdict::{NotVerified, Proven, ProvenWithFindings, Refused};
        assert_eq!(Proven.combine(ProvenWithFindings), ProvenWithFindings);
        assert_eq!(ProvenWithFindings.combine(NotVerified), NotVerified);
        assert_eq!(NotVerified.combine(Refused), Refused);
        assert_eq!(Refused.combine(Proven), Refused);
    }

    #[test]
    fn block_counts_lines_from_one() {
        let t = "%\nG21\nG0 X1 Z2\n%";
        assert_eq!(block(t, 3).as_deref(), Some("G0 X1 Z2"));
        assert_eq!(block(t, 0), None);
        assert_eq!(block(t, 9), None);
    }

    // No outside reference: regression test of when the two estimates of the load disagree
    // (issue #724: 354 % from the simulator beside "within its power").
    #[test]
    fn a_simulator_that_sees_an_overload_alone_is_a_finding() {
        let f = load_disagreement(None, Some(354.0), 0.88).expect("a finding");
        assert_eq!(
            (f.severity, f.kind.as_str()),
            (Severity::Quality, "spindle_load")
        );
        assert!(
            f.message.contains("354 %") && f.message.contains("88 %"),
            "{}",
            f.message
        );
        for (peak, ratio) in [
            (None, 0.0),
            (Some(99.0), 0.2),
            (Some(109.0), 0.93),
            (Some(150.0), 1.4),
        ] {
            assert_eq!(
                load_disagreement(None, peak, ratio),
                None,
                "{peak:?} {ratio}"
            );
        }
    }
}
