//! The command line on the sample STEP part.
//!
//! Reference: the part's drawing (`intuicam_cam::samples::collar_shaft_section`: Ø30 ×
//! 60, Ø12 blind bore, 3 mm groove), and composition: the program written must be the
//! one `intuicam-project` posts for the same file and settings, whose G-code is checked
//! against LinuxCNC's interpreter in `intuicam-post/tests/post.rs`.

use std::path::PathBuf;
use std::process::Command;

use intuicam_post::Dialect;
use intuicam_project::{Job, Settings};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn out_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli");
    std::fs::create_dir_all(&d).unwrap();
    d
}

// Reference: the seller's table of set 2133 lists no drill and a parting tool for small
// bars, so on the lathe planned with it the Ø12 bore is not opened. The Intui lathe, the default,
// comes with its own set, whose Ø10.2 drill and boring bar open it (IntuiLATHE
// `mechanics/params/tools.yaml`).
#[test]
fn a_machine_is_planned_with_its_own_tools() {
    let step = root().join("assets/models/collar_shaft.step");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("T7  is-bore"), "{stdout}");
    assert!(!stdout.contains("no drill in the library"), "{stdout}");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap()])
        .args(["--machine", "modulathe-v2"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("T1  sclcr-1212"), "{stdout}");
    assert!(
        stdout.contains("T7  qa-1212"),
        "groove with the parting blade:\n{stdout}"
    );
    assert!(stdout.contains("no drill in the library"), "{stdout}");
    let bad = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--tools", "nope"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown tool library 'nope'"));
}

#[test]
fn plans_the_sample_step_part() {
    let step = root().join("assets/models/collar_shaft.step");
    let dir = out_dir();
    let (ngc, tbl, proj) = (
        dir.join("a.ngc"),
        dir.join("tool.tbl"),
        dir.join("a.intui"),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args([
            "plan",
            step.to_str().unwrap(),
            "--tools",
            "generic-25mm",
            "--dialect",
            "linuxcnc",
            "--ra",
            "1.6",
        ])
        .arg("-o")
        .arg(&ngc)
        .arg("--tool-table")
        .arg(&tbl)
        .arg("--project")
        .arg(&proj)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    print!("{stdout}");
    assert!(stdout.contains("Ø30.000 × 60.000 mm"), "{stdout}");
    for op in ["Facing", "Drilling", "Grooving", "Parting off"] {
        assert!(stdout.contains(op), "{op} missing:\n{stdout}");
    }
    assert!(!stdout.contains("warning"), "{stdout}");

    // the same program as the library posts
    let bytes = std::fs::read(&step).unwrap();
    let model = intuicam_io::read_model("collar_shaft.step", &bytes).unwrap();
    let mut job = Job::new(Settings {
        tools: intuicam_tooling::ToolLibrary::default_lathe(),
        ..Settings::for_new_part()
    });
    job.set_part_with_faces("collar_shaft", model.merged(), model.faces.clone());
    job.settings.dialect = Some(Dialect::LinuxCnc);
    job.settings.post.program_name = "COLLAR_SHAFT".into();
    let program = job.program().unwrap();
    assert_eq!(std::fs::read_to_string(&ngc).unwrap(), program.text);
    assert_eq!(
        std::fs::read_to_string(&tbl).unwrap(),
        program.linuxcnc_tool_table()
    );

    // the saved part gives the same program, with nothing else said
    let again = dir.join("again.ngc");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .arg("plan")
        .arg(&proj)
        .arg("-o")
        .arg(&again)
        .output()
        .unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(std::fs::read_to_string(&again).unwrap(), program.text);
}

#[test]
fn unknown_material_is_reported() {
    let step = root().join("assets/models/collar_shaft.step");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--material", "unobtainium"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown material"));
}

#[test]
fn threads_are_cut_as_requested() {
    let step = root().join("assets/models/collar_shaft.step");
    let nc = out_dir().join("t.nc");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--thread", "M20x1.5"])
        .args(["--tools", "generic-25mm"])
        .arg("-o")
        .arg(&nc)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(stdout.contains("Threading"), "{stdout}");
    assert!(!stdout.contains("warning"), "{stdout}");

    // the program the library posts with the thread in the settings
    let bytes = std::fs::read(&step).unwrap();
    let model = intuicam_io::read_model("collar_shaft.step", &bytes).unwrap();
    let mut job = Job::new(Settings {
        tools: intuicam_tooling::ToolLibrary::default_lathe(),
        ..Settings::for_new_part()
    });
    job.set_part_with_faces("collar_shaft", model.merged(), model.faces.clone());
    job.settings.post.program_name = "COLLAR_SHAFT".into();
    job.settings.threads.push(intuicam_cam::ThreadRequest {
        thread: intuicam_tooling::MetricThread::parse("M20x1.5", false).unwrap(),
        length: None,
    });
    assert_eq!(
        std::fs::read_to_string(&nc).unwrap(),
        job.program().unwrap().text
    );

    // a designation that is not ISO 965-1's is refused with its reason
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--thread", "20x1.5"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--thread: '20x1.5' is not"));
}

