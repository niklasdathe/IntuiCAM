//! Live differential verification against LinuxCNC (`bin/inivar` and headless `uspace`
//! controller simulation via the standalone `niklasdathe/linuxcnc-lathe-sim` repo).
//!
//! References:
//! * LinuxCNC Configuration documentation (`inivar`, `[TRAJ]`, `[AXIS_X]`/`[AXIS_Z]`,
//!   `[JOINT_n]`, `[EMCIO] TOOL_CHANGE_POSITION`, `[SPINDLE_0]`).
//! * LinuxCNC's own `configs/sim/axis/lathe.ini` and live `uspace` `milltask` + `motmod`.
//! * ISO 31-1 / NIST SP 811 (`1 inch = 25.4 mm` exact).
//! * Closed forms for arc cardinal bounding boxes and feasible `G54` work-zero windows.
//!
//! Set `LINUXCNC_DIR` to a built LinuxCNC checkout and `LINUXCNC_LATHE_SIM_DIR` to a
//! checkout of `linuxcnc-lathe-sim` (CI pins its commit; see `docs/references.md`) to
//! run the profile drift, live controller and `inivar` checks; without them, each
//! test reports that it was skipped.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::samples::{collar_shaft_mesh, threaded_sleeve_mesh};
use intuicam_cam::{
    plan, plan_setup, OperationKind, Plan, PlanRequest, SetupPlanOptions, ThreadRequest,
};
use intuicam_geom::{mesh::revolve, Frame, Zr};
use intuicam_nc::{
    check_limits, estimate_cycle_time, read, simulate_probe, Dialect, MachineSetup, ProbeError,
    ProbeKind, ProbeState, ProbeSurface, ProbeWorld, ToolOffset, WorkpieceOdProbe, WorkpieceZProbe,
};
use intuicam_post::{post, Dialect as PostDialect, PostOptions};
use intuicam_tooling::{
    builtin_material, generate_sim_ini, LinuxCncIni, MachineDynamics, MachineProfile, MetricThread,
    Quality, SimIniOptions, TailstockUse, ToolLibrary, ToolStationMap,
};
use serde::Deserialize;

static SIM_LOCK: Mutex<()> = Mutex::new(());

fn linuxcnc_dir() -> Option<PathBuf> {
    let p = std::env::var_os("LINUXCNC_DIR")?;
    let path = PathBuf::from(p);
    if path.join("bin/inivar").exists() && path.join("scripts/linuxcnc").exists() {
        Some(path)
    } else {
        panic!("LINUXCNC_DIR={path:?} does not contain a built LinuxCNC tree");
    }
}

/// Checkout of `niklasdathe/linuxcnc-lathe-sim`, which owns the virtual machines and
/// the `runner/run_sim.py` / `runner/read_ini.py` harness.
fn sim_repo_dir() -> Option<PathBuf> {
    let p = std::env::var_os("LINUXCNC_LATHE_SIM_DIR")?;
    let path = PathBuf::from(p);
    if path.join("machines.json").exists() && path.join("runner/run_sim.py").exists() {
        Some(path)
    } else {
        panic!("LINUXCNC_LATHE_SIM_DIR={path:?} is not a linuxcnc-lathe-sim checkout");
    }
}

/// Both external trees needed by the live tests, or `None` to skip.
fn live_env() -> Option<(PathBuf, PathBuf)> {
    Some((linuxcnc_dir()?, sim_repo_dir()?))
}

/// Headless INI of an IntuiCAM machine profile id, from the sim repo's `machines.json`.
fn sim_ini_path(sim: &Path, machine_id: &str) -> PathBuf {
    let index: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sim.join("machines.json")).unwrap())
            .expect("parse machines.json");
    let rel = index["machines"][machine_id]["ini"]
        .as_str()
        .unwrap_or_else(|| panic!("machines.json has no headless ini for {machine_id}"));
    sim.join(rel)
}

/// Parses an INI, expanding `#INCLUDE` relative to the including file's directory.
fn parse_ini_file(path: &Path) -> LinuxCncIni {
    let base = path.parent().unwrap().to_path_buf();
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("missing {}: {e}", path.display()));
    LinuxCncIni::parse_with_includes(&text, |inc| {
        std::fs::read_to_string(base.join(inc)).map_err(|e| e.to_string())
    })
    .unwrap_or_else(|e| panic!("{}: {e:?}", path.display()))
}

#[derive(Debug, Deserialize)]
struct IniJson {
    linear_unit_mm: f64,
    is_lathe: bool,
    machine_name: Option<String>,
    tool_table: Option<String>,
    x_min_mm: Option<f64>,
    x_max_mm: Option<f64>,
    z_min_mm: Option<f64>,
    z_max_mm: Option<f64>,
    traj_max_vel_mm_min: Option<f64>,
    #[serde(default)]
    x_max_accel_mm_s2: Option<f64>,
    #[serde(default)]
    z_max_accel_mm_s2: Option<f64>,
    #[serde(default)]
    traj_max_accel_mm_s2: Option<f64>,
    max_rpm: Option<f64>,
    tool_change_position_zr_mm: Option<[f64; 2]>,
}

#[derive(Debug, Deserialize)]
struct SimResult {
    ok: bool,
    timed_out: bool,
    soft_limit_error: bool,
    errors: Vec<String>,
    #[serde(default)]
    messages: Vec<String>,
    m00_pauses: usize,
    tools_seen: Vec<u32>,
    g54_offset_mm: Option<[f64; 2]>,
    observed_x_min_mm: Option<f64>,
    observed_x_max_mm: Option<f64>,
    observed_z_min_mm: Option<f64>,
    observed_z_max_mm: Option<f64>,
    #[serde(default)]
    motion_elapsed_s: Option<f64>,
    #[serde(default)]
    #[allow(dead_code)]
    program_elapsed_s: Option<f64>,
    #[serde(default)]
    peak_vel_mm_s: Option<f64>,
    #[serde(default)]
    probe_tripped: bool,
    #[serde(default)]
    probed_position_mm: Option<[f64; 2]>,
    #[serde(default)]
    trace_rows: Option<usize>,
    #[serde(default)]
    trace_dropped: Option<usize>,
    #[serde(default)]
    trace_overruns: Option<usize>,
    #[serde(default)]
    servo_period_s: Option<f64>,
    /// Least room between turret and tailstock, on a machine that has one.
    #[serde(default)]
    tailstock_room_mm: Option<f64>,
}

