//! `intuicam verify` on a threaded part: the thread the run cuts is not a gouge.
//!
//! The model draws a thread as its plain cylinder (ISO 6410-1:1993 shows a thread by its
//! crest line; the STEP holds no helix), so the thread's flanks lie inside the nominal
//! section by up to the thread depth. The plan records that region as a thread zone and
//! its own simulation leaves it out; the run's face check must do the same.
//!
//! Reference: LinuxCNC's own servo-rate run of the showcase sleeve's one-setup program
//! (`tests/reference/closed_loop/showcase_sleeve_thread.*`, see
//! `tests/reference/SOURCE.md`). The M24×1 inside thread is cut 5/8·H = 0.541 mm past
//! the minor diameter (ISO 68-1:1998 basic profile, H = 0.866·P): before the fix the
//! run read as gouged by that much at the thread.

use intuicam_cam::Severity;
use intuicam_nc::MachineKinematics;
use intuicam_project::verify::{twin_work_zero, verify, RunInput, VerifyOptions};
use intuicam_project::{Job, Project};
use std::io::Read;

#[test]
fn recorded_thread_is_not_a_gouge() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // the project file the CLI verifies (`assets/models/showcase_sleeve.intuicam`)
    let text =
        std::fs::read_to_string(root.join("assets/models/showcase_sleeve.intuicam")).unwrap();
    let mut job = Job::from_project(Project::from_json(&text).unwrap());
    // named as `intuicam verify` names it, after the part
    job.settings.post.program_name = job.part_name().to_ascii_uppercase();
    let plan = job.plan().unwrap().clone();
    assert!(
        !plan.thread_zones.is_empty(),
        "the sleeve's plan cuts its thread"
    );
    let program = job.program().unwrap().clone();
    let dir = root.join("tests/reference/closed_loop");
    let recorded = std::fs::read_to_string(dir.join("showcase_sleeve_thread.ngc")).unwrap();
    assert_eq!(
        recorded, program.text,
        "the posted program changed: record showcase_sleeve_thread again (SOURCE.md)"
    );
    let mut csv = String::new();
    flate2::read::GzDecoder::new(
        std::fs::File::open(dir.join("showcase_sleeve_thread.csv.gz")).unwrap(),
    )
    .read_to_string(&mut csv)
    .unwrap();
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let input = RunInput {
        program: &program,
        trace: Some(&csv),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: twin_work_zero(&kin, plan.workpiece.chuck_face),
        kinematics: kin,
        scene: None,
    };
    let mut t = 0.0;
    let report = verify(&mut job, &input, &VerifyOptions::default(), &mut || {
        t += 1.0;
        t
    });
    let gouges: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.kind == "face" && f.severity == Severity::Critical)
        .map(|f| &f.message)
        .collect();
    assert!(gouges.is_empty(), "{gouges:#?}");
    // the thread's bore is still checked away from the thread: the faces were measured
    assert!(report.faces.len() > 10, "{}", report.faces.len());
}