#[test]
fn internal_threads_are_cut_as_requested() {
    // the threaded sleeve (`intuicam_cam::samples::threaded_sleeve_section`): an
    // internal M24×1.5 in its Ø22.376 bore (D1, ISO 724), an undercut behind it
    let step = root().join("assets/models/threaded_sleeve.step");
    let nc = out_dir().join("sleeve.ngc");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--thread", "M24x1.5-6H"])
        .args(["--tools", "generic-25mm"])
        .args(["--dialect", "linuxcnc", "--g76"])
        .arg("-o")
        .arg(&nc)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("id-thread-60"), "{stdout}");
    assert!(stdout.contains("id-groove-3"), "{stdout}");
    assert!(!stdout.contains("warning"), "{stdout}");

    // the same program as the library posts, checked against LinuxCNC in intuicam-post
    let bytes = std::fs::read(&step).unwrap();
    let model = intuicam_io::read_model("threaded_sleeve.step", &bytes).unwrap();
    let mut job = Job::new(Settings {
        tools: intuicam_tooling::ToolLibrary::default_lathe(),
        ..Settings::for_new_part()
    });
    job.set_part_with_faces("threaded_sleeve", model.merged(), model.faces.clone());
    job.settings.dialect = Some(Dialect::LinuxCnc);
    job.settings.post.program_name = "THREADED_SLEEVE".into();
    job.settings.post.linuxcnc_g76 = true;
    job.settings.threads.push(intuicam_cam::ThreadRequest {
        thread: intuicam_tooling::MetricThread::parse("M24x1.5-6H", true).unwrap(),
        length: None,
    });
    let program = job.program().unwrap().text.clone();
    assert_eq!(std::fs::read_to_string(&nc).unwrap(), program);
    assert_eq!(program.lines().filter(|l| l.starts_with("G76")).count(), 1);
}

#[test]
fn arcs_can_be_turned_off() {
    // the arcs themselves are checked against LinuxCNC in intuicam-post/tests/post.rs
    let step = root().join("assets/models/collar_shaft.step");
    let run = |extra: &[&str], out: &str| {
        let nc = out_dir().join(out);
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
            .args(extra)
            .arg("-o")
            .arg(&nc)
            .output()
            .unwrap();
        (o, std::fs::read_to_string(&nc).unwrap_or_default())
    };
    let arcs = |t: &str| {
        t.lines()
            .filter(|l| l.starts_with("G02") || l.starts_with("G03"))
            .count()
    };
    let (o, with) = run(&[], "arcs.nc");
    assert!(o.status.success() && arcs(&with) > 0);
    let (o, without) = run(&["--arc-tolerance", "0"], "lines.nc");
    assert!(o.status.success() && arcs(&without) == 0);
    assert!(without.lines().count() > with.lines().count());
    let (o, _) = run(&["--arc-tolerance=-1"], "bad.nc");
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--arc-tolerance"));
}

#[test]
fn toleranced_diameters_are_finished_to_the_middle_of_their_zone() {
    // Reference: DIN EN ISO 286-2:2019-09 Table 22: Ø20 h6 = 0/−0.013 mm, so the
    // middle is Ø19.9935. The feed marks may take a third of the zone (4.33 µm on the
    // diameter), so the pass runs half of that below the middle: Ø19.9913 (#448). The
    // plan itself is checked in
    // intuicam-cam/tests/plan.rs
    let step = root().join("assets/models/collar_shaft.step");
    let run = |extra: &[&str], out: &str| {
        let nc = out_dir().join(out);
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            // pinned to the Fanuc machine: the assertions read its upper-case comments
            .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
            .args(["--machine", "generic-fanuc"])
            .args(extra)
            .arg("-o")
            .arg(&nc)
            .output()
            .unwrap();
        (o, std::fs::read_to_string(&nc).unwrap_or_default())
    };
    let (o, fit) = run(&["--fit", "Ø20 h6", "--fit", "25h7"], "fit.nc");
    assert!(o.status.success());
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(
        stdout.contains("Ø25 h7: no Ø25.000 cylinder outside"),
        "{stdout}"
    );
    assert!(fit.contains("ISO 286> TO D19.9913"), "{fit}");
    let (_, plain) = run(&[], "nofit.nc");
    assert_ne!(fit, plain);
    let (o, _) = run(&["--fit", "Ø20 x6"], "badfit.nc");
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--fit"));
}

