//! The second setup as a job stage: what the app's Setup 2 editor shows and edits.
//!
//! Reference: no outside reference (CLAUDE.md rule 1, regression test): the stage must
//! equal the planner called directly (`Job::multi_setup_plan`, itself checked in
//! `intuicam-cam::multi_setup` against the closed-form undercut and Pappus volume), and
//! the second setup's edits must reach the second setup only, as
//! `plan_multi_setup_with` promises. The edited finishing feed gives the kinematic
//! roughness `Ra = f²/(32·rε)` (Sandvik Coromant turning formulas).

use intuicam_cam::{OperationKind, OperationOverride, Plan, RoughingStrategy};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::Frame;
use intuicam_project::{Job, MultiSetupOptions, Settings};

/// Ø20 × 15, Ø36 collar over z ∈ [-35, -15], Ø24 × 15 behind it: the collar's back
/// face looks towards the chuck whichever end is first, so the part needs two setups.
fn double_ended_shaft() -> Job {
    let p = Zr::new;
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
    let mut job = Job::new(Settings::default());
    job.set_part("double-ended shaft", revolve(&section, 96, &Frame::WORLD));
    job
}

fn op(plan: &Plan, kind: OperationKind) -> intuicam_cam::Operation {
    plan.operations
        .iter()
        .find(|o| o.kind == kind)
        .cloned()
        .unwrap_or_else(|| panic!("no {kind:?}"))
}

#[test]
fn the_setups_stage_equals_the_planner_and_takes_the_second_setups_edits() {
    let mut job = double_ended_shaft();
    let direct = job.multi_setup_plan(MultiSetupOptions::default()).unwrap();
    let stage = job.setups().unwrap().clone();
    assert!(stage == direct, "the stage differs from the planner");
    let op2 = stage.op2.as_ref().expect("a second setup");
    assert!(op2.note.starts_with("Setup 2 (G55)"), "{}", op2.note);
    let first = job.plan().unwrap().clone();

    // edit the second setup's finishing feed and roughing strategy
    let f = 0.08;
    job.settings
        .op2_overrides
        .operations
        .push(OperationOverride {
            kind: OperationKind::FinishTurning,
            feed_per_rev: Some(f),
            ..OperationOverride::default()
        });
    job.settings.op2_overrides.roughing = Some(RoughingStrategy::Transverse);
    let edited = job.setups().unwrap().clone();
    assert!(edited == job.multi_setup_plan(MultiSetupOptions::default()).unwrap());
    let op2 = &edited.op2.as_ref().unwrap().plan;
    let fin = op(op2, OperationKind::FinishTurning);
    assert!(fin.edited && (fin.cutting.feed_per_rev - f).abs() < 1e-12);
    let ra = f * f / (32.0 * fin.nose_radius) * 1000.0;
    assert!((fin.cutting.expected_ra_um.unwrap() - ra).abs() < 1e-9);
    let rough = op(op2, OperationKind::RoughTurning);
    assert_eq!(rough.roughing, Some(RoughingStrategy::Transverse));
    assert!(rough.edited);

    // the first setup, in the stage and as the job's own plan, is untouched
    assert!(edited.op1 == stage.op1, "setup 1 changed");
    assert!(job.plan().unwrap() == &first, "the job's plan changed");
    assert!(!op(&first, OperationKind::FinishTurning).edited);

    // a first-setup edit replans both (the second setup starts from the first's
    // carried stock) and keeps the second setup's own edits
    job.settings.overrides.finish_allowance = Some(0.3);
    let again = job.setups().unwrap().clone();
    assert!(again.op1 != edited.op1);
    let fin2 = op(
        &again.op2.as_ref().unwrap().plan,
        OperationKind::FinishTurning,
    );
    assert!(fin2.edited && (fin2.cutting.feed_per_rev - f).abs() < 1e-12);
}
