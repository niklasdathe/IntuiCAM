//! End-to-end tests of multi-setup closed-loop verification (`verify_multi_setup`, issue #389)
//! on the showcase shaft (`assets/models/showcase_shaft.step`): Op1 (`G54`) turns the front
//! collar, bearing seat and stepped blind bore and parts off with a 1 mm back-face allowance;
//! Op2 (`G55`, flipped 180° into bored soft jaws) faces the back end, turns and threads
//! `M24×1.5-6g`, and finishes the rear profile.
//!
//! References:
//! - ISO 841 / DIN 66217: 180° flip coordinate map `z₂ = −L − z₁`.
//! - ISO 965-1 / ISO 6410-1: thread flanks cut inside the nominal cylinder, so smooth feature
//!   and face checks honor the combined Op1 + flipped Op2 `thread_zones`.
//! - ISO 286-2:2019 Table 22 (`Ø20 k5`: +2/+11 µm, IT5 finer than IT6 turning holds -> Quality).
//! - ISO 2768-1:1991 Table 1 class m (±0.2 mm on faces up to 30 mm, ±0.3 mm on 74 mm length).
//! - ISO 14253-1:2017 §5.2–5.4: conformance and non-conformance with expanded uncertainty `U`.

use std::f64::consts::{PI, TAU};
use std::path::PathBuf;

use intuicam_cam::{Decision, FitRequest, Severity, ThreadCycle};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_nc::read::{read, Dialect, MotionKind, SpindleSpeed};
use intuicam_nc::{MachineKinematics, MachineTrace};
use intuicam_post::Program;
use intuicam_project::samples::showcase_shaft_settings;
use intuicam_project::verify::{
    twin_work_zero, verify, verify_multi_setup, RunInput, StageId, Verdict, VerifyOptions,
};
use intuicam_project::{post_setup, Job, MultiSetupOptions, Settings, SetupStrategy};
use intuicam_tooling::{TailstockUse, ToolLibrary};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn showcase_shaft_job() -> Job {
    let bytes = std::fs::read(root().join("assets/models/showcase_shaft.step")).unwrap();
    let m = intuicam_io::read_model("showcase_shaft.step", &bytes).unwrap();
    let (fits, left_out, notes) = FitRequest::from_linked_callouts(&m.callouts, &m.faces);
    assert!(
        left_out.is_empty() && notes.is_empty(),
        "{left_out:?} {notes:?}"
    );
    let mut job = Job::new(Settings {
        fits,
        ..showcase_shaft_settings()
    });
    job.set_part_with_faces("showcase_shaft", m.merged(), m.faces.clone());
    job.set_callouts(m.callouts);
    job
}