#[test]
fn tolerance_classes_in_the_file_are_used() {
    // Reference: tests/reference/step/collar_shaft_fits_occt.step, Ø20 h6 and Ø12 H7
    // written by Open CASCADE's AP242 GD&T writer; ISO 286-2 Tables 22, 6 and 21 (g6 at
    // Ø20: −0.020/−0.007, middle Ø19.9865). The passes run a sixth of the zone off the
    // middle, half the height the feed marks may have: Ø19.9913, Ø12.0120, Ø19.9843 (#448)
    let step = root().join("tests/reference/step/collar_shaft_fits_occt.step");
    let run = |extra: &[&str], out: &str| {
        let nc = out_dir().join(out);
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            // pinned to the Fanuc machine: the assertions read its upper-case comments
            .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
            .args(["--machine", "generic-fanuc"])
            .args(extra)
            .arg("-o")
            .arg(&nc)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        (
            String::from_utf8_lossy(&o.stdout).to_string(),
            std::fs::read_to_string(&nc).unwrap(),
        )
    };
    let (stdout, nc) = run(&[], "pmi.nc");
    assert!(
        stdout.contains("fit       Ø20 h6 (from the file)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("fit       Ø12 H7 (from the file)"),
        "{stdout}"
    );
    assert!(
        nc.contains("TO D19.9913") && nc.contains("TO D12.0120"),
        "{nc}"
    );
    // a class on the command line replaces the file's on that diameter
    let (_, nc) = run(&["--fit", "Ø20 g6"], "pmi_g6.nc");
    assert!(
        nc.contains("TO D19.9843") && !nc.contains("TO D19.9913"),
        "{nc}"
    );
    assert!(nc.contains("TO D12.0120"));
}

#[test]
fn plans_with_linuxcnc_machine_ini() {
    // Reference: LinuxCNC INI configuration (`[TRAJ] LINEAR_UNITS = inch`,
    // `[AXIS_X]` / `[AXIS_Z]` soft limits, ISO 31-1 25.4 mm/in).
    let dir = out_dir();
    let ini = dir.join("sim_lathe.ini");
    std::fs::write(
        &ini,
        "\
[EMC]
MACHINE = Sim-Lathe-CLI
[DISPLAY]
LATHE = 1
[TRAJ]
COORDINATES = X Z
LINEAR_UNITS = inch
MAX_LINEAR_VELOCITY = 2.0
[EMCIO]
TOOL_CHANGE_POSITION = 2.0 0.0 1.0
[SPINDLE_0]
MAX_FORWARD_VELOCITY = 2800
[AXIS_X]
MIN_LIMIT = -1.0
MAX_LIMIT = 10.0
[AXIS_Z]
MIN_LIMIT = -18.0
MAX_LIMIT = 2.0
",
    )
    .unwrap();
    let step = root().join("assets/models/collar_shaft.step");
    let nc = dir.join("from_ini.ngc");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
        .arg("--machine-ini")
        .arg(&ini)
        .arg("-o")
        .arg(&nc)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let text = std::fs::read_to_string(&nc).unwrap();
    assert!(text.contains("G7"), "LinuxCNC dialect expected: {text}");
}

#[test]
fn plans_with_linuxcnc_machine_ini_include() {
    let dir = out_dir();
    let inc = dir.join("common_lathe.inc");
    std::fs::write(
        &inc,
        "\
[DISPLAY]
LATHE = 1
[TRAJ]
COORDINATES = X Z
LINEAR_UNITS = mm
MAX_LINEAR_VELOCITY = 30.0
[EMCIO]
TOOL_CHANGE_POSITION = 60.0 0.0 40.0
[SPINDLE_0]
MAX_FORWARD_VELOCITY = 2500
[AXIS_X]
MIN_LIMIT = -10.0
MAX_LIMIT = 140.0
[AXIS_Z]
MIN_LIMIT = -260.0
MAX_LIMIT = 40.0
",
    )
    .unwrap();
    let ini = dir.join("parent_lathe.ini");
    std::fs::write(
        &ini,
        "\
[EMC]
MACHINE = Included-Lathe-CLI
#INCLUDE common_lathe.inc
",
    )
    .unwrap();
    let step = root().join("assets/models/collar_shaft.step");
    let nc = dir.join("from_included_ini.ngc");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
        .arg("--machine-ini")
        .arg(&ini)
        .arg("-o")
        .arg(&nc)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let text = std::fs::read_to_string(&nc).unwrap();
    assert!(text.contains("Included-Lathe-CLI"), "{text}");
    assert!(text.contains("G7"), "{text}");
}

#[test]
fn plans_tube_stock_and_exports_step_nc() {
    let dir = out_dir();
    let step = root().join("assets/models/threaded_sleeve.step");
    let stpnc = dir.join("sleeve_tube.stpnc");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args([
            "plan",
            step.to_str().unwrap(),
            "--tools",
            "generic-25mm",
            "--stock-form",
            "tube",
            "--stock-diameter",
            "40",
            "--stock-inner-diameter",
            "16",
            "--step-nc",
        ])
        .arg(&stpnc)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("tube (ID 16.0 mm)"), "{stdout}");
    assert!(
        !stdout.contains(" Drill "),
        "pre-drilled tube should skip center drilling:\n{stdout}"
    );
    let p21 = std::fs::read_to_string(&stpnc).unwrap();
    assert!(p21.starts_with("ISO-10303-21;"), "{p21}");
    assert!(p21.contains("TURNING_SCHEMA"), "{p21}");
    assert!(p21.contains("MACHINING_WORKINGSTEP"), "{p21}");
}