fn read_ini_with_inivar(lcnc: &Path, sim: &Path, ini_path: &Path) -> IniJson {
    let script = sim.join("runner/read_ini.py");
    let out = Command::new("python3")
        .arg(&script)
        .arg("--linuxcnc-dir")
        .arg(lcnc)
        .arg("--ini")
        .arg(ini_path)
        .output()
        .expect("run linuxcnc-lathe-sim runner/read_ini.py");
    assert!(
        out.status.success(),
        "read_ini.py failed on {}:\n{}",
        ini_path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse read_ini.py json")
}

fn run_virtual_sim(
    lcnc: &Path,
    ini_path: &Path,
    ngc_text: &str,
    tool_table: Option<&str>,
    g54: Zr,
    feed_override: f64,
) -> SimResult {
    run_virtual_sim_with_args(
        lcnc,
        ini_path,
        ngc_text,
        tool_table,
        g54,
        feed_override,
        &[],
    )
}

fn run_virtual_sim_with_args(
    lcnc: &Path,
    ini_path: &Path,
    ngc_text: &str,
    tool_table: Option<&str>,
    g54: Zr,
    feed_override: f64,
    extra_args: &[&str],
) -> SimResult {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("intuicam-lcnc-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ngc_path = dir.join("prog.ngc");
    std::fs::write(&ngc_path, ngc_text).unwrap();
    let tbl_path = tool_table.map(|txt| {
        let p = dir.join("tool.tbl");
        std::fs::write(&p, txt).unwrap();
        p
    });

    let script = sim_repo_dir()
        .expect("LINUXCNC_LATHE_SIM_DIR")
        .join("runner/run_sim.py");
    let mut cmd = Command::new("python3");
    cmd.arg(&script)
        .arg("--linuxcnc-dir")
        .arg(lcnc)
        .arg("--ini")
        .arg(ini_path)
        .arg("--ngc")
        .arg(&ngc_path)
        .arg("--g54-x")
        .arg(format!("{:.6}", g54.r))
        .arg("--g54-z")
        .arg(format!("{:.6}", g54.z))
        .arg("--feed-override")
        .arg(format!("{feed_override:.2}"))
        .arg("--timeout")
        .arg("120");
    if let Some(ref tbl) = tbl_path {
        cmd.arg("--tool-table").arg(tbl);
    }
    // a program that ends for the lid is started again; hand-written ones may not read
    let starts = read(ngc_text, Dialect::LinuxCnc).map_or(1, |p| p.starts());
    cmd.args(["--starts", &starts.to_string()]);
    for a in extra_args {
        cmd.arg(a);
    }
    let out = cmd
        .output()
        .expect("run linuxcnc-lathe-sim runner/run_sim.py");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "run_sim.py failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "bad run_sim.py JSON ({e}):\n{}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn pin_mesh() -> intuicam_geom::mesh::TriMesh {
    let section: Vec<Zr> = [
        (-25.0, 0.0),
        (-25.0, 5.5),
        (-24.5, 6.0),
        (-8.0, 6.0),
        (-8.0, 4.0),
        (-0.5, 4.0),
        (0.0, 3.5),
        (0.0, 0.0),
    ]
    .iter()
    .map(|&(z, r)| Zr::new(z, r))
    .collect();
    revolve(&section, 128, &Frame::default())
}

fn plan_part(
    mesh: &intuicam_geom::mesh::TriMesh,
    machine: &MachineProfile,
    material_id: &str,
    threads: &[&str],
) -> Plan {
    plan_part_with(
        mesh,
        machine,
        material_id,
        threads,
        &ToolLibrary::default_lathe(),
    )
}

fn plan_part_with(
    mesh: &intuicam_geom::mesh::TriMesh,
    machine: &MachineProfile,
    material_id: &str,
    threads: &[&str],
    tools: &ToolLibrary,
) -> Plan {
    let a = analyze(mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let thread_reqs: Vec<ThreadRequest> = threads
        .iter()
        .map(|s| ThreadRequest {
            thread: MetricThread::parse(s, false).unwrap(),
            length: None,
        })
        .collect();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material(material_id).unwrap(),
        machine,
        tools,
        quality: Quality::default(),
        threads: &thread_reqs,
        fits: &[],
    })
    .expect("plan")
}

// Reference: LinuxCNC's own `bin/inivar` on upstream `configs/sim/axis/lathe.ini` and
// the four virtual example-lathe INI files of `linuxcnc-lathe-sim` (`#INCLUDE`
// composed), plus a drift check of each one's machine values against
// `generate_sim_ini` for the matching built-in `MachineProfile`.
#[test]
fn inivar_agrees_with_rust_ini_reader() {
    let Some(sim) = sim_repo_dir() else {
        eprintln!("skipped sim-repo drift and inivar checks: set LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    for m in MachineProfile::builtin() {
        let ini_path = sim_ini_path(&sim, &m.id);
        let disk = parse_ini_file(&ini_path)
            .to_machine_profile(&m.id, None)
            .unwrap();
        let generated = LinuxCncIni::parse(&generate_sim_ini(&m, &SimIniOptions::default()))
            .unwrap()
            .to_machine_profile(&m.id, None)
            .unwrap();
        let (dt, gt) = (disk.travel.unwrap(), generated.travel.unwrap());
        for (what, a, b) in [
            ("X min", dt.x_limits.unwrap().min, gt.x_limits.unwrap().min),
            ("X max", dt.x_limits.unwrap().max, gt.x_limits.unwrap().max),
            ("Z min", dt.z_limits.unwrap().min, gt.z_limits.unwrap().min),
            ("Z max", dt.z_limits.unwrap().max, gt.z_limits.unwrap().max),
            ("rapid rate", disk.rapid_rate, generated.rapid_rate),
            (
                "max rpm",
                disk.effective_max_rpm(),
                generated.effective_max_rpm(),
            ),
        ] {
            assert!(
                (a - b).abs() < 1e-3,
                "{}: {what} {a} drifted from generate_sim_ini {b}",
                ini_path.display()
            );
        }
        assert_eq!(
            disk.dynamics
                .map(|d| (d.x_max_accel_mm_s2, d.z_max_accel_mm_s2)),
            generated
                .dynamics
                .map(|d| (d.x_max_accel_mm_s2, d.z_max_accel_mm_s2)),
            "{}: axis accelerations drifted from generate_sim_ini",
            ini_path.display()
        );
    }

    let Some(lcnc) = linuxcnc_dir() else {
        eprintln!("skipped live inivar check: set LINUXCNC_DIR");
        return;
    };

    let mut ini_paths: Vec<PathBuf> = MachineProfile::builtin()
        .into_iter()
        .map(|m| sim_ini_path(&sim, &m.id))
        .collect();
    ini_paths.push(lcnc.join("configs/sim/axis/lathe.ini"));

    for path in ini_paths {
        let parsed = parse_ini_file(&path);
        let profile = parsed.to_machine_profile("test", None).unwrap();
        let ref_json = read_ini_with_inivar(&lcnc, &sim, &path);

        assert!(
            (parsed.linear_unit_mm().unwrap() - ref_json.linear_unit_mm).abs() < 1e-9,
            "{}",
            path.display()
        );
        assert_eq!(parsed.is_lathe(), ref_json.is_lathe, "{}", path.display());
        assert_eq!(
            parsed.machine_name().map(str::to_string),
            ref_json.machine_name,
            "{}",
            path.display()
        );
        assert_eq!(
            parsed.tool_table_path().map(str::to_string),
            ref_json.tool_table,
            "{}",
            path.display()
        );

        let travel = profile.travel.unwrap();
        let xl = travel.x_limits.unwrap();
        let zl = travel.z_limits.unwrap();
        assert!(
            (xl.min - ref_json.x_min_mm.unwrap()).abs() < 1e-5,
            "{}",
            path.display()
        );
        assert!(
            (xl.max - ref_json.x_max_mm.unwrap()).abs() < 1e-5,
            "{}",
            path.display()
        );
        assert!(
            (zl.min - ref_json.z_min_mm.unwrap()).abs() < 1e-5,
            "{}",
            path.display()
        );
        assert!(
            (zl.max - ref_json.z_max_mm.unwrap()).abs() < 1e-5,
            "{}",
            path.display()
        );

        if let Some(traj_v) = ref_json.traj_max_vel_mm_min {
            assert!(
                (profile.rapid_rate - traj_v).abs() < 1e-2,
                "{}",
                path.display()
            );
        }
        if let Some(rpm) = ref_json.max_rpm {
            assert!(
                (profile.effective_max_rpm() - rpm).abs() < 1e-2,
                "{}",
                path.display()
            );
        }
        let got_tc = parsed.tool_change_position_mm().unwrap();
        match (got_tc, ref_json.tool_change_position_zr_mm) {
            (Some(p), Some([zr_z, zr_r])) => {
                assert!((p.z - zr_z).abs() < 1e-5 && (p.r - zr_r).abs() < 1e-5);
            }
            (None, None) => {}
            other => panic!(
                "{}: tool_change_position mismatch {other:?}",
                path.display()
            ),
        }
        if let (Some(dyn_lim), Some(ax), Some(az)) = (
            profile.dynamics,
            ref_json.x_max_accel_mm_s2,
            ref_json.z_max_accel_mm_s2,
        ) {
            assert!(
                (dyn_lim.x_max_accel_mm_s2 - ax).abs() < 1e-4,
                "{}: x_max_accel",
                path.display()
            );
            assert!(
                (dyn_lim.z_max_accel_mm_s2 - az).abs() < 1e-4,
                "{}: z_max_accel",
                path.display()
            );
            assert_eq!(
                dyn_lim.traj_max_accel_mm_s2.is_some(),
                ref_json.traj_max_accel_mm_s2.is_some(),
                "{}: traj_max_accel presence",
                path.display()
            );
            if let (Some(a), Some(b)) =
                (dyn_lim.traj_max_accel_mm_s2, ref_json.traj_max_accel_mm_s2)
            {
                assert!((a - b).abs() < 1e-4, "{}", path.display());
            }
        }
    }
}

// Reference: live LinuxCNC (`uspace` controller) running posted programs for every
// built-in IntuiCAM lathe configuration.
#[test]
fn example_lathes_run_clean_in_virtual_linuxcnc() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let run_case = |machine_id: &str,
                    base_machine: MachineProfile,
                    mesh: &intuicam_geom::mesh::TriMesh,
                    material_id: &str,
                    threads: &[&str],
                    linuxcnc_g76: bool,
                    expected_m00: Option<usize>| {
        let ini_path = sim_ini_path(&sim, machine_id);
        let ini = parse_ini_file(&ini_path);
        let ini_profile = ini.to_machine_profile(machine_id, None).unwrap();

        // Keep the built-in chuck/tool-changer definition while inheriting exact INI travel limits.
        let mut machine = base_machine;
        machine.travel = ini_profile.travel;

        let p = plan_part(mesh, &machine, material_id, threads);
        assert!(
            p.warnings.iter().all(|f| !f.is_critical()),
            "{machine_id}: {:?}",
            p.warnings
        );
        if !threads.is_empty() {
            assert!(
                p.operations
                    .iter()
                    .any(|o| o.kind == OperationKind::Threading),
                "{machine_id}: expected Threading op for {threads:?}"
            );
        }
        let opts = PostOptions {
            linuxcnc_g76,
            ..PostOptions::default()
        };
        let prog = post(&p, &machine, PostDialect::LinuxCnc, &opts);
        let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
        let lim = check_limits(&nc, &machine, None);
        assert!(lim.findings.is_empty(), "{machine_id}: {:?}", lim.findings);

        let fx = lim.feasible_x_zero.expect("feasible X window");
        let fz = lim.feasible_z_zero.expect("feasible Z window");
        let g54 = Zr::new(0.5 * (fz.min + fz.max), 0.5 * (fx.min + fx.max));

        let setup_check = check_limits(
            &nc,
            &machine,
            Some(&MachineSetup {
                work_zero: g54,
                tool_offsets: Vec::new(),
            }),
        );
        assert!(
            setup_check.findings.is_empty(),
            "{machine_id}: {:?}",
            setup_check.findings
        );

        let tbl = prog.linuxcnc_tool_table();
        let sim = run_virtual_sim(&lcnc, &ini_path, &prog.text, Some(&tbl), g54, 50.0);
        assert!(
            sim.ok && !sim.soft_limit_error && !sim.timed_out && sim.errors.is_empty(),
            "{machine_id} (g76={linuxcnc_g76}) failed in live LinuxCNC: {sim:?}"
        );
        assert!(
            !sim.tools_seen.is_empty(),
            "{machine_id}: no tools loaded in live sim: {sim:?}"
        );
        let [got_g54_x, got_g54_z] = sim.g54_offset_mm.expect("g54_offset_mm");
        assert!(
            (got_g54_x - g54.r).abs() < 1e-3 && (got_g54_z - g54.z).abs() < 1e-3,
            "{machine_id}: G54 mismatch got [{got_g54_x}, {got_g54_z}] vs {g54:?}"
        );
        let travel = machine.travel.unwrap();
        let xl = travel.x_limits.unwrap();
        let zl = travel.z_limits.unwrap();
        assert!(
            sim.observed_x_min_mm.unwrap() >= xl.min - 1e-3
                && sim.observed_x_max_mm.unwrap() <= xl.max + 1e-3
                && sim.observed_z_min_mm.unwrap() >= zl.min - 1e-3
                && sim.observed_z_max_mm.unwrap() <= zl.max + 1e-3,
            "{machine_id}: observed position exceeded soft limits: {sim:?} vs {travel:?}"
        );
        if let Some(want_pauses) = expected_m00 {
            assert_eq!(
                sim.m00_pauses, want_pauses,
                "{machine_id}: expected {want_pauses} manual M00 tool-change pauses, got {sim:?}"
            );
        } else {
            assert_eq!(sim.m00_pauses, 0, "{machine_id}: unexpected pause {sim:?}");
        }
    };

    // 1. bench-linuxcnc: external G33 & G76 on pin, plus internal boring/grooving/G76 on sleeve
    let pin = pin_mesh();
    run_case(
        "bench-linuxcnc",
        MachineProfile::bench_linuxcnc(),
        &pin,
        "en-aw-6082",
        &["M8x1.25"],
        false,
        None,
    );
    run_case(
        "bench-linuxcnc",
        MachineProfile::bench_linuxcnc(),
        &pin,
        "en-aw-6082",
        &["M8x1.25"],
        true,
        None,
    );
    run_case(
        "bench-linuxcnc",
        MachineProfile::bench_linuxcnc(),
        &threaded_sleeve_mesh(),
        "en-aw-6082",
        &["M24x1.5-6H"],
        true,
        None,
    );

    // 2. modulathe-v2: single-tool manual toolpost pauses at every tool change
    let modulathe = MachineProfile::modulathe_v2();
    let mod_plan = plan_part(&pin, &modulathe, "en-aw-6082", &[]);
    let mut tool_changes = 0usize;
    let mut prev = None;
    for op in &mod_plan.operations {
        if prev != Some(op.tool_number) {
            tool_changes += 1;
        }
        prev = Some(op.tool_number);
    }
    run_case(
        "modulathe-v2",
        modulathe,
        &pin,
        "en-aw-6082",
        &[],
        false,
        Some(tool_changes),
    );

    // 3. haas-desktop-lathe: Ø12x25 pin within 68.58 x 69.85 mm slide travel
    run_case(
        "haas-desktop-lathe",
        MachineProfile::haas_desktop_lathe(),
        &pin,
        "en-aw-6082",
        &[],
        false,
        None,
    );

    // 4. generic-fanuc: full 9-operation steel collar shaft (drill, bore, groove, G33, part)
    run_case(
        "generic-fanuc",
        MachineProfile::generic_fanuc(),
        &collar_shaft_mesh(),
        "c45",
        &["M20x1.5"],
        false,
        None,
    );
}

// A nut with an M12 thread, made with the Intui tool set on the Intui lathe: every tool
// change must happen where the simulated turret lets its disc turn (#501).
// Reference: linuxcnc-lathe-sim `hal/intui_turret.py`, IntuiLATHE's turret sequence, which
// refuses an M6 below machine X 52 (`[TURRET]SAFE_X`), run by live LinuxCNC. The same
// program without its moves to machine X must be refused. The time of each change is
// compared with `MachineProfile::tool_change_s` (IntuiLATHE `turret/calc.py`).
#[test]
fn intui_lathe_changes_tools_where_its_turret_may_turn() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let machine = MachineProfile::intui_lathe();
    let ini_path = sim_ini_path(&sim, &machine.id);
    let tools = ToolLibrary::intui_standard();
    let d1 = 12.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.75; // ISO 68-1
    let section =
        [(0.0, d1), (0.0, 24.0), (-16.0, 24.0), (-16.0, d1)].map(|(z, d)| Zr::new(z, d / 2.0));
    let nut = revolve(&section, 160, &Frame::default());
    let a = analyze(&nut, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        threads: &[ThreadRequest {
            thread: MetricThread::parse("M12-6H", true).unwrap(),
            length: None,
        }],
        fits: &[],
    })
    .expect("plan");
    assert!(
        p.warnings.iter().all(|f| !f.is_critical()),
        "{:?}",
        p.warnings
    );
    let stations = ToolStationMap::of_library(&tools, &machine);
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    // tools in the axial bores (even stations) sit nearer to the disc's axis than the
    // outside tools' tips, which machine X counts from
    let g = machine.turret_geometry.unwrap();
    let offset = format!(" X{} ", g.bore_radius - g.tip_radius);
    let table: String = prog
        .linuxcnc_tool_table_at(&stations)
        .lines()
        .map(|l| {
            let axial = [2, 4, 6, 8].iter().any(|p| l.contains(&format!(" P{p} ")));
            let l = if axial {
                l.replacen(" X0 ", &offset, 1)
            } else {
                l.to_string()
            };
            l + "\n"
        })
        .collect();
    let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
    let lim = check_limits(&nc, &machine, None);
    assert!(lim.findings.is_empty(), "{:?}", lim.findings);
    let fz = lim.feasible_z_zero.unwrap();
    let g54 = Zr::new(0.5 * (fz.min + fz.max), 0.0);

    let trace_path =
        std::env::temp_dir().join(format!("intuicam-turret-{}.csv", std::process::id()));
    let trace_arg = trace_path.to_string_lossy().to_string();
    let run = |text: &str, args: &[&str]| {
        run_virtual_sim_with_args(&lcnc, &ini_path, text, Some(&table), g54, 50.0, args)
    };
    let res = run(&prog.text, &["--trace", &trace_arg]);
    assert!(
        res.ok && !res.soft_limit_error && !res.timed_out && res.errors.is_empty(),
        "{res:?}"
    );
    let csv = std::fs::read_to_string(&trace_path).expect("trace CSV");
    let _ = std::fs::remove_file(&trace_path);
    if let Ok(keep) = std::env::var("INTUICAM_KEEP_TURRET_TRACE") {
        std::fs::write(&keep, &csv).unwrap();
        std::fs::write(format!("{keep}.ngc"), &prog.text).unwrap();
    }
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let (cx, ct) = (col("x_mm"), col("tool"));
    let rows: Vec<(f64, u32)> = lines
        .map(|l| {
            let v: Vec<&str> = l.split(',').collect();
            (v[cx].parse().unwrap(), v[ct].parse().unwrap())
        })
        .collect();
    let dt = res.servo_period_s.expect("servo period");
    let x = machine.tool_change_position.unwrap().r;
    let there = |k: usize| (rows[k].0 - x).abs() < 1e-3;
    let mut changes = 0;
    for k in 1..rows.len() {
        let (from, to) = (rows[k - 1].1, rows[k].1);
        if from == to || to == 0 {
            continue;
        }
        changes += 1;
        assert!(there(k), "T{from} to T{to} at machine X {}", rows[k].0);
        if from == 0 {
            continue; // the first tool: the turret may already stand at its station
        }
        // the slide stands still at X 60 from the end of the way out to the way back,
        // with the new tool's way in Z in it (6 m/min) and the spindle's stop
        let first = (0..k).rev().take_while(|&i| there(i)).last().unwrap_or(k);
        let last = (k..rows.len()).take_while(|&i| there(i)).last().unwrap();
        #[allow(clippy::cast_precision_loss)]
        let stood = (last - first) as f64 * dt;
        let want = machine.tool_change_s(stations.pocket_of(from), stations.pocket_of(to));
        eprintln!("T{from} to T{to}: {stood:.2} s at X {x}, change {want:.2} s");
        assert!(
            (want - 0.2..want + 2.0).contains(&stood),
            "T{from} to T{to}: {stood:.2} s at the change position, the change takes {want:.2} s"
        );
    }
    assert!(changes >= 4, "{changes} tool changes in {res:?}");
    // the drill reached the spindle axis: its bore is 32 mm nearer to the disc's axis
    let deepest = res.observed_x_min_mm.unwrap();
    assert!(
        (deepest - (g.bore_radius - g.tip_radius)).abs() < 0.01,
        "{deepest}"
    );

    let near: String = prog
        .text
        .lines()
        .filter(|l| !l.contains("G53"))
        .map(|l| format!("{l}\n"))
        .collect();
    let refused = run(&near, &[]);
    assert!(
        !refused.ok || !refused.errors.is_empty(),
        "the turret turned beside the part: {refused:?}"
    );
}

