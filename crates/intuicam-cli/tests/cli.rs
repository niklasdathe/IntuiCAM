//! The command line on the sample STEP part.
//!
//! Reference: the part's drawing (`intuicam_cam::samples::collar_shaft_section`: Ø30 ×
//! 60, Ø12 blind bore, 3 mm groove), and composition: the program written must be the
//! one `intuicam-project` posts for the same file and settings, whose G-code is checked
//! against LinuxCNC's interpreter in `intuicam-post/tests/post.rs`.

use std::path::PathBuf;
use std::process::Command;

use intuicam_post::Dialect;
use intuicam_project::{Job, Project, Settings};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn out_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli");
    std::fs::create_dir_all(&d).unwrap();
    d
}

// Reference: the seller's table of set 2133 lists no drill and a parting tool for small
// bars, so by default the Ø12 bore is not opened and the Ø32 bar is not cut off.
#[test]
fn the_first_tool_library_is_the_default() {
    let step = root().join("assets/models/collar_shaft.step");
    let out = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .args(["plan", step.to_str().unwrap()])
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
        dir.join("a.intuicam"),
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
        ..Settings::default()
    });
    job.set_part("collar_shaft", model.merged());
    job.settings.dialect = Some(Dialect::LinuxCnc);
    job.settings.post.program_name = "COLLAR_SHAFT".into();
    let program = job.program().unwrap();
    assert_eq!(std::fs::read_to_string(&ngc).unwrap(), program.text);
    assert_eq!(
        std::fs::read_to_string(&tbl).unwrap(),
        program.linuxcnc_tool_table()
    );

    // the saved project plans to the same program
    let p = Project::from_json(&std::fs::read_to_string(&proj).unwrap()).unwrap();
    let mut again = Job::from_project(p);
    assert_eq!(again.program().unwrap().text, program.text);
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
        ..Settings::default()
    });
    job.set_part("collar_shaft", model.merged());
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
        ..Settings::default()
    });
    job.set_part("threaded_sleeve", model.merged());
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
    // finishing pass aims at Ø19.9935; the plan itself is checked in
    // intuicam-cam/tests/plan.rs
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
    let (o, fit) = run(&["--fit", "Ø20 h6", "--fit", "25h7"], "fit.nc");
    assert!(o.status.success());
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(
        stdout.contains("Ø25 h7: no Ø25.000 cylinder outside"),
        "{stdout}"
    );
    assert!(fit.contains("ISO 286> TO D19.9935"), "{fit}");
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
    // Ø20: −0.020/−0.007, so Ø19.9865)
    let step = root().join("tests/reference/step/collar_shaft_fits_occt.step");
    let run = |extra: &[&str], out: &str| {
        let nc = out_dir().join(out);
        let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
            .args(["plan", step.to_str().unwrap(), "--tools", "generic-25mm"])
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
        nc.contains("TO D19.9935") && nc.contains("TO D12.0090"),
        "{nc}"
    );
    // a class on the command line replaces the file's on that diameter
    let (_, nc) = run(&["--fit", "Ø20 g6"], "pmi_g6.nc");
    assert!(
        nc.contains("TO D19.9865") && !nc.contains("TO D19.9935"),
        "{nc}"
    );
    assert!(nc.contains("TO D12.0090"));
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