#[test]
fn plans_multi_setup_two_and_exports_g54_g55_and_step_nc() {
    let dir = out_dir();
    let step = root().join("assets/models/collar_shaft.step");
    let ngc_op1 = dir.join("collar.ngc");
    let ngc_op2 = dir.join("collar_op2.ngc");
    let stpnc = dir.join("collar_multi.stpnc");
    let json = dir.join("collar_multi.json");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args([
            "plan",
            step.to_str().unwrap(),
            "--tools",
            "generic-25mm",
            "--multi-setup",
            "two",
            "-o",
        ])
        .arg(&ngc_op1)
        .arg("--step-nc")
        .arg(&stpnc)
        .arg("--json")
        .arg(&json)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("G54") && stdout.contains("G55"), "{stdout}");
    let g54 = std::fs::read_to_string(&ngc_op1).unwrap();
    let g55 = std::fs::read_to_string(&ngc_op2).unwrap();
    assert!(g54.contains("G54"), "{g54}");
    assert!(g55.contains("G55"), "{g55}");
    let p21 = std::fs::read_to_string(&stpnc).unwrap();
    assert!(
        p21.contains("WORKPLAN_SETUP_1") && p21.contains("WORKPLAN_SETUP_2"),
        "{p21}"
    );
    assert!(json.exists());
}

// Reference: none outside (a flag of this program); regression. The sample's Ø32 bar is
// deeper than the Paulimot blade reaches: by default it is parted partway and says so,
// with --no-partial-parting the old "not cut off" refusal returns.
#[test]
fn partial_parting_can_be_turned_off() {
    let step = root().join("assets/models/collar_shaft.step");
    let run = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap()])
            .args(extra)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let on = run(&[]);
    assert!(on.contains("PARTIAL PARTING"), "{on}");
    let json = out_dir().join("partial.json");
    run(&["--json", json.to_str().unwrap()]);
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    assert!(v["partial_parting"]["web_diameter"].is_number());
    let off = run(&["--no-partial-parting"]);
    assert!(!off.contains("PARTIAL PARTING"), "{off}");
    assert!(off.contains("the part is not cut off"), "{off}");
}

#[test]
fn stock_diameter_that_is_not_a_size_is_refused() {
    // Reference: none (input validation; regression for #305, where `nan` and `inf`
    // panicked in the polygon arithmetic). The pattern is the other size options.
    let step = root().join("assets/models/collar_shaft.step");
    for bad in ["nan", "inf", "0", "1e308"] {
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--stock-diameter", bad])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success(), "{bad} accepted");
        assert!(!stderr.contains("panicked"), "{bad}: {stderr}");
        assert!(stderr.contains("stock"), "{bad}: {stderr}");
    }
}

#[test]
fn roughness_that_is_not_a_roughness_is_refused() {
    // Reference: ISO 21920-2, Ra is a positive quantity (regression for #296: `nan`
    // and `0` were accepted and `-1` read as an unknown flag).
    let step = root().join("assets/models/collar_shaft.step");
    for bad in ["nan", "0", "-1", "inf"] {
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--ra", bad])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success(), "{bad} accepted");
        assert!(
            stderr.contains("--ra:") && stderr.contains("positive roughness"),
            "{bad}: {stderr}"
        );
    }
}

#[test]
fn a_cylinder_carries_one_thread() {
    // Reference: ISO 965-1 / ISO 261, one designation per threaded feature (#301): the
    // same thread twice is cut once, another pitch on the same cylinder replaces it.
    let step = root().join("assets/models/collar_shaft.step");
    let run = |threads: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_intuicam"));
        c.args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"]);
        for t in threads {
            c.args(["--thread", t]);
        }
        let o = c.output().unwrap();
        let stdout = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(o.status.success(), "{stdout}");
        stdout
    };
    let ops = |s: &str| s.lines().filter(|l| l.contains("Threading")).count();
    let twice = run(&["M20x1.5-6g", "M20x1.5-6g"]);
    assert_eq!(ops(&twice), 1, "{twice}");
    assert!(
        twice.contains("asked twice for the same cylinder"),
        "{twice}"
    );
    let other = run(&["M20x1.5", "M20x1"]);
    assert_eq!(ops(&other), 1, "{other}");
    assert!(other.contains("M20x1-6g replaces M20x1.5-6g"), "{other}");
}