// A shaft held in the Intui lathe's tailstock (IntuiLATHE #123). The simulator puts the
// tailstock where the program's messages say at each end, as the operator does with the lid
// open (#722), starts it again, and switches off when the turret
// or its slide meets it.
// Reference: live LinuxCNC and the simulator's own model of the tailstock
// (`hal/tailstock.py`), whose sizes are tested against the lathe's solids there.
#[test]
fn intui_lathe_turns_a_shaft_in_its_tailstock() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let machine = MachineProfile::intui_lathe();
    let ini_path = sim_ini_path(&sim, &machine.id);
    let tools = ToolLibrary::intui_standard();
    let section =
        [(0.0, 0.0), (0.0, 10.0), (-120.0, 10.0), (-120.0, 0.0)].map(|(z, r)| Zr::new(z, r));
    let mesh = revolve(&section, 160, &Frame::default());
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let p = plan_setup(
        &PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &tools,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        },
        &SetupPlanOptions {
            tailstock: TailstockUse::Auto,
            ..SetupPlanOptions::default()
        },
    )
    .expect("plan");
    let place = p.tailstock.expect("the lathe's tailstock is known");
    assert!(place.supports, "{:?}", p.warnings);

    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    // the centre drill's tip stands in front of the turret's tool plane, and its bore is
    // nearer to the disc's axis than the outside tools' tips
    let g = machine.turret_geometry.unwrap();
    let drill = tools.tools.iter().find(|t| t.number == 5).unwrap();
    let parts = drill.holder_parts();
    let end = parts.iter().flatten().map(|p| p.z).fold(0.0, f64::max);
    let offset = format!(" X{} Z{:.3} ", g.bore_radius - g.tip_radius, end - g.face_z);
    let table: String = prog
        .linuxcnc_tool_table_at(&ToolStationMap::of_library(&tools, &machine))
        .lines()
        .map(|l| {
            if l.starts_with("T5 ") {
                l.replacen(" X0 Z0 ", &offset, 1) + "\n"
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    assert!(table.contains(&offset), "{table}");
    // the jaws stand at machine Z -100
    let g54 = Zr::new(-100.0 - p.workpiece.chuck_face, 0.0);
    let run = |text: &str, name: &str| {
        let trace = std::env::temp_dir().join(format!("{name}-{}.csv", std::process::id()));
        let arg = trace.to_string_lossy().to_string();
        let args = ["--trace", &arg];
        let res =
            run_virtual_sim_with_args(&lcnc, &ini_path, text, Some(&table), g54, 100.0, &args);
        if let Ok(keep) = std::env::var("INTUICAM_KEEP_TAILSTOCK_TRACE") {
            std::fs::copy(&trace, format!("{keep}-{name}.csv")).unwrap();
            std::fs::write(format!("{keep}-{name}.ngc"), text).unwrap();
        }
        let _ = std::fs::remove_file(&trace);
        res
    };
    let res = run(&prog.text, "as-planned");
    assert!(
        res.ok && !res.soft_limit_error && !res.timed_out && res.errors.is_empty(),
        "{res:?}"
    );
    assert_eq!(res.m00_pauses, 1, "the check before the first move");
    let starts = read(&prog.text, Dialect::LinuxCnc).unwrap().starts();
    assert_eq!(starts, 3, "to begin, centre in, centre out");
    let room = res
        .tailstock_room_mm
        .expect("a simulator that knows the tailstock");
    assert!(room > 0.0, "{room}");

    // 15 mm too near, its head stands where the disc turns the front of the shaft
    let told = format!("SLIDE THE TAILSTOCK TO {:.0}.", place.reading);
    assert!(prog.text.contains(&told), "{told}");
    let near = format!("SLIDE THE TAILSTOCK TO {:.0}.", place.reading - 15.0);
    let res = run(&prog.text.replace(&told, &near), "too-near");
    assert!(
        !res.ok && res.errors.iter().any(|e| e.contains("into the tailstock")),
        "{res:?}"
    );
}

// A stepped bore drilled with two drills that share station 6 of the Intui turret (#506):
// the program ends for the change by hand, because the lid has to be opened (#722), and the
// tool table names one pocket for both.
// Reference: live LinuxCNC (`M2` ends the program, the runner starts it again from its first
// line, and only the step the program wrote down leads it past the drilling; `T n M6` turns the simulated turret to the tool's pocket), and the closed
// form of the drill point (DIN 1897, 118°): the tip lies (D/2)/tan 59° below full diameter.
#[test]
fn intui_lathe_ends_for_drills_that_share_a_station() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let machine = MachineProfile::intui_lathe();
    let ini_path = sim_ini_path(&sim, &machine.id);
    let tools = ToolLibrary::intui_standard();
    let section = [
        (0.0, 5.1),
        (0.0, 11.0),
        (-24.0, 11.0),
        (-24.0, 2.5),
        (-14.0, 2.5),
        (-14.0, 5.1),
    ]
    .map(|(z, r)| Zr::new(z, r));
    let sleeve = revolve(&section, 160, &Frame::default());
    let p = plan_part_with(&sleeve, &machine, "c45", &[], &tools);
    assert!(
        p.warnings.iter().all(|f| !f.is_critical()),
        "{:?}",
        p.warnings
    );
    let changes = p.hand_changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let (first, second) = (changes[0].out, changes[0].into);
    let stations = ToolStationMap::of_library(&tools, &machine);
    assert_eq!(stations.pocket_of(first), stations.pocket_of(second));

    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    // station 6 is an axial bore, nearer to the disc's axis than the outside tools' tips
    let g = machine.turret_geometry.unwrap();
    let offset = format!(" X{} ", g.bore_radius - g.tip_radius);
    let table: String = prog
        .linuxcnc_tool_table_at(&stations)
        .lines()
        .map(|l| {
            let axial = [2, 4, 6, 8].iter().any(|p| l.contains(&format!(" P{p} ")));
            if axial {
                l.replacen(" X0 ", &offset, 1) + "\n"
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
    let lim = check_limits(&nc, &machine, None);
    assert!(lim.findings.is_empty(), "{:?}", lim.findings);
    let fz = lim.feasible_z_zero.unwrap();
    let g54 = Zr::new(0.5 * (fz.min + fz.max), 0.0);
    let trace_path =
        std::env::temp_dir().join(format!("intuicam-shared-{}.csv", std::process::id()));
    let trace_arg = trace_path.to_string_lossy().to_string();
    let res = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        &prog.text,
        Some(&table),
        g54,
        50.0,
        &["--trace", &trace_arg],
    );
    assert!(
        res.ok && !res.soft_limit_error && !res.timed_out && res.errors.is_empty(),
        "{res:?}"
    );
    assert_eq!(res.m00_pauses, 1, "the check before the first move");
    assert_eq!(nc.starts(), 2, "to begin, and after the change");
    let csv = std::fs::read_to_string(&trace_path).expect("trace CSV");
    let _ = std::fs::remove_file(&trace_path);
    if let Ok(keep) = std::env::var("INTUICAM_KEEP_SHARED_TRACE") {
        std::fs::write(&keep, &csv).unwrap();
        std::fs::write(format!("{keep}.ngc"), &prog.text).unwrap();
    }
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let (cz, ct) = (col("z_mm"), col("tool"));
    let mut deepest = std::collections::BTreeMap::new();
    for l in lines {
        let v: Vec<&str> = l.split(',').collect();
        let (z, t): (f64, u32) = (v[cz].parse().unwrap(), v[ct].parse().unwrap());
        let d = deepest.entry(t).or_insert(f64::INFINITY);
        *d = d.min(z - g54.z);
    }
    for t in [first, second] {
        let want = p
            .operations
            .iter()
            .filter(|o| o.tool_number == t)
            .flat_map(|o| o.path.moves.iter().map(|m| m.to.z))
            .fold(f64::INFINITY, f64::min);
        assert!(
            (deepest[&t] - want).abs() < 0.01,
            "T{t}: {} {want}",
            deepest[&t]
        );
    }
    // Ø5 full through the 24 mm part
    assert!(deepest[&second] < -24.0 - 2.5 / 59f64.to_radians().tan());
}

// Stepped drilling of the M24 sleeve with the Paulimot set's MK2 drills (Ø18 to the
// shoulder, then Ø16 through), run by live LinuxCNC on the bench lathe.
// Reference 1, closed form for the 118° drill point (DIN 1897 point angle σ): the tip lies
// h = (D/2)/tan(σ/2) below the last point at full diameter. Ø18 stops at full diameter
// z = −18.399 (above the Ø16 shoulder at z = −19 of `threaded_sleeve_section`), tip
// −18.399 − 9/tan 59° = −23.807; Ø16 goes through the 30 mm part with 1 mm breakthrough,
// tip −31 − 8/tan 59° = −35.807 (the same numbers as `stepped_drilling_reads_back` in
// readback.rs, there against `rs274`).
// Reference 2, LinuxCNC's executed trajectory: with each tool's Z offset 0 in the tool
// table, the deepest Z a drill reaches in the servo-rate trace is G54 Z plus its tip.
#[test]
fn stepped_drilled_sleeve_runs_in_virtual_linuxcnc() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let machine_id = "bench-linuxcnc";
    let ini_path = sim_ini_path(&sim, machine_id);
    let mut machine = MachineProfile::bench_linuxcnc();
    machine.travel = parse_ini_file(&ini_path)
        .to_machine_profile(machine_id, None)
        .unwrap()
        .travel;
    let p = plan_part_with(
        &threaded_sleeve_mesh(),
        &machine,
        "c45",
        &["M24x1.5-6H"],
        &ToolLibrary::paulimot_12mm_with_drills(),
    );
    assert!(
        p.warnings.iter().all(|f| !f.is_critical()),
        "{:?}",
        p.warnings
    );
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
    let lim = check_limits(&nc, &machine, None);
    assert!(lim.findings.is_empty(), "{:?}", lim.findings);
    let (fx, fz) = (lim.feasible_x_zero.unwrap(), lim.feasible_z_zero.unwrap());
    let g54 = Zr::new(0.5 * (fz.min + fz.max), 0.5 * (fx.min + fx.max));

    // the drills: the tools of the drilling operations, larger first
    let mut drills: Vec<(u32, f64)> = Vec::new();
    for op in &p.operations {
        if op.kind == OperationKind::Drilling && !drills.iter().any(|d| d.0 == op.tool_number) {
            let tip = op
                .path
                .moves
                .iter()
                .map(|m| m.to.z)
                .fold(f64::INFINITY, f64::min);
            drills.push((op.tool_number, tip));
        }
    }
    assert_eq!(drills.len(), 2, "{drills:?}");
    for ((_, tip), want) in drills.iter().zip([-23.807, -35.807]) {
        assert!((tip - want).abs() < 1e-3, "drill tip {tip} vs {want}");
    }

    let trace_path =
        std::env::temp_dir().join(format!("intuicam-sleeve-{}.csv", std::process::id()));
    let trace_arg = trace_path.to_string_lossy().to_string();
    let res = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        &prog.text,
        Some(&prog.linuxcnc_tool_table()),
        g54,
        50.0,
        &["--trace", &trace_arg],
    );
    assert!(
        res.ok && !res.soft_limit_error && !res.timed_out && res.errors.is_empty(),
        "{res:?}"
    );
    let csv = std::fs::read_to_string(&trace_path).expect("trace CSV");
    let _ = std::fs::remove_file(&trace_path);
    if let Ok(keep) = std::env::var("INTUICAM_KEEP_SLEEVE_TRACE") {
        std::fs::write(&keep, &csv).unwrap();
        std::fs::write(format!("{keep}.ngc"), &prog.text).unwrap();
        std::fs::write(format!("{keep}.g54"), format!("{} {}\n", g54.z, g54.r)).unwrap();
    }
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let (cx, cz, ct) = (col("x_mm"), col("z_mm"), col("tool"));
    let rows: Vec<Vec<f64>> = lines
        .map(|l| l.split(',').map(|v| v.parse::<f64>().unwrap()).collect())
        .collect();
    for (tool, tip) in &drills {
        assert!(res.tools_seen.contains(tool), "T{tool} not loaded: {res:?}");
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mine: Vec<&Vec<f64>> = rows.iter().filter(|r| r[ct] as u32 == *tool).collect();
        let deepest = mine.iter().map(|r| r[cz]).fold(f64::INFINITY, f64::min);
        assert!(
            (deepest - (g54.z + tip)).abs() < 1e-3,
            "T{tool}: deepest Z {deepest} vs G54 {} + tip {tip}",
            g54.z
        );
        // the drill stays on the axis while it is below the face (X is a diameter)
        let off_axis = mine
            .iter()
            .filter(|r| r[cz] < g54.z - 1e-3)
            .map(|r| (r[cx] - g54.r).abs())
            .fold(0.0, f64::max);
        assert!(off_axis < 1e-3, "T{tool}: {off_axis} mm off the axis");
    }
}

// Reference: live LinuxCNC soft-limit enforcement (`MIN_LIMIT`/`MAX_LIMIT` in
// `configs` / `motmod`) compared differentially against `intuicam_nc::check_limits`.
#[test]
fn soft_limit_pass_and_fail_agree_with_live_linuxcnc_sim() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!(
            "skipped live soft-limit oracle test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR"
        );
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let ini_path = sim_ini_path(&sim, "bench-linuxcnc");
    let ini = parse_ini_file(&ini_path);
    // bench-linuxcnc.ini has X in [-5, 100], Z in [-300, 30]
    let machine = ini.to_machine_profile("bench-linuxcnc", None).unwrap();

    struct Case<'a> {
        name: &'a str,
        gcode: &'a str,
        tbl: &'a str,
        g54: Zr,
        offsets: Vec<ToolOffset>,
        expect_pass: bool,
    }

    let cases = [
        Case {
            name: "just inside limits",
            gcode: "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z0.0
G1 X100.0 Z-200.0 F0.2
M5
M2
",
            tbl: "T1 P1 D0.0 Q0\n",
            // machine X in [59, 99] <= 100; Z in [-171, 29] <= 30
            g54: Zr::new(29.0, 49.0),
            offsets: vec![],
            expect_pass: true,
        },
        Case {
            name: "z min soft-limit violation",
            gcode: "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z0.0
G1 Z-100.0 F0.2
M5
M2
",
            tbl: "T1 P1 D0.0 Q0\n",
            // machine Z reaches -210 - 100 = -310 < -300
            g54: Zr::new(-210.0, 0.0),
            offsets: vec![],
            expect_pass: false,
        },
        Case {
            name: "x max soft-limit violation",
            gcode: "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z0.0
G1 X40.0 F0.2
M5
M2
",
            tbl: "T1 P1 D0.0 Q0\n",
            // X40 diam = r20 -> machine X = 85 + 20 = 105 > 100
            g54: Zr::new(0.0, 85.0),
            offsets: vec![],
            expect_pass: false,
        },
        Case {
            name: "g3 arc cardinal bulge past z max",
            gcode: "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z0.0
G3 X60.0 Z0.0 I10.0 K0.0 F0.2
M5
M2
",
            tbl: "T1 P1 D0.0 Q0\n",
            // endpoints at machine Z = 25 <= 30, arc midpoint bulges to Z = 35 > 30
            g54: Zr::new(25.0, 0.0),
            offsets: vec![],
            expect_pass: false,
        },
        Case {
            name: "tool offset pushes z past min limit",
            gcode: "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z0.0
G1 Z-60.0 F0.2
M5
M2
",
            tbl: "T1 P1 Z-150.0 D0.0 Q0\n",
            // machine Z = -100 + (-150) + (-60) = -310 < -300
            g54: Zr::new(-100.0, 0.0),
            offsets: vec![ToolOffset {
                tool: 1,
                x: 0.0,
                z: -150.0,
            }],
            expect_pass: false,
        },
    ];

    for case in cases {
        let nc = read(case.gcode, Dialect::LinuxCnc).unwrap();
        let setup = MachineSetup {
            work_zero: case.g54,
            tool_offsets: case.offsets,
        };
        let lim = check_limits(&nc, &machine, Some(&setup));
        let rust_pass = lim.findings.iter().all(|f| !f.is_critical());
        let sim = run_virtual_sim(&lcnc, &ini_path, case.gcode, Some(case.tbl), case.g54, 25.0);

        assert_eq!(
            rust_pass, case.expect_pass,
            "{}: rust check_limits got {:?}, expected pass={}",
            case.name, lim.findings, case.expect_pass
        );
        assert_eq!(
            sim.ok && !sim.soft_limit_error,
            case.expect_pass,
            "{}: live LinuxCNC sim got {sim:?}, expected pass={}",
            case.name,
            case.expect_pass
        );
        if !case.expect_pass {
            assert!(
                sim.soft_limit_error,
                "{}: live LinuxCNC failed for non-limit reason? {sim:?}",
                case.name
            );
        }
    }
}

