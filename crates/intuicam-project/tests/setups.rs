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

// Reference: ISO 13715:2019 edge break, as the job applies it (`EdgeFinish::default`:
// 0.2 × 45° on every sharp convex edge). The first setup leaves the back face's edges
// to parting off; the second setup, which faces that end, breaks them. Flipped
// (z₂ = −L − z₁), the old back face's outer edge (Ø24 at z₁ = −50) is at z₂ = 0, r 12,
// and a 0.2 × 45° break puts vertices at (0, 11.8) and (−0.2, 12) (issue #250).
#[test]
fn the_second_setup_breaks_the_edges_parting_off_left() {
    let mut job = double_ended_shaft();
    let m = job.setups().unwrap().clone();
    let op2 = m.op2.as_ref().expect("a second setup");
    let section = &op2.plan.workpiece.section;
    let has = |z: f64, r: f64| {
        section
            .iter()
            .any(|p| (p.z - z).abs() < 1e-6 && (p.r - r).abs() < 1e-6)
    };
    assert!(
        has(0.0, 11.8) && has(-0.2, 12.0),
        "no 0.2 × 45° break at the old back edge: {section:?}"
    );
    assert!(!has(0.0, 12.0), "the old back edge is still sharp");
    assert!(op2
        .plan
        .warnings
        .iter()
        .any(|w| w.message.contains("setup 2 finishes")));
    // setup 1 no longer tells the user to break them in a second setup
    assert!(!m
        .op1
        .plan
        .warnings
        .iter()
        .any(|w| w.message.contains("parted off")));
    // with the break off, the edge stays square
    job.settings.edges.deburr = false;
    let plain = job.setups().unwrap().clone();
    let s2 = &plain.op2.as_ref().unwrap().plan.workpiece.section;
    assert!(s2
        .iter()
        .any(|p| p.z.abs() < 1e-6 && (p.r - 12.0).abs() < 1e-6));
}