// Reference: `intuicam-project`'s `Job::manifest` (itself checked against the release
// gate in `tests/handoff.rs`) and FIPS 180-4 for the digest: the manifest the CLI
// writes must name the program file it wrote, by its SHA-256, and clear it.
#[test]
fn writes_the_job_for_the_machine_screen() {
    let step = root().join("assets/models/collar_shaft.step");
    let dir = out_dir().join("job");
    std::fs::create_dir_all(&dir).unwrap();
    let (ngc, job) = (dir.join("c.ngc"), dir.join("c.intuijob"));
    for multi in ["off", "two"] {
        let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--multi-setup", multi])
            .arg("--output")
            .arg(&ngc)
            .arg("--job")
            .arg(&job)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let m = intuicam_job::Manifest::from_json(&std::fs::read_to_string(&job).unwrap()).unwrap();
        let files: Vec<&str> = m.setups.iter().map(|s| s.program.file.as_str()).collect();
        let want: &[&str] = if multi == "off" {
            &["c.ngc"]
        } else {
            &["c.ngc", "c_op2.ngc"]
        };
        assert_eq!(files, want);
        for s in &m.setups {
            let bytes = std::fs::read(dir.join(&s.program.file)).unwrap();
            assert_eq!(s.program.sha256, intuicam_job::sha256_hex(&bytes));
            assert!(m.gate(&s.program.file, &bytes).is_some());
        }
    }
    // the manifest names programs by file name, so it must lie beside them
    let other = out_dir().join("elsewhere.intuijob");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap(), "--output"])
        .arg(&ngc)
        .arg("--job")
        .arg(&other)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("must be in the folder"));
}