// Reference: live LinuxCNC `motmod` trajectory planner (trapezoidal / triangular
// reversals, G2 circular arc, and G96 constant surface speed across spindle RPM clamp).
#[test]
fn dynamic_cycle_time_matches_live_linuxcnc_trajectory_planner() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!(
            "skipped live trajectory timing test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR"
        );
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ini_path = sim_ini_path(&sim, "bench-linuxcnc");
    let ini = parse_ini_file(&ini_path);
    let mut machine = ini.to_machine_profile("bench-linuxcnc", None).unwrap();
    machine.tool_change_time = 0.0;

    let tbl = "T1 P1 D0.4 Q9\n";
    let g54 = Zr::new(0.0, 0.0);

    // Case 1: 10 short 4 mm reversals (below crit distance v^2/a = 5 mm): triangular accel
    // dominates (~1.789 s at 44.72 mm/s vs unaccelerated 0.80 s at 50 mm/s).
    let mut tri_moves = String::from("G21 G18 G90 G7 G95\nT1 M6 G43\nG0 X0.0 Z0.0\n");
    for _ in 0..5 {
        tri_moves.push_str("G0 Z-4.0\nG0 Z0.0\n");
    }
    tri_moves.push_str("M2\n");

    let tri_prog = read(&tri_moves, Dialect::LinuxCnc).unwrap();
    let tri_est = estimate_cycle_time(&tri_prog, &machine);
    assert!(tri_est.segments.iter().all(|s| s.triangular));
    let tri_sim = run_virtual_sim(&lcnc, &ini_path, &tri_moves, Some(tbl), g54, 1.0);
    assert!(tri_sim.ok, "triangular timing failed: {tri_sim:?}");
    let tri_obs = tri_sim.motion_elapsed_s.expect("motion_elapsed_s");
    let tri_peak = tri_sim.peak_vel_mm_s.expect("peak_vel_mm_s");
    eprintln!(
        "timing triangular: est={:.3}s peak={:.2}mm/s | lcnc obs={:.3}s peak={:.2}mm/s",
        tri_est.motion_s, tri_est.peak_vel_mm_s, tri_obs, tri_peak
    );
    let tri_tol = (0.12 * tri_est.motion_s).max(0.20);
    assert!(
        (tri_obs - tri_est.motion_s).abs() <= tri_tol,
        "triangular mismatch: est={:.3}s vs obs={:.3}s (tol={:.3}s)",
        tri_est.motion_s,
        tri_obs,
        tri_tol
    );
    assert!(
        tri_obs > 1.3,
        "expected accel-dominated time >1.3s, got {tri_obs}"
    );
    assert!(
        tri_peak < 49.0,
        "expected peak below 50 mm/s on 4 mm move, got {tri_peak}"
    );

    // Case 2: Trapezoidal rapid (100 mm) + linear feed (30 mm @ F600) + G2 semicircle
    // arc (R = 10 mm @ F1200).
    let mix_ngc = "\
G21 G18 G90 G7 G94
T1 M6 G43
M3 S1000
G0 X0.0 Z0.0
G0 Z-100.0
G1 Z-70.0 F600
G2 X0.0 Z-50.0 I0.0 K10.0 F1200
M5
M2
";
    let mix_prog = read(mix_ngc, Dialect::LinuxCnc).unwrap();
    let mix_est = estimate_cycle_time(&mix_prog, &machine);
    let mix_sim = run_virtual_sim(&lcnc, &ini_path, mix_ngc, Some(tbl), g54, 1.0);
    assert!(mix_sim.ok, "trapezoidal mix failed: {mix_sim:?}");
    let mix_obs = mix_sim.motion_elapsed_s.expect("motion_elapsed_s");
    let mix_peak = mix_sim.peak_vel_mm_s.expect("peak_vel_mm_s");
    eprintln!(
        "timing trap+arc: est={:.3}s peak={:.2}mm/s | lcnc obs={:.3}s peak={:.2}mm/s",
        mix_est.motion_s, mix_est.peak_vel_mm_s, mix_obs, mix_peak
    );
    let mix_tol = (0.08 * mix_est.motion_s).max(0.25);
    assert!(
        (mix_obs - mix_est.motion_s).abs() <= mix_tol,
        "trap+arc mismatch: est={:.3}s vs obs={:.3}s (tol={:.3}s)",
        mix_est.motion_s,
        mix_obs,
        mix_tol
    );
    assert!(
        (mix_peak - mix_est.peak_vel_mm_s).abs() <= 2.5,
        "peak mismatch: est={:.2} vs obs={:.2}",
        mix_est.peak_vel_mm_s,
        mix_peak
    );

    // Case 3: CSS (G96) facing across spindle clamp (r = 20 -> 2 mm, crossing r_clamp = 9.549 mm).
    let css_ngc = "\
G21 G18 G90 G7 G95
T1 M6 G43
G0 X0.0 Z0.0
G0 X40.0 Z0.0
G96 D2500 S150 M3
G1 X4.0 F0.2
M5
M2
";
    let css_prog = read(css_ngc, Dialect::LinuxCnc).unwrap();
    let css_est = estimate_cycle_time(&css_prog, &machine);
    let css_sim = run_virtual_sim(&lcnc, &ini_path, css_ngc, Some(tbl), g54, 1.0);
    assert!(css_sim.ok, "css timing failed: {css_sim:?}");
    let css_obs = css_sim.motion_elapsed_s.expect("motion_elapsed_s");
    eprintln!(
        "timing css facing: est={:.3}s | lcnc obs={:.3}s",
        css_est.motion_s, css_obs
    );
    let css_tol = (0.10 * css_est.motion_s).max(0.25);
    assert!(
        (css_obs - css_est.motion_s).abs() <= css_tol,
        "css mismatch: est={:.3}s vs obs={:.3}s (tol={:.3}s)",
        css_est.motion_s,
        css_obs,
        css_tol
    );

    // Case 4 (issue #200): the same CSS facing on ModuLathe v2, whose virtual spindle has
    // inertia ([SPINDLE_SIM] RAMP_RPM_PER_S, a linear ramp, plus a short first-order
    // lag). LinuxCNC holds the G1 until `spindle.0.at-speed` (0 -> 637 rpm) and then
    // scales the G95 feed by the lagging speed feedback inside r*. The estimate
    // counts the at-speed wait in `spindle_ramp_s` and the lag in `motion_s`.
    let ml_ini_path = sim_ini_path(&sim, "modulathe-v2");
    let ml_ini = parse_ini_file(&ml_ini_path);
    let ramp = ml_ini
        .get_f64("SPINDLE_SIM", "RAMP_RPM_PER_S")
        .unwrap()
        .expect("modulathe-v2 [SPINDLE_SIM] RAMP_RPM_PER_S");
    let mut ml = ml_ini.to_machine_profile("modulathe-v2", None).unwrap();
    ml.tool_change_time = 0.0;
    let mut dynamics = ml.dynamics.expect("modulathe-v2 axis dynamics");
    dynamics.spindle_accel_rpm_s = Some(ramp);
    ml.dynamics = Some(dynamics);
    // vc 80 m/min and f 0.4 put r* = (f·K²/(60·α))^(1/3) = 8.96 mm above the D2000
    // clamp radius 6.37 mm, so the feed rides the ramp between them.
    let ml_css_ngc = css_ngc
        .replace("D2500 S150", "D2000 S80")
        .replace("F0.2", "F0.4");
    let ml_prog = read(&ml_css_ngc, Dialect::LinuxCnc).unwrap();
    let ml_est = estimate_cycle_time(&ml_prog, &ml);
    let mut ml_ideal = ml.clone();
    ml_ideal.dynamics = Some(MachineDynamics {
        spindle_accel_rpm_s: None,
        ..dynamics
    });
    let ml_ideal_est = estimate_cycle_time(&ml_prog, &ml_ideal);
    let ml_sim = run_virtual_sim(&lcnc, &ml_ini_path, &ml_css_ngc, Some(tbl), g54, 1.0);
    assert!(ml_sim.ok, "modulathe css timing failed: {ml_sim:?}");
    let ml_obs = ml_sim.motion_elapsed_s.expect("motion_elapsed_s");
    let ml_total = ml_est.motion_s + ml_est.spindle_ramp_s;
    eprintln!(
        "timing css facing, spindle ramp {ramp} rpm/s: est={:.3}s (motion {:.3}s + at-speed wait {:.3}s; ideal spindle {:.3}s) | lcnc obs={:.3}s",
        ml_total, ml_est.motion_s, ml_est.spindle_ramp_s, ml_ideal_est.motion_s, ml_obs
    );
    let ml_tol = 0.03 * ml_total;
    assert!(
        (ml_obs - ml_total).abs() <= ml_tol,
        "spindle-ramp css mismatch: est={ml_total:.3}s vs obs={ml_obs:.3}s (tol={ml_tol:.3}s)"
    );
}

fn parse_probe_debug(messages: &[String]) -> Option<(f64, f64, f64)> {
    for msg in messages.iter().rev() {
        if let Some(idx) = msg.find("PROBE_RESULT") {
            let rest = &msg[idx + "PROBE_RESULT".len()..];
            let nums: Vec<f64> = rest
                .split_whitespace()
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
            if nums.len() >= 3 {
                return Some((nums[0], nums[1], nums[2]));
            }
        }
    }
    None
}

