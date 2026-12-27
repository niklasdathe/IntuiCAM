//! `intuicam verify`: plan and post a part, run it on the machine in LinuxCNC (or replay a
//! recorded run) and give one verdict (closed-loop phase C5,
//! `docs/plans/closed-loop-verification.md`; the stages in
//! [`intuicam_project::verify`]).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use intuicam_cam::Plan;
use intuicam_geom::lathe::Zr;
use intuicam_geom::DVec3;
use intuicam_nc::{shifts_along, MachineKinematics};
use intuicam_post::Program;
use intuicam_project::verify::{
    twin_work_zero, verify, verify_multi_setup, RunInput, StageId, Verdict, VerifyOptions,
    VerifyReport,
};
use intuicam_project::{post_setup, Job, MultiSetupOptions, SetupStrategy};

use crate::twin::Twin;
use crate::verify_render::{pose_png, section_svg, PosedBody};

/// Exit status of `intuicam verify` for each verdict (0 when the part is proven).
#[must_use]
pub fn exit_code(v: Verdict) -> u8 {
    match v {
        Verdict::Proven | Verdict::ProvenWithFindings => 0,
        Verdict::NotVerified => 3,
        Verdict::Refused => 4,
    }
}

/// The options of `intuicam verify` beyond those of `plan`.
#[derive(clap::Args)]
pub struct VerifyRunArgs {
    /// Replay this recorded run instead of running LinuxCNC: the trace CSV of the sim's
    /// `run_sim.py --trace` (`.csv` or `.csv.gz`).
    #[arg(long, value_name = "FILE")]
    pub trace: Option<PathBuf>,
    /// Replay this recorded run for setup 2 (`G55`) in multi-setup mode (`.csv` or `.csv.gz`).
    #[arg(long, value_name = "FILE")]
    pub trace_op2: Option<PathBuf>,
    /// The program that was run, if not the one posted now (a hand-edited program on the
    /// same plan and tools).
    #[arg(long, value_name = "FILE")]
    pub program: Option<PathBuf>,
    /// The setup 2 (`G55`) program that was run, if not the one posted now.
    #[arg(long, value_name = "FILE")]
    pub program_op2: Option<PathBuf>,
    /// A `niklasdathe/linuxcnc-lathe-sim` checkout: its machine meshes for the 3D check
    /// and its runner for a live run (default: `$LINUXCNC_LATHE_SIM_DIR`).
    #[arg(long, value_name = "DIR")]
    pub lathe_sim: Option<PathBuf>,
    /// A built LinuxCNC tree, to run the program live (default: `$LINUXCNC_DIR`). Without
    /// it and without `--trace` nothing is run and the verdict is not verified.
    #[arg(long, value_name = "DIR")]
    pub linuxcnc: Option<PathBuf>,
    /// The work offset the program ran with, `Z,X` in machine coordinates (X as a radius).
    /// Default: the twin's setup, the plan's chuck face on the jaw face and `X0` on the
    /// spindle axis.
    #[arg(long, value_name = "Z,X", allow_hyphen_values = true)]
    pub g54: Option<String>,
    /// The work offset setup 2 (`G55`) ran with, `Z,X` in machine coordinates (X as a radius).
    /// Default: the twin's setup, setup 2's soft-jaw face on the jaw face and `X0` on the
    /// spindle axis.
    #[arg(long, value_name = "Z,X", allow_hyphen_values = true)]
    pub g55: Option<String>,
    /// Directory for the report (`report.json`, `report.md`) and the renders.
    #[arg(long, value_name = "DIR", default_value = "verify")]
    pub out: PathBuf,
    /// How many times the programmed feed a live run goes at, up to what the axes reach: the
    /// default saves time. With 1 it takes as long as the real part, and a simulated machine
    /// that knows its spindle motor (the Intui lathe) also gives the motor's load and stops
    /// where a cut overloads it.
    #[arg(long, default_value_t = 100.0)]
    pub feed_override: f64,
}

fn parse_work_offset(flag: &str, t: &str) -> Result<Zr, String> {
    let (z, x) = t
        .split_once(',')
        .ok_or_else(|| format!("{flag} {t:?} is not Z,X"))?;
    Ok(Zr::new(
        z.trim().parse().map_err(|_| format!("{flag} {t:?}"))?,
        x.trim().parse().map_err(|_| format!("{flag} {t:?}"))?,
    ))
}

