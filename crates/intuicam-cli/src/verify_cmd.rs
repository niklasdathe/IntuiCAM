//! `intuicam verify`: plan and post a part, run it on the machine in LinuxCNC (or replay a
//! recorded run) and give one verdict (closed-loop phase C5,
//! `docs/plans/closed-loop-verification.md`; the stages in
//! [`intuicam_project::verify`]).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::TriMesh;
use intuicam_nc::{MachineBody, MachineKinematics, MachineScene, Moves};
use intuicam_project::verify::{
    twin_work_zero, verify, RunInput, Verdict, VerifyOptions, VerifyReport,
};
use intuicam_project::Job;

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
    /// The program that was run, if not the one posted now (a hand-edited program on the
    /// same plan and tools).
    #[arg(long, value_name = "FILE")]
    pub program: Option<PathBuf>,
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
    /// Directory for the report (`report.json`, `report.md`) and the renders.
    #[arg(long, value_name = "DIR", default_value = "verify")]
    pub out: PathBuf,
    /// Feed override of a live run, % (LinuxCNC caps it by the ini's `MAX_FEED_OVERRIDE`).
    #[arg(long, default_value_t = 100.0)]
    pub feed_override: f64,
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

/// The ModuLathe v2's designed contacts (C1 gate), by part name.
const MODULATHE_CONTACTS: &str =
    include_str!("../../../tests/reference/machines/modulathe_v2/contacts.json");

/// The machine twin's meshes from the sim checkout, by group (pose zero, twin frame).
pub fn twin_meshes(sim: &Path) -> Result<Vec<(String, Moves, TriMesh)>, String> {
    let mut out = Vec::new();
    for (group, moves) in [
        ("static", Moves::Fixed),
        ("tailstock", Moves::Fixed),
        ("spindle", Moves::Spindle),
        ("carriage_z", Moves::CarriageZ),
        ("cross_slide_x", Moves::CrossSlideX),
    ] {
        let dir = sim.join("vismach/models/modulathe_v2").join(group);
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "stl"))
            .collect();
        files.sort();
        for f in files {
            let bytes = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
            let mesh =
                intuicam_geom::stl::read(&bytes).map_err(|e| format!("{}: {e}", f.display()))?;
            let label = f
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            out.push((format!("{group}/{label}"), moves, mesh));
        }
    }
    Ok(out)
}

/// The pairs of the twin that overlap through a fault of the model with an open issue
/// (`known_faults` of the contact list): left out of the check like the C3 gate does, and
/// named in every report so they stay visible.
pub fn known_faults() -> Vec<String> {
    let decl: serde_json::Value = serde_json::from_str(MODULATHE_CONTACTS).unwrap_or_default();
    decl["known_faults"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            format!(
                "{} / {} (issue #{}): {}",
                c["a"].as_str().unwrap_or("?"),
                c["b"].as_str().unwrap_or("?"),
                c["issue"],
                c["why"].as_str().unwrap_or("")
            )
        })
        .collect()
}

/// The 3D scene of `meshes` with the designed contacts, flush pairs and known model
/// faults left out.
pub fn twin_scene(meshes: &[(String, Moves, TriMesh)]) -> Result<MachineScene, String> {
    let decl: serde_json::Value =
        serde_json::from_str(MODULATHE_CONTACTS).map_err(|e| e.to_string())?;
    let designed: Vec<(String, String)> = ["contacts", "flush", "known_faults"]
        .iter()
        .filter_map(|k| decl[*k].as_array())
        .flatten()
        .filter_map(|c| Some((c["a"].as_str()?.to_string(), c["b"].as_str()?.to_string())))
        .collect();
    let bodies = meshes
        .iter()
        .map(|(n, m, mesh)| MachineBody::new(n.clone(), *m, mesh))
        .collect();
    Ok(MachineScene::new(bodies, &designed))
}

