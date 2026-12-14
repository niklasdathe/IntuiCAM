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
//! | [`StageId::Machine`] | the machine, 3D (slides against chuck, headstock, tailstock), the tool and holder against bar and chuck (2D), the soft limits and the spindle along the trace | C3 |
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

use geo::MultiPolygon;
use intuicam_cam::deviation::Station;
use intuicam_cam::{
    face_deviations, polygon_section, verify_dimensions, Decision, DeviationOptions,
    DimensionOptions, DimensionalReport, FaceDeviation, Finding, FitRequest, Severity,
};
use intuicam_geom::lathe::Zr;
use intuicam_nc::trace::TRACE_SIMPLIFY_MM;
use intuicam_nc::{
    check_run, simulate_trace, MachineKinematics, MachineScene, MachineTrace, RunCheckOptions,
    RunFinding, RunFindingKind, ToolTableEntry,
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
    VerifyFinding {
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
        RunFindingKind::RapidIntoMaterial => "rapid_into_material",
        RunFindingKind::CutSpindleStopped => "cut_spindle_stopped",
        RunFindingKind::SoftLimit => "soft_limit",
        RunFindingKind::SpindleReversal => "spindle_reversal",
    }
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

/// Runs every stage on `job` and `input` (module docs). `clock` gives the wall time (s).
///
/// # Panics
///
/// Never on valid input; the stages report what they cannot do.
#[allow(clippy::too_many_lines)] // one stage after the other
pub fn verify(
    job: &mut Job,
    input: &RunInput<'_>,
    opts: &VerifyOptions,
    clock: &mut dyn FnMut() -> f64,
) -> VerifyReport {
    let mut r = VerifyReport::default();
    let text = input.program.text.as_str();

    // ---- plan
    let t0 = clock();
    let plan = match job.plan() {
        Ok(p) => p.clone(),
        Err(e) => {
            r.findings.push(VerifyFinding {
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
                t0,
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
        t0,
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
    let Some(csv) = input.trace else {
        let t1 = clock();
        r.stage(
            StageId::Run,
            false,
            "no run: nothing recorded".into(),
            t0,
            t1,
        );
        return r;
    };
    let trace = match MachineTrace::parse(csv) {
        Ok(t) if !t.samples.is_empty() => t,
        Ok(_) | Err(_) => {
            let t1 = clock();
            r.stage(
                StageId::Run,
                false,
                "the trace does not read".into(),
                t0,
                t1,
            );
            return r;
        }
    };
    let dialect = match input.program.dialect {
        intuicam_post::Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
        intuicam_post::Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
    };
    let nc = intuicam_nc::read(text, dialect).ok();
    let first_line = nc
        .as_ref()
        .and_then(|p| p.motions.first())
        .and_then(|m| i32::try_from(m.line).ok())
        .unwrap_or(1);
    let last_line = nc
        .as_ref()
        .and_then(|p| p.motions.last())
        .and_then(|m| i32::try_from(m.line).ok())
        .unwrap_or(first_line);
    let reached = trace.samples.iter().map(|s| s.line).max().unwrap_or(0);
    let dropped = trace.dropped_samples();
    let mut run_complete = true;
    for e in input.run_errors {
        r.findings.push(VerifyFinding {
            stage: StageId::Run,
            severity: Severity::Critical,
            kind: "linuxcnc_error".into(),
            message: format!("LinuxCNC: {e}"),
            line: Some(reached),
            block: block(text, reached),
            t_s: trace.samples.last().map(|s| s.t_s),
            sample: Some(trace.samples.len() - 1),
            machine_xz: trace.samples.last().map(|s| [s.x_mm, s.z_mm]),
            at: None,
            run: None,
        });
    }
    if reached < last_line {
        run_complete = false;
        r.findings.push(VerifyFinding {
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
        run_complete = false;
        r.findings.push(VerifyFinding {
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
    r.samples = trace.samples.len();
    r.run_time_s = trace.samples.last().map_or(0.0, |s| s.t_s) - trace.samples[0].t_s;
    let t1 = clock();
    r.stage(
        StageId::Run,
        run_complete,
        format!(
            "{} samples, {:.1} s machine time, lines {first_line}…{reached} of {last_line}",
            r.samples, r.run_time_s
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
    for f in &run.findings {
        r.findings.push(VerifyFinding {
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
    let t1 = clock();
    let summary = match &run.machine {
        Some(m) => format!(
            "3D: {} part pairs over {} samples ({} designed contacts left out); tool, holder and chuck in 2D; soft limits",
            m.pairs, m.samples, m.designed
        ),
        None => "3D check skipped: no machine meshes; tool, holder and chuck in 2D; soft limits"
            .into(),
    };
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
    let nominal = analysis.profile.section();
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
    let sizes = verify_dimensions(
        &material,
        &plan.workpiece,
        &analysis.features,
        &fits,
        &plan.thread_zones,
        quality,
        size_opts,
    );
    // the same decisions on the plan's own simulation: a size the plan already fails (a
    // bore it cannot open, a part left on the bar) is the plan's finding, not the run's
    let planned = job.dimensions(size_opts).ok();
    let locate = |at: Zr| {
        last_cut_near(&trace, input.work_zero, at).map(|k| {
            let s = &trace.samples[k];
            (k, s)
        })
    };
    let mut part_findings = Vec::new();
    if cuts.unknown_tool_samples_moving > 0 {
        part_findings.push(VerifyFinding {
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
    for f in &faces.faces {
        let tol = quality.tolerance_at(2.0 * f.from.r.max(f.to.r));
        let mut worst: Option<&Station> = None;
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
            if near_end || in_web || uncut(s.at) || in_thread(s.at) {
                continue;
            }
            let Some(d) = s.deviation_mm else { continue };
            if d.abs() > tol && worst.is_none_or(|w| w.deviation_mm.unwrap_or(0.0).abs() < d.abs())
            {
                worst = Some(s);
            }
        }
        if let Some(s) = worst {
            let d = s.deviation_mm.unwrap_or(0.0);
            let loc = locate(s.at);
            part_findings.push(VerifyFinding {
                stage: StageId::Part,
                severity: Severity::Critical,
                kind: "face".into(),
                message: format!(
                    "face {} ({}) {} by {:.4} mm at z {:.3} r {:.3}, beyond its ±{tol:.3} mm",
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
}