fn env_dir(arg: Option<&PathBuf>, var: &str) -> Option<PathBuf> {
    arg.cloned()
        .or_else(|| std::env::var_os(var).map(PathBuf::from))
        .filter(|p| !p.as_os_str().is_empty())
}

fn read_text(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if path.extension().is_some_and(|e| e == "gz") {
        use std::io::Read;
        let mut s = String::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_string(&mut s)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(s)
    } else {
        String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8", path.display()))
    }
}

/// A live run: the recorded trace, the run's errors and, where the simulator estimates it,
/// the highest load on the spindle motor (% of its rated torque).
#[derive(Default)]
struct LiveRun {
    trace: Option<String>,
    errors: Vec<String>,
    load_peak: Option<f64>,
}

/// The options that tell `run_sim.py` the bar in the chuck, its material and the tools that
/// are blades, so that it estimates the spindle's load. Empty where that estimate does not
/// hold: a machine without one (`has_load`), a tube, a hexagonal or square bar or the turned
/// blank of a second setup (the simulator knows a solid round bar only), or a run at more
/// than the programmed feed, which cuts thicker chips than the program.
fn load_args(
    settings: &intuicam_project::Settings,
    wp: &intuicam_cam::workpiece::Workpiece,
    feed_override: f64,
    has_load: bool,
) -> Vec<String> {
    let round = matches!(
        settings.analysis.stock.form,
        intuicam_tooling::workholding::StockForm::RoundBar
    ) && wp.stock_inner_radius <= 1e-6
        && wp.initial_stock.is_none();
    if !has_load || !round || feed_override > 1.0 {
        return Vec::new();
    }
    let blades: Vec<String> = settings
        .tools
        .tools
        .iter()
        .filter_map(|t| match t.kind {
            intuicam_tooling::ToolKind::Grooving { width, .. }
            | intuicam_tooling::ToolKind::FaceGrooving { width, .. }
            | intuicam_tooling::ToolKind::Parting { width, .. } => {
                Some(format!("{}:{width:?}", t.number))
            }
            _ => None,
        })
        .collect();
    let mut args = Vec::new();
    let mut add = |name: &str, value: String| args.extend([name.to_string(), value]);
    add("--stock-diameter", format!("{:.4}", 2.0 * wp.stock_radius));
    add(
        "--stock-length",
        format!("{:.4}", wp.stock_front - wp.stock_back()),
    );
    add("--stock-front", format!("{:.4}", wp.stock_front));
    add("--stock-kc11", format!("{:.4}", settings.material.kc11));
    add("--stock-mc", format!("{:.4}", settings.material.mc));
    add("--blades", blades.join(","));
    args
}

/// Whether the simulated machine of `ini` estimates the spindle's load: `[SPINDLE_LOAD]` in
/// the ini or in a file beside it that it includes, and a runner that takes the material.
fn estimates_load(ini: &Path, runner: &str) -> bool {
    let beside = ini.parent().and_then(|d| std::fs::read_dir(d).ok());
    runner.contains("--stock-kc11")
        && beside
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p == ini || p.extension().is_some_and(|x| x == "inc"))
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .any(|t| t.lines().any(|l| l.trim() == "[SPINDLE_LOAD]"))
}