/// One headless LinuxCNC run of `program` (sim repo `runner/run_sim.py --trace`), one at a
/// time on this computer: the trace CSV and LinuxCNC's errors.
fn run_live(
    lcnc: &Path,
    sim: &Path,
    machine_id: &str,
    program: &intuicam_post::Program,
    g54: Zr,
    feed_override: f64,
    out: &Path,
) -> Result<(String, Vec<String>), String> {
    let index: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(sim.join("machines.json"))
            .map_err(|e| format!("{}: {e}", sim.join("machines.json").display()))?,
    )
    .map_err(|e| e.to_string())?;
    let ini = index["machines"][machine_id]["ini"]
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
        out.join("program.ngc"),
        out.join("tool.tbl"),
        out.join("trace.csv"),
    );
    let result = (|| {
        std::fs::write(&ngc, &program.text).map_err(|e| e.to_string())?;
        std::fs::write(&tbl, program.linuxcnc_tool_table()).map_err(|e| e.to_string())?;
        let o = Command::new("python3")
            .arg(sim.join("runner/run_sim.py"))
            .args(["--linuxcnc-dir".as_ref(), lcnc.as_os_str()])
            .args(["--ini".as_ref(), ini.as_os_str()])
            .args(["--ngc".as_ref(), ngc.as_os_str()])
            .args(["--tool-table".as_ref(), tbl.as_os_str()])
            .args([
                "--g54-x",
                &format!("{:.6}", g54.r),
                "--g54-z",
                &format!("{:.6}", g54.z),
            ])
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
        Ok((text, errors))
    })();
    let _ = std::fs::remove_file(&lock);
    result
}

/// Runs `intuicam verify` on `job` (built from the `plan` options).
#[allow(clippy::too_many_lines)] // one command
pub fn run(mut job: Job, a: &VerifyRunArgs) -> Result<Verdict, String> {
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
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let is_twin = job.settings.machine.id == "modulathe-v2";

    // the program: posted now, or the one given
    let posted = job.program().map_err(|e| e.to_string())?.clone();
    let mut program = posted.clone();
    if let Some(p) = &a.program {
        program.text = read_text(p)?;
    }
    let plan = job.plan().map_err(|e| e.to_string())?.clone();
    let work_zero = match &a.g54 {
        Some(t) => {
            let (z, x) = t
                .split_once(',')
                .ok_or_else(|| format!("--g54 {t:?} is not Z,X"))?;
            Zr::new(
                z.trim().parse().map_err(|_| format!("--g54 {t:?}"))?,
                x.trim().parse().map_err(|_| format!("--g54 {t:?}"))?,
            )
        }
        None => twin_work_zero(&kin, plan.workpiece.chuck_face),
    };

    let sim = env_dir(a.lathe_sim.as_ref(), "LINUXCNC_LATHE_SIM_DIR");
    let lcnc = env_dir(a.linuxcnc.as_ref(), "LINUXCNC_DIR");
    let meshes = match (&sim, is_twin) {
        (Some(s), true) => Some(twin_meshes(s)?),
        _ => None,
    };
    let scene = meshes.as_deref().map(twin_scene).transpose()?;

    // the run
    let (trace, errors) = if let Some(t) = &a.trace {
        (Some(read_text(t)?), Vec::new())
    } else if let (Some(l), Some(s)) = (&lcnc, &sim) {
        eprintln!(
            "running {} lines on LinuxCNC ({})…",
            program.text.lines().count(),
            job.settings.machine.id
        );
        let (t, e) = run_live(
            l,
            s,
            &job.settings.machine.id,
            &program,
            work_zero,
            a.feed_override,
            &a.out,
        )?;
        (Some(t).filter(|t| !t.is_empty()), e)
    } else {
        (None, Vec::new())
    };

    let input = RunInput {
        program: &program,
        trace: trace.as_deref(),
        run_errors: &errors,
        work_zero,
        kinematics: kin,
        scene: scene.as_ref(),
    };
    let report = verify(&mut job, &input, &VerifyOptions::default(), &mut clock);

    // renders: one per finding above information that has a place. On the machine, the
    // first contact of its parts is the crash: what touches in the same 2 ms (the other
    // jaws of the same chuck) is drawn, later findings only listed.
    let crash_t = report
        .findings
        .iter()
        .filter(|f| {
            f.stage == intuicam_project::verify::StageId::Machine
                && f.severity == intuicam_cam::Severity::Critical
                && f.kind == "machine_contact"
        })
        .filter_map(|f| f.t_s)
        .fold(f64::INFINITY, f64::min);
    let mut names = Vec::new();
    for (i, f) in report.findings.iter().enumerate() {
        let after_crash = f.stage == intuicam_project::verify::StageId::Machine
            && f.t_s.is_some_and(|t| t > crash_t + 0.002);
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
            "{:02}-{}{}",
            i + 1,
            f.kind,
            f.line.map_or(String::new(), |l| format!("-line{l}"))
        );
        let svg = section_svg(
            &report,
            f,
            work_zero,
            plan.workpiece.chuck_face,
            plan.workpiece.stock_radius,
        );
        let p = renders.join(format!("{stem}.svg"));
        std::fs::write(&p, svg).map_err(|e| format!("{}: {e}", p.display()))?;
        files.push(format!("renders/{stem}.svg"));
        if let (Some(m), Some(tr)) = (&meshes, &report.trace) {
            let bodies: Vec<PosedBody<'_>> = m
                .iter()
                .map(|(n, mv, mesh)| PosedBody {
                    name: n,
                    moves: *mv,
                    mesh,
                })
                .collect();
            if let Some(png) = pose_png(&bodies, &kin, tr, f) {
                let p = renders.join(format!("{stem}-pose.png"));
                std::fs::write(&p, png).map_err(|e| format!("{}: {e}", p.display()))?;
                files.push(format!("renders/{stem}-pose.png"));
            }
        }
        names.push(files);
    }

    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    write(&a.out.join("report.json"), &json)?;
    let md = markdown(&job, &report, work_zero, &names, a);
    write(&a.out.join("report.md"), &md)?;
    print!("{}", summary(&report));
    if scene.is_some() {
        for f in known_faults() {
            println!("known     model fault left out of the 3D check: {f}");
        }
    }
    eprintln!("report: {}", a.out.join("report.md").display());
    Ok(report.verdict())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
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
    for f in r
        .findings
        .iter()
        .filter(|f| f.severity != intuicam_cam::Severity::Info)
    {
        let at = match (f.line, f.t_s) {
            (Some(l), Some(t)) => format!("line {l}, t {t:.3} s: "),
            (Some(l), None) => format!("line {l}: "),
            _ => String::new(),
        };
        let _ = writeln!(s, "finding   {:?} {}{}", f.severity, at, f.message);
    }
    let _ = writeln!(s, "verdict   {}", r.verdict().label().to_uppercase());
    s
}