// Reference: live LinuxCNC `uspace` controller + HAL `comp` probe simulation for
// `G38.2`–`G38.5`, `#5061`/`#5063`/`#5070` parameters, `s.probe_tripped` /
// `s.probed_position`, and workpiece Z/OD touch-off cycles in `G7` diameter mode.
#[test]
fn probing_g38_semantics_and_params_match_live_linuxcnc() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live HAL probe test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ini_path = sim_ini_path(&sim, "bench-linuxcnc");
    let ini = parse_ini_file(&ini_path);
    let machine = ini.to_machine_profile("bench-linuxcnc", None).unwrap();

    // 1. Two-touch WorkpieceZProbe (G54 Z = -50.0, machine surface Z <= -60.0 -> work Z = -10.0).
    let g54_z_case = Zr::new(-50.0, 0.0);
    let z_cycle = WorkpieceZProbe {
        probe_r: 5.0,
        start_z: 5.0,
        target_z: -25.0,
        rough_feed: 300.0,
        fine_feed: 60.0,
        retract_mm: 2.0,
    };
    let z_ngc = z_cycle.to_linuxcnc_gcode(true);
    let z_world = ProbeWorld {
        surfaces: vec![ProbeSurface::ZPlane {
            z: -60.0,
            solid_below: true,
        }],
        stylus_radius: 0.0,
        max_overtravel_mm: Some(0.5),
    };
    let mut z_st = ProbeState::new(
        Zr::new(g54_z_case.z + 5.0, 5.0),
        g54_z_case,
        Zr::new(0.0, 0.0),
    );
    let _ = simulate_probe(
        &mut z_st,
        ProbeKind::G38_2,
        Zr::new(-25.0, 5.0),
        300.0,
        &z_world,
        &machine,
    )
    .unwrap();
    z_st.machine_pos.z += 2.0;
    let z_rust = simulate_probe(
        &mut z_st,
        ProbeKind::G38_2,
        Zr::new(-25.0, 5.0),
        60.0,
        &z_world,
        &machine,
    )
    .unwrap();
    let z_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        &z_ngc,
        None,
        g54_z_case,
        1.0,
        &["--probe-z-le", "-60.0"],
    );
    assert!(z_sim.ok, "WorkpieceZProbe failed: {z_sim:?}");
    let (p5061, p5063, p5070) = parse_probe_debug(&z_sim.messages)
        .unwrap_or_else(|| panic!("missing PROBE_RESULT in {:?}", z_sim.messages));
    eprintln!(
        "probe Z: rust z5063={:.3} | lcnc #5061={:.4} #5063={:.4} #5070={:.1} pos={:?}",
        z_st.z_5063, p5061, p5063, p5070, z_sim.probed_position_mm
    );
    assert!(z_rust.tripped && z_sim.probe_tripped && (p5070 - 1.0).abs() < 1e-6);
    assert!((p5063 - z_st.z_5063).abs() < 0.01);
    let z_mpos = z_sim.probed_position_mm.expect("probed_position_mm");
    assert!((z_mpos[1] - z_rust.stop_machine_pos.z).abs() < 0.01);

    // 2. Two-touch WorkpieceOdProbe in G7 diameter mode: verify #5061 is radial 15.0 (not 30.0).
    let g54_x_case = Zr::new(-50.0, 5.0);
    let od_cycle = WorkpieceOdProbe {
        probe_z: -5.0,
        start_x_diam: 60.0,
        target_x_diam: 10.0,
        rough_feed: 300.0,
        fine_feed: 60.0,
        retract_mm: 2.0,
    };
    let od_ngc = od_cycle.to_linuxcnc_gcode(true);
    let od_world = ProbeWorld {
        surfaces: vec![ProbeSurface::XRadius {
            r: 20.0,
            solid_below: true,
        }],
        stylus_radius: 0.0,
        max_overtravel_mm: None,
    };
    let mut od_st = ProbeState::new(
        Zr::new(g54_x_case.z - 5.0, g54_x_case.r + 30.0),
        g54_x_case,
        Zr::new(0.0, 0.0),
    );
    let _ = simulate_probe(
        &mut od_st,
        ProbeKind::G38_2,
        Zr::new(-5.0, 5.0),
        300.0,
        &od_world,
        &machine,
    )
    .unwrap();
    od_st.machine_pos.r += 2.0;
    let od_rust = simulate_probe(
        &mut od_st,
        ProbeKind::G38_2,
        Zr::new(-5.0, 5.0),
        60.0,
        &od_world,
        &machine,
    )
    .unwrap();
    let od_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        &od_ngc,
        None,
        g54_x_case,
        1.0,
        &["--probe-x-le", "20.0"],
    );
    assert!(od_sim.ok, "WorkpieceOdProbe failed: {od_sim:?}");
    let (ox, _oz, o70) = parse_probe_debug(&od_sim.messages)
        .unwrap_or_else(|| panic!("missing OD PROBE_RESULT in {:?}", od_sim.messages));
    eprintln!(
        "probe OD (G7): rust x5061={:.3} diam={:.3} | lcnc #5061={:.4} #5070={:.1} pos={:?}",
        od_st.x_5061,
        WorkpieceOdProbe::measured_diameter(od_st.x_5061, 0.0),
        ox,
        o70,
        od_sim.probed_position_mm
    );
    assert!(od_rust.tripped && (o70 - 1.0).abs() < 1e-6);
    assert!(
        (ox - od_st.x_5061).abs() < 0.01,
        "#5061 should be radial 15.0 in G7, got {ox}"
    );
    assert!((WorkpieceOdProbe::measured_diameter(ox, 0.0) - 30.0).abs() < 0.02);
    let od_mpos = od_sim.probed_position_mm.expect("od probed_position_mm");
    assert!((od_mpos[0] - od_rust.stop_machine_pos.r).abs() < 0.01);

    // 3. G38.2 miss -> BOTH fail.
    let miss_world = ProbeWorld::default();
    let mut m_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    assert_eq!(
        simulate_probe(
            &mut m_st,
            ProbeKind::G38_2,
            Zr::new(-5.0, 0.0),
            60.0,
            &miss_world,
            &machine
        ),
        Err(ProbeError::NoContact)
    );
    let g38_2_miss = "\
G21 G18 G90 G7 G94
G0 X0.0 Z0.0
G38.2 Z-5.0 F60.0
M2
";
    let miss_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_2_miss,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "0"],
    );
    assert!(
        !miss_sim.ok,
        "G38.2 miss unexpectedly succeeded: {miss_sim:?}"
    );

    // 4. G38.3 miss -> BOTH succeed with #5070 = 0.
    let mut m3_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    let m3_res = simulate_probe(
        &mut m3_st,
        ProbeKind::G38_3,
        Zr::new(-5.0, 0.0),
        60.0,
        &miss_world,
        &machine,
    )
    .unwrap();
    let g38_3_miss = "\
G21 G18 G90 G7 G94
G0 X0.0 Z0.0
G38.3 Z-5.0 F60.0
(DEBUG, PROBE_RESULT #5061 #5063 #5070)
M2
";
    let m3_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_3_miss,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "0"],
    );
    assert!(m3_sim.ok, "G38.3 miss failed: {m3_sim:?}");
    let (_, _, m3_5070) = parse_probe_debug(&m3_sim.messages).expect("G38.3 PROBE_RESULT");
    assert!(!m3_res.tripped && !m3_st.tripped_5070 && m3_5070.abs() < 1e-6);

    // 5. G38.2 already tripped -> BOTH fail; G38.3 already tripped -> BOTH succeed immediately at
    //    start without moving and set #5070 = 1.
    let solid_world = ProbeWorld {
        surfaces: vec![ProbeSurface::ZPlane {
            z: 100.0,
            solid_below: true,
        }],
        stylus_radius: 0.0,
        max_overtravel_mm: None,
    };
    let mut s2_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    assert_eq!(
        simulate_probe(
            &mut s2_st,
            ProbeKind::G38_2,
            Zr::new(-5.0, 0.0),
            60.0,
            &solid_world,
            &machine
        ),
        Err(ProbeError::AlreadyTripped(ProbeKind::G38_2))
    );
    let g38_2_tripped_prog = "G21 G18 G90 G7 G94\nG0 X0.0 Z0.0\nG38.2 Z-5.0 F60.0\nM2\n";
    let s2_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_2_tripped_prog,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "1"],
    );
    assert!(
        !s2_sim.ok,
        "G38.2 already-tripped unexpectedly succeeded: {s2_sim:?}"
    );

    let mut s3_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    let s3_rust = simulate_probe(
        &mut s3_st,
        ProbeKind::G38_3,
        Zr::new(-5.0, 0.0),
        60.0,
        &solid_world,
        &machine,
    )
    .unwrap();
    let g38_3_tripped_prog = "\
G21 G18 G90 G7 G94
G0 X0.0 Z0.0
G38.3 Z-5.0 F60.0
(DEBUG, PROBE_RESULT #5061 #5063 #5070)
M2
";
    let s3_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_3_tripped_prog,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "1"],
    );
    assert!(s3_sim.ok, "G38.3 already-tripped failed: {s3_sim:?}");
    let (s3_x5061, s3_z5063, s3_5070) =
        parse_probe_debug(&s3_sim.messages).expect("G38.3 already-tripped PROBE_RESULT");
    assert!(s3_rust.tripped && s3_st.tripped_5070 && (s3_5070 - 1.0).abs() < 1e-6);
    assert!((s3_x5061 - s3_st.x_5061).abs() < 0.01 && (s3_z5063 - s3_st.z_5063).abs() < 0.01);
    assert!(s3_sim.observed_z_min_mm.unwrap_or(-1.0).abs() < 0.01);

    // 6. G38.4 probe-away loss of contact: approach cleanly with G38.2 at F1200 (20 mm/s,
    //    overtravel v^2/(2a) = 0.40 mm -> stops inside at machine Z ≈ -60.40 mm), then
    //    retract with G38.4 until contact breaks at machine Z = -60.0 (work Z = -10.0).
    let mut aw_st = ProbeState::new(
        Zr::new(g54_z_case.z - 10.4, 0.0),
        g54_z_case,
        Zr::new(0.0, 0.0),
    );
    let aw_rust = simulate_probe(
        &mut aw_st,
        ProbeKind::G38_4,
        Zr::new(0.0, 0.0),
        60.0,
        &z_world,
        &machine,
    )
    .unwrap();
    let g38_4_ok = "\
G21 G18 G90 G7 G94
G0 X0.0 Z0.0
G38.2 Z-15.0 F1200.0
G38.4 Z0.0 F60.0
(DEBUG, PROBE_RESULT #5061 #5063 #5070)
M2
";
    let aw_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_4_ok,
        None,
        g54_z_case,
        1.0,
        &["--probe-z-le", "-60.0"],
    );
    assert!(aw_sim.ok, "G38.4 away failed: {aw_sim:?}");
    let (_, aw_z5063, aw_5070) = parse_probe_debug(&aw_sim.messages).expect("G38.4 PROBE_RESULT");
    eprintln!(
        "probe away G38.4: rust z5063={:.3} | lcnc #5063={:.4} #5070={:.1}",
        aw_st.z_5063, aw_z5063, aw_5070
    );
    assert!(aw_rust.tripped && (aw_5070 - 1.0).abs() < 1e-6);
    assert!((aw_z5063 - aw_st.z_5063).abs() < 0.01);

    // 7. G38.4 already clear -> BOTH fail; G38.5 never loses contact -> BOTH ok with #5070 = 0.
    let mut clr_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    assert_eq!(
        simulate_probe(
            &mut clr_st,
            ProbeKind::G38_4,
            Zr::new(5.0, 0.0),
            60.0,
            &miss_world,
            &machine
        ),
        Err(ProbeError::AlreadyClear(ProbeKind::G38_4))
    );
    let g38_4_clr = "G21 G18 G90 G7 G94\nG0 X0.0 Z0.0\nG38.4 Z5.0 F60.0\nM2\n";
    let clr_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_4_clr,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "0"],
    );
    assert!(
        !clr_sim.ok,
        "G38.4 already-clear unexpectedly succeeded: {clr_sim:?}"
    );

    let mut s5_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    let s5_rust = simulate_probe(
        &mut s5_st,
        ProbeKind::G38_5,
        Zr::new(5.0, 0.0),
        60.0,
        &solid_world,
        &machine,
    )
    .unwrap();
    let g38_5_stuck = "\
G21 G18 G90 G7 G94
G0 X0.0 Z0.0
G38.5 Z5.0 F60.0
(DEBUG, PROBE_RESULT #5061 #5063 #5070)
M2
";
    let s5_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_5_stuck,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "1"],
    );
    assert!(s5_sim.ok, "G38.5 miss failed: {s5_sim:?}");
    let (_, _, s5_5070) = parse_probe_debug(&s5_sim.messages).expect("G38.5 PROBE_RESULT");
    assert!(!s5_rust.tripped && !s5_st.tripped_5070 && s5_5070.abs() < 1e-6);

    // 8. G38.5 already clear at start -> BOTH succeed immediately without moving, #5070 = 1.
    let mut s5_clr_st = ProbeState::new(Zr::new(0.0, 0.0), Zr::new(0.0, 0.0), Zr::new(0.0, 0.0));
    let s5_clr_rust = simulate_probe(
        &mut s5_clr_st,
        ProbeKind::G38_5,
        Zr::new(5.0, 0.0),
        60.0,
        &miss_world,
        &machine,
    )
    .unwrap();
    let g38_5_clr_prog = "\
G21 G18 G90 G7 G94
G0 X0.0 Z0.0
G38.5 Z5.0 F60.0
(DEBUG, PROBE_RESULT #5061 #5063 #5070)
M2
";
    let s5_clr_sim = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        g38_5_clr_prog,
        None,
        Zr::new(0.0, 0.0),
        1.0,
        &["--probe-always", "0"],
    );
    assert!(s5_clr_sim.ok, "G38.5 already-clear failed: {s5_clr_sim:?}");
    let (s5c_x5061, s5c_z5063, s5c_5070) =
        parse_probe_debug(&s5_clr_sim.messages).expect("G38.5 already-clear PROBE_RESULT");
    assert!(s5_clr_rust.tripped && s5_clr_st.tripped_5070 && (s5c_5070 - 1.0).abs() < 1e-6);
    assert!(
        (s5c_x5061 - s5_clr_st.x_5061).abs() < 0.01 && (s5c_z5063 - s5_clr_st.z_5063).abs() < 0.01
    );
    assert!(s5_clr_sim.observed_z_max_mm.unwrap_or(1.0).abs() < 0.01);
}

// Reference: LinuxCNC's own `sampler`/`halsampler` trace of the run (linuxcnc-lathe-sim
// `run_sim.py --trace`, closed-loop plan phase C0) against the same run's runner bounds
// and tool list, and the servo period of the headless ini (1 ms). The sim repo checks the
// trace against LinuxCNC's canonical path (`tests/test_trace.py`); here the posted
// program must also set its path tolerance (#228) so that path is what the part gets.
#[test]
fn posted_program_run_is_recorded_at_the_servo_rate() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let machine_id = "modulathe-v2";
    let ini_path = sim_ini_path(&sim, machine_id);
    let mut machine = MachineProfile::modulathe_v2();
    machine.travel = parse_ini_file(&ini_path)
        .to_machine_profile(machine_id, None)
        .unwrap()
        .travel;
    let p = plan_part(&collar_shaft_mesh(), &machine, "c45", &[]);
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
    assert_eq!(
        nc.path_tolerance_mm,
        Some(intuicam_post::LINUXCNC_PATH_TOLERANCE_MM)
    );
    let lim = check_limits(&nc, &machine, None);
    let (fx, fz) = (lim.feasible_x_zero.unwrap(), lim.feasible_z_zero.unwrap());
    let g54 = Zr::new(0.5 * (fz.min + fz.max), 0.5 * (fx.min + fx.max));

    let trace_path =
        std::env::temp_dir().join(format!("intuicam-trace-{}.csv", std::process::id()));
    let trace_arg = trace_path.to_string_lossy().to_string();
    let res = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        &prog.text,
        Some(&prog.linuxcnc_tool_table()),
        g54,
        50.0,
        &["--trace", &trace_arg],
    );
    assert!(res.ok && res.errors.is_empty(), "{res:?}");
    let csv = std::fs::read_to_string(&trace_path).expect("trace CSV");
    let _ = std::fs::remove_file(&trace_path);
    // CI keeps the trace for the live Vismach comparison of the machine twin (C1)
    if let Ok(keep) = std::env::var("INTUICAM_KEEP_TRACE") {
        std::fs::write(keep, &csv).expect("keep the trace");
    }
    // the trace reader of the machine twin reads the same file
    let parsed = intuicam_nc::MachineTrace::parse(&csv).expect("trace reader");
    assert_eq!(parsed.dropped_samples(), 0);
    let mut lines = csv.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let col = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let (cx, cz, ct, cs) = (col("x_mm"), col("z_mm"), col("tool"), col("sample"));
    let rows: Vec<Vec<f64>> = lines
        .map(|l| l.split(',').map(|v| v.parse::<f64>().unwrap()).collect())
        .collect();

    assert_eq!(res.servo_period_s, Some(0.001));
    assert_eq!(res.trace_rows, Some(rows.len()));
    assert_eq!((res.trace_dropped, res.trace_overruns), (Some(0), Some(0)));
    // consecutive sample numbers: one row per servo period
    assert!(rows
        .windows(2)
        .all(|w| (w[1][cs] - w[0][cs] - 1.0).abs() < 0.5));
    // the trace holds every position the runner polled (every 2 ms, so the extremes
    // agree to within one servo period at the 50 mm/s rapid rate)
    let ext = |c: usize| {
        rows.iter()
            .map(|r| r[c])
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            })
    };
    let (xr, zr) = (ext(cx), ext(cz));
    for (got, want) in [
        (xr.0, res.observed_x_min_mm),
        (xr.1, res.observed_x_max_mm),
        (zr.0, res.observed_z_min_mm),
        (zr.1, res.observed_z_max_mm),
    ] {
        assert!(
            (got - want.unwrap()).abs() <= 0.06,
            "trace {got} vs runner {want:?}"
        );
    }
    // the tool column follows the program's tool changes
    let mut order: Vec<u32> = Vec::new();
    for r in &rows {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let t = r[ct] as u32;
        if t != 0 && !order.contains(&t) {
            order.push(t);
        }
    }
    assert_eq!(order, res.tools_seen);
}

/// Volume (mm³) of the solid a `(z, r)` region sweeps about the axis: Pappus, `2π · r̄ · A`.
fn revolved_volume(region: &geo::MultiPolygon<f64>) -> f64 {
    use geo::{Area, Centroid};
    let a = region.unsigned_area();
    if a == 0.0 {
        return 0.0;
    }
    std::f64::consts::TAU * region.centroid().map_or(0.0, |c| c.y()) * a
}

fn window(region: &geo::MultiPolygon<f64>, z0: f64, z1: f64, r_max: f64) -> geo::MultiPolygon<f64> {
    use geo::BooleanOps;
    let rect = geo::Rect::new(
        geo::coord! { x: z0, y: 0.0 },
        geo::coord! { x: z1, y: r_max },
    );
    region.intersection(&geo::MultiPolygon(vec![rect.to_polygon()]))
}

// Closed-loop phase C2 gate (docs/plans/closed-loop-verification.md): the part cut from
// LinuxCNC's own trajectory.
// Reference 1, closed forms: a Ø20 shaft with a 2 × 45° chamfer from the plan's bar; in
// z ∈ [−35, −5] the material left is the cylinder r = 10, π·10²·30 by Pappus (and the bar
// less it is removed); on the chamfer's flank z ∈ [−1.6, −0.4] the frustum
// π·h/3·(R² + R·r + r²). Within 0.01 % (the plan's own gate).
// Reference 2, two independent implementations: IntuiCAM's readback of the posted program
// and LinuxCNC's executed trajectory. The two final sections differ by at most
// (P + s)·L: the program's `G64 P` tolerance plus the trace simplification, times the
// trace's feed length.
#[test]
fn part_cut_from_the_trace_matches_closed_forms_and_the_readback() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ini_path = sim_ini_path(&sim, "modulathe-v2");
    let (p, machine) = c2_part();
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
    let lim = check_limits(&nc, &machine, None);
    let (fx, fz) = (lim.feasible_x_zero.unwrap(), lim.feasible_z_zero.unwrap());
    let g54 = Zr::new(0.5 * (fz.min + fz.max), 0.5 * (fx.min + fx.max));

    let trace_path = std::env::temp_dir().join(format!("intuicam-c2-{}.csv", std::process::id()));
    let trace_arg = trace_path.to_string_lossy().to_string();
    let res = run_virtual_sim_with_args(
        &lcnc,
        &ini_path,
        &prog.text,
        Some(&prog.linuxcnc_tool_table()),
        g54,
        100.0,
        &["--trace", &trace_arg],
    );
    assert!(res.ok && res.errors.is_empty(), "{res:?}");
    let csv = std::fs::read_to_string(&trace_path).expect("trace CSV");
    let _ = std::fs::remove_file(&trace_path);
    if let Ok(keep) = std::env::var("INTUICAM_KEEP_C2_TRACE") {
        std::fs::write(&keep, &csv).unwrap();
        std::fs::write(format!("{keep}.ngc"), &prog.text).unwrap();
        std::fs::write(format!("{keep}.g54"), format!("{} {}\n", g54.z, g54.r)).unwrap();
    }
    c2_gate(&p, &machine, &prog.text, &csv, g54);
}