/// One headless LinuxCNC run of `program` (sim repo `runner/run_sim.py --trace`), one at a
/// time on this computer.
#[allow(clippy::too_many_arguments)]
fn run_live(
    lcnc: &Path,
    sim: &Path,
    settings: &intuicam_project::Settings,
    program: &intuicam_post::Program,
    wp: &intuicam_cam::workpiece::Workpiece,
    g54: Zr,
    g55: Option<Zr>,
    feed_override: f64,
    out: &Path,
    suffix: &str,
) -> Result<LiveRun, String> {
    let machine_id = &settings.machine.id;
    let runner_path = sim.join("runner/run_sim.py");
    let runner_text = std::fs::read_to_string(&runner_path)
        .map_err(|e| format!("{}: {e}", runner_path.display()))?;
    if g55.is_some() && !runner_text.contains("--g55-x") {
        return Err(format!(
            "{} does not support --g55-x / --g55-z (update linuxcnc-lathe-sim for live two-setup verification)",
            runner_path.display()
        ));
    }
    let index: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(sim.join("machines.json"))
            .map_err(|e| format!("{}: {e}", sim.join("machines.json").display()))?,
    )
    .map_err(|e| e.to_string())?;
    let ini = index["machines"][machine_id.as_str()]["ini"]
        .as_str()
        .ok_or_else(|| format!("the lathe sim has no LinuxCNC config for '{machine_id}'"))?;
    let ini = sim.join(ini);
    // two LinuxCNC instances share their real-time shared memory: one at a time
    let lock = std::env::temp_dir().join("intuicam-linuxcnc.lock");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
        .map_err(|_| {
            format!(
                "another LinuxCNC run holds {} (remove it if none is running)",
                lock.display()
            )
        })?;
    let (ngc, tbl, csv) = (
        out.join(format!("program{suffix}.ngc")),
        out.join(format!("tool{suffix}.tbl")),
        out.join(format!("trace{suffix}.csv")),
    );
    let result = (|| {
        std::fs::write(&ngc, &program.text).map_err(|e| e.to_string())?;
        let stations =
            intuicam_tooling::ToolStationMap::of_library(&settings.tools, &settings.machine);
        std::fs::write(&tbl, program.linuxcnc_tool_table_at(&stations))
            .map_err(|e| e.to_string())?;
        let mut cmd = Command::new("python3");
        cmd.arg(&runner_path)
            .args(["--linuxcnc-dir".as_ref(), lcnc.as_os_str()])
            .args(["--ini".as_ref(), ini.as_os_str()])
            .args(["--ngc".as_ref(), ngc.as_os_str()])
            .args(["--tool-table".as_ref(), tbl.as_os_str()])
            .args([
                "--g54-x",
                &format!("{:.6}", g54.r),
                "--g54-z",
                &format!("{:.6}", g54.z),
            ]);
        if let Some(g55) = g55 {
            cmd.args([
                "--g55-x",
                &format!("{:.6}", g55.r),
                "--g55-z",
                &format!("{:.6}", g55.z),
            ]);
        }
        let has_load = estimates_load(&ini, &runner_text);
        if has_load && feed_override > 1.0 {
            eprintln!(
                "at {feed_override} times the feed the simulator leaves the spindle motor's \
                 load out: --feed-override 1 includes it"
            );
        }
        cmd.args(load_args(settings, wp, feed_override, has_load));
        // a program that ends for the lid is started again (issue #704)
        let dialect = intuicam_nc::Dialect::LinuxCnc;
        let again = intuicam_nc::read(&program.text, dialect).map_or(0, |p| {
            let ends = |s: &&intuicam_nc::Stop| s.kind == intuicam_nc::StopKind::StartAgain;
            p.stops.iter().filter(ends).count()
        });
        cmd.args(["--starts", &(1 + again).to_string()]);
        let o = cmd
            .args([
                "--feed-override",
                &format!("{feed_override:.2}"),
                "--timeout",
                "1200",
            ])
            .args(["--trace".as_ref(), csv.as_os_str()])
            .output()
            .map_err(|e| format!("run_sim.py: {e}"))?;
        let json: serde_json::Value = serde_json::from_slice(&o.stdout).map_err(|e| {
            format!(
                "run_sim.py ({e}): {}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        })?;
        let mut errors: Vec<String> = json["errors"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if json["ok"].as_bool() != Some(true) && errors.is_empty() {
            errors.push("the run did not finish".into());
        }
        let text = std::fs::read_to_string(&csv).unwrap_or_default();
        Ok(LiveRun {
            trace: Some(text).filter(|t| !t.is_empty()),
            errors,
            load_peak: json["spindle_load_peak_percent"].as_f64(),
        })
    })();
    let _ = std::fs::remove_file(&lock);
    result
}

/// Runs `intuicam verify` on `job` (built from the `plan` options).
#[allow(clippy::too_many_lines)] // one command
pub fn run(
    mut job: Job,
    a: &VerifyRunArgs,
    multi_setup: Option<SetupStrategy>,
) -> Result<Verdict, String> {
    let start = std::time::Instant::now();
    let mut clock = || start.elapsed().as_secs_f64();
    std::fs::create_dir_all(&a.out).map_err(|e| format!("{}: {e}", a.out.display()))?;
    let renders = a.out.join("renders");
    // renders of an earlier verification in the same place would be mistaken for this one's
    if let Ok(old) = std::fs::read_dir(&renders) {
        for e in old.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "svg" || x == "png") {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    std::fs::create_dir_all(&renders).map_err(|e| format!("{}: {e}", renders.display()))?;
    let kin = MachineKinematics::for_machine(&job.settings.machine.id);

    let sim = env_dir(a.lathe_sim.as_ref(), "LINUXCNC_LATHE_SIM_DIR");
    let lcnc = env_dir(a.linuxcnc.as_ref(), "LINUXCNC_DIR");
    let (machine, tools) = (job.settings.machine.clone(), job.settings.tools.clone());
    let twin_for = |plan: &Plan, program: &Program| match &sim {
        Some(s) => Twin::load(
            s,
            &machine,
            &tools,
            plan.workpiece.stock_radius,
            &program.text,
            plan.tailstock,
        ),
        None => Ok(None),
    };

    let (report, work_zero, g55_zero, op1_wp, op2_wp, twin, twin2) =
        if let Some(strategy) = multi_setup {
            let an_warnings = job.analysis().map_err(|e| e.to_string())?.warnings.clone();
            let multi = job
                .multi_setup_plan(MultiSetupOptions {
                    strategy,
                    stock_form: job.settings.analysis.stock.form,
                    ..MultiSetupOptions::default()
                })
                .map_err(|e| e.to_string())?;
            let (mut prog1, _) = post_setup(&multi, 1, &job.settings, &an_warnings)
                .expect("setup 1 is always planned")
                .map_err(|e| e.to_string())?;
            if let Some(p) = &a.program {
                prog1.text = read_text(p)?;
            }
            let mut prog2 = match post_setup(&multi, 2, &job.settings, &an_warnings) {
                Some(r) => Some(r.map_err(|e| e.to_string())?.0),
                None => None,
            };
            if let (Some(p), Some(p2)) = (&a.program_op2, &mut prog2) {
                p2.text = read_text(p)?;
            }

            let work_zero = match &a.g54 {
                Some(t) => parse_work_offset("--g54", t)?,
                None => twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face),
            };
            let g55_zero = match &multi.op2 {
                Some(s2) => Some(match &a.g55 {
                    Some(t) => parse_work_offset("--g55", t)?,
                    None => twin_work_zero(&kin, s2.plan.workpiece.chuck_face),
                }),
                None => None,
            };

            let run1 = if let Some(t) = &a.trace {
                LiveRun {
                    trace: Some(read_text(t)?),
                    ..LiveRun::default()
                }
            } else if let (Some(l), Some(s)) = (&lcnc, &sim) {
                eprintln!(
                    "running setup 1 ({} lines) on LinuxCNC ({})…",
                    prog1.text.lines().count(),
                    job.settings.machine.id
                );
                run_live(
                    l,
                    s,
                    &job.settings,
                    &prog1,
                    &multi.op1.plan.workpiece,
                    work_zero,
                    None,
                    a.feed_override,
                    &a.out,
                    "",
                )?
            } else {
                LiveRun::default()
            };

            let run2 = if let (Some(p2), Some(s2), Some(g55)) = (&prog2, &multi.op2, g55_zero) {
                if let Some(t) = &a.trace_op2 {
                    LiveRun {
                        trace: Some(read_text(t)?),
                        ..LiveRun::default()
                    }
                } else if let (Some(l), Some(s)) = (&lcnc, &sim) {
                    eprintln!(
                        "running setup 2 ({} lines) on LinuxCNC ({})…",
                        p2.text.lines().count(),
                        job.settings.machine.id
                    );
                    run_live(
                        l,
                        s,
                        &job.settings,
                        p2,
                        &s2.plan.workpiece,
                        work_zero,
                        Some(g55),
                        a.feed_override,
                        &a.out,
                        "_op2",
                    )?
                } else {
                    LiveRun::default()
                }
            } else {
                LiveRun::default()
            };

            // the jaws grip another diameter in each setup
            let twin = twin_for(&multi.op1.plan, &prog1)?;
            let twin2 = match multi.op2.as_ref().zip(prog2.as_ref()) {
                Some((s2, p2)) => twin_for(&s2.plan, p2)?,
                None => None,
            };
            let (scene, scene2) = (
                twin.as_ref().map(Twin::scene),
                twin2.as_ref().map(Twin::scene),
            );
            let op1_input = RunInput {
                program: &prog1,
                trace: run1.trace.as_deref(),
                run_errors: &run1.errors,
                load_peak_percent: run1.load_peak,
                work_zero,
                kinematics: kin,
                scene: scene.as_ref(),
            };
            let op2_input = prog2.as_ref().zip(g55_zero).map(|(p2, g55)| RunInput {
                program: p2,
                trace: run2.trace.as_deref(),
                run_errors: &run2.errors,
                load_peak_percent: run2.load_peak,
                work_zero: g55,
                kinematics: kin,
                scene: scene2.as_ref(),
            });
            let report = verify_multi_setup(
                &mut job,
                &multi,
                &op1_input,
                op2_input.as_ref(),
                &VerifyOptions::default(),
                &mut clock,
            );
            (
                report,
                work_zero,
                g55_zero,
                multi.op1.plan.workpiece.clone(),
                multi.op2.as_ref().map(|s2| s2.plan.workpiece.clone()),
                twin,
                twin2,
            )
        } else {
            // the program: posted now, or the one given
            let posted = job.program().map_err(|e| e.to_string())?.clone();
            let mut program = posted.clone();
            if let Some(p) = &a.program {
                program.text = read_text(p)?;
            }
            let plan = job.plan().map_err(|e| e.to_string())?.clone();
            let work_zero = match &a.g54 {
                Some(t) => parse_work_offset("--g54", t)?,
                None => twin_work_zero(&kin, plan.workpiece.chuck_face),
            };

            // the run
            let run = if let Some(t) = &a.trace {
                LiveRun {
                    trace: Some(read_text(t)?),
                    ..LiveRun::default()
                }
            } else if let (Some(l), Some(s)) = (&lcnc, &sim) {
                eprintln!(
                    "running {} lines on LinuxCNC ({})…",
                    program.text.lines().count(),
                    job.settings.machine.id
                );
                run_live(
                    l,
                    s,
                    &job.settings,
                    &program,
                    &plan.workpiece,
                    work_zero,
                    None,
                    a.feed_override,
                    &a.out,
                    "",
                )?
            } else {
                LiveRun::default()
            };

            let twin = twin_for(&plan, &program)?;
            let scene = twin.as_ref().map(Twin::scene);
            let input = RunInput {
                program: &program,
                trace: run.trace.as_deref(),
                run_errors: &run.errors,
                load_peak_percent: run.load_peak,
                work_zero,
                kinematics: kin,
                scene: scene.as_ref(),
            };
            let report = verify(&mut job, &input, &VerifyOptions::default(), &mut clock);
            (report, work_zero, None, plan.workpiece, None, twin, None)
        };

    // renders: one per finding above information that has a place. On the machine, the
    // first contact of its parts is the crash: what touches in the same 2 ms (the other
    // jaws of the same chuck) is drawn, later findings only listed.
    let crash_t_for = |setup: Option<u8>| {
        report
            .findings
            .iter()
            .filter(|f| {
                f.setup == setup
                    && f.stage == StageId::Machine
                    && f.severity == intuicam_cam::Severity::Critical
                    && f.kind == "machine_contact"
            })
            .filter_map(|f| f.t_s)
            .fold(f64::INFINITY, f64::min)
    };
    let mut names = Vec::new();
    for (i, f) in report.findings.iter().enumerate() {
        let after_crash =
            f.stage == StageId::Machine && f.t_s.is_some_and(|t| t > crash_t_for(f.setup) + 0.002);
        // a finding nowhere in particular (the plan's) has nothing to show
        if f.severity == intuicam_cam::Severity::Info
            || (f.line.is_none() && f.at.is_none())
            || after_crash
        {
            names.push(Vec::new());
            continue;
        }
        let mut files = Vec::new();
        let stem = format!(
            "{:02}-{}{}{}",
            i + 1,
            f.setup.map_or_else(String::new, |s| format!("op{s}-")),
            f.kind,
            f.line.map_or(String::new(), |l| format!("-line{l}"))
        );
        let (wz, cf, sr) = match (f.setup, &op2_wp, g55_zero) {
            (Some(2), Some(wp2), g55) => {
                (g55.unwrap_or(work_zero), wp2.chuck_face, wp2.stock_radius)
            }
            _ => (work_zero, op1_wp.chuck_face, op1_wp.stock_radius),
        };
        let svg = section_svg(&report, f, wz, cf, sr);
        let p = renders.join(format!("{stem}.svg"));
        std::fs::write(&p, svg).map_err(|e| format!("{}: {e}", p.display()))?;
        files.push(format!("renders/{stem}.svg"));
        let tr = if f.setup == Some(2) {
            report.setup2_trace.as_ref()
        } else {
            report.trace.as_ref()
        };
        let shown = if f.setup == Some(2) { &twin2 } else { &twin };
        if let (Some(m), Some(tr)) = (shown, tr) {
            let upto = f.run.as_ref().map_or(0, |r| r.sample + 1);
            // one sample more: a tool change shows between two
            let upto = &tr.samples[..(upto + 1).min(tr.samples.len())];
            let at = upto.len().saturating_sub(2);
            let bodies: Vec<PosedBody<'_>> = m
                .parts
                .iter()
                .filter(|p| p.during.along(upto).get(at).copied().unwrap_or(true))
                .filter(|p| {
                    !Twin::hides_the_room(&p.name)
                        || f.run
                            .as_ref()
                            .is_some_and(|r| r.a == p.name || r.b == p.name)
                })
                .map(|p| PosedBody {
                    name: &p.name,
                    moves: p.moves,
                    mesh: &p.mesh,
                    shift: shifts_along(&p.stands, upto)
                        .get(at)
                        .copied()
                        .unwrap_or(DVec3::ZERO),
                })
                .collect();
            if let Some(png) = pose_png(&bodies, m.view, &kin, tr, f) {
                let p = renders.join(format!("{stem}-pose.png"));
                std::fs::write(&p, png).map_err(|e| format!("{}: {e}", p.display()))?;
                files.push(format!("renders/{stem}-pose.png"));
            }
        }
        names.push(files);
    }

    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    write(&a.out.join("report.json"), &json)?;
    let md = markdown(&job, &report, work_zero, g55_zero, &names, a, twin.as_ref());
    write(&a.out.join("report.md"), &md)?;
    print!("{}", summary(&report));
    if let Some(t) = &twin {
        for f in &t.known_faults {
            println!("known     model fault left out of the 3D check: {f}");
        }
        if !t.not_covered.is_empty() {
            println!("note      {}", t.not_covered);
        }
    }
    eprintln!("report: {}", a.out.join("report.md").display());
    Ok(report.verdict())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The simulator's load on the spindle motor in words. Where the cut stops the spindle its
/// number is meaningless: the chip per turn grows without end.
fn load_text(percent: f64) -> String {
    if percent > 1000.0 {
        "more than it can turn".into()
    } else {
        format!("up to {percent:.0} % of the torque it holds")
    }
}

/// The verdict and the findings above information, for the terminal.
fn summary(r: &VerifyReport) -> String {
    let mut s = String::new();
    for st in &r.stages {
        let _ = writeln!(
            s,
            "stage     {:<24} {:<22} {:>7.2} s  {}",
            st.id.label(),
            st.verdict.label(),
            st.time_s,
            st.summary
        );
    }
    if let Some(p) = r.spindle_load_peak_percent {
        let _ = writeln!(
            s,
            "load      spindle motor: {} (simulator's estimate, coarser than the check above)",
            load_text(p)
        );
    }
    for f in r
        .findings
        .iter()
        .filter(|f| f.severity != intuicam_cam::Severity::Info)
    {
        let setup = f
            .setup
            .map_or_else(String::new, |n| format!("[setup {n}] "));
        let at = match (f.line, f.t_s) {
            (Some(l), Some(t)) => format!("line {l}, t {t:.3} s: "),
            (Some(l), None) => format!("line {l}: "),
            _ => String::new(),
        };
        let _ = writeln!(s, "finding   {:?} {setup}{at}{}", f.severity, f.message);
    }
    let _ = writeln!(s, "verdict   {}", r.verdict().label().to_uppercase());
    s
}

fn markdown(
    job: &Job,
    r: &VerifyReport,
    work_zero: Zr,
    g55_zero: Option<Zr>,
    renders: &[Vec<String>],
    a: &VerifyRunArgs,
    twin: Option<&Twin>,
) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "# Verification of {}\n", job.part_name());
    let _ = writeln!(s, "**Verdict: {}**\n", r.verdict().label());
    let run = match (&a.trace, &a.trace_op2) {
        (Some(t1), Some(t2)) => format!(
            "replay of `{}` (setup 1) and `{}` (setup 2)",
            t1.display(),
            t2.display()
        ),
        (Some(t), None) => format!("replay of `{}`", t.display()),
        (None, Some(t2)) => format!("replay of `{}` (setup 2)", t2.display()),
        (None, None) if r.samples > 0 => "live LinuxCNC run".into(),
        (None, None) => "no run".into(),
    };
    match g55_zero {
        Some(g55) => {
            let _ = writeln!(
                s,
                "Machine `{}`, {run}, work offsets `G54 Z{:.4} X{:.4}` (setup 1), `G55 Z{:.4} X{:.4}` (setup 2) (X as a radius).\n",
                job.settings.machine.id, work_zero.z, work_zero.r, g55.z, g55.r
            );
        }
        None => {
            let _ = writeln!(
                s,
                "Machine `{}`, {run}, work offset `G54 Z{:.4} X{:.4}` (X as a radius).\n",
                job.settings.machine.id, work_zero.z, work_zero.r
            );
        }
    }
    s.push_str("| Stage | Result | Time | What it did |\n|---|---|---|---|\n");
    for st in &r.stages {
        let _ = writeln!(
            s,
            "| {} | {} | {:.2} s | {} |",
            st.id.label(),
            st.verdict.label(),
            st.time_s,
            st.summary
        );
    }
    if let Some(p) = r.spindle_load_peak_percent {
        let _ = writeln!(
            s,
            "\nLoad on the spindle motor: **{}** (the \
             simulator's estimate for the bar in the chuck, coarser than the check of the machine stage and not measured; drilling and \
             threading are not in it{}).",
            load_text(p),
            if r.setups == Some(2) {
                ", nor is setup 2"
            } else {
                ""
            }
        );
    }
    if let Some(t) = twin.filter(|_| {
        r.stages
            .iter()
            .any(|st| st.id == StageId::Machine && st.summary.starts_with("3D"))
    }) {
        if !t.known_faults.is_empty() {
            s.push_str(
                "\nKnown faults of the machine model, left out of the 3D check until fixed:\n\n",
            );
            for f in &t.known_faults {
                let _ = writeln!(s, "- {f}");
            }
        }
        if !t.not_covered.is_empty() {
            let _ = writeln!(s, "\n{}", t.not_covered);
        }
    }
    s.push_str("\n## Findings\n\n");
    let mut any = false;
    for (f, files) in r.findings.iter().zip(renders) {
        if f.severity == intuicam_cam::Severity::Info {
            continue;
        }
        any = true;
        let setup = f.setup.map_or_else(String::new, |n| format!("setup {n}, "));
        let _ = writeln!(
            s,
            "- **{:?}** ({setup}{}, {}): {}",
            f.severity,
            f.stage.label(),
            f.kind,
            f.message
        );
        if let (Some(l), Some(b)) = (f.line, &f.block) {
            let _ = writeln!(
                s,
                "  - line {l}: `{b}`{}",
                f.t_s.map_or(String::new(), |t| format!(" at t = {t:.3} s"))
            );
        }
        if let Some([x, z]) = f.machine_xz {
            let _ = writeln!(s, "  - machine X {x:.3} Z {z:.3}");
        }
        for file in files {
            let _ = writeln!(s, "  - render: [{file}]({file})");
        }
    }
    if !any {
        s.push_str("None.\n");
    }
    s
}
