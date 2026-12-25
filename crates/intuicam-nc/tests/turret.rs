//! The turret beside the cutting tool, on the path the machine ran.

use intuicam_analysis::{recognize_features, StockForm, StockSpec, TurnProfile};
use intuicam_cam::{plan, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_nc::trace::TraceSample;
use intuicam_nc::{turret_collisions, MachineTrace, RunFindingKind, ToolTableEntry};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

const LEN: f64 = 40.0;

/// A plain bar of diameter `d`, faced by T1.
fn bar(d: f64, machine: &MachineProfile, tools: &ToolLibrary) -> Plan {
    let r = d / 2.0;
    let prof = TurnProfile {
        face_recesses: Vec::new(),
        outer: [(0.0, 0.0), (0.0, r), (-LEN, r), (-LEN, 0.0)]
            .map(|(z, r)| Zr::new(z, r))
            .to_vec(),
        inner: vec![],
        length: LEN,
        max_radius: r,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: d,
        length: LEN + 30.0,
        front_allowance: 1.0, // faced with T1
        chuck_face_z: -LEN - 40.0,
        parting_z: -LEN,
        fits_chuck: true,
        reason: String::new(),
    };
    plan(&PlanRequest {
        profile: &prof,
        features: &recognize_features(&prof),
        stock: &stock,
        material: &builtin_material("c45").unwrap(),
        machine,
        tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .unwrap()
}

/// T1 goes straight in to Ø16 at 30 mm behind the front, 0.02 mm a sample, line 9 the feed.
fn plunge(r: f64) -> MachineTrace {
    let mut samples = Vec::new();
    let mut push = |x: f64, z: f64, line: i32, motion_type: i32| {
        #[allow(clippy::cast_precision_loss)]
        let t = samples.len() as f64 * 0.001;
        samples.push(TraceSample {
            sample: samples.len() as u64,
            t_s: t,
            x_mm: x,
            z_mm: z,
            spindle_revs: 20.0 * t,
            spindle_rpm: 1200.0,
            vel_mm_s: 20.0,
            tool: 1,
            line,
            motion_type,
            in_position: false,
        });
    };
    push(r + 5.0, 5.0, 7, 1);
    push(r + 5.0, 5.0, 8, 1);
    push(r + 5.0, -30.0, 8, 1);
    let mut x = r + 5.0;
    while x > 8.0 {
        push(x, -30.0, 9, 2);
        x -= 0.02;
    }
    MachineTrace { samples }
}

/// Reference: manifold3d 4.0.0 on the exported meshes: with station 3 (T1) at the work and a Ø50
/// bar that reaches 30 mm past the tool plane, disc and bar first touch with the tip at X 10.951
/// (bisection on their intersection), at the corners of the hollow in the lug. A Ø30 bar is touched only at X 5.
#[test]
fn the_disc_hits_the_bar_at_the_line_it_happens() {
    let (machine, tools) = (MachineProfile::intui_lathe(), ToolLibrary::intui_standard());
    let run = |d: f64| {
        let p = bar(d, &machine, &tools);
        let op = p.operations.iter().find(|o| o.tool_number == 1).unwrap();
        let table = [ToolTableEntry {
            number: 1,
            nose_radius: op.nose_radius,
            orientation: 2,
        }];
        let zero = Zr::new(0.0, 0.0);
        turret_collisions(&p, &machine, &tools, &plunge(d / 2.0), &table, zero, 7)
    };
    let f: Vec<_> = run(50.0)
        .into_iter()
        .filter(|f| f.message.contains("the turret disc hits the work"))
        .collect();
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!((f[0].kind, f[0].line), (RunFindingKind::Turret, 9));
    assert_eq!(f[0].severity, Severity::Critical);
    assert!((f[0].x_mm - 10.951).abs() < 0.05, "{}", f[0].x_mm);
    assert!(run(30.0).is_empty(), "{:#?}", run(30.0));
}