// The same C2 gate on a recorded run (docs/plans/closed-loop-verification.md §8: recorded
// traces are replayed on every push). The trace, program and G54 were recorded with
// `INTUICAM_KEEP_C2_TRACE` from the live test above against linuxcnc-lathe-sim at the
// commit pinned in CI; see tests/reference/SOURCE.md.
#[test]
fn recorded_trace_cuts_the_part_within_the_closed_forms_and_the_readback() {
    use std::io::Read;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/linuxcnc/traces");
    let mut csv = String::new();
    flate2::read::GzDecoder::new(
        std::fs::File::open(dir.join("c2_chamfered_shaft.csv.gz")).expect("recorded trace"),
    )
    .read_to_string(&mut csv)
    .unwrap();
    let program = std::fs::read_to_string(dir.join("c2_chamfered_shaft.ngc")).unwrap();
    let g54_text = std::fs::read_to_string(dir.join("c2_chamfered_shaft.g54")).unwrap();
    let v: Vec<f64> = g54_text
        .split_whitespace()
        .map(|w| w.parse().unwrap())
        .collect();
    let (p, machine) = c2_part();
    c2_gate(&p, &machine, &program, &csv, Zr::new(v[0], v[1]));
}

/// The C2 part: a Ø20 × 40 shaft with a 2 × 45° chamfer, planned for the ModuLathe v2.
fn c2_part() -> (Plan, MachineProfile) {
    let machine = MachineProfile::modulathe_v2();
    let section: Vec<Zr> = [
        (-40.0, 0.0),
        (-40.0, 10.0),
        (-2.0, 10.0),
        (0.0, 8.0),
        (0.0, 0.0),
    ]
    .iter()
    .map(|&(z, r)| Zr::new(z, r))
    .collect();
    let mesh = revolve(&section, 256, &Frame::default());
    let p = plan_part(&mesh, &machine, "c45", &[]);
    (p, machine)
}

/// Cuts the part from a LinuxCNC trace of `program` and checks it against the closed forms
/// and the readback (see the live test above for the references).
fn c2_gate(p: &Plan, machine: &MachineProfile, program: &str, csv: &str, g54: Zr) {
    use geo::{Area, BooleanOps};
    let prog = post(p, machine, PostDialect::LinuxCnc, &PostOptions::default());
    let tools: Vec<intuicam_nc::ToolTableEntry> = prog
        .tools
        .iter()
        .map(|t| intuicam_nc::ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect();
    let readback = intuicam_nc::check(p, program, Dialect::LinuxCnc, machine, &tools, 0.0);
    let readback_left = readback.material.clone().expect("readback material");
    let nc = read(program, Dialect::LinuxCnc).unwrap();
    let tol = nc.path_tolerance_mm.expect("the post sets G64 P");
    let trace = intuicam_nc::MachineTrace::parse(csv).unwrap();
    assert_eq!(
        trace.dropped_samples(),
        0,
        "a real-time run that missed servo periods"
    );
    let first_line = i32::try_from(nc.motions.first().expect("motions").line).unwrap();
    let (v, left, cuts) = intuicam_nc::simulate_trace(p, &trace, &tools, g54, first_line);
    assert_eq!(cuts.unknown_tool_samples_moving, 0, "{cuts:?}");
    eprintln!("readback verification {:?}", readback.verification);
    eprintln!(
        "trace: {} samples -> {} points in {} cuts; verification {v:?}",
        cuts.samples,
        cuts.points,
        cuts.cuts.len()
    );

    if let Ok(path) = std::env::var("INTUICAM_C2_DUMP") {
        // for renders: both final sections and the trace's tool reference paths
        let rings = |m: &geo::MultiPolygon<f64>| -> Vec<Vec<(f64, f64)>> {
            m.0.iter()
                .flat_map(|poly| std::iter::once(poly.exterior()).chain(poly.interiors()))
                .map(|r| r.coords().map(|c| (c.x, c.y)).collect())
                .collect()
        };
        let paths: Vec<Vec<(f64, f64, bool)>> = cuts
            .cuts
            .iter()
            .map(|c| {
                c.path
                    .segments()
                    .map(|(_, m)| (m.to.z, m.to.r, m.kind.cuts()))
                    .collect()
            })
            .collect();
        let dump = serde_json::json!({
            "trace": rings(&left), "readback": rings(&readback_left), "paths": paths,
        });
        std::fs::write(path, dump.to_string()).unwrap();
    }
    // The trace's cut against the plan: nothing deeper than the program may stand off the
    // plan by design (post deviation), plus LinuxCNC's blend P and the simplification s.
    let allowed = PostOptions::default().deviation() + tol + intuicam_nc::trace::TRACE_SIMPLIFY_MM;
    for (what, depth) in [
        ("gouge", v.gouge_depth),
        ("leftover", v.leftover_depth),
        ("rapid collision", v.rapid_collision_depth),
        ("holder collision", v.holder_collision_depth),
        ("fixture collision", v.fixture_collision_depth),
    ] {
        assert!(depth <= allowed, "{what} {depth} mm > {allowed} mm: {v:?}");
    }

    // closed forms
    let bar = p.workpiece.stock_radius;
    let cyl = window(&left, -35.0, -5.0, bar + 1.0);
    let (got, want) = (revolved_volume(&cyl), std::f64::consts::PI * 100.0 * 30.0);
    eprintln!("cylinder z -35..-5: {got:.4} mm³, Pappus {want:.4} mm³");
    assert!((got - want).abs() <= 1e-4 * want, "{got} vs {want}");
    let removed = window(&p.workpiece.stock(), -35.0, -5.0, bar + 1.0).difference(&cyl);
    let (got_r, want_r) = (
        revolved_volume(&removed),
        std::f64::consts::PI * (bar * bar - 100.0) * 30.0,
    );
    // 0.01 % of the removed volume (the plan's gate) is 0.1 µm on this radius, finer than
    // the simulation draws the nose: its polygon circumscribes the nose arc and stands up to
    // ARC_TOLERANCE beyond it (`intuicam_cam::shape`), so the simulated cut may lie that
    // much deeper over the cylinder's lateral surface 2π·r·L (issue #333)
    let model = 2.0 * std::f64::consts::PI * 10.0 * 30.0 * intuicam_cam::shape::ARC_TOLERANCE;
    assert!(
        (got_r - want_r).abs() <= 1e-4 * want_r + model,
        "removed {got_r} vs {want_r} (bound 0.01 % + {model:.4} mm³)"
    );
    // the chamfer's flank, away from its two corners by more than the nose radius: the
    // post fits arcs through the planned corner points, which the readback gate covers
    let cham = window(&left, -1.6, -0.4, bar + 1.0);
    let (r0, r1) = (8.4, 9.6); // r = 8 − z on the flank
    let (got_c, want_c) = (
        revolved_volume(&cham),
        std::f64::consts::PI * 1.2 / 3.0 * (r1 * r1 + r1 * r0 + r0 * r0),
    );
    let rb_c = revolved_volume(&window(&readback_left, -1.6, -0.4, bar + 1.0));
    eprintln!("chamfer flank z -1.6..-0.4: trace {got_c:.4} mm³, readback {rb_c:.4}, frustum {want_c:.4} mm³");
    // The written program may stand off the plan by the post's deviation (arc tolerance
    // plus word rounding), LinuxCNC's blend by P and the trace simplification by s: each
    // shifts the flank's lateral surface π(r0 + r1)·√2·h by at most that distance.
    let lateral = std::f64::consts::PI * (r0 + r1) * 1.2 * std::f64::consts::SQRT_2;
    let flank_bound = lateral
        * (PostOptions::default().deviation() + tol + intuicam_nc::trace::TRACE_SIMPLIFY_MM);
    eprintln!("chamfer flank bound {flank_bound:.4} mm³ (lateral {lateral:.2} mm²)");
    assert!((got_c - want_c).abs() <= flank_bound, "{got_c} vs {want_c}");

    // against the readback
    let feed_len: f64 = cuts
        .cuts
        .iter()
        .flat_map(|c| {
            c.path
                .segments()
                .filter(|(_, m)| m.kind.cuts())
                .map(|(a, m)| a.distance(m.to))
        })
        .sum();
    let bound = (tol + intuicam_nc::trace::TRACE_SIMPLIFY_MM) * feed_len;
    let diff = left.xor(&readback_left).unsigned_area();
    eprintln!("trace vs readback: symmetric difference {diff:.6} mm², bound (P + s)·L = {bound:.6} mm² (L = {feed_len:.1} mm)");
    assert!(diff <= bound, "{diff} > {bound}");
}

// ---------------------------------------------------------------------------------------
// Closed-loop phase C3: every collision along the run (docs/plans/closed-loop-verification.md)
// ---------------------------------------------------------------------------------------

/// The parts of the ModuLathe v2 in the sim repo's STEP model, `group/label`, at pose zero in
/// the twin's frame, with the chuck's jaws on the 30 mm bar.
fn modulathe_parts(
    sim: &Path,
    chord: f64,
) -> Vec<(String, intuicam_nc::Moves, intuicam_geom::mesh::TriMesh)> {
    use intuicam_io::machine_model::full::{self, Group};
    use intuicam_nc::Moves;
    full::from_sim(sim, 15.0)
        .unwrap()
        .at_pose_zero()
        .meshes(chord)
        .unwrap()
        .into_iter()
        .filter(|(label, _, _)| !full::is_a_tool(label))
        .map(|(label, group, mesh)| {
            let moves = match group {
                Group::Static | Group::Tailstock => Moves::Fixed,
                Group::Spindle => Moves::Spindle,
                Group::CarriageZ => Moves::CarriageZ,
                Group::CrossSlideX => Moves::CrossSlideX,
            };
            (format!("{}/{label}", group.name()), moves, mesh)
        })
        .collect()
}

/// The ModuLathe v2 for the 3D check and the designed contacts of the C1 gate.
fn modulathe_scene(sim: &Path) -> intuicam_nc::MachineScene {
    use intuicam_nc::{MachineBody, MachineScene};
    let bodies = modulathe_parts(sim, 0.05)
        .iter()
        .map(|(name, moves, mesh)| MachineBody::new(name.clone(), *moves, mesh))
        .collect();
    let decl: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/reference/machines/modulathe_v2/contacts.json"),
        )
        .unwrap(),
    )
    .unwrap();
    // designed contacts, flush pairs and the known faults with an open issue (contacts.json;
    // the C1 gate reports the known faults on every run)
    let designed: Vec<(String, String)> = ["contacts", "flush", "known_faults"]
        .iter()
        .flat_map(|k| decl[*k].as_array().unwrap().iter())
        .map(|c| {
            (
                c["a"].as_str().unwrap().to_string(),
                c["b"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    MachineScene::new(bodies, &designed)
}

fn gunzip(path: &Path) -> String {
    use std::io::Read;
    let mut s = String::new();
    flate2::read::GzDecoder::new(
        std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    )
    .read_to_string(&mut s)
    .unwrap();
    s
}

fn tool_entries(prog: &intuicam_post::Program) -> Vec<intuicam_nc::ToolTableEntry> {
    prog.tools
        .iter()
        .map(|t| intuicam_nc::ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect()
}

/// The setup the machine twin stands for: the plan's chuck face on the twin's jaw face
/// (machine `Z = -40`, `MachineKinematics::MODULATHE_V2_SIM`) and work `X0` on the spindle
/// axis (the twin's machine `X0`), so the 2D chuck of the plan and the 3D chuck of the twin
/// are one chuck.
fn twin_g54(p: &Plan) -> Zr {
    Zr::new(
        intuicam_nc::MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm - p.workpiece.chuck_face,
        0.0,
    )
}

/// One run of the C3 corpus: a program on the C2 shaft's setup (its plan and tools, the
/// twin's chuck, `twin_g54`) and the collision it must be refused for.
struct C3Case {
    name: &'static str,
    program: String,
    /// The collision it must be refused for; `None` for a clean run.
    expect: Option<C3Expect>,
}

#[derive(Debug)]
struct C3Expect {
    kind: intuicam_nc::RunFindingKind,
    /// `a` and `b` of the finding contain these.
    a: &'static str,
    b: &'static str,
    /// Program line (1-based): the line marked `(EXPECT)`.
    line: i32,
    /// Machine `X` (radius) and `Z` of the first contact, from the closed form; `None`
    /// where the motion does not decide it.
    x_mm: Option<f64>,
    z_mm: Option<f64>,
    /// Why, for the failure message.
    why: String,
}

/// Contact tolerance of the corpus: the plan's 0.1 mm (C3 gate).
const C3_TOL_MM: f64 = 0.1;

/// The first line of `program` that holds `(EXPECT)`, 1-based (LinuxCNC's
/// `motion.program-line` counts the file's lines from 1).
fn expect_line(program: &str) -> i32 {
    i32::try_from(
        program
            .lines()
            .position(|l| l.contains("(EXPECT)"))
            .expect("an (EXPECT) line")
            + 1,
    )
    .unwrap()
}

/// `(z_min, z_max)` of the polygon's crossing with the horizontal line at radius `r`.
fn z_span_at(poly: &[Zr], r: f64) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a.r - r) * (b.r - r) > 0.0 || (a.r == b.r && a.r != r) {
            continue;
        }
        let zs = if (a.r - b.r).abs() < 1e-15 {
            vec![a.z, b.z]
        } else {
            vec![a.z + (r - a.r) / (b.r - a.r) * (b.z - a.z)]
        };
        for z in zs {
            lo = lo.min(z);
            hi = hi.max(z);
        }
    }
    (lo <= hi).then_some((lo, hi))
}

/// `(r_min, r_max)` of the polygon's crossing with the vertical line at `z`.
fn r_span_at(poly: &[Zr], z: f64) -> Option<(f64, f64)> {
    let swapped: Vec<Zr> = poly.iter().map(|p| Zr::new(p.r, p.z)).collect();
    z_span_at(&swapped, z)
}

/// The C3 corpus (closed-loop plan, C3 gate: "a sabotage corpus of programs with a known
/// collision, each constructed so the contact point and line are known in closed form").
/// Work coordinates, `G7` diameters; the twin's setup puts work `Z0` at machine `Z` 8 and
/// work `X0` on the axis, so machine `Z` = work `Z` + 8 and machine `X` = diameter / 2.
#[allow(clippy::too_many_lines)] // one closed form per case
fn c3_corpus(p: &Plan, tools: &[intuicam_nc::ToolTableEntry]) -> Vec<C3Case> {
    use intuicam_nc::RunFindingKind as K;
    let g54 = twin_g54(p);
    let head = "%\nG7 G18 G21 G40 G80 G90 G94\nG64 P0.001\nT1 M06 G43\nG97 S500 M03\n";
    let prog = |body: &str| format!("{head}{body}M5\nM2\n%\n");
    // T1 as the 2D check sees it: outline and holder about the nose centre, which lies at
    // (+rε, +rε) from the programmed point for LinuxCNC orientation 2 (LinuxCNC user
    // manual, "Lathe Tool Orientation")
    let t1 = tools.iter().find(|t| t.number == 1).unwrap();
    assert_eq!(t1.orientation, 2);
    let to_ref = Zr::new(t1.nose_radius, t1.nose_radius);
    let op = p.operations.iter().find(|o| o.tool_number == 1).unwrap();
    let mut t1_parts: Vec<Vec<Zr>> = vec![op.outline.clone()];
    t1_parts.extend(op.holder.iter().cloned());

    // Jaw steps of the twin's chuck (`spindle/chuck_jaw_1`, x and y of its
    // corners): radius √(33.6² + 8²) = 34.539 over z −9…0, √(53² + 8²) = 53.600 over
    // −18…−9, √(71² + 8²) = 71.449 behind. The toolpost (`Toolpost60`) spans
    // x 20…80, y 20…80, z 0…60 about the tool-tip reference (the tip sits in its chuck-side
    // face, issue #234), so its nearest radius at machine X is √((X + 20)² + 20²).
    let toolpost_r = |x: f64| (x + 20.0).hypot(20.0);
    let jaw_step = (
        33.6_f64.hypot(8.0),
        53.0_f64.hypot(8.0),
        71.0_f64.hypot(8.0),
    );
    let jaw_face_z = intuicam_nc::MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm;

    let mut out = Vec::new();

    // 1. The toolpost runs into the jaws. At X 15 its nearest radius is 40.31, between the
    //    front and the middle jaw step, so its chuck-side face (the tip's z) meets the
    //    middle step's face at z = −9 behind the jaw face: tip at machine Z = −40 − 9 = −49.
    //    The tool itself reaches the jaws first on the same line (a fixture finding); the
    //    gate looks for the toolpost contact among that line's findings.
    {
        let x = 15.0;
        let r = toolpost_r(x);
        assert!(jaw_step.0 < r && r < jaw_step.1);
        let program = prog("G00 X30. Z20.\nG00 Z-60. (EXPECT)\nG00 Z20.\n");
        out.push(C3Case {
            name: "toolpost_into_jaws",
            expect: Some(C3Expect {
                kind: K::MachineContact,
                a: "cross_slide_x/Toolpost60",
                b: "spindle/chuck_jaw",
                line: expect_line(&program),
                x_mm: Some(x),
                z_mm: Some(jaw_face_z - 9.0),
                why: "toolpost chuck-side face (the tip's z) on the middle jaw step (z −9)".into(),
            }),
            program,
        });
    }

    // 2. The cross slide runs into the tailstock. The top-plate guards
    //    (`TopPlateGuardLong1/2`, y 80…123, and `TopPlateGuardShort2`, whose edge
    //    reaches the plate's x = −90 at X 70, issue #260; all up to z 163 about the tip) meet the
    //    tailstock plate (`TailstockPlate`, y 100…140, from z 344 in the twin): tip at
    //    twin z 344 − 163 = 181, machine Z = 181 − 40 = 141. Nothing of the slides reaches
    //    the tailstock before (the carriage's bellows at 162.485 against z 344 at 181.515,
    //    its rail blocks at 160 against 342.5 at 182.5, the top plate at 160 against the
    //    tailstock body's 344.5 at 184.5).
    {
        let program = prog("G00 X60. Z30.\nG00 Z200. (EXPECT)\nG00 Z30.\n");
        out.push(C3Case {
            name: "cross_slide_into_tailstock",
            expect: Some(C3Expect {
                kind: K::MachineContact,
                a: "cross_slide_x/TopPlateGuard",
                b: "tailstock/TailstockPlate",
                line: expect_line(&program),
                x_mm: Some(30.0),
                z_mm: Some(344.0 - 163.0 + jaw_face_z),
                why: "top-plate guard (z +163) on the tailstock plate (z 344)".into(),
            }),
            program,
        });
    }

    // 3. A rapid runs the tool into a jaw (2D, the plan's chuck). At X 50 the toolpost's
    //    nearest radius is 72.8, outside all jaw steps (71.449), so only the tool and its
    //    holder can meet the chuck: the first contact of T1's parts moving along −Z with
    //    the plan's chuck section, at the radius where the gap is smallest.
    {
        let x = 50.0;
        assert!(toolpost_r(x) > jaw_step.2 * 1.001);
        let fixture: Vec<Vec<Zr>> = p.workpiece.chuck.clone();
        // nose centre in work coordinates at programmed X: r = x + rε
        let r_ref = x + to_ref.r;
        let mut z_contact = f64::NEG_INFINITY; // nose-centre z of first contact
        let mut k = 0;
        while k <= 200_000 {
            let r = f64::from(k) * 0.001; // work radius, 0…200 mm in 1 µm steps
            k += 1;
            let tool_lo = t1_parts
                .iter()
                .filter_map(|q| z_span_at(q, r - r_ref))
                .map(|s| s.0)
                .fold(f64::INFINITY, f64::min);
            let fix_hi = fixture
                .iter()
                .filter_map(|q| z_span_at(q, r))
                .map(|s| s.1)
                .fold(f64::NEG_INFINITY, f64::max);
            if tool_lo.is_finite() && fix_hi.is_finite() {
                z_contact = z_contact.max(fix_hi - tool_lo);
            }
        }
        assert!(z_contact.is_finite());
        let z_prog = z_contact - to_ref.z; // programmed point, work
        let program = prog("G00 X100. Z10.\nG00 Z-70. (EXPECT)\nG00 Z10.\n");
        out.push(C3Case {
            name: "rapid_tool_into_jaw",
            expect: Some(C3Expect {
                kind: K::Fixture,
                a: "T1",
                b: "chuck",
                line: expect_line(&program),
                x_mm: Some(x),
                z_mm: Some(z_prog + g54.z),
                why: format!(
                    "T1's parts meet the plan's chuck at nose-centre z {z_contact:.3} (work)"
                ),
            }),
            program,
        });
    }

    // 4. and 5. A rapid, and a feed with the spindle stopped, plunge into the bar
    //    (radius `stock_radius`) at work z −10: the first contact is where T1's parts'
    //    lowest point over the bar reaches the bar's radius.
    let r_contact = {
        let bar = p.workpiece.stock_radius;
        let z_ref = -10.0 + to_ref.z;
        let mut lo = f64::INFINITY;
        let mut k = -20_000;
        while k <= 20_000 {
            let dz = f64::from(k) * 0.001;
            k += 1;
            let z = z_ref + dz; // work z of this slice of the tool
            if z > p.workpiece.stock_front || z < p.workpiece.chuck_face {
                continue;
            }
            for q in &t1_parts {
                if let Some((r0, _)) = r_span_at(q, dz) {
                    lo = lo.min(r0);
                }
            }
        }
        // nose centre radius at contact, then the programmed point
        bar - lo - to_ref.r
    };
    for (name, kind, body) in [
        (
            "rapid_into_bar",
            K::RapidIntoMaterial,
            "G00 X30. Z-10.\nG00 X10. (EXPECT)\nG00 X30.\n",
        ),
        (
            "feed_with_spindle_stopped",
            K::CutSpindleStopped,
            "G00 X30. Z-10.\nM05\nG01 X10. F100. (EXPECT)\nG00 X30.\n",
        ),
    ] {
        let program = prog(body);
        out.push(C3Case {
            name,
            expect: Some(C3Expect {
                kind,
                a: "T1",
                b: "workpiece",
                line: expect_line(&program),
                x_mm: Some(r_contact + g54.r),
                z_mm: Some(-10.0 + g54.z),
                why: format!("T1's lowest point reaches the bar (r {:.3}) at programmed radius {r_contact:.4}", p.workpiece.stock_radius),
            }),
            program,
        });
    }
    out
}

/// Checks the run of `case` (its LinuxCNC trace `csv`): the expected finding is there, at
/// its line and within [`C3_TOL_MM`] of its closed-form contact, and it is the first
/// critical finding of the run.
fn c3_gate(case: &C3Case, scene: &intuicam_nc::MachineScene, csv: &str) -> intuicam_nc::RunCheck {
    let (p, machine) = c2_part();
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let tools = tool_entries(&prog);
    let trace = intuicam_nc::MachineTrace::parse(csv).unwrap();
    assert_eq!(
        trace.dropped_samples(),
        0,
        "{}: missed servo periods",
        case.name
    );
    let nc = read(&case.program, Dialect::LinuxCnc).unwrap();
    let first_line = i32::try_from(nc.motions.first().unwrap().line).unwrap();
    let run = intuicam_nc::check_run(
        Some(scene),
        &intuicam_nc::MachineKinematics::MODULATHE_V2_SIM,
        &p,
        &trace,
        &tools,
        twin_g54(&p),
        first_line,
        &machine.travel.unwrap(),
        &intuicam_nc::RunCheckOptions::default(),
    );
    eprintln!("{}:", case.name);
    for f in &run.findings {
        eprintln!("  {:?} {}", f.severity, f.to_finding().message);
    }
    let Some(e) = &case.expect else {
        // a clean run: no critical finding at all (its readback has none either)
        assert_eq!(
            run.critical().count(),
            0,
            "{}: {:#?}",
            case.name,
            run.findings
        );
        return run;
    };
    let earliest = run
        .critical()
        .next()
        .unwrap_or_else(|| panic!("{}: no critical finding, expected {e:?}", case.name));
    assert_eq!(
        earliest.line, e.line,
        "{}: the first critical finding {earliest:?} is not on the line",
        case.name
    );
    // the expected finding: the first of its kind and pair
    let first = run
        .critical()
        .find(|f| f.kind == e.kind && f.a.contains(e.a) && f.b.contains(e.b))
        .unwrap_or_else(|| {
            panic!(
                "{}: no {:?} finding of {} / {}: {:#?}",
                case.name, e.kind, e.a, e.b, run.findings
            )
        });
    assert_eq!(first.line, e.line, "{}: line", case.name);
    for (what, got, want) in [("X", first.x_mm, e.x_mm), ("Z", first.z_mm, e.z_mm)] {
        if let Some(want) = want {
            assert!(
                (got - want).abs() <= C3_TOL_MM,
                "{}: contact at {what} {got:.4}, closed form {want:.4} ({})",
                case.name,
                e.why
            );
            eprintln!(
                "  contact {what} {got:.4}, closed form {want:.4}: {:+.4} mm",
                got - want
            );
        }
    }
    run
}

/// The C3 corpus run live on LinuxCNC, the traces kept with `INTUICAM_KEEP_C3_TRACES=dir`
/// (`<name>.csv`, `<name>.ngc`) for the recorded replay below.
#[test]
fn sabotage_runs_are_refused_at_the_right_line_live() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live virtual sim test: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _guard = SIM_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ini_path = sim_ini_path(&sim, "modulathe-v2");
    let (p, machine) = c2_part();
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let scene = modulathe_scene(&sim);
    let keep = std::env::var("INTUICAM_KEEP_C3_TRACES")
        .ok()
        .map(PathBuf::from);
    let mut cases = c3_corpus(&p, &tool_entries(&prog));
    cases.push(c3_clean_case(&prog.text));
    for case in &cases {
        let trace_path = std::env::temp_dir().join(format!(
            "intuicam-c3-{}-{}.csv",
            case.name,
            std::process::id()
        ));
        let res = run_virtual_sim_with_args(
            &lcnc,
            &ini_path,
            &case.program,
            Some(&prog.linuxcnc_tool_table()),
            twin_g54(&p),
            100.0,
            &["--trace", &trace_path.to_string_lossy()],
        );
        assert!(res.ok && res.errors.is_empty(), "{}: {res:?}", case.name);
        let csv = std::fs::read_to_string(&trace_path).expect("trace CSV");
        let _ = std::fs::remove_file(&trace_path);
        if let Some(dir) = &keep {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("{}.csv", case.name)), &csv).unwrap();
            std::fs::write(dir.join(format!("{}.ngc", case.name)), &case.program).unwrap();
        }
        c3_gate(case, &scene, &csv);
    }
}