// Reference: the CLI's own hand-off output (`plan --output --job`, checked above against
// the manifest's SHA-256 and gate) for the same part and settings (issue #353). What the
// app exports through `Job::machine_files` must be byte for byte the same files.
#[test]
fn the_app_export_writes_what_the_cli_writes() {
    // a part that needs two setups (as in intuicam-project's tests/setups.rs): Ø20 × 15,
    // a Ø36 collar over z ∈ [-35, -15] and Ø24 × 15 behind it, as an STL
    let p = intuicam_geom::Zr::new;
    let section = [
        p(0.0, 0.0),
        p(0.0, 10.0),
        p(-15.0, 10.0),
        p(-15.0, 18.0),
        p(-35.0, 18.0),
        p(-35.0, 12.0),
        p(-50.0, 12.0),
        p(-50.0, 0.0),
    ];
    let mesh = intuicam_geom::mesh::revolve(&section, 96, &intuicam_geom::Frame::WORLD);
    let stl = out_dir().join("double_ended.stl");
    std::fs::write(&stl, intuicam_io::stl::write_stl("double_ended", &mesh)).unwrap();
    let mut two = 0;
    let model = |name: &str| root().join("assets/models").join(name);
    for (part, step, separately) in [
        ("collar_shaft", model("collar_shaft.step"), false),
        ("collar_shaft", model("collar_shaft.step"), true),
        ("threaded_sleeve", model("threaded_sleeve.step"), false),
        ("double_ended", stl, false),
    ] {
        let bytes = std::fs::read(&step).unwrap();
        let file = step.file_name().unwrap().to_str().unwrap();
        let model = intuicam_io::read_model(file, &bytes).unwrap();
        let mut job = Job::new(Settings {
            tools: intuicam_tooling::ToolLibrary::default_lathe(),
            ..Settings::for_new_part()
        });
        job.set_part_with_faces(part, model.merged(), model.faces.clone());
        job.settings.dialect = Some(Dialect::LinuxCnc);
        job.settings.post.program_name = part.to_uppercase();
        job.settings.part_off_separately = separately;
        let multi = if job.has_second_setup() {
            "auto"
        } else {
            "off"
        };
        let files = job.machine_files("m").unwrap();

        let dir = out_dir().join(format!("machine-files-{part}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
            .args(["--dialect", "linuxcnc", "--multi-setup", multi])
            .args(separately.then_some("--part-off-separately"))
            .arg("--output")
            .arg(dir.join("m.ngc"))
            .arg("--job")
            .arg(dir.join("m.intuijob"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let mut written: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        written.sort();
        let mut names: Vec<String> = files.iter().map(|(f, _)| f.clone()).collect();
        names.sort();
        assert_eq!(names, written, "{part} ({multi})");
        for (file, text) in &files {
            assert_eq!(
                &std::fs::read_to_string(dir.join(file)).unwrap(),
                text,
                "{part}: {file}"
            );
        }
        if separately {
            assert_eq!(files.len(), 3, "{part}: two programs and the job");
        }
        if multi == "auto" {
            assert_eq!(files.len(), 3, "{part}: two programs and the job");
            two += 1;
        }
    }
    assert_eq!(two, 1, "the double-ended shaft is made in two setups");
}

// Reference: the part's STEP file (docs/scan-profile.md, "Where the scan has to stop"):
// form and run-out tolerances on both Ø20 and the Ø30, which is their datum.
#[test]
fn lists_the_stops_of_the_scan() {
    let step = root().join("tests/reference/step/collar_shaft_gdt_occt.step");
    let json = out_dir().join("stops.json");
    let run = |more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["scan-stops", step.to_str().unwrap()])
            .args(more)
            .output()
            .unwrap()
    };
    let out = run(&["--report", json.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert_eq!(stdout.matches("on Ø30.000").count(), 3, "{stdout}");
    let stops: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 9);
    // the chuck hides the Ø30
    let out = run(&["--back-limit", "-29"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(stdout.matches("not served").count(), 3, "{stdout}");
    assert!(!run(&["--scan-rpm", "0"]).status.success());
}

// Reference: tests/reference/scan (IntuiSCAN's simulation, Ø20 made 12 µm over): out of
// ISO 286 h6 (0/−13 µm), inside ISO 2768-m (±0.2 mm).
#[test]
fn compares_a_simulated_scan_with_the_part() {
    let step = root().join("assets/models/collar_shaft.step");
    let scan = root().join("tests/reference/scan/collar_shaft_profile.json");
    let (svg, json) = (out_dir().join("scan.svg"), out_dir().join("scan.json"));
    let run = |scan: &std::path::Path, more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["compare-scan", step.to_str().unwrap()])
            .args(["--profile", scan.to_str().unwrap()])
            .args(more)
            .output()
            .unwrap()
    };
    let out = run(
        &scan,
        &[
            "--fit",
            "Ø20 h6",
            "--svg",
            svg.to_str().unwrap(),
            "--report",
            json.to_str().unwrap(),
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(4), "{stdout}");
    assert_eq!(stdout.matches("OUT OF TOLERANCE").count(), 1, "{stdout}");
    assert!(stdout.contains("SIMULATED"), "{stdout}");
    assert!(stdout.contains("21 flagged by the scanner"), "{stdout}");
    let picture = std::fs::read_to_string(&svg).unwrap();
    assert!(picture.ends_with("</svg>") && picture.contains("SIMULATED"));
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    assert_eq!(report["diameters"][0]["decision"], "NonConform");

    let out = run(&scan, &[]);
    assert_eq!(out.status.code(), Some(0));

    let other = out_dir().join("not-a-profile.json");
    std::fs::write(&other, r#"{"format": "intuiscan-calib-v1"}"#).unwrap();
    let out = run(&other, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("intuiscan-calib-v1"));
}

// Reference: as above for the decisions (ISO 14253-1, ISO 14405-1). The folder mode has no
// outside reference; its part is a regression test.
#[test]
fn writes_a_measurement_report_for_every_scan() {
    let step = root().join("assets/models/collar_shaft.step");
    let scan = root().join("tests/reference/scan/collar_shaft_profile.json");
    let dir = out_dir().join("scans");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let header = dir.join("report.toml");
    std::fs::write(&header, "owner = \"Workshop\"\ncustomer = \"Müller\"\n").unwrap();
    let run = |more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["measurement-report", step.to_str().unwrap()])
            .args(["--fit", "Ø20 h6", "--simulated"])
            .args(["--header", header.to_str().unwrap()])
            .args(more)
            .output()
            .unwrap()
    };
    let (pdf, data) = (dir.join("one.pdf"), dir.join("one.data"));
    let hand = dir.join("hand.list");
    std::fs::write(
        &hand,
        r#"[{"characteristic": 10, "nominal": 60, "readings": [60.02], "uncertainty": 0.03, "instrument": "caliper 7"}]"#,
    )
    .unwrap();
    let one = [
        "--profile",
        scan.to_str().unwrap(),
        "--pdf",
        pdf.to_str().unwrap(),
        "--data",
        data.to_str().unwrap(),
        "--hand",
        hand.to_str().unwrap(),
        "--serial",
        "0815",
    ];
    let out = run(&one);
    // the front Ø20 is 12 µm too large
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(v["header"]["customer"], "Müller");
    assert_eq!(v["header"]["serial"], "0815");
    assert_eq!(v["items"][1]["decision"], "NonConform");
    assert_eq!(v["items"][9]["decision"], "Conform");

    // every scan of a folder gets its report, once; what is no scan is named
    for n in ["part-1", "part-2"] {
        std::fs::copy(&scan, dir.join(n).with_extension("json")).unwrap();
    }
    let watch = ["--watch", dir.to_str().unwrap(), "--once"];
    let out = run(&watch);
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .matches("wrote ")
            .count(),
        2
    );
    assert!(dir.join("part-1.pdf").exists() && dir.join("part-2.pdf").exists());
    std::fs::write(dir.join("other.json"), "{}").unwrap();
    let out = run(&watch);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stdout).contains("wrote "));
    assert!(String::from_utf8_lossy(&out.stderr).contains("other.json"));
}