fn markdown(
    job: &Job,
    r: &VerifyReport,
    work_zero: Zr,
    renders: &[Vec<String>],
    a: &VerifyRunArgs,
) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "# Verification of {}\n", job.part_name());
    let _ = writeln!(s, "**Verdict: {}**\n", r.verdict().label());
    let run = match (&a.trace, &a.linuxcnc) {
        (Some(t), _) => format!("replay of `{}`", t.display()),
        (None, _) if r.samples > 0 => "live LinuxCNC run".into(),
        _ => "no run".into(),
    };
    let _ = writeln!(
        s,
        "Machine `{}`, {run}, work offset `G54 Z{:.4} X{:.4}` (X as a radius).\n",
        job.settings.machine.id, work_zero.z, work_zero.r
    );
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
    if r.stages.iter().any(|st| {
        st.id == intuicam_project::verify::StageId::Machine && st.summary.starts_with("3D")
    }) {
        let faults = known_faults();
        if !faults.is_empty() {
            s.push_str(
                "\nKnown faults of the machine model, left out of the 3D check until fixed:\n\n",
            );
            for f in faults {
                let _ = writeln!(s, "- {f}");
            }
        }
    }
    s.push_str("\n## Findings\n\n");
    let mut any = false;
    for (f, files) in r.findings.iter().zip(renders) {
        if f.severity == intuicam_cam::Severity::Info {
            continue;
        }
        any = true;
        let _ = writeln!(
            s,
            "- **{:?}** ({}, {}): {}",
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
