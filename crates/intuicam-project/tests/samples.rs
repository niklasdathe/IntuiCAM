//! The app's two sample parts (`assets/models/showcase_*.step` with the setups of
//! `intuicam_project::samples`): opened as the app opens them, they must use every
//! feature they are meant to show, the shaft must be planned with its warning and the
//! sleeve with none.
//!
//! References:
//! - PMI: the ISO 286 classes were written into the STEP files by Open CASCADE's XDE
//!   GD&T writer (`tests/reference/step/write_fits.py`, an independent implementation of
//!   ISO 10303-242), and must be read back as `Ø20 k5` and `Ø30 g6`.
//! - The shaft's warning: `k5` is tolerance grade IT5 (ISO 286-1:2010 §3.2.6), finer than
//!   the IT6 finish turning holds (`intuicam_cam::fit::FINISH_TURNING_IT`; Dietrich, Praxis
//!   der Zerspantechnik, 2016, p. 81), so the plan asks for a fine finishing or grinding step.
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
    assert_eq!(fits, ["Ø20 k5"], "PMI");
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
    // the warning: the k5 bearing seat is finer than turning holds
    let f = findings(&mut job);
    assert!(
        f.iter().any(|(s, m)| *s == Severity::Quality
            && m.starts_with("Ø20 k5: IT5 is finer than finish turning holds")),
        "{f:?}"
    );
    assert!(f.iter().all(|(s, _)| *s != Severity::Critical), "{f:?}");
}

#[test]
fn the_sleeve_shows_its_features_with_no_finding_but_its_clamping() {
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
    // Reference: ISO 13715:2019 edge break (0.2 × 45° at the parted-off front bore mouth)
    // and closed-form carried blank from Setup 1: Setup 1 already finished the Ø20/Ø22.917
    // stepped through bore and the Ø30→Ø26 OD groove, so Setup 2 drops Drilling,
    // RoughBoring, and Grooving completely and trims FinishBoring to the front mouth edge
    // break (cutting length far below the 40 mm bore length) with zero gouge and only the
    // three 0.4 mm insert nose-radius corner fillets (~0.104 mm² < 0.15 mm²) remaining.
    let op1_fb = m
        .op1
        .plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishBoring)
        .expect("setup 1 finish boring");
    let op2_plan = &m.op2.as_ref().expect("setup 2").plan;
    let op2 = kinds(op2_plan);
    assert!(!op2.contains(&OperationKind::Drilling), "{op2:?}");
    assert!(!op2.contains(&OperationKind::RoughBoring), "{op2:?}");
    assert!(!op2.contains(&OperationKind::Grooving), "{op2:?}");
    let op2_fb = op2_plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishBoring)
        .expect("setup 2 finish boring for front bore-mouth edge break");
    assert!(
        op2_fb.path.cutting_length() < 8.0
            && op2_fb.path.cutting_length() < 0.25 * op1_fb.path.cutting_length(),
        "expected trimmed edge-break FinishBoring, got {:.2} mm (Op1 {:.2} mm)",
        op2_fb.path.cutting_length(),
        op1_fb.path.cutting_length()
    );
    let deepest_cut_z = op2_fb
        .path
        .segments()
        .filter(|(_, mv)| mv.kind.cuts())
        .map(|(a, mv)| a.z.min(mv.to.z))
        .fold(f64::INFINITY, f64::min);
    assert!(
        deepest_cut_z > -3.0,
        "FinishBoring should stay near front bore mouth, reached z={deepest_cut_z:.2}"
    );
    let v2 = &op2_plan.verification;
    assert!(
        v2.gouge_area < 1e-4 && v2.gouge_depth <= intuicam_cam::plan::COLLISION_DEPTH,
        "{v2:?}"
    );
    assert!(v2.leftover_area < 0.15 && v2.leftover_depth < 0.2, "{v2:?}");
    assert!(m.final_gouge_area < 1e-4 && m.final_leftover_area < 0.15);
    let f = findings(&mut job);
    assert!(f.iter().all(|(s, _)| *s != Severity::Critical), "{f:?}");
    // the bench chuck holds the sleeve with less than VDI 3106 asks for (#443), and at its
    // full force would yield the wall in setup 2's jaws (#439)
    let issues: Vec<_> = f
        .iter()
        .filter(|(s, m)| {
            *s != Severity::Info
                && !m.contains("workholding: VDI 3106 asks for")
                && !m.contains("yields in the soft jaws")
                // g6 is IT6: held only under the best conditions (#641)
                && !m.starts_with("Ø30 g6: finish turning holds IT6 only")
        })
        .collect();
    assert!(issues.is_empty(), "{issues:?}");
}