fn arc_samples(a: Zr, b: Zr, c: Zr, clockwise: bool) -> Vec<Zr> {
    let ang = |p: Zr| (p.r - c.r).atan2(p.z - c.z);
    let (a0, a1) = (ang(a), ang(b));
    let mut sweep = if clockwise {
        -(a0 - a1).rem_euclid(TAU)
    } else {
        (a1 - a0).rem_euclid(TAU)
    };
    if sweep.abs() < 1e-12 {
        sweep = if clockwise { -TAU } else { TAU };
    }
    let r = a.distance(c).max(b.distance(c));
    let sag = 1e-4;
    let step = if r > sag {
        2.0 * (1.0 - sag / r).acos()
    } else {
        TAU
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((sweep.abs() / step).ceil() as usize).clamp(4, 2000);
    (1..=n)
        .map(|i| {
            if i == n {
                b
            } else {
                #[allow(clippy::cast_precision_loss)]
                let t = a0 + sweep * (i as f64 / n as f64);
                Zr::new(c.z + r * t.cos(), c.r + r * t.sin())
            }
        })
        .collect()
}

/// Synthesizes a LinuxCNC servo-rate CSV trace from `program` executed at `actual_work_zero`
/// (`Z, radius`). Using `actual_work_zero != expected_work_zero` models a setup offset error
/// cleanly without altering the G-code.
fn synthetic_trace(program: &Program, actual_work_zero: Zr) -> String {
    use std::fmt::Write as _;
    let nc = read(&program.text, Dialect::LinuxCnc).expect("read LinuxCNC program");
    let mut out = String::from(
        "sample,t_s,x_mm,z_mm,spindle_revs,spindle_rpm,vel_mm_s,tool,line,motion_type,in_position\n",
    );
    let mut sample: u64 = 0;
    let mut t_s: f64 = 0.0;
    let mut revs: f64 = 0.0;
    let mut prev_tool: i32 = -1;
    let mut last_pos = Zr::new(0.0, 0.0);
    let mut last_line: i32 = 1;
    let mut last_mtype: i32 = 1;
    let mut last_rpm: f64 = 0.0;

    let emit = |out: &mut String,
                sample: &mut u64,
                t_s: f64,
                pos: Zr,
                revs: f64,
                rpm: f64,
                tool: i32,
                line: i32,
                mtype: i32,
                in_pos: bool| {
        let x = actual_work_zero.r + pos.r;
        let z = actual_work_zero.z + pos.z;
        let in_p = i32::from(in_pos);
        let _ = writeln!(
            out,
            "{},{t_s:.6},{x:.6},{z:.6},{revs:.6},{rpm:.3},0.0,{tool},{line},{mtype},{in_p}",
            *sample
        );
        *sample += 1;
    };

    for (idx, m) in nc.motions.iter().enumerate() {
        let tool = i32::try_from(m.tool.unwrap_or(0)).unwrap_or(0);
        let line = i32::try_from(m.line).unwrap_or(1);
        let rpm_at = |r: f64| -> f64 {
            if !m.spindle.running {
                return 0.0;
            }
            let mag = match m.spindle.speed {
                Some(SpindleSpeed::Rpm(s)) => s,
                Some(SpindleSpeed::Css { vc, max_rpm }) => {
                    let d = (2.0 * r.abs()).max(1.0);
                    let raw = (vc * 1000.0) / (PI * d);
                    max_rpm.map_or(raw, |cap| raw.min(cap))
                }
                None => 0.0,
            };
            if m.spindle.clockwise {
                mag
            } else {
                -mag
            }
        };

        if idx == 0 {
            let rpm = rpm_at(m.to.r);
            emit(
                &mut out,
                &mut sample,
                t_s,
                m.to,
                revs,
                rpm,
                tool,
                line,
                1,
                false,
            );
            prev_tool = tool;
            last_pos = m.to;
            last_line = line;
            last_mtype = 1;
            last_rpm = rpm;
            continue;
        }

        let mut segs: Vec<(Zr, Zr, i32, f64)> = Vec::new();
        match m.kind {
            MotionKind::Rapid => segs.push((m.from, m.to, 1, 20.0)),
            MotionKind::Linear { feed } => {
                let speed = (feed * rpm_at(m.to.r).abs() / 60.0).max(2.0);
                segs.push((m.from, m.to, 2, speed));
            }
            MotionKind::Thread { lead } => {
                let speed = (lead * rpm_at(m.to.r).abs() / 60.0).max(5.0);
                segs.push((m.from, m.to, 2, speed));
            }
            MotionKind::Arc {
                clockwise,
                centre,
                feed,
            } => {
                let speed = (feed * rpm_at(m.to.r).abs() / 60.0).max(2.0);
                let mut cur = m.from;
                for q in arc_samples(m.from, m.to, centre, clockwise) {
                    segs.push((cur, q, 3, speed));
                    cur = q;
                }
            }
            MotionKind::ThreadCycle(c) => {
                let cycle = ThreadCycle {
                    pitch: c.pitch,
                    z_start: m.from.z,
                    z_end: c.z_end,
                    drive_r: m.from.r,
                    crest_r: m.from.r + c.crest_offset,
                    depth: c.depth,
                    first_depth: c.first_depth,
                    degression: c.degression,
                    compound_deg: c.compound_deg,
                    spring_passes: c.spring_passes,
                };
                let mut cur = m.from;
                for mv in &cycle.path().moves {
                    let (mtype, speed) = match mv.kind {
                        intuicam_cam::MoveKind::Rapid => (1, 20.0),
                        intuicam_cam::MoveKind::Dwell { .. } => continue,
                        intuicam_cam::MoveKind::Feed { feed } => (2, (feed * 10.0).max(2.0)),
                        intuicam_cam::MoveKind::Thread { lead } => (2, (lead * 10.0).max(5.0)),
                    };
                    segs.push((cur, mv.to, mtype, speed));
                    cur = mv.to;
                }
            }
        }

        if tool != prev_tool {
            let start_p = segs.first().map_or(m.from, |s| s.0);
            let rpm = rpm_at(start_p.r);
            t_s += 0.005;
            revs += (rpm / 60.0) * 0.005;
            emit(
                &mut out,
                &mut sample,
                t_s,
                start_p,
                revs,
                rpm,
                tool,
                line,
                segs.first().map_or(1, |s| s.2),
                false,
            );
            prev_tool = tool;
        }

        for (a, b, mtype, speed) in segs {
            let dist = a.distance(b);
            if mtype == 3 {
                let dt = (dist / speed).max(0.001);
                let rpm = rpm_at(b.r);
                t_s += dt;
                revs += (rpm / 60.0) * dt;
                emit(
                    &mut out,
                    &mut sample,
                    t_s,
                    b,
                    revs,
                    rpm,
                    tool,
                    line,
                    mtype,
                    false,
                );
                last_pos = b;
                last_line = line;
                last_mtype = mtype;
                last_rpm = rpm;
                continue;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let steps = ((dist / 1.5).ceil() as usize).clamp(4, 120);
            let step_dt = (dist / speed / steps as f64).max(0.002);
            for k in 1..=steps {
                #[allow(clippy::cast_precision_loss)]
                let frac = k as f64 / steps as f64;
                let p = a + (b - a) * frac;
                let rpm = rpm_at(p.r);
                t_s += step_dt;
                revs += (rpm / 60.0) * step_dt;
                emit(
                    &mut out,
                    &mut sample,
                    t_s,
                    p,
                    revs,
                    rpm,
                    tool,
                    line,
                    mtype,
                    false,
                );
                last_pos = p;
                last_line = line;
                last_mtype = mtype;
                last_rpm = rpm;
            }
        }
    }

    t_s += 0.005;
    emit(
        &mut out,
        &mut sample,
        t_s,
        last_pos,
        revs,
        last_rpm,
        prev_tool.max(0),
        last_line,
        last_mtype,
        true,
    );
    out
}

// Reference: ISO 965-1 / ISO 6410-1 (M24×1.5-6g rear thread zone combined across setups),
// ISO 286-2:2019 Table 22 (Ø20 k5 bearing seat: Quality finding only), ISO 2768-1 class m
// (±0.2 mm on Ø20–Ø30, ±0.3 mm on 74 mm overall length), and ISO 841 180° flip map.
#[test]
fn showcase_shaft_multi_setup_verifies_both_setups_and_honors_rear_thread() {
    let mut job = showcase_shaft_job();
    let notes = job.analysis().unwrap().warnings.clone();
    let multi = job
        .multi_setup_plan(MultiSetupOptions {
            strategy: SetupStrategy::Auto,
            ..MultiSetupOptions::default()
        })
        .unwrap();
    let s2 = multi.op2.as_ref().expect("showcase_shaft requires setup 2");
    assert!(
        !s2.plan.thread_zones.is_empty(),
        "setup 2 cuts rear M24x1.5-6g thread"
    );

    let (prog1, _) = post_setup(&multi, 1, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let (prog2, _) = post_setup(&multi, 2, &job.settings, &notes)
        .unwrap()
        .unwrap();

    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let g54 = twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face);
    let g55 = twin_work_zero(&kin, s2.plan.workpiece.chuck_face);
    let csv1 = synthetic_trace(&prog1, g54);
    let csv2 = synthetic_trace(&prog2, g55);

    let op1 = RunInput {
        program: &prog1,
        trace: Some(&csv1),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g54,
        kinematics: kin,
        scene: None,
    };
    let op2 = RunInput {
        program: &prog2,
        trace: Some(&csv2),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g55,
        kinematics: kin,
        scene: None,
    };
    let mut t = 0.0_f64;
    let mut clock = || {
        t += 0.01;
        t
    };
    let report = verify_multi_setup(
        &mut job,
        &multi,
        &op1,
        Some(&op2),
        &VerifyOptions::default(),
        &mut clock,
    );

    assert_eq!(report.setups, Some(2));
    assert_eq!(report.stages.len(), 5);
    assert_eq!(
        report.critical().count(),
        0,
        "unexpected critical findings: {:#?}",
        report.critical().collect::<Vec<_>>()
    );
    let part_stage = report
        .stages
        .iter()
        .find(|s| s.id == StageId::Part)
        .unwrap();
    assert_eq!(
        part_stage.verdict,
        Verdict::ProvenWithFindings,
        "Part stage findings: {:#?}",
        report
            .findings
            .iter()
            .filter(|f| f.stage == StageId::Part)
            .collect::<Vec<_>>()
    );
    let sizes = report.sizes.as_ref().unwrap();
    let non_drill_cone: Vec<_> = sizes
        .checks
        .iter()
        .filter(|c| !c.label.contains("bore Ø12") && !c.label.contains("shoulder at 6.000"))
        .collect();
    assert!(
        non_drill_cone
            .iter()
            .all(|c| c.decision == Decision::Conform),
        "expected all turned features and overall length to conform: {non_drill_cone:#?}"
    );
    // Rear M24x1.5-6g thread zone is honored: Ø24.000 cylinder is skipped from smooth-diameter checks.
    assert!(
        !sizes
            .checks
            .iter()
            .any(|c| (c.zone.nominal_mm - 24.0).abs() < 0.05),
        "threaded Ø24 spigot must be skipped by combined thread_zones: {:#?}",
        sizes.checks
    );
    assert!(report.material.is_some());
    assert!(report.setup2_material.is_some());
    assert!(!report.setup2_nominal.is_empty());
    assert!(report.trace.is_some());
    assert!(report.setup2_trace.is_some());

    let n1 = MachineTrace::parse(&csv1).unwrap().samples.len();
    let n2 = MachineTrace::parse(&csv2).unwrap().samples.len();
    assert_eq!(report.samples, n1 + n2);
}

// Reference: ISO 2768-1:1991 Table 1 class m (±0.2 mm on faces up to 30 mm, ±0.3 mm on 74 mm
// overall length) and ISO 14253-1:2017 §5.2: shifting Setup 2 work offset G55 Z by −0.500 mm
// faces the back end 0.500 mm too short (length 73.5 mm < 73.7 − U), which must refuse the
// run with `setup == Some(2)`.
#[test]
fn sabotaged_op2_trace_is_refused_with_setup_two() {
    let mut job = showcase_shaft_job();
    let notes = job.analysis().unwrap().warnings.clone();
    let multi = job
        .multi_setup_plan(MultiSetupOptions {
            strategy: SetupStrategy::Auto,
            ..MultiSetupOptions::default()
        })
        .unwrap();
    let s2 = multi.op2.as_ref().unwrap();
    let (prog1, _) = post_setup(&multi, 1, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let (prog2, _) = post_setup(&multi, 2, &job.settings, &notes)
        .unwrap()
        .unwrap();

    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let g54 = twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face);
    let g55 = twin_work_zero(&kin, s2.plan.workpiece.chuck_face);
    let csv1 = synthetic_trace(&prog1, g54);
    // Sabotage Op2: shift G55 Z by -0.5 mm (cuts back face 0.5 mm short).
    let csv2 = synthetic_trace(&prog2, Zr::new(g55.z - 0.5, g55.r));

    let op1 = RunInput {
        program: &prog1,
        trace: Some(&csv1),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g54,
        kinematics: kin,
        scene: None,
    };
    let op2 = RunInput {
        program: &prog2,
        trace: Some(&csv2),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g55,
        kinematics: kin,
        scene: None,
    };
    let mut t = 0.0_f64;
    let mut clock = || {
        t += 0.01;
        t
    };
    let report = verify_multi_setup(
        &mut job,
        &multi,
        &op1,
        Some(&op2),
        &VerifyOptions::default(),
        &mut clock,
    );

    assert_eq!(report.verdict(), Verdict::Refused);
    assert!(
        report.critical().any(|f| f.setup == Some(2)
            && f.stage == StageId::Part
            && f.kind == "face"
            && f.line.is_some()),
        "expected critical Setup 2 face finding, got: {:#?}",
        report.critical().collect::<Vec<_>>()
    );
    let len = report
        .sizes
        .as_ref()
        .unwrap()
        .checks
        .iter()
        .find(|c| c.label.contains("overall length"))
        .unwrap();
    assert_eq!(len.decision, Decision::NonConform);
    assert!((len.measured_max_mm.unwrap() - 73.5).abs() < 0.05);
}

// Reference: closed-loop verification principle ("Nothing hidden", docs/plans/closed-loop-verification.md §2):
// verifying only Op1 of a two-setup plan when Op2 has no trace must yield Verdict::NotVerified.
#[test]
fn missing_op2_trace_returns_not_verified() {
    let mut job = showcase_shaft_job();
    let notes = job.analysis().unwrap().warnings.clone();
    let multi = job
        .multi_setup_plan(MultiSetupOptions {
            strategy: SetupStrategy::Auto,
            ..MultiSetupOptions::default()
        })
        .unwrap();
    let s2 = multi.op2.as_ref().unwrap();
    let (prog1, _) = post_setup(&multi, 1, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let (prog2, _) = post_setup(&multi, 2, &job.settings, &notes)
        .unwrap()
        .unwrap();

    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let g54 = twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face);
    let g55 = twin_work_zero(&kin, s2.plan.workpiece.chuck_face);
    let csv1 = synthetic_trace(&prog1, g54);

    let op1 = RunInput {
        program: &prog1,
        trace: Some(&csv1),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g54,
        kinematics: kin,
        scene: None,
    };
    let op2_no_trace = RunInput {
        program: &prog2,
        trace: None,
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g55,
        kinematics: kin,
        scene: None,
    };

    let mut t = 0.0_f64;
    let mut clock = || {
        t += 0.01;
        t
    };
    let r_none = verify_multi_setup(
        &mut job,
        &multi,
        &op1,
        None,
        &VerifyOptions::default(),
        &mut clock,
    );
    assert_eq!(r_none.setups, Some(2));
    assert_eq!(r_none.verdict(), Verdict::NotVerified);

    let r_empty = verify_multi_setup(
        &mut job,
        &multi,
        &op1,
        Some(&op2_no_trace),
        &VerifyOptions::default(),
        &mut clock,
    );
    assert_eq!(r_empty.setups, Some(2));
    assert_eq!(r_empty.verdict(), Verdict::NotVerified);
    assert_eq!(
        r_empty
            .stages
            .iter()
            .find(|s| s.id == StageId::Run)
            .unwrap()
            .verdict,
        Verdict::NotVerified
    );
}

// Reference: collar_shaft is monotonic towards the chuck apart from a 3 mm groove, so
// SetupStrategy::Auto plans a single setup (multi.op2.is_none()); verify_multi_setup falls
// back cleanly to verifying Op1 alone with setups == Some(1).
#[test]
fn single_setup_part_verifies_with_one_setup() {
    let bytes = std::fs::read(root().join("assets/models/collar_shaft.step")).unwrap();
    let m = intuicam_io::read_model("collar_shaft.step", &bytes).unwrap();
    let mut job = Job::new(Settings {
        tools: ToolLibrary::default_lathe(),
        ..Settings::default()
    });
    job.set_part_with_faces("collar_shaft", m.merged(), m.faces.clone());
    let notes = job.analysis().unwrap().warnings.clone();
    let multi = job
        .multi_setup_plan(MultiSetupOptions {
            strategy: SetupStrategy::Auto,
            ..MultiSetupOptions::default()
        })
        .unwrap();
    assert!(multi.op2.is_none());
    let (prog1, _) = post_setup(&multi, 1, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let g54 = twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face);
    let csv1 = synthetic_trace(&prog1, g54);
    let op1 = RunInput {
        program: &prog1,
        trace: Some(&csv1),
        run_errors: &[],
        load_peak_percent: None,
        work_zero: g54,
        kinematics: kin,
        scene: None,
    };
    let mut t = 0.0_f64;
    let mut clock = || {
        t += 0.01;
        t
    };
    let report = verify_multi_setup(
        &mut job,
        &multi,
        &op1,
        None,
        &VerifyOptions::default(),
        &mut clock,
    );
    assert_eq!(report.setups, Some(1));
    assert_eq!(report.critical().count(), 0);
    assert!(report
        .findings
        .iter()
        .all(|f| f.severity != Severity::Critical));
    assert_eq!(
        report
            .stages
            .iter()
            .find(|s| s.id == StageId::Part)
            .unwrap()
            .verdict,
        Verdict::Proven
    );
}

// Reference: ISO 14253-1:2017 §5 and ISO 2768-1 class m on a Ø12 × 130 shaft turned in a
// tailstock centre (#332). The centre hole (ISO 6411-A2.5/5.3) is not in the model; the
// hole is planned, so it is no deviation of the front face. ISO 6983-1: M00 stops the
// program for the operator, M05 the spindle first.
#[test]
fn a_shaft_turned_in_a_tailstock_centre_verifies() {
    let length = 130.0;
    let section = [
        Zr::new(0.0, 0.0),
        Zr::new(length, 0.0),
        Zr::new(length, 6.0),
        Zr::new(0.0, 6.0),
    ];
    let mesh = revolve(
        &section,
        256,
        &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X),
    );
    let mut settings = Settings {
        tools: ToolLibrary::paulimot_12mm_with_drills(),
        tailstock: TailstockUse::Auto,
        ..Settings::default()
    };
    settings.edges.deburr = false;
    let mut job = Job::new(settings);
    job.set_part("slender shaft", mesh);
    let prog = job.program().unwrap().clone();
    let run_in = prog.text.find("RUN THE TAILSTOCK CENTRE").expect("run in");
    let back_off = prog
        .text
        .find("BACK THE TAILSTOCK CENTRE OFF")
        .expect("back off");
    assert!(run_in < back_off);
    // between M05 and M00 there is nothing but what the operator has to do; a tool that is
    // changed by hand at the same time is asked for at the same stop
    for at in [run_in, back_off] {
        let code = |l: &&str| !l.starts_with('(');
        let begin = prog.text[..at].rfind('\n').unwrap() + 1;
        let before = prog.text[..begin].lines().rfind(code);
        let after = prog.text[begin..].lines().find(code);
        assert_eq!((before, after), (Some("M05"), Some("M00")));
    }

    let plan = job.plan().unwrap().clone();
    assert!(plan.workpiece.centre_hole.is_some());
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let g54 = twin_work_zero(&kin, plan.workpiece.chuck_face);
    let csv = synthetic_trace(&prog, g54);
    let mut clock = || 0.0;
    let report = verify(
        &mut job,
        &RunInput {
            program: &prog,
            trace: Some(&csv),
            run_errors: &[],
            load_peak_percent: None,
            work_zero: g54,
            kinematics: kin,
            scene: None,
        },
        &VerifyOptions::default(),
        &mut clock,
    );
    assert_eq!(
        report.critical().count(),
        0,
        "{:#?}",
        report.critical().collect::<Vec<_>>()
    );
    assert!(!report.stations.is_empty());
}

// Reference: the drawing (`intuicam_cam::samples::showcase_shaft_section`): Ø12 × 6 opening
// Ø8.5 to 16 deep with a 118° point, 74 mm long. Turned end for end (ISO 841, z₂ = −L − z₁)
// the bore opens at the chuck, so setup 2 has to make it (#436). Pappus's second theorem
// gives the volume it takes out: π(6²·6 + 4.25²·10 + 4.25²·h/3), h = 4.25/tan 59°. The run
// that leaves setup 2's bore out must be refused by the sizes of ISO 2768-1 class m.
#[test]
fn a_bore_at_the_back_is_made_by_setup_2_and_seen_by_the_closed_loop() {
    use intuicam_cam::OperationKind as K;
    let mut job = showcase_shaft_job();
    job.settings.analysis.flip = true;
    // the drawing's roundovers are given in the frame of the part as it was
    job.settings.edges.rounds.clear();
    let notes = job.analysis().unwrap().warnings.clone();
    let multi = job
        .multi_setup_plan(MultiSetupOptions::default())
        .expect("plan");
    let s2 = multi.op2.as_ref().expect("the bore asks for setup 2");
    let bores = |p: &intuicam_cam::Plan| {
        p.operations
            .iter()
            .filter(|o| matches!(o.kind, K::Drilling | K::RoughBoring | K::FinishBoring))
            .count()
    };
    assert_eq!(bores(&multi.op1.plan), 0);
    assert!(bores(&s2.plan) >= 2, "{:?}", s2.plan.warnings);

    // the Ø12 drill's 118° point leaves its cone on the step down to Ø8.5 (#438). It touches
    // the step's 0.2 mm edge break at r 4.45, z −6, so it meets the Ø12 wall at
    // z = −6 + (6 − 4.45)/tan 59°
    let cone = -6.0 + (6.0 - 4.45) / 59f64.to_radians().tan();
    assert!(
        s2.plan.warnings.iter().any(|w| {
            w.severity == Severity::Incomplete
                && w.message.starts_with("the drills leave")
                && w.message.contains(&format!("at z {cone:.2}…"))
        }),
        "{:?}",
        s2.plan.warnings
    );

    // what is left of the bar on the finished part: the drawing's volume
    let h = 4.25 / 59f64.to_radians().tan();
    let bore = PI * (36.0 * 6.0 + 4.25 * 4.25 * (10.0 + h / 3.0));
    let v = |s: &[Zr]| intuicam_geom::lathe::revolved_volume(s).abs();
    let a = job.analysis().unwrap().clone();
    let (whole, solid) = (v(&a.profile.finished_section()), v(&a.profile.section()));
    assert!(
        ((solid - whole) / bore - 1.0).abs() < 1e-6,
        "{solid} - {whole} vs {bore}"
    );

    let (prog1, _) = post_setup(&multi, 1, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let (prog2, _) = post_setup(&multi, 2, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let g54 = twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face);
    let g55 = twin_work_zero(&kin, s2.plan.workpiece.chuck_face);
    let csv1 = synthetic_trace(&prog1, g54);
    let csv2 = synthetic_trace(&prog2, g55);
    // the same run with the drills and bars cutting air
    let bore_tools: Vec<String> = s2
        .plan
        .operations
        .iter()
        .filter(|o| matches!(o.kind, K::Drilling | K::RoughBoring | K::FinishBoring))
        .map(|o| o.tool_number.to_string())
        .collect();
    let air: String = csv2
        .lines()
        .map(|l| {
            let mut c: Vec<String> = l.split(',').map(String::from).collect();
            if bore_tools.contains(&c[7]) {
                c[3] = format!("{:.6}", g55.z + 50.0);
            }
            c.join(",") + "\n"
        })
        .collect();
    let mut run = |csv2: &str| {
        let input = |program, trace, work_zero| RunInput {
            program,
            trace: Some(trace),
            run_errors: &[],
            load_peak_percent: None,
            work_zero,
            kinematics: kin,
            scene: None,
        };
        let mut t = 0.0_f64;
        verify_multi_setup(
            &mut job,
            &multi,
            &input(&prog1, csv1.as_str(), g54),
            Some(&input(&prog2, csv2, g55)),
            &VerifyOptions::default(),
            &mut || {
                t += 0.01;
                t
            },
        )
    };
    let bore_checks = |r: &intuicam_project::verify::VerifyReport| {
        r.sizes
            .as_ref()
            .unwrap()
            .checks
            .iter()
            .filter(|c| c.label.starts_with("bore Ø"))
            .map(|c| (c.label.clone(), c.decision))
            .collect::<Vec<_>>()
    };
    let good = run(&csv2);
    assert_eq!(
        good.critical().count(),
        0,
        "{:#?}",
        good.critical().collect::<Vec<_>>()
    );
    // the Ø12 counterbore keeps the cone of its 118° drill point, as when it is at the
    // front: the plan says so, so the closed loop calls it incomplete, not critical
    assert_eq!(
        bore_checks(&good),
        [
            ("bore Ø8.500".to_string(), Decision::Conform),
            ("bore Ø12.000".to_string(), Decision::NonConform)
        ]
    );

    let bad = run(&air);
    assert_eq!(bore_checks(&bad)[0].1, Decision::NonConform);
    assert!(bad
        .critical()
        .any(|f| f.kind == "size" && f.message.starts_with("bore Ø8.5")));
}
