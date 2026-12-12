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
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, ThreadRequest};
use intuicam_geom::{mesh::revolve, Frame, Zr};
use intuicam_nc::{
    check_limits, estimate_cycle_time, read, simulate_probe, Dialect, MachineSetup, ProbeError,
    ProbeKind, ProbeState, ProbeSurface, ProbeWorld, ToolOffset, WorkpieceOdProbe, WorkpieceZProbe,
};
use intuicam_post::{post, Dialect as PostDialect, PostOptions};
use intuicam_tooling::{
    builtin_material, generate_sim_ini, LinuxCncIni, MachineProfile, MetricThread, Quality,
    SimIniOptions, ToolLibrary,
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
        tools: &ToolLibrary::default_lathe(),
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
    assert_eq!(nc.path_tolerance_mm, Some(0.001));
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
    assert!(
        (got_r - want_r).abs() <= 1e-4 * want_r,
        "removed {got_r} vs {want_r}"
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
