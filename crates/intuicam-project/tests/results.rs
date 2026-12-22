//! [`Job::results`] computed in one job and shown by another, as the app does it: planned
//! on another thread or in a web worker, and carried over as JSON.

use intuicam_cam::PlanError;
use intuicam_project::{Job, JobError, Results, Runs, Settings};
use intuicam_tooling::builtin_material;

fn part(name: &str) -> Job {
    let path = format!(
        "{}/../../assets/models/{name}.step",
        env!("CARGO_MANIFEST_DIR")
    );
    let model = intuicam_io::read_model(name, &std::fs::read(path).unwrap()).unwrap();
    let mut job = Job::new(Settings::default());
    job.set_part_with_faces(name, model.merged(), model.faces.clone());
    job
}

fn carried(results: &Results) -> Results {
    serde_json::from_str(&serde_json::to_string(results).unwrap()).unwrap()
}

// Reference: a job that computes its stages one by one itself. For a part made in one setup
// (the samples, in two, are in `samples.rs`), and again after an edit: the job that shows the
// results must give the same and run no stage.
#[test]
fn results_shown_by_another_job_are_those_it_would_compute() {
    let mut planner = part("collar_shaft");
    let mut shown = part("collar_shaft");
    shown.set_pending();
    assert!(shown.is_pending());
    assert_eq!(shown.setups().unwrap_err(), JobError::Pending);

    let mut edited = planner.settings.clone();
    edited.material = builtin_material("x5crni18-10").unwrap();
    edited.edges.deburr = false;
    for settings in [planner.settings.clone(), edited] {
        planner.settings = settings.clone();
        shown.set_results(settings.clone(), carried(&planner.results()));
        assert!(!shown.is_pending());

        let mut direct = part("collar_shaft");
        direct.settings = settings;
        assert_eq!(shown.analysis(), direct.analysis());
        assert!(!direct.has_second_setup());
        assert!(!shown.has_second_setup());
        assert_eq!(shown.setups(), direct.setups());
        assert_eq!(shown.plan(), direct.plan());
        assert_eq!(shown.program(), direct.program());
        assert_eq!(shown.finished(), direct.finished());
        let mut readback = direct.readback().unwrap().clone();
        readback.material = None; // not written (`CheckReport::material`)
        assert_eq!(shown.readback(), Ok(&readback));
        assert_eq!(
            shown.machine_files("part").unwrap(),
            direct.machine_files("part").unwrap()
        );
    }
    assert_eq!(shown.runs(), Runs::default());
    // only what the edit changed ran again
    assert_eq!(planner.runs().analysis, 1);
}

// Reference: as above. A refusal (here a roughness of zero, `PlanError::Setting`, and a job
// without a part) is a result like any other: carried over, not computed again.
#[test]
fn a_refusal_is_shown_and_not_computed_again() {
    let mut planner = part("collar_shaft");
    planner.settings.quality.roughness_ra_um = 0.0;
    let results = planner.results();
    let mut shown = part("collar_shaft");
    shown.set_results(planner.settings.clone(), carried(&results));
    let refused = shown.plan().unwrap_err();
    assert!(
        matches!(refused, JobError::Plan(PlanError::Setting(_))),
        "{refused:?}"
    );
    assert_eq!(planner.plan().unwrap_err(), refused);
    assert_eq!(shown.program().unwrap_err(), refused);
    assert!(shown.machine_files("part").is_err());
    assert_eq!(shown.runs(), Runs::default());

    assert_eq!(
        Job::new(Settings::default()).results(),
        Results::refused(JobError::NoPart)
    );
}
