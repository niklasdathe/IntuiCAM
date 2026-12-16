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
use intuicam_project::samples::showcase_shaft_settings;
use intuicam_project::{
    FitRequest, Job, MultiSetupOptions, Project, Settings, SetupStrategy, WorkOffset,
    FORMAT_VERSION,
};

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

// Reference: ISO 6983-1:2009 work offsets (`G54` for setup 1, `G55` for setup 2) and,
// for equality, the CLI's `--multi-setup` posting (`post_setup`, the same function the
// CLI calls; checked by hand byte for byte on the shaft of issue #248). Otherwise a
// regression test: what the app shows and exports for a two-setup part (#248).
#[test]
fn each_setup_is_posted_read_back_and_named_by_its_work_offset() {
    let mut job = double_ended_shaft();
    assert!(job.has_second_setup());
    let multi = job.multi_setup_plan(MultiSetupOptions::default()).unwrap();
    let notes = job.analysis().unwrap().warnings.clone();
    for n in [1u8, 2] {
        let (direct, _) = intuicam_project::post_setup(&multi, n, &job.settings, &notes)
            .unwrap()
            .unwrap();
        let program = job.setup_program(n).unwrap().clone();
        assert_eq!(
            program.text, direct.text,
            "setup {n} differs from the CLI's"
        );
        let g = if n == 1 { "G54" } else { "G55" };
        assert!(
            program.text.lines().any(|l| l.trim() == g),
            "setup {n}: no {g}"
        );
        let other = if n == 1 { "G55" } else { "G54" };
        assert!(!program.text.lines().any(|l| l.trim() == other));
        let rb = job.setup_readback(n).unwrap();
        assert!(rb.motions > 0 && !rb.findings.iter().any(|f| f.is_critical()));
    }
    // setup 2 takes the next program number and the name with `_OP2`, as the CLI's
    let name = job.settings.post.program_name.clone();
    assert!(job
        .setup_program(2)
        .unwrap()
        .text
        .contains(&format!("{name}_OP2")));
    assert!(matches!(
        job.setup_program(3),
        Err(intuicam_project::JobError::NoSetup(3))
    ));

    // kept until an input changes, then posted again from the new setups
    let posts = job.runs().post;
    job.setup_program(1).unwrap();
    job.setup_program(2).unwrap();
    assert_eq!(job.runs().post, posts);
    job.settings
        .op2_overrides
        .operations
        .push(OperationOverride {
            kind: OperationKind::FinishTurning,
            feed_per_rev: Some(0.08),
            ..OperationOverride::default()
        });
    let edited = job.setup_program(2).unwrap().text.clone();
    assert_ne!(edited, job.setup_program(1).unwrap().text);
    assert!(job.runs().post > posts);
    assert!(
        edited.contains("F0.08"),
        "the edit is not in setup 2's program"
    );

    // a part made in one setup has no second program
    let p = Zr::new;
    let mut plain = Job::new(Settings::default());
    plain.set_part(
        "plain shaft",
        revolve(
            &[p(0.0, 0.0), p(0.0, 10.0), p(-30.0, 10.0), p(-30.0, 0.0)],
            96,
            &Frame::WORLD,
        ),
    );
    assert!(!plain.has_second_setup());
    assert!(matches!(
        plain.setup_program(2),
        Err(intuicam_project::JobError::NoSetup(2))
    ));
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

// Reference: the part's own section: setup 2 grips the Ø20 front journal of setup 1
// (the soft jaws are bored to it), and the bar is the Ø38 the analysis chose. No outside
// reference for the wording; regression test for issue #273.
#[test]
fn setup_2s_header_names_its_blank_not_the_bar() {
    let mut job = double_ended_shaft();
    // the header comments up to the line with the part length (long comments wrap)
    let header = |t: &str| {
        let lines: Vec<&str> = t.lines().collect();
        let end = lines
            .iter()
            .position(|l| l.contains("part length"))
            .expect("a header");
        lines[2..=end].join(" ")
    };
    let one = header(&job.setup_program(1).unwrap().text);
    let two = header(&job.setup_program(2).unwrap().text);
    assert!(one.contains("Bar D38."), "{one}");
    assert!(!two.contains("Bar D"), "{two}");
    assert!(
        two.contains("setup 1 part flipped, gripped D20.00") && two.contains("soft jaws"),
        "{two}"
    );
    // the one-setup program is unchanged
    assert!(header(&job.program().unwrap().text).contains("Bar D38."));
}

// Reference: ISO 5608:2012 §2.2.2 hand L (left-hand holder SCLCL1212-06 feeds towards +z /
// tailstock) and ISO 6983-1:2009 (G54 / G55 work offsets). Otherwise a regression test for
// issue #390: showcase_shaft defaults to SetupStrategy::Auto (two setups, no back turning)
// and switching to SetupStrategy::SingleSetup plans one setup with BackTurning.
#[test]
fn showcase_shaft_switches_between_auto_two_setups_and_single_setup_back_turning() {
    let path = format!(
        "{}/../../assets/models/showcase_shaft.step",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(path).unwrap();
    let model = intuicam_io::read_model("showcase_shaft.step", &bytes).unwrap();
    let (fits, left_out, notes) = FitRequest::from_linked_callouts(&model.callouts, &model.faces);
    assert!(
        left_out.is_empty() && notes.is_empty(),
        "{left_out:?} {notes:?}"
    );
    let mut job = Job::new(Settings {
        fits,
        ..showcase_shaft_settings()
    });
    job.set_part_with_faces("showcase_shaft.step", model.merged(), model.faces.clone());
    job.set_callouts(model.callouts.clone());

    assert_eq!(job.settings.setup_strategy, SetupStrategy::Auto);
    assert!(job.has_second_setup());
    let auto_setups = job.setups().unwrap().clone();
    assert!(auto_setups.op2.is_some());
    assert!(auto_setups
        .op1
        .plan
        .operations
        .iter()
        .all(|o| o.kind != OperationKind::BackTurning));

    job.settings.setup_strategy = SetupStrategy::SingleSetup;
    assert!(!job.has_second_setup());
    assert!(job.setups().unwrap().op2.is_none());
    let plan = job.plan().unwrap().clone();
    let back = op(&plan, OperationKind::BackTurning);
    assert_eq!(back.tool_id, "sclcl-1212");
    assert!(
        back.tool_name.contains("SCLCL1212-06"),
        "expected SCLCL1212-06, got {}",
        back.tool_name
    );
}

// Reference: ISO 6983-1:2009 (G54 for setup 1, G55 for setup 2) and ISO 13715:2019
// (back-face edge breaks finished in setup 2); regression test for issue #390
// (SetupStrategy::TwoSetup forces a second setup even on a part with no rear step).
#[test]
fn two_setup_strategy_forces_second_setup_without_rear_step() {
    let p = Zr::new;
    let mut plain = Job::new(Settings::default());
    plain.set_part(
        "plain shaft",
        revolve(
            &[p(0.0, 0.0), p(0.0, 10.0), p(-30.0, 10.0), p(-30.0, 0.0)],
            96,
            &Frame::WORLD,
        ),
    );
    assert_eq!(plain.settings.setup_strategy, SetupStrategy::Auto);
    assert!(!plain.has_second_setup());

    plain.settings.setup_strategy = SetupStrategy::TwoSetup;
    assert!(plain.has_second_setup());
    let setups = plain.setups().unwrap().clone();
    let op2 = setups.op2.as_ref().expect("forced second setup");
    assert_eq!(op2.work_offset, WorkOffset::G55);
    let g55 = plain.setup_program(2).unwrap().text.clone();
    assert!(g55.lines().any(|l| l.trim() == "G55"), "{g55}");
    assert!(!g55.lines().any(|l| l.trim() == "G54"), "{g55}");

    plain.settings.setup_strategy = SetupStrategy::SingleSetup;
    assert!(!plain.has_second_setup());
}

// Reference: serde default deserialization and FORMAT_VERSION backward compatibility
// (no outside standard; regression test for issue #390).
#[test]
fn setup_strategy_round_trips_and_legacy_projects_default_to_auto() {
    assert_eq!(FORMAT_VERSION, 2);

    for strategy in [
        SetupStrategy::Auto,
        SetupStrategy::SingleSetup,
        SetupStrategy::TwoSetup,
    ] {
        let mut job = double_ended_shaft();
        job.settings.setup_strategy = strategy;
        let json = job.to_project().to_json();
        let loaded = Project::from_json(&json).unwrap();
        assert_eq!(loaded.settings.setup_strategy, strategy);
    }

    // Legacy project JSON without `setup_strategy` loads as `SetupStrategy::Auto`.
    let bare = Project::from_json(r#"{"format":1}"#).unwrap();
    assert_eq!(bare.settings.setup_strategy, SetupStrategy::Auto);

    let mut job = double_ended_shaft();
    job.settings.setup_strategy = SetupStrategy::SingleSetup;
    let json = job.to_project().to_json();
    let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(v["settings"]
        .as_object_mut()
        .unwrap()
        .remove("setup_strategy")
        .is_some());
    let legacy = Project::from_json(&v.to_string()).unwrap();
    assert_eq!(legacy.settings.setup_strategy, SetupStrategy::Auto);

    let showcase_path = format!(
        "{}/../../assets/models/showcase_shaft.intuicam",
        env!("CARGO_MANIFEST_DIR")
    );
    let showcase_json = std::fs::read_to_string(showcase_path).unwrap();
    let showcase = Project::from_json(&showcase_json).unwrap();
    assert_eq!(showcase.settings.setup_strategy, SetupStrategy::Auto);
}