// Reference: `docs/rework.md`: whether the part is hollow has to be said, and a wall the
// cut would bend past its strength (`intuicam_tooling::wall`) is not released.
#[test]
fn a_scanned_part_is_not_changed_before_its_bore_is_stated() {
    let scan = root().join("tests/reference/scan/collar_shaft_profile.json");
    let program = out_dir().join("rework.ngc");
    let _ = std::fs::remove_file(&program);
    let run = |more: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["rework", scan.to_str().unwrap()])
            .args(["--chuck-face", "-50", "--gripped", "25"])
            .args(["--groove", "z-8:z-12:d16"])
            .args(["-o", program.to_str().unwrap()])
            .args(more)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), said)
    };
    for (more, why) in [
        (&[][..], "is the part hollow?"),
        (&["--bore", "d15.4"], "too thin"),
        (&["--bore", "z0:z-10:d16"], "cuts into the bore"),
    ] {
        let (ok, said) = run(more);
        assert!(!ok && said.contains(why), "{more:?}: {said}");
        assert!(!program.exists(), "{more:?}");
    }
    let (ok, said) = run(&["--bore", "d10", "--shoulder", "5=0.1", "--chamfer", "5=1"]);
    assert!(ok, "{said}");
    let text = std::fs::read_to_string(&program).unwrap();
    assert!(text.contains("bore D10 through as stated"), "{text}");
    // Reference: the seller's table of set 2133, whose T2 is this holder: on the lathe with
    // that set the part is not cut with the Intui lathe's tools (#721)
    let (ok, said) = run(&[
        "--bore",
        "d10",
        "--shoulder",
        "5=0.1",
        "--machine",
        "modulathe-v2",
    ]);
    assert!(ok, "{said}");
    let text = std::fs::read_to_string(&program).unwrap();
    assert!(text.contains("T2 SDJCR1212-07 right"), "{text}");
}

/// The entities of a Part 21 file, as `id -> (name, arguments)`.
fn part21_entities(text: &str) -> std::collections::HashMap<String, (String, Vec<String>)> {
    text.lines()
        .filter_map(|l| l.strip_suffix(");")?.split_once('='))
        .filter(|(id, _)| id.starts_with('#'))
        .map(|(id, rest)| {
            let (name, inner) = rest.split_once('(').unwrap();
            let (mut args, mut depth, mut quoted) = (vec![String::new()], 0, false);
            for c in inner.chars() {
                match c {
                    '\'' => quoted = !quoted,
                    '(' if !quoted => depth += 1,
                    ')' if !quoted => depth -= 1,
                    _ => {}
                }
                if c == ',' && depth == 0 && !quoted {
                    args.push(String::new());
                } else {
                    args.last_mut().unwrap().push(c);
                }
            }
            (id.to_string(), (name.to_string(), args))
        })
        .collect()
}

