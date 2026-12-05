//! The job pipeline.
//!
//! There is no outside reference for caching itself, so these are composition and
//! regression tests: each stage must equal the crates' own functions called directly
//! (each checked against its references in its own crate), a stage must rerun exactly
//! when one of its inputs changes, and a project must survive a JSON round trip.
//! One value is anchored outside: the finishing feed follows `Ra = f²/(32·rε)`
//! (Sandvik Coromant turning formulas), so a finer roughness target must lower it.

use intuicam_analysis::analyze;
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::{plan, OperationKind, PlanRequest, ThreadRequest};
use intuicam_post::{post, Dialect};
use intuicam_project::{Job, JobError, Project, Runs, Settings};
use intuicam_tooling::MetricThread;

fn job() -> Job {
    let mut j = Job::new(Settings::default());
    j.set_part("collar shaft", collar_shaft_mesh());
    j
}

#[test]
fn stages_equal_the_crates_called_directly() {
    let mut j = job();
    let s = Settings::default();
    let a = analyze(&collar_shaft_mesh(), &s.machine.chuck, &s.analysis).unwrap();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &s.material,
        machine: &s.machine,
        tools: &s.tools,
        quality: s.quality,
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let g = post(&p, &s.machine, Dialect::Fanuc, &s.post);
    assert_eq!(j.analysis().unwrap(), &a);
    assert_eq!(j.plan().unwrap(), &p);
    assert_eq!(j.program().unwrap(), &g);
}

#[test]
fn only_affected_stages_rerun() {
    let mut j = job();
    j.program().unwrap();
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 1,
            post: 1
        }
    );
    j.program().unwrap();
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 1,
            post: 1
        }
    );

    // a dialect is a post setting
    j.settings.dialect = Some(Dialect::LinuxCnc);
    assert!(j.program().unwrap().text.contains("G7 G18"));
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 1,
            post: 2
        }
    );

    // a roughness target is a planning setting
    let finish = |j: &mut Job| {
        j.plan()
            .unwrap()
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishTurning)
            .unwrap()
            .cutting
            .feed_per_rev
    };
    let f16 = finish(&mut j);
    j.settings.quality.roughness_ra_um = 0.8;
    let f08 = finish(&mut j);
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 2,
            post: 2
        }
    );
    // Ra ∝ f²: halving Ra lowers the feed by √2 unless a lower limit of the insert binds
    assert!(
        f08 < f16 && f08 >= f16 / 2f64.sqrt() - 1e-9,
        "{f16} → {f08}"
    );

    // stock choices are analysis settings, and everything after follows
    j.settings.analysis.flip = true;
    let _ = j.program();
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 2,
            plan: 3,
            post: 3
        }
    );

    // a new part starts over
    j.set_part("again", collar_shaft_mesh());
    j.program().unwrap();
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 3,
            plan: 4,
            post: 4
        }
    );
}

#[test]
fn threads_are_a_planning_setting() {
    let mut j = job();
    j.program().unwrap();
    j.settings.threads.push(ThreadRequest {
        thread: MetricThread::parse("M20x1.5", false).unwrap(),
        length: None,
    });
    let text = j.program().unwrap().text.clone();
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 2,
            post: 2
        }
    );
    // Fanuc's G32 single-pass threading with the lead as F (Fanuc 0i-TF manual, G32);
    // the passes themselves are checked against LinuxCNC's G76 in intuicam-cam
    assert!(
        text.lines()
            .any(|l| l.starts_with("G32") && l.ends_with("F1.5")),
        "{text}"
    );
    // and a project keeps them
    let back = Project::from_json(&j.to_project().to_json()).unwrap();
    assert_eq!(back.settings.threads, j.settings.threads);
}

#[test]
fn no_part_is_an_error() {
    let mut j = Job::default();
    assert_eq!(j.program().unwrap_err(), JobError::NoPart);
}

#[test]
fn project_round_trips_through_json() {
    let mut j = job();
    j.settings.quality.roughness_ra_um = 3.2;
    j.settings.dialect = Some(Dialect::LinuxCnc);
    let text = j.to_project().to_json();
    let p = Project::from_json(&text).unwrap();
    assert_eq!(p, j.to_project());
    let mut k = Job::from_project(p);
    assert_eq!(k.program().unwrap(), j.program().unwrap());

    // a newer format is refused, missing settings take their defaults
    let newer = text.replacen("\"format\":1", "\"format\":99", 1);
    assert!(Project::from_json(&newer).is_err());
    let bare = Project::from_json(r#"{"format":1}"#).unwrap();
    assert_eq!(bare.settings, Settings::default());
}
