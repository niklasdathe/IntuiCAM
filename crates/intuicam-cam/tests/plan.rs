//! Planning a whole part: mesh → analysis → plan → simulation.
//!
//! The sample is a Ø20 shaft with a 1×45° chamfer, a 3 × 1.5 mm groove, a Ø30 collar
//! and a Ø12 blind bore 10 deep with a 118° drill-point bottom, turned from a tilted
//! mesh. Expected values come from the drawing and from closed forms:
//!
//! * what a rounded corner leaves in a sharp inside corner of angle α:
//!   `A(r, α) = r²·(cot(α/2) − (π − α)/2)` (see `tests/operations.rs`);
//! * the kinematic roughness `Ra = f²/(32 rε)` (Sandvik Coromant turning formulas);
//! * nose radii from the ISO 1832 insert codes (last digits: rε in 1/10 mm).

use std::f64::consts::PI;

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::shape::ARC_TOLERANCE;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn corner_leftover(r: f64, alpha_deg: f64) -> f64 {
    let a = alpha_deg.to_radians();
    r * r * (1.0 / (a / 2.0).tan() - (PI - a) / 2.0)
}

fn sample_section() -> Vec<Zr> {
    let apex = -10.0 - 6.0 / 59f64.to_radians().tan();
    let pts = [
        (apex, 0.0),
        (-60.0, 0.0),
        (-60.0, 15.0),
        (-30.0, 15.0),
        (-30.0, 10.0),
        (-24.0, 10.0),
        (-24.0, 8.5),
        (-21.0, 8.5),
        (-21.0, 10.0),
        (-1.0, 10.0),
        (0.0, 9.0),
        (0.0, 6.0),
        (-10.0, 6.0),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    v.reverse();
    v
}

fn sample_plan(quality: Quality) -> Plan {
    let frame = Frame::from_z(
        DVec3::new(40.0, 7.0, -3.0),
        -DVec3::new(1.0, -2.0, 0.5).normalize(),
        DVec3::X,
    );
    let mesh = revolve(&sample_section(), 160, &frame);
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::default_lathe();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality,
    })
    .expect("plan")
}

#[test]
fn sample_part_is_planned_in_shop_order() {
    let p = sample_plan(Quality::default());
    let kinds: Vec<OperationKind> = p.operations.iter().map(|o| o.kind).collect();
    // Reference: operation order of common turning practice (Sandvik Coromant, Metal
    // Cutting Technology, turning): face, drill, rough OD/ID, finish OD/ID, groove, part.
    assert_eq!(
        kinds,
        [
            OperationKind::Facing,
            OperationKind::Drilling,
            OperationKind::RoughTurning,
            OperationKind::RoughBoring,
            OperationKind::FinishTurning,
            OperationKind::FinishBoring,
            OperationKind::Grooving,
            OperationKind::PartingOff,
        ]
    );
    let tool = |k| {
        p.operations
            .iter()
            .find(|o| o.kind == k)
            .map(|o| o.tool_id.as_str())
            .unwrap()
    };
    // Ø12 bore: the largest drill leaving ≥ 0.5 mm a side is Ø10, which admits the
    // DCMT 07 bar (min bore Ø10).
    assert_eq!(tool(OperationKind::Drilling), "drill-10");
    assert_eq!(tool(OperationKind::RoughTurning), "od-rough"); // CNMG, εr 80°
    assert_eq!(tool(OperationKind::FinishTurning), "od-finish"); // VBMT, εr 35°
    assert_eq!(tool(OperationKind::Grooving), "od-groove-3"); // 3 mm groove
    assert_eq!(tool(OperationKind::PartingOff), "parting-3");
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
}

#[test]
fn finishing_feed_meets_the_roughness() {
    let p = sample_plan(Quality::default());
    let fin = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    // Reference: Ra = f²/(32 rε) (Sandvik). VBMT 160404 → rε = 0.4 (ISO 1832); for
    // Ra 1.6 µm the feed may be at most sqrt(1.6 · 32 · 0.4 / 1000) = 0.1431 mm/rev.
    let f_max = (1.6f64 * 32.0 * 0.4 / 1000.0).sqrt();
    assert!(fin.nose_radius == 0.4);
    assert!(fin.cutting.feed_per_rev <= f_max + 1e-12);
    let ra = 1000.0 * fin.cutting.feed_per_rev.powi(2) / (32.0 * 0.4);
    assert!(ra <= 1.6 + 1e-9, "{ra}");
    // every feed move of the finishing pass runs at that feed
    for m in &fin.path.moves {
        if let intuicam_cam::MoveKind::Feed { feed } = m.kind {
            assert!((feed - fin.cutting.feed_per_rev).abs() < 1e-12);
        }
    }
}

#[test]
fn simulation_leaves_only_the_corner_radii() {
    let p = sample_plan(Quality::default());
    let v = &p.verification;
    assert!(v.gouge_area < 1e-4, "{v:?}");
    assert!(v.rapid_collision_area < 1e-9, "{v:?}");
    // inside corners: shoulder (VBMT rε 0.4, 90°), two groove corners (blade rc 0.2,
    // 90°), bore bottom (DCMT 070202 rε 0.2; wall to 118° cone: 180° − 59° = 121°)
    let expected =
        corner_leftover(0.4, 90.0) + 2.0 * corner_leftover(0.2, 90.0) + corner_leftover(0.2, 121.0);
    // the circumscribed tool polygons may cut up to ARC_TOLERANCE deeper along each arc
    let slack =
        ARC_TOLERANCE * (0.4 * PI / 2.0 + 2.0 * 0.2 * PI / 2.0 + 0.2 * 59f64.to_radians()) + 1e-4;
    assert!(
        (v.leftover_area - expected).abs() <= slack,
        "{} vs {expected} ± {slack}",
        v.leftover_area
    );
}

// Reference: the cycle time is the sum of the operation times (each t = ∫ ds/(f·n),
// Sandvik) and one tool change per change of tool.
#[test]
fn cycle_time_adds_up() {
    let p = sample_plan(Quality::default());
    let machine = MachineProfile::generic_fanuc();
    let mut tools: Vec<&str> = p.operations.iter().map(|o| o.tool_id.as_str()).collect();
    tools.dedup();
    let sum: f64 = p.operations.iter().map(|o| o.time_s).sum::<f64>()
        + tools.len() as f64 * machine.tool_change_time;
    assert!((p.cycle_time_s - sum).abs() < 1e-9);
    assert!(
        p.cycle_time_s > 30.0 && p.cycle_time_s < 1200.0,
        "{}",
        p.cycle_time_s
    );
}