// Reference: the drawing of the collar shaft, from which the STEP file is made
// (`assets/models/SOURCE.md`): Ø20 from z 0 to −30 with a 1 × 45° chamfer and a 3 mm groove
// to Ø17 at z −21, Ø30 from −30 to −60, a Ø12 bore 10 mm deep with a 118° point.
// DIN EN ISO 286-2:2019-09: h6 on Ø20 and H7 on Ø12 have the fundamental deviation 0.
// ISO 2768-1 class m: ±0.1 mm up to 6 mm, ±0.2 mm up to 30 mm. ISO 14649-10:2004(E) §4.2.1.1 and
// ISO 14649-12:2005(E) §4.2.3.2 for what each attribute says.
#[test]
fn step_nc_says_the_sizes_tolerances_and_material_of_the_part() {
    let dir = out_dir();
    let step = root().join("assets/models/collar_shaft.step");
    let run = |file: &str, extra: &[&str]| {
        let out = dir.join(file);
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--material", "cuzn39pb3"])
            .args(["--fit", "20h6", "--fit", "12H7"])
            .args(extra)
            .arg("--step-nc")
            .arg(&out)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{stderr}");
        std::fs::read_to_string(out).unwrap()
    };
    for (file, extra) in [
        ("collar_sizes.stpnc", &[][..]),
        ("collar_sizes_two.stpnc", &["--multi-setup", "two"][..]),
    ] {
        let text = run(file, extra);
        let all = part21_entities(&text);
        let num = |s: &str| s.parse::<f64>().unwrap();
        // size and tolerance of a toleranced_length_measure
        let size = |id: &str| {
            let (name, a) = &all[id];
            assert_eq!(name, "TOLERANCED_LENGTH_MEASURE");
            let (kind, t) = &all[&a[1]];
            (num(&a[0]), format!("{kind}({})", t.join(",")))
        };
        // z of an axis2_placement_3d, or of a plane
        let z = |id: &str| {
            let mut e = &all[id];
            if e.0 == "PLANE" {
                e = &all[&e.1[1]];
            }
            let xyz = &all[&e.1[1]].1[1];
            num(xyz.trim_matches(['(', ')']).split(',').nth(2).unwrap())
        };
        let close = |a: f64, b: f64| assert!((a - b).abs() < 2e-3, "{file}: {a} against {b}");

        // the Ø32 bar is the raw piece and no feature
        let cylinders = |name: &str| all.values().filter(|e| e.0 == name).collect::<Vec<_>>();
        let mut outside: Vec<(f64, f64, String)> = Vec::new();
        for (_, a) in cylinders("OUTER_DIAMETER") {
            let ((d, tol), (length, general)) = (size(&a[4]), size(&a[5]));
            let t = if length > 6.01 { "0.2000" } else { "0.1000" };
            assert_eq!(general, format!("PLUS_MINUS_VALUE({t},{t},4)"), "{file}");
            assert!(a[2] != "()", "a step cuts it");
            outside.push((d, length, tol));
        }
        outside.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
        outside.dedup_by(|a, b| (a.0 - b.0).abs() < 2e-3 && (a.1 - b.1).abs() < 2e-3);
        let (h6, m) = (
            "LIMITS_AND_FITS(0.0000,6.,.SHAFT.)",
            "PLUS_MINUS_VALUE(0.2000,0.2000,4)",
        );
        let drawn = [(20.0, 20.0, h6), (20.0, 6.0, h6), (30.0, 30.0, m)];
        assert_eq!(outside.len(), drawn.len(), "{file}: {outside:?}");
        for (got, want) in outside.iter().zip(drawn) {
            close(got.0, want.0);
            close(got.1, want.1);
            assert_eq!(got.2, want.2, "{file}");
        }

        let holes = cylinders("ROUND_HOLE");
        assert_eq!(holes.len(), 1, "{file}");
        let a = &holes[0].1;
        let (d, tol) = size(&a[5]);
        close(d, 12.0);
        assert_eq!(tol, "LIMITS_AND_FITS(0.0000,7.,.HOLE.)");
        close(z(&a[3]), 0.0);
        close(z(&a[4]), -10.0);
        let (bottom, angle) = &all[&a[7]];
        assert_eq!(bottom, "CONICAL_HOLE_BOTTOM");
        close(num(&angle[0]), 118.0);

        // every point of every contour and groove lies on the drawing's section
        let section = [
            (0.0, 6.0),
            (0.0, 9.0),
            (-1.0, 10.0),
            (-21.0, 10.0),
            (-21.0, 8.5),
            (-24.0, 8.5),
            (-24.0, 10.0),
            (-30.0, 10.0),
            (-30.0, 15.0),
            (-60.0, 15.0),
            (-10.0, 6.0),
        ];
        let mut points = 0;
        for (name, a) in all.values() {
            if name == "CARTESIAN_POINT" && a[0] == "'PROFILE'" {
                let c: Vec<f64> = a[1].trim_matches(['(', ')']).split(',').map(num).collect();
                let on = |&(z, r): &(f64, f64)| {
                    let here = |z: f64| (c[0] - z).abs() < 2e-3 && (c[1] - r).abs() < 2e-3;
                    // the second setup sees the part turned end for end
                    here(z) || here(-60.0 - z)
                };
                assert!(section.iter().any(on), "{file}: {a:?}");
                points += 1;
            }
        }
        assert!(points > 0);

        let faces = cylinders("REVOLVED_FLAT");
        assert!(!faces.is_empty());
        for (_, a) in faces {
            let width = num(&all[&all[&a[6]].1[1]].1[1]);
            let outer = num(&a[5]) + width;
            assert!(
                (outer - 9.0).abs() < 2e-3 || (outer - 15.0).abs() < 2e-3,
                "{a:?}"
            );
        }

        assert!(
            text.contains("CuZn39Pb3") && !text.contains("STEEL"),
            "{file}"
        );
        assert!(text.contains("DESCRIPTIVE_PARAMETER('ISO 513 GROUP','N')"));
        // ISO 8601, UTC, and not the day the writer was written
        let stamp = text
            .split_once(".stpnc','")
            .unwrap()
            .1
            .split('\'')
            .next()
            .unwrap();
        assert_eq!((stamp.len(), stamp.ends_with('Z')), (20, true), "{stamp}");
        assert!(stamp > "2027-01-01", "{stamp}");
    }
}
