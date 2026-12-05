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
    let mut job = Job::new(Settings::default());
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