/// The same corpus on the recorded runs (`tests/reference/closed_loop/`, recorded with
/// `INTUICAM_KEEP_C3_TRACES` from the live test above; see `tests/reference/SOURCE.md`),
/// replayed on every push. Needs the machine meshes of the sim repo
/// (`LINUXCNC_LATHE_SIM_DIR`), not LinuxCNC. `INTUICAM_C3_DUMP=dir` writes each run's
/// findings and poses for the renders.
#[test]
fn recorded_sabotage_runs_are_refused_at_the_right_line() {
    let Some(sim) = std::env::var_os("LINUXCNC_LATHE_SIM_DIR").map(PathBuf::from) else {
        eprintln!("skipped C3 recorded corpus: set LINUXCNC_LATHE_SIM_DIR for the machine meshes");
        return;
    };
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/closed_loop");
    let (p, machine) = c2_part();
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let scene = modulathe_scene(&sim);
    let mut cases = c3_corpus(&p, &tool_entries(&prog));
    cases.push(c3_clean_case(&prog.text));
    let dump = std::env::var("INTUICAM_C3_DUMP").ok().map(PathBuf::from);
    for case in &cases {
        let recorded = std::fs::read_to_string(dir.join(format!("{}.ngc", case.name))).unwrap();
        assert_eq!(
            recorded, case.program,
            "{}: the recorded program differs from the corpus: record again",
            case.name
        );
        let csv = gunzip(&dir.join(format!("{}.csv.gz", case.name)));
        let run = c3_gate(case, &scene, &csv);
        if case.name == "chamfered_shaft_twin_setup" {
            // the clean program: its readback finds no collision (the 2D plan check), and
            // the run on the twin finds none either (differential; issue #234)
            let readback = intuicam_nc::check(
                &p,
                &case.program,
                Dialect::LinuxCnc,
                &machine,
                &tool_entries(&prog),
                0.0,
            );
            assert!(readback
                .findings
                .iter()
                .all(|f| f.severity != intuicam_cam::Severity::Critical));
            let critical: Vec<_> = run.critical().collect();
            assert!(critical.is_empty(), "clean run: {critical:#?}");
        }
        if let Some(out) = &dump {
            c3_dump(out, case, &scene, &csv, &run);
        }
    }
}

/// Poses every 10 ms of machine time (all of a short run, ±2 s about the first critical
/// finding of a long one, or about its sample nearest the chuck if it has none), with the
/// smallest distance of the toolpost to the chuck and the tailstock, for the renders and
/// the video.
fn c3_dump(
    out: &Path,
    case: &C3Case,
    scene: &intuicam_nc::MachineScene,
    csv: &str,
    run: &intuicam_nc::RunCheck,
) {
    let trace = intuicam_nc::MachineTrace::parse(csv).unwrap();
    let kin = intuicam_nc::MachineKinematics::MODULATHE_V2_SIM;
    // the first critical finding, or for a clean run the sample nearest the chuck
    let t_hit = run.critical().next().map_or_else(
        || {
            trace
                .samples
                .iter()
                .min_by(|a, b| a.z_mm.total_cmp(&b.z_mm))
                .map_or(0.0, |s| s.t_s)
        },
        |f| f.t_s,
    );
    let t_end = trace.samples.last().map_or(0.0, |s| s.t_s);
    let (t0, t1) = if t_end > 8.0 {
        (t_hit - 2.0, t_hit + 2.0)
    } else {
        (0.0, t_end)
    };
    let watch: Vec<(usize, usize)> = {
        let movers: Vec<usize> = [
            "cross_slide_x/Toolpost60",
            "cross_slide_x/TopPlateGuardLong1",
            "cross_slide_x/TopPlateGuardLong2",
        ]
        .iter()
        .filter_map(|n| scene.find(n))
        .collect();
        let setups: Vec<usize> = scene
            .bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                b.name.starts_with("spindle/chuck") || b.name.starts_with("tailstock/")
            })
            .map(|(i, _)| i)
            .collect();
        movers
            .iter()
            .flat_map(|&a| setups.iter().map(move |&b| (a, b)))
            .collect()
    };
    let mut frames = Vec::new();
    let mut next = t0;
    for s in &trace.samples {
        if s.t_s + 1e-9 < next || s.t_s > t1 {
            continue;
        }
        next = s.t_s + 0.01;
        let pose = kin.pose(s);
        let (mut best, mut pair) = (f64::INFINITY, String::new());
        for &(a, b) in &watch {
            if let Some(d) = scene.distance_at(a, b, pose.x, pose.z) {
                if d.distance < best {
                    best = d.distance;
                    pair = format!("{} / {}", scene.bodies[a].name, scene.bodies[b].name);
                }
            }
        }
        frames.push(serde_json::json!({
            "t": s.t_s, "x": s.x_mm, "z": s.z_mm, "revs": s.spindle_revs, "line": s.line,
            "twin_x": pose.x, "twin_z": pose.z, "d": best, "pair": pair,
        }));
    }
    std::fs::create_dir_all(out).unwrap();
    let json = serde_json::json!({
        "name": case.name,
        "program": case.program,
        "jaw_face_z": kin.jaw_face_z_mm,
        "findings": run.findings,
        "frames": frames,
    });
    std::fs::write(out.join(format!("{}.json", case.name)), json.to_string()).unwrap();
}

