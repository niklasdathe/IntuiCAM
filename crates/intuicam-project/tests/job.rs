//! The job pipeline.
//!
//! There is no outside reference for caching itself, so these are composition and
//! regression tests: each stage must equal the crates' own functions called directly
//! (each checked against its references in its own crate), a stage must rerun exactly
//! when one of its inputs changes, and a project must survive a JSON round trip.
//! One value is anchored outside: the finishing feed follows `Ra = f²/(32·rε)`
//! (Sandvik Coromant turning formulas), so a finer roughness target must lower it.

use intuicam_analysis::{
    analyze, finish_edges, finish_outer_edges, recognize_features, FinishedProfile,
};
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::{plan, OperationKind, PlanRequest, ThreadRequest};
use intuicam_post::{post, Dialect};
use intuicam_project::{Job, JobError, Project, Runs, Settings, FORMAT_VERSION};
use intuicam_tooling::MetricThread;

/// These tests are about the pipeline, and expect Fanuc G-code (G32 threading, `M30`):
/// pinned to the generic Fanuc machine, not the default machine (ModuLathe v2).
fn settings() -> Settings {
    Settings {
        machine: intuicam_tooling::MachineProfile::generic_fanuc(),
        ..Settings::default()
    }
}

fn job() -> Job {
    let mut j = Job::new(settings());
    j.set_part("collar shaft", collar_shaft_mesh());
    j
}

