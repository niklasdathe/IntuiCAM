//! An external undercut under a high shoulder (issue #207): the blade comes down past
//! the shoulder, so the depth it needs is from the shoulder's top to the undercut's
//! floor, not the groove's depth below its lower rim.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::PlanRequest;
use intuicam_cam::{plan, OperationKind, Plan, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolKind, ToolLibrary};

/// Ø10 cylinder 12 mm long, a 4 mm undercut to Ø7, then a Ø40 shoulder 25 mm long.
/// The undercut's floor (r 3.5) lies 1.5 mm below its front rim (r 5) and 16.5 mm
/// below the shoulder's top (r 20).
const FLOOR: f64 = 3.5;
const SHOULDER: f64 = 20.0;

fn section() -> Vec<Zr> {
    let pts = [
        (0.0, 0.0),
        (0.0, 5.0),
        (-12.0, 5.0),
        (-12.0, FLOOR),
        (-16.0, FLOOR),
        (-16.0, SHOULDER),
        (-40.0, SHOULDER),
        (-40.0, 0.0),
    ];
    pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect()
}

fn plan_with_blade_reach(reach: f64) -> Plan {
    let mut s = section();
    // counter-clockwise, as the samples are drawn
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let mut tools = ToolLibrary::default_lathe();
    for t in &mut tools.tools {
        match &mut t.kind {
            ToolKind::Grooving { max_depth, .. } | ToolKind::Parting { max_depth, .. } => {
                *max_depth = reach;
            }
            _ => {}
        }
    }
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

// Reference: the blade's catalogue reach, the radial distance from its cutting edge to
// where the head widens (Sandvik Coromant CoroCut blade "max cutting depth" ar), held
// against the closed-form depth the blade must go below the highest material beside
// the slot: shoulder top − undercut floor = 20 − 3.5 = 16.5 mm.
#[test]
fn a_blade_too_short_for_the_shoulder_leaves_the_undercut_uncut() {
    let needed = SHOULDER - FLOOR;
    let p = plan_with_blade_reach(needed - 0.1);
    assert_eq!(p.uncut_grooves.len(), 1, "{:?}", p.uncut_grooves);
    let g = p.uncut_grooves[0];
    assert!(
        (g[0] + 16.0).abs() < 0.05 && (g[1] + 12.0).abs() < 0.05,
        "{g:?}"
    );
    assert!(
        (g[2] - FLOOR).abs() < 0.05 && (g[3] - SHOULDER).abs() < 0.05,
        "{g:?}"
    );
    let finding = p
        .warnings
        .iter()
        .find(|w| w.severity == Severity::Incomplete && w.contains("left uncut"))
        .expect("an Incomplete finding for the uncut undercut");
    assert!(finding.contains("16.50 mm"), "{}", finding.message);
    // no blade plunged it, and nothing critical (no holder through the shoulder)
    assert!(
        !p.operations
            .iter()
            .any(|o| o.kind == OperationKind::Grooving),
        "{:?}",
        p.operations.iter().map(|o| o.kind).collect::<Vec<_>>()
    );
    assert!(
        p.warnings.iter().all(|w| w.severity < Severity::Critical),
        "{:?}",
        p.warnings
    );
}

// Reference: as above; a blade that reaches 16.5 mm plunges the undercut.
#[test]
fn a_blade_long_enough_plunges_the_undercut() {
    let p = plan_with_blade_reach(SHOULDER - FLOOR + 0.1);
    assert!(p.uncut_grooves.is_empty(), "{:?}", p.uncut_grooves);
    assert!(p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::Grooving));
}

// Reference: the owner's caliper measurement of the QA1212R-03 parting tool
// (assets/tools/solidcraft/measurements/qa-1212.json): the insert stands 0.5 mm proud
// of a straight left side (towards the chuck, its corner), and the head widens only to
// the right. The blade therefore goes down beside a shoulder at the undercut's back
// wall whatever the shoulder's height; only the front rim (r 5, 1.5 mm above the floor)
// is beside the widening head.
#[test]
fn the_measured_paulimot_blade_plunges_beside_a_high_shoulder() {
    let mut s = section();
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::paulimot_12mm();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    assert!(p.uncut_grooves.is_empty(), "{:?}", p.uncut_grooves);
    assert!(p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::Grooving && o.tool_id == "qa-1212"));
    // a graze within the model's accuracy (1 µm) is no collision, as in the bench
    assert!(
        p.verification.holder_collision_depth <= 1e-3,
        "{:?}",
        p.verification
    );
    assert!(
        p.warnings.iter().all(|w| w.severity < Severity::Critical),
        "{:?}",
        p.warnings
    );
}
