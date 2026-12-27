//! The spindle's load along a run ([`intuicam_nc::spindle`]).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::Frame;
use intuicam_nc::read::{Spindle, SpindleSpeed};
use intuicam_nc::{
    spindle_load, FeedMode, MachineTrace, Motion, MotionKind, NcProgram, RunFindingKind,
    ToolTableEntry, TraceSample,
};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, SpindleEnvelope, ToolLibrary};

const LINE: i32 = 20;
const DEPTH: f64 = 3.0;
const FEED: f64 = 0.2;
const LENGTH: f64 = 35.0;

fn shaft(machine: &MachineProfile) -> Plan {
    let section =
        [(-40.0, 0.0), (-40.0, 10.0), (0.0, 10.0), (0.0, 0.0)].map(|(z, r)| Zr::new(z, r));
    let mesh = revolve(&section, 128, &Frame::default());
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine,
        tools: &ToolLibrary::default_lathe(),
        quality: Quality::default(),
        threads: &[],
        fits: &[],
    })
    .unwrap()
}

/// One pass `DEPTH` deep along the bar at `rpm`: the program.
fn program(p: &Plan, tool: u32, rpm: f64) -> NcProgram {
    let r = p.workpiece.stock_radius - DEPTH;
    let motion = |line: usize, from: Zr, to: Zr, kind: MotionKind| Motion {
        line,
        tool: Some(tool),
        from,
        to,
        kind,
        spindle: Spindle {
            running: true,
            clockwise: true,
            speed: Some(SpindleSpeed::Rpm(rpm)),
        },
        feed_mode: FeedMode::PerRevolution,
        machine_x: false,
    };
    let (far, start) = (Zr::new(5.0, 40.0), Zr::new(5.0, r));
    let end = Zr::new(5.0 - LENGTH, r);
    let cut = usize::try_from(LINE).unwrap();
    NcProgram {
        motions: vec![
            motion(cut - 1, far, start, MotionKind::Rapid),
            motion(cut, start, end, MotionKind::Linear { feed: FEED }),
        ],
        ..NcProgram::default()
    }
}

/// Its run, sampled every 10 ms, at 5 times the programmed feed, as the sim is run to save
/// time: the load is the program's.
fn pass(p: &Plan, tool: i32, rpm: f64) -> MachineTrace {
    let speed = 5.0 * FEED * rpm / 60.0; // mm/s
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (LENGTH / speed / 0.01).round() as u64;
    let samples = (0..=n)
        .map(|k| {
            #[allow(clippy::cast_precision_loss)]
            let t = k as f64 * 0.01;
            TraceSample {
                sample: k,
                t_s: t,
                x_mm: p.workpiece.stock_radius - DEPTH,
                z_mm: 5.0 - speed * t,
                spindle_revs: rpm * t / 60.0,
                spindle_rpm: rpm,
                vel_mm_s: speed,
                tool,
                line: LINE,
                motion_type: 2,
                in_position: false,
            }
        })
        .collect();
    MachineTrace { samples }
}

// Reference: the power of a turning cut, P = kc·ap·f·vc/60 000 (kW), kc = kc1.1·h^−mc
// (Kienzle; Sandvik Coromant's formulas for turning), vc at the middle of the cut. The
// nose radius and the 95° edge move it by a few percent. IEC 60034-1 (momentary excess
// torque, unverified): a motor stands 1.6 times its torque for 15 s.
#[test]
fn a_cut_beyond_the_spindle_is_reported_with_its_power() {
    let material = builtin_material("c45").unwrap();
    let mut machine = MachineProfile::modulathe_v2();
    let p = shaft(&machine);
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::RoughTurning)
        .unwrap();
    let tools = [ToolTableEntry {
        number: op.tool_number,
        nose_radius: op.nose_radius,
        orientation: 2,
    }];
    let tool = i32::try_from(op.tool_number).unwrap();
    let power = |rpm: f64| {
        let vc = std::f64::consts::TAU * (p.workpiece.stock_radius - DEPTH / 2.0) * rpm / 1000.0;
        material.kc11 * FEED.powf(-material.mc) * DEPTH * FEED * vc / 60_000.0
    };
    let mut check = |rpm: f64, ratio: f64| {
        // rated at this speed: the net power is 0.8 of the motor's, and no torque in reserve
        machine.spindle_power_kw = power(rpm) / ratio / 0.8;
        machine.spindle_envelope =
            SpindleEnvelope::from_base_rpm(machine.spindle_power_kw, rpm, 0.8);
        let trace = pass(&p, tool, rpm);
        let nc = program(&p, op.tool_number, rpm);
        let zero = Zr::new(0.0, 0.0);
        spindle_load(&p, &trace, &tools, zero, &nc, &machine, &material)
    };
    // twice the power: it stalls
    let (f, load) = check(1000.0, 2.0);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!((f[0].kind, f[0].line), (RunFindingKind::SpindleLoad, LINE));
    assert_eq!(f[0].severity, Severity::Critical);
    assert!((load.worst_ratio / 2.0 - 1.0).abs() < 0.05, "{load:?}");
    // 1.3 times for the 30 mm in the bar: 9 s at 1000 rpm, 18 s at 500 rpm
    let (f, load) = check(1000.0, 1.3);
    assert!(f.is_empty(), "{f:#?}");
    assert!((load.worst_ratio / 1.3 - 1.0).abs() < 0.05, "{load:?}");
    let (f, _) = check(500.0, 1.3);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0].severity, Severity::Quality);
    // within its power
    let (f, load) = check(500.0, 0.9);
    assert!(f.is_empty(), "{f:#?}");
    assert!((load.worst_ratio / 0.9 - 1.0).abs() < 0.05, "{load:?}");
    // twice the power at 1000 rpm, on a spindle with constant power above 400 rpm: it has
    // 1000/400 of that torque there, so the cut needs 0.8 of the largest torque and only
    // slows the spindle down
    let net = power(1000.0) / 2.0;
    machine.spindle_power_kw = net;
    machine.spindle_envelope = SpindleEnvelope::from_base_rpm(net, 400.0, 1.0);
    let nc = program(&p, op.tool_number, 1000.0);
    let trace = pass(&p, tool, 1000.0);
    let (f, _) = spindle_load(
        &p,
        &trace,
        &tools,
        Zr::new(0.0, 0.0),
        &nc,
        &machine,
        &material,
    );
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0].severity, Severity::Quality);
    assert!(f[0].message.contains("slows down"), "{f:#?}");
}