#[test]
fn stages_equal_the_crates_called_directly() {
    let mut j = job();
    let s = settings();
    let a = analyze(&collar_shaft_mesh(), &s.machine.chuck, &s.analysis).unwrap();
    // the edges are finished before planning (intuicam_analysis::edges)
    let finished = finish_edges(&a.profile, &s.edges);
    let plan_for = |finished: &FinishedProfile| {
        let features = recognize_features(&finished.profile);
        plan(&PlanRequest {
            profile: &finished.profile,
            features: &features,
            stock: &a.stock,
            material: &s.material,
            machine: &s.machine,
            tools: &s.tools,
            quality: s.quality,
            fits: &[],
            threads: &[],
        })
        .unwrap()
    };
    let mut p = plan_for(&finished);
    assert_eq!(j.analysis().unwrap(), &a);
    assert_eq!(j.finished().unwrap(), finished);
    // no drill of the library opens the bore: it is planned again with the bore and its
    // mouth as modelled (issue #213)
    let mut finished = finished;
    if p.bore_unmade {
        finished = finish_outer_edges(&a.profile, &s.edges);
        p = plan_for(&finished);
    }
    // the job adds what the edge finish did to the planner's findings
    let jp = j.plan().unwrap().clone();
    assert_eq!(jp.operations, p.operations);
    assert_eq!(jp.verification, p.verification);
    assert_eq!(jp.warnings[..p.warnings.len()], p.warnings[..]);
    assert!(jp.warnings[p.warnings.len()..]
        .iter()
        .all(|f| f.message.contains("ISO 13715")));
    assert_eq!(j.finished().unwrap(), finished);
    let g = post(&jp, &s.machine, Dialect::Fanuc, &s.post);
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
    let newer = text.replacen(&format!("\"format\":{FORMAT_VERSION}"), "\"format\":99", 1);
    assert!(Project::from_json(&newer).is_err());
    let bare = Project::from_json(r#"{"format":1}"#).unwrap();
    assert_eq!(bare.settings, Settings::default());
}

// Reference: ISO 12100 (risk reduction comes before use) for the rule, ISO 6983-1 for
// M00 (program stop: the operator must restart). No outside implementation to compare
// with: a regression test of the release rule. A plan with a critical finding is not
// posted; released on purpose it stops with M00 before its first move.
#[test]
fn a_critical_finding_blocks_release() {
    use intuicam_cam::Finding;
    use intuicam_project::release;
    use intuicam_tooling::MachineProfile;

    let mut j = job();
    let mut p = j.plan().unwrap().clone();
    assert_eq!(release(&p, false), Ok(()));
    p.warnings
        .push(Finding::critical("simulation: 1 mm² cut from the part"));
    p.warnings
        .push(Finding::incomplete("no drill opens the bore"));
    match release(&p, false) {
        Err(JobError::NotReleased(f)) => {
            assert_eq!(f.len(), 1);
            assert!(f[0].contains("cut from the part"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(release(&p, true), Ok(()));
    let machine = MachineProfile::bench_linuxcnc();
    let text = post(&p, &machine, Dialect::LinuxCnc, &Default::default()).text;
    let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('(')).collect();
    let stop = lines.iter().position(|l| *l == "M00").expect("M00");
    let first_move = lines
        .iter()
        .position(|l| l.starts_with("G0") || l.starts_with("G1") || l.starts_with('X'))
        .expect("a move");
    assert!(stop < first_move, "{text}");
    assert!(text.contains("(CRITICAL: simulation: 1 mm"));
    assert!(text.contains("(INCOMPLETE: no drill opens the bore)"));
    // the clean plan has no stop
    let clean = post(
        j.plan().unwrap(),
        &machine,
        Dialect::LinuxCnc,
        &Default::default(),
    );
    assert!(!clean.text.lines().any(|l| l == "M00"));
}

/// Every job reads its program back. A plan whose own findings are clean but whose
/// toolpath was changed afterwards (as a faulty post or a hand edit would) must be
/// caught on the program as written: refused, or released with the findings and `M00`.
/// Reference: closed form. The finishing nose, a circle of radius `rε` whose centre is
/// fed along the Ø20 cylinder at `r = 10 − d + rε`, reaches exactly `d` into it;
/// ISO 6983-1 for `M00`.
#[test]
fn every_job_reads_its_program_back() {
    use intuicam_cam::{MoveKind, OperationKind};
    use intuicam_geom::lathe::Zr;
    use intuicam_project::{post_checked, read_back};
    use intuicam_tooling::MachineProfile;

    let mut j = job();
    let clean = j.readback().unwrap().clone();
    assert!(clean.findings.is_empty(), "{:?}", clean.findings);
    assert!(clean.motions > 50);
    let mut p = j.plan().unwrap().clone();
    let machine = MachineProfile::bench_linuxcnc();
    let program = intuicam_post::post(&p, &machine, Dialect::LinuxCnc, &Default::default());
    assert!(read_back(&p, &program, &machine, 0.0035)
        .findings
        .is_empty());

    // the longest stretch of the section on the Ø20 cylinder
    let s = &p.workpiece.section;
    let (a, b) = s
        .iter()
        .zip(s.iter().cycle().skip(1))
        .filter(|(a, b)| (a.r - 10.0).abs() < 1e-3 && (b.r - 10.0).abs() < 1e-3)
        .max_by(|x, y| (x.0.z - x.1.z).abs().total_cmp(&(y.0.z - y.1.z).abs()))
        .expect("a Ø20 cylinder");
    let (z_hi, z_lo) = (a.z.max(b.z), a.z.min(b.z));
    let op = p
        .operations
        .iter_mut()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .expect("external finishing");
    let (re, d) = (op.nose_radius, 0.2);
    let feed = op
        .path
        .moves
        .iter()
        .find_map(|m| match m.kind {
            MoveKind::Feed { feed } => Some(feed),
            _ => None,
        })
        .unwrap();
    let r = 10.0 - d + re;
    let (z0, z1) = (z_hi - 1.5, z_lo + 1.5);
    op.path.rapid(Zr::new(op.path.end().z, 30.0));
    op.path.rapid(Zr::new(z0, 30.0));
    op.path.rapid(Zr::new(z0, 12.0));
    op.path.feed(Zr::new(z0, r), feed);
    op.path.feed(Zr::new(z1, r), feed);
    op.path.feed(Zr::new(z1, 30.0), feed);
    assert!(p.warnings.iter().all(|f| !f.is_critical()));

    let report = read_back(
        &p,
        &intuicam_post::post(&p, &machine, Dialect::LinuxCnc, &Default::default()),
        &machine,
        0.0035,
    );
    let v = report.verification.as_ref().expect("read back");
    assert!((v.gouge_depth - d).abs() < 1e-3, "{}", v.gouge_depth);
    assert!(report.findings.iter().any(|f| f.is_critical()));

    for dialect in [Dialect::LinuxCnc, Dialect::Fanuc] {
        match post_checked(&p, &machine, dialect, &Default::default(), &[], false) {
            Err(JobError::NotReleased(f)) => {
                assert!(f.iter().any(|f| f.contains("posted program")), "{f:?}");
            }
            other => panic!("{other:?}"),
        }
        let (program, readback) =
            post_checked(&p, &machine, dialect, &Default::default(), &[], true).unwrap();
        assert!(readback.findings.iter().any(|f| f.is_critical()));
        assert!(program.text.lines().any(|l| l == "M00"), "{}", program.text);
        let upper = program.text.to_uppercase();
        assert!(upper.contains("(CRITICAL: POSTED PROGRAM"), "{upper}");
    }
}

// Reference: ISO 6983-1 for the words (G95 feed per revolution with F in mm/rev, G96
// constant surface speed with S in m/min) and the kinematic roughness Ra = f²/(32 rε)
// (Sandvik Coromant turning formulas). The override must reach the program as written,
// and after every edit the plan is made again, posted again, and the posted program is
// read back again.
#[test]
fn an_override_replans_reposts_and_is_read_back_again() {
    use intuicam_cam::{OperationOverride, PlanOverrides};

    let mut j = job();
    j.settings.dialect = Some(Dialect::LinuxCnc); // ISO 6983 G95/G96 words
    j.readback().unwrap();
    let before = j.runs();
    assert_eq!(
        before,
        Runs {
            analysis: 1,
            plan: 1,
            post: 1
        }
    );
    let readbacks = j.readback().unwrap().motions;
    assert!(readbacks > 50);

    let (vc, fn_) = (123.0, 0.07);
    j.settings.overrides = PlanOverrides {
        operations: vec![OperationOverride {
            kind: OperationKind::FinishTurning,
            cutting_speed: Some(vc),
            feed_per_rev: Some(fn_),
            ..OperationOverride::default()
        }],
        ..PlanOverrides::default()
    };
    // the readback runs on the new program: stages ran once more, analysis did not
    let report = j.readback().unwrap().clone();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 2,
            post: 2
        }
    );
    let op = j
        .plan()
        .unwrap()
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap()
        .clone();
    assert!(op.edited);
    assert!((op.cutting.feed_per_rev - fn_).abs() < 1e-12);
    assert!((op.cutting.cutting_speed - vc).abs() < 1e-12);
    let ra = fn_ * fn_ / (32.0 * op.nose_radius) * 1000.0;
    assert!((op.cutting.expected_ra_um.unwrap() - ra).abs() < 1e-9);

    // the words in the program (ISO 6983-1): G95 feed per revolution up front, then in
    // the finishing tool's block G96 with S the cutting speed and F the feed
    let text = j.program().unwrap().text.clone();
    assert!(text.lines().any(|l| l.contains("G95")), "{text}");
    let tool = format!("T{} M06", op.tool_number);
    let block: Vec<&str> = text
        .lines()
        .skip_while(|l| !l.starts_with(&tool))
        .skip(1)
        .take_while(|l| !l.contains("M06"))
        .collect();
    assert!(
        block
            .iter()
            .any(|l| l.contains("G96") && l.contains("S123 ")),
        "{block:?}"
    );
    assert!(
        block.iter().any(|l| l.contains("F0.07")),
        "no F0.07 after {tool}: {block:?}"
    );
    assert!(block
        .iter()
        .all(|l| !l.contains("F0.2") && !l.contains("F0.3")));

    // the same settings again re-plan nothing
    j.program().unwrap();
    assert_eq!(j.runs().plan, 2);
    // an edit back to none re-plans once more
    j.settings.overrides = PlanOverrides::default();
    j.readback().unwrap();
    assert_eq!(
        j.runs(),
        Runs {
            analysis: 1,
            plan: 3,
            post: 3
        }
    );
}

// Reference: serde's defaults (no outside standard): a project file written before
// overrides existed has no such field and must load with none; one with overrides
// survives a round trip.
#[test]
fn overrides_round_trip_and_old_projects_load() {
    use intuicam_project::{OperationOverride, PlanOverrides};

    let old = Project::from_json(&Project::from_json(r#"{"format":1}"#).unwrap().to_json())
        .unwrap()
        .to_json();
    // remove the field from the JSON text: an old file
    let mut v: serde_json::Value = serde_json::from_str(&old).unwrap();
    assert!(v["settings"]
        .as_object_mut()
        .unwrap()
        .remove("overrides")
        .is_some());
    let loaded = Project::from_json(&v.to_string()).unwrap();
    assert_eq!(loaded.settings.overrides, PlanOverrides::default());

    let mut j = job();
    j.settings.overrides = PlanOverrides {
        operations: vec![OperationOverride {
            kind: OperationKind::Grooving,
            enabled: false,
            tool_id: Some("x".into()),
            cutting_speed: Some(90.0),
            feed_per_rev: Some(0.05),
            depth_of_cut: None,
        }],
        finish_allowance: Some(0.3),
        roughing: Some(intuicam_cam::RoughingStrategy::Transverse),
    };
    let p = Project::from_json(&j.to_project().to_json()).unwrap();
    assert_eq!(p.settings.overrides, j.settings.overrides);
}

// Reference: ISO 6983-1 for the words (G95 feed per revolution, F in mm/rev; G97 spindle
// speed, S in rev/min) and ISO 3002-3 for the spindle speed of a drill, n = 1000·vc/(π·D).
// A drilling override must reach the posted program and survive the readback.
#[test]
fn a_drilling_override_reaches_the_posted_program() {
    use intuicam_cam::{OperationOverride, PlanOverrides};
    use intuicam_tooling::ToolKind;

    // the threaded sleeve (stepped bore) with the Paulimot set and its drills
    let mut j = Job::new(Settings::default());
    j.settings.tools = intuicam_tooling::ToolLibrary::paulimot_12mm_with_drills();
    j.set_part("sleeve", intuicam_cam::samples::threaded_sleeve_mesh());
    j.settings.dialect = Some(Dialect::LinuxCnc);
    let (vc, fn_) = (31.0, 0.045);
    j.settings.overrides = PlanOverrides {
        operations: vec![OperationOverride {
            kind: OperationKind::Drilling,
            cutting_speed: Some(vc),
            feed_per_rev: Some(fn_),
            ..OperationOverride::default()
        }],
        ..PlanOverrides::default()
    };
    let report = j.readback().unwrap().clone();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    let plan = j.plan().unwrap().clone();
    let drills: Vec<_> = plan
        .operations
        .iter()
        .filter(|o| o.kind == OperationKind::Drilling)
        .collect();
    assert!(!drills.is_empty(), "the sleeve has a bore");
    let text = j.program().unwrap().text.clone();
    for op in drills {
        assert!(op.edited);
        let d = j
            .settings
            .tools
            .tools
            .iter()
            .find_map(|t| match t.kind {
                ToolKind::Drill { diameter, .. } if t.id == op.tool_id => Some(diameter),
                _ => None,
            })
            .expect("drill");
        let rpm = 1000.0 * vc / (std::f64::consts::PI * d);
        let tool = format!("T{} M06", op.tool_number);
        let block: Vec<&str> = text
            .lines()
            .skip_while(|l| !l.starts_with(&tool))
            .skip(1)
            .take_while(|l| !l.contains("M06"))
            .collect();
        // F is modal (ISO 6983-1): the feed in force at the block's first cutting move is
        // the last F word written up to and including that move
        let first_cut = text
            .lines()
            .skip_while(|l| !l.starts_with(&tool))
            .position(|l| l.starts_with("G01"))
            .map(|n| {
                text.lines()
                    .position(|l| l.starts_with(&tool))
                    .expect("tool line")
                    + n
            })
            .expect("a cutting move");
        let feed = text
            .lines()
            .take(first_cut + 1)
            .flat_map(|l| l.split_whitespace())
            .filter_map(|w| w.strip_prefix('F').and_then(|n| n.parse::<f64>().ok()))
            .last()
            .expect("an F word");
        assert!((feed - fn_).abs() < 1e-9, "F{feed} in force after {tool}");
        let s_words: Vec<f64> = block
            .iter()
            .flat_map(|l| l.split_whitespace())
            .filter_map(|w| w.strip_prefix('S').and_then(|n| n.parse().ok()))
            .collect();
        assert!(
            s_words.iter().any(|s| (s - rpm).abs() <= 1.0),
            "S{rpm:.0} expected in {block:?}"
        );
    }
}

// Reference: none outside (a setting of this program); regression. The setting is on by
// default, old project files without it load with it on, it is part of the plan's cache
// key, and the posted program carries the ISO 6983-1 comment at the cut (the sample's
// Ø32 bar is deeper than the Paulimot blade's 9.5 mm reach).
#[test]
fn partial_parting_is_a_setting_that_replans_and_reaches_the_program() {
    assert!(Settings::default().partial_parting);
    let old = Project::from_json(r#"{"format":1}"#).unwrap();
    assert!(old.settings.partial_parting);

    let mut j = job();
    let p = j.plan().unwrap().clone();
    let pp = p.partial_parting.as_ref().expect("partial");
    let text = j.program().unwrap().text.clone();
    let want = format!(
        "PARTIAL PARTING - WEB D{:.1} REMAINS AT Z{:.2} - CUT OFF BY HAND",
        pp.web_diameter, pp.cut_z
    );
    assert!(text.contains(&want.to_uppercase()), "{text}");
    assert!(
        text.contains("INCOMPLETE: PARTIAL PARTING: TOOL"),
        "header: {text}"
    );

    j.settings.partial_parting = false;
    let p = j.plan().unwrap().clone();
    assert!(p.partial_parting.is_none());
    assert!(!p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::PartingOff));
    assert!(!j.program().unwrap().text.contains("PARTIAL PARTING -"));
}

#[test]
fn stock_sizes_from_a_project_file_that_are_not_sizes_are_an_error_not_a_panic() {
    // Reference: none (input validation; regression for #305: a project whose stock
    // diameter was 1e308 panicked in the polygon arithmetic).
    for bad in [f64::NAN, f64::INFINITY, 1e308, 0.0, -3.0] {
        let mut s = settings();
        s.analysis.stock.diameter = Some(bad);
        let mut j = Job::new(s);
        j.set_part("collar shaft", collar_shaft_mesh());
        let e = j.plan().map(|_| ()).expect_err("refused");
        assert!(e.to_string().contains("stock's diameter"), "{bad}: {e}");
    }
    let mut s = settings();
    s.analysis.stock.face_allowance = f64::NAN;
    let mut j = Job::new(s);
    j.set_part("collar shaft", collar_shaft_mesh());
    assert!(j.plan().is_err());
}