/// The C2 shaft's own program on the twin's setup. It runs clean: with the tool tip in the
/// toolpost's chuck-side face (issue #234) the tool always leads the toolpost towards the
/// chuck, so a program the 2D check passes keeps the toolpost off the jaws.
fn c3_clean_case(program: &str) -> C3Case {
    C3Case {
        name: "chamfered_shaft_twin_setup",
        program: program.to_string(),
        expect: None,
    }
}

// Reference: Open CASCADE 8.0.1.1 `BRepExtrema_DistShapeShape` on the ModuLathe B-rep parts
// (`tests/reference/closed_loop/occt_distances.json`, made offline by `occt_distances.py`
// from the part STEP files), 50 poses of slide parts approaching the tailstock and the
// headstock. The C3 check's mesh distance (BVH) agrees within the two
// meshes' chord (0.01 mm each)
// plus 1 µm (the plan's C3 gate).
#[test]
fn mesh_distances_agree_with_open_cascade() {
    let Some(sim) = std::env::var_os("LINUXCNC_LATHE_SIM_DIR").map(PathBuf::from) else {
        eprintln!("skipped C3 distance oracle: set LINUXCNC_LATHE_SIM_DIR for the machine meshes");
        return;
    };
    use intuicam_nc::{MachineBody, MachineScene};
    let refs: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/reference/closed_loop/occt_distances.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let rows = refs["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 50);
    let mut names: Vec<String> = Vec::new();
    for r in rows {
        for k in ["a", "b"] {
            let n = r[k].as_str().unwrap().to_string();
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    let bodies: Vec<MachineBody> = modulathe_parts(&sim, 0.01)
        .iter()
        .filter(|(n, _, _)| names.contains(n))
        .map(|(n, moves, mesh)| MachineBody::new(n.clone(), *moves, mesh))
        .collect();
    assert_eq!(bodies.len(), names.len());
    let scene = MachineScene::new(bodies, &[]);
    let bound = 0.01 + 0.01 + 0.001;
    let mut worst: f64 = 0.0;
    for r in rows {
        let (a, b) = (
            scene.find(r["a"].as_str().unwrap()).unwrap(),
            scene.find(r["b"].as_str().unwrap()).unwrap(),
        );
        let (x, z) = (r["x"].as_f64().unwrap(), r["z"].as_f64().unwrap());
        let want = r["distance"].as_f64().unwrap();
        let got = scene.distance_at(a, b, x, z).unwrap().distance;
        worst = worst.max((got - want).abs());
        assert!(
            (got - want).abs() <= bound,
            "{} / {} at x {x} z {z}: mesh {got:.6} mm, Open CASCADE {want:.6} mm",
            r["a"],
            r["b"]
        );
    }
    eprintln!(
        "mesh vs Open CASCADE over {} poses: worst {:.4} µm (bound {:.0} µm)",
        rows.len(),
        worst * 1e3,
        bound * 1e3
    );
}

/// How far (mm) a run's feed moves left the program's path, and the line where they were
/// furthest off: each feed sample's distance from the nearest of the motions around the line LinuxCNC names (it
/// names the next line from the middle of a blend on).
fn furthest_from_path(
    trace: &intuicam_nc::MachineTrace,
    prog: &intuicam_nc::NcProgram,
    g54: Zr,
) -> (f64, i32) {
    use intuicam_nc::MotionKind;
    let distance = |m: &intuicam_nc::Motion, p: Zr| -> f64 {
        let along = |a: Zr, b: Zr| {
            let (dz, dr) = (b.z - a.z, b.r - a.r);
            let l2 = dz * dz + dr * dr;
            let t = if l2 > 0.0 {
                (((p.z - a.z) * dz + (p.r - a.r) * dr) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            p.distance(Zr::new(a.z + t * dz, a.r + t * dr))
        };
        let MotionKind::Arc {
            clockwise, centre, ..
        } = m.kind
        else {
            return along(m.from, m.to);
        };
        // the sweep from the start in the arc's own sense (G2 clockwise with Z to the
        // right and X up, ISO 841)
        let angle = |q: Zr| (q.r - centre.r).atan2(q.z - centre.z);
        let sense = if clockwise { -1.0 } else { 1.0 };
        let sweep = |q: Zr| (sense * (angle(q) - angle(m.from))).rem_euclid(std::f64::consts::TAU);
        if sweep(p) <= sweep(m.to) {
            (p.distance(centre) - m.from.distance(centre)).abs()
        } else {
            p.distance(m.from).min(p.distance(m.to))
        }
    };
    let mut worst = (0.0_f64, 0);
    for s in &trace.samples {
        // LinuxCNC's motion types 2 (feed) and 3 (arc)
        if s.line <= 0 || !matches!(s.motion_type, 2 | 3) {
            continue;
        }
        let p = Zr::new(s.z_mm - g54.z, s.x_mm - g54.r);
        let line = usize::try_from(s.line).unwrap();
        let at = prog.motions.partition_point(|m| m.line < line);
        let end = prog.motions.partition_point(|m| m.line <= line);
        let near = &prog.motions[at.saturating_sub(2)..(end + 2).min(prog.motions.len())];
        let d = near
            .iter()
            .map(|m| distance(m, p))
            .fold(f64::INFINITY, f64::min);
        if d > worst.0 {
            worst = (d, s.line);
        }
    }
    worst
}

// Reference: LinuxCNC's own trajectory of the posted programs (`tests/reference/SOURCE.md`,
// "playback"), against the path the program's words describe. The bound is the last digit
// of those words, 1 µm: a run that leaves the path by less cuts what the program says.
// With `G64 P0.001` LinuxCNC left arcs before a tangent line by up to 15 µm (#467).
#[test]
fn recorded_playback_runs_stay_on_the_programmed_path() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/playback");
    for stem in [
        "collar_shaft",
        "threaded_sleeve",
        "recessed_disc",
        "thin_pin",
    ] {
        let program = std::fs::read_to_string(root.join(format!("{stem}.ngc"))).unwrap();
        let prog = read(&program, Dialect::LinuxCnc).unwrap();
        let g54 = std::fs::read_to_string(root.join(format!("{stem}.g54"))).unwrap();
        let g54: Vec<f64> = g54.split_whitespace().map(|v| v.parse().unwrap()).collect();
        let csv = gunzip(&root.join(format!("{stem}.csv.gz")));
        let trace = intuicam_nc::MachineTrace::parse(&csv).unwrap();
        let (d, line) = furthest_from_path(&trace, &prog, Zr::new(g54[0], g54[1]));
        eprintln!(
            "{stem}: furthest from the path {:.2} µm, line {line}",
            d * 1e3
        );
        assert!(
            d <= 0.001,
            "{stem}: LinuxCNC left the path by {d} mm at line {line}"
        );
    }
}

// Machining playback P0 (docs/plans/machining-playback.md): when each program line
// starts on the timeline against LinuxCNC's `motion.program-line` on runs recorded at
// 100 % feed (output only).
// Reference: LinuxCNC's trajectory planner, recorded with linuxcnc-lathe-sim at the commit
// pinned in CI (tests/reference/SOURCE.md, "Playback timing"); the timeline uses the sim's
// own axis limits and spindle ramp from its INI, and the ModuLathe's own tool changer: a
// one-tool block reloaded by hand during the `M0` before each `M6` (the sim acknowledges
// both at once), so the hand changes' 60 s must stay off the clock (#378).
#[test]
fn recorded_playback_line_times_match_linuxcnc() {
    let Some(sim) = sim_repo_dir() else {
        eprintln!("skipping: LINUXCNC_LATHE_SIM_DIR not set");
        return;
    };
    let ini = parse_ini_file(&sim_ini_path(&sim, "modulathe-v2"));
    let ramp = ini.get_f64("SPINDLE_SIM", "RAMP_RPM_PER_S").unwrap();
    let mut machine = ini.to_machine_profile("modulathe-v2", None).unwrap();
    let modulathe = intuicam_tooling::MachineProfile::modulathe_v2();
    machine.tool_changer = modulathe.tool_changer;
    machine.tool_change_time = modulathe.tool_change_time;
    assert!(machine.tool_change_time > 0.0);
    let mut dynamics = machine.dynamics.expect("modulathe-v2 axis dynamics");
    dynamics.spindle_accel_rpm_s = ramp;
    machine.dynamics = Some(dynamics);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/playback");
    for stem in ["collar_shaft", "threaded_sleeve", "recessed_disc"] {
        let program = std::fs::read_to_string(root.join(format!("{stem}.ngc"))).unwrap();
        let trace = intuicam_nc::MachineTrace::parse(&gunzip(&root.join(format!("{stem}.csv.gz"))))
            .unwrap();
        let trace = trace.with_labels_aligned(trace.label_lead());
        let prog = read(&program, Dialect::LinuxCnc).unwrap();
        let tl = intuicam_nc::Timeline::from_program(&prog, &machine);
        let t0 = trace.samples.first().unwrap().t_s;
        let run_s = trace.samples.last().unwrap().t_s - t0;
        // (line, LinuxCNC start, timeline start), in the order LinuxCNC ran them
        let mut seen = std::collections::BTreeSet::new();
        let mut lines: Vec<(usize, f64, f64)> = Vec::new();
        for s in &trace.samples {
            if s.line <= 0 || !seen.insert(s.line) {
                continue;
            }
            if let Some(t_tl) = tl.line_start_s(s.line as usize) {
                lines.push((s.line as usize, s.t_s - t0, t_tl));
            }
        }
        // LinuxCNC's planner joins a short or collinear line to the one before it
        // (G64 P blending), and `motion.program-line` then names the later line for
        // both: it starts long before the earlier line could end. Such a line is not
        // compared; the line after it is.
        let mut joined = Vec::new();
        let mut worst = (0.0_f64, 0usize);
        for w in lines.windows(2) {
            let ((_, l0, t0_), (line, l1, t1)) = (w[0], w[1]);
            if t1 - t0_ > 0.2 && l1 - l0 < 0.5 * (t1 - t0_) {
                joined.push(line);
                continue;
            }
            let d = l1 - t1;
            if std::env::var_os("INTUICAM_PLAYBACK_LINES").is_some() {
                eprintln!("{stem} line {line} lcnc {l1:.3} timeline {t1:.3} d {d:+.3}");
            }
            if d.abs() > worst.0.abs() {
                worst = (d, line);
            }
        }
        eprintln!(
            "{stem}: {} lines, joined by LinuxCNC {joined:?}; run {run_s:.3} s, timeline {:.3} s; \
             worst line {} {:+.3} s",
            lines.len(),
            tl.total_s(),
            worst.1,
            worst.0
        );
        assert!(
            lines.len() > 50,
            "{stem}: only {} lines matched",
            lines.len()
        );
        assert!(joined.len() <= 3, "{stem}: LinuxCNC joined {joined:?}");
        // The run's length within 0.5 %.
        assert!(
            (run_s - tl.total_s()).abs() <= 0.005 * run_s,
            "{stem}: run {run_s} s, timeline {} s",
            tl.total_s()
        );
        // Every line within 1.1 s: LinuxCNC starts from where the sim's machine stands
        // and ramps the spindle during that first rapid, which the program does not say
        // (about 1 s on the collar shaft); after the first feed the lines agree within
        // 0.4 s.
        assert!(
            worst.0.abs() <= 1.1,
            "{stem}: line {} off by {} s",
            worst.1,
            worst.0
        );
    }
}

// Machining playback P4 (docs/plans/machining-playback.md): the readback's critical
// findings located on the timeline land on the line each sabotage program breaks.
// Reference: the closed-loop C3 corpus, whose collisions are built in by construction at
// the line marked `(EXPECT)` (closed forms in `c3_corpus`); the clean C2 program has none.
#[test]
fn playback_locates_the_sabotage_on_its_line() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/closed_loop");
    let (p, machine) = c2_part();
    let prog = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let table = tool_entries(&prog);
    for (name, expect) in [
        (
            "toolpost_into_jaws",
            Some(intuicam_nc::LocatedKind::IntoChuck),
        ),
        (
            "rapid_tool_into_jaw",
            Some(intuicam_nc::LocatedKind::IntoChuck),
        ),
        (
            "rapid_into_bar",
            Some(intuicam_nc::LocatedKind::RapidThroughMaterial),
        ),
        (
            "feed_with_spindle_stopped",
            Some(intuicam_nc::LocatedKind::Gouge),
        ),
        // the 2D section cannot see the cross slide: that one is the 3D run check's (C3)
        ("cross_slide_into_tailstock", None),
        ("chamfered_shaft_twin_setup", None),
    ] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.ngc"))).unwrap();
        let read_back = read(&text, Dialect::LinuxCnc).unwrap();
        let tl = intuicam_nc::Timeline::from_program(&read_back, &machine);
        let located = tl.locate(&p, &table, 0.0);
        eprintln!("{name}: {located:?}");
        // the readback's simulation tells whether there is anything to locate
        let whole =
            intuicam_nc::check(&p, &text, Dialect::LinuxCnc, &machine, &table, 0.0).verification;
        assert_eq!(
            intuicam_nc::LocatedKind::any_in(&whole.unwrap(), 0.0),
            !located.is_empty(),
            "{name}: {located:?}"
        );
        match expect {
            Some(kind) => {
                let line = expect_line(&text) as usize;
                let l = located
                    .iter()
                    .find(|l| l.kind == kind)
                    .unwrap_or_else(|| panic!("{name}: no {kind:?} in {located:?}"));
                assert_eq!(
                    l.line, line,
                    "{name}: {kind:?} at line {}, expected {line}",
                    l.line
                );
                assert!((l.t_s - tl.line_start_s(line).unwrap()).abs() < 1e-9);
                // nothing is located before the sabotage
                assert!(
                    located.iter().all(|l| l.line >= line),
                    "{name}: {located:?}"
                );
            }
            None if name == "chamfered_shaft_twin_setup" => {
                assert!(located.is_empty(), "{name}: {located:?}");
            }
            None => {}
        }
    }
}