// Reference: the job that was solved, itself computed stage by stage: carried over as the
// web page carries it (JSON), no stage may run again and nothing may differ. The sample's
// project file, which the web build solves, must hold the part its STEP file gives.
#[test]
fn a_solved_sample_opens_without_computing_anything() {
    for (name, settings) in [
        (
            "showcase_shaft",
            showcase_shaft_settings as fn() -> Settings,
        ),
        ("showcase_sleeve", showcase_sleeve_settings),
    ] {
        let mut job = open(&format!("{name}.step"), settings);
        let path = format!(
            "{}/../../assets/models/{name}.intuicam",
            env!("CARGO_MANIFEST_DIR")
        );
        let saved =
            intuicam_project::Project::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let read = job.to_project();
        assert_eq!(saved.part, read.part);
        assert_eq!(saved.exact_faces, read.exact_faces);
        assert_eq!(saved.callouts, read.callouts);
        assert_eq!(saved.settings.fits, read.settings.fits);

        let mut solved = job.solve().unwrap();
        let json = serde_json::to_string(&solved).unwrap();
        let mut opened = Job::from_solved(serde_json::from_str(&json).unwrap());
        for p in solved.results.setup_programs.iter_mut().flatten() {
            p.readback.material = None; // not written (`CheckReport::material`)
        }
        assert!(opened.solve().unwrap() == solved, "{name} differs");
        assert_eq!(opened.runs(), intuicam_project::Runs::default());
    }
}

// Reference: none outside, a regression test: the depth of cut follows the spindle's power,
// and at some depths the roughing holder grazed the corner the passes above had left behind
// the shaft's collar by 0.02 mm, so that the sample was refused (#476).
#[test]
fn the_shaft_is_released_at_every_spindle_power() {
    for power_kw in [0.9, 1.2, 1.35, 1.5] {
        let mut job = open("showcase_shaft.step", showcase_shaft_settings);
        let machine = &mut job.settings.machine;
        machine.spindle_power_kw = power_kw;
        let motor = machine.spindle_envelope.as_mut().unwrap();
        motor.max_torque_nm *= power_kw / 1.35;
        assert!(job.setups().is_ok(), "{power_kw} kW");
    }
}

/// Setup 2 of the shaft starts from what setup 1 left, so each of its roughing passes cuts
/// (#707): over the finished neck and collar they cut air for two minutes.
///
/// Reference: closed form: a pass that takes nothing off the stock standing before it is an
/// air cut. The stock is the one setup 1 leaves, taken down operation by operation.
#[test]
fn setup_2_roughs_only_what_setup_1_left() {
    use geo::Area;
    use intuicam_cam::{path::Toolpath, simulate::remove};
    let mut job = open("showcase_shaft.step", showcase_shaft_settings);
    let plan = &job.setups().unwrap().op2.as_ref().unwrap().plan;
    let mut stock = plan.workpiece.stock();
    let mut passes = 0;
    for op in &plan.operations {
        if op.kind != OperationKind::RoughTurning {
            stock = remove(&stock, &[(op.outline.clone(), op.path.clone())]);
            continue;
        }
        let mut from = op.path.start;
        let mut pass = Toolpath::new(from);
        let mut end = |pass: &mut Toolpath, at| {
            if pass.moves.iter().any(|m| m.kind.cuts()) {
                let left = remove(&stock, &[(op.outline.clone(), pass.clone())]);
                let taken = stock.unsigned_area() - left.unsigned_area();
                assert!(
                    taken > 1e-6,
                    "air cut from {:?}: {:?}",
                    pass.start,
                    pass.moves
                );
                stock = left;
                passes += 1;
            }
            *pass = Toolpath::new(at);
        };
        for &m in &op.path.moves {
            if !m.kind.cuts() {
                end(&mut pass, m.to);
            } else {
                pass.moves.push(m);
            }
            from = m.to;
        }
        end(&mut pass, from);
    }
    assert!(
        passes > 0,
        "the first setup leaves a corner behind the collar"
    );
}
