//! The app's two sample parts (`assets/models/showcase_*.step` with the setups of
//! `intuicam_project::samples`): opened as the app opens them, they must use every
//! feature they are meant to show, the shaft must be planned with its warning and the
//! sleeve with none.
//!
//! References:
//! - PMI: the ISO 286 classes were written into the STEP files by Open CASCADE's XDE
//!   GD&T writer (`tests/reference/step/write_fits.py`, an independent implementation of
//!   ISO 10303-242), and must be read back as `Ø20 h6` and `Ø30 g6`.
//! - Partial parting: closed form. The web left is the bar's diameter less twice the
//!   blade's reach: `Ø32 − 2 × 10.8 = Ø10.4` (bar Ø32, the next EN 10060 size above the
//!   Ø30 part; the QA1212R-03's reach as the tool library gives it).
//! - Everything else (which operations appear, that the sleeve has no finding above
//!   `Info`) has no outside reference: a regression test of the samples (CLAUDE.md
//!   rule 1).

use intuicam_cam::{OperationKind, Severity};
use intuicam_project::samples::{showcase_shaft_settings, showcase_sleeve_settings};
use intuicam_project::{FitRequest, Job, Settings};

fn open(file: &str, settings: fn() -> Settings) -> Job {
    let path = format!("{}/../../assets/models/{file}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(path).unwrap();
    let m = intuicam_io::read_model(file, &bytes).unwrap();
    let (fits, left_out, notes) = FitRequest::from_linked_callouts(&m.callouts, &m.faces);
    assert!(
        left_out.is_empty() && notes.is_empty(),
        "{left_out:?} {notes:?}"
    );
    let mut job = Job::new(Settings { fits, ..settings() });
    job.set_part_with_faces(file, m.merged(), m.faces.clone());
    job.set_callouts(m.callouts.clone());
    job
}

/// Every finding of both setups and of both programs read back.
fn findings(job: &mut Job) -> Vec<(Severity, String)> {
    let m = job.setups().unwrap().clone();
    let mut out: Vec<(Severity, String)> = m
        .op1
        .plan
        .warnings
        .iter()
        .chain(m.op2.iter().flat_map(|s| s.plan.warnings.iter()))
        .map(|f| (f.severity, f.message.clone()))
        .collect();
    for n in [1, 2] {
        let r = job.setup_readback(n).unwrap().clone();
        out.extend(r.findings.iter().map(|f| (f.severity, f.message.clone())));
    }
    out
}

fn kinds(plan: &intuicam_cam::Plan) -> Vec<OperationKind> {
    plan.operations.iter().map(|o| o.kind).collect()
}

#[test]
fn the_shaft_shows_its_features_and_its_warning() {
    let mut job = open("showcase_shaft.step", showcase_shaft_settings);
    let fits: Vec<String> = job.settings.fits.iter().map(ToString::to_string).collect();
    assert_eq!(fits, ["Ø20 h6"], "PMI");
    assert!(job.has_second_setup());
    let m = job.setups().unwrap().clone();
    let op1 = kinds(&m.op1.plan);
    let op2 = kinds(&m.op2.as_ref().unwrap().plan);
    for k in [
        OperationKind::Facing,
        OperationKind::Drilling,
        OperationKind::RoughTurning,
        OperationKind::FinishTurning,
        OperationKind::Grooving,
        OperationKind::PartingOff,
    ] {
        assert!(op1.contains(&k), "setup 1 lacks {k:?}: {op1:?}");
    }
    // two drills for the stepped blind bore, the larger first
    assert_eq!(
        op1.iter()
            .filter(|k| **k == OperationKind::Drilling)
            .count(),
        2
    );
    // the thread on the rear spigot is cut in setup 2, where that end is the front
    assert!(op2.contains(&OperationKind::Threading), "{op2:?}");
    assert!(!op1.contains(&OperationKind::Threading), "{op1:?}");
    // the edited finishing feed
    let finish = m
        .op1
        .plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    assert!((finish.cutting.feed_per_rev - 0.08).abs() < 1e-9);
    // the warning: parted off partway, the web as the closed form gives it
    let pp = m
        .op1
        .plan
        .partial_parting
        .as_ref()
        .expect("partial parting");
    let stock_d = 2.0 * m.op1.plan.workpiece.stock_radius;
    assert!((stock_d - 32.0).abs() < 1e-9, "bar Ø{stock_d}");
    assert!(
        (pp.web_diameter - (stock_d - 2.0 * pp.reach)).abs() < 0.05,
        "{pp:?}"
    );
    let f = findings(&mut job);
    assert!(
        f.iter()
            .any(|(s, m)| *s == Severity::Incomplete && m.contains("PARTIAL PARTING")),
        "{f:?}"
    );
    assert!(f.iter().all(|(s, _)| *s != Severity::Critical), "{f:?}");
}

#[test]
fn the_sleeve_shows_its_features_with_no_finding() {
    let mut job = open("showcase_sleeve.step", showcase_sleeve_settings);
    let fits: Vec<String> = job.settings.fits.iter().map(ToString::to_string).collect();
    assert_eq!(fits, ["Ø30 g6"], "PMI");
    assert!(job.has_second_setup());
    let m = job.setups().unwrap().clone();
    let op1 = kinds(&m.op1.plan);
    for k in [
        OperationKind::Facing,
        OperationKind::Drilling,
        OperationKind::RoughTurning,
        OperationKind::RoughBoring,
        OperationKind::FinishTurning,
        OperationKind::FinishBoring,
        OperationKind::Grooving,
        OperationKind::Threading,
        OperationKind::PartingOff,
    ] {
        assert!(op1.contains(&k), "setup 1 lacks {k:?}: {op1:?}");
    }
    assert!(m.op1.plan.partial_parting.is_none());
    let f = findings(&mut job);
    let issues: Vec<_> = f.iter().filter(|(s, _)| *s != Severity::Info).collect();
    assert!(issues.is_empty(), "{issues:?}");
}
