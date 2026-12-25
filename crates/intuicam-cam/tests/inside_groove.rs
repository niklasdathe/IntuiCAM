//! Circlip grooves inside a bore with the bar of the Intui tool set (issue #553).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// A bush Ø30 with the bore `bore` and a groove Ø`floor` × 1.1 whose front wall lies `deep`
/// behind the front face.
fn bush(bore: f64, floor: f64, deep: f64, length: f64) -> Plan {
    let (r, rf) = (bore / 2.0, floor / 2.0);
    let mesh = revolve(
        &[
            Zr::new(0.0, r),
            Zr::new(0.0, 15.0),
            Zr::new(-length, 15.0),
            Zr::new(-length, r),
            Zr::new(-deep - 1.1, r),
            Zr::new(-deep - 1.1, rf),
            Zr::new(-deep, rf),
            Zr::new(-deep, r),
        ],
        160,
        &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X),
    );
    let machine = MachineProfile::intui_lathe();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::intui_standard(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

fn uncut(p: &Plan) -> bool {
    p.warnings
        .iter()
        .any(|w| w.severity == Severity::Incomplete && w.message.contains("grooving blade"))
}

// References: DIN 472 (circlips for bores), size 16: groove Ø16.8 × 1.1 (from makers' circlip
// tables, the standard's text is unverified); the bar is MGR 8 B1.0 L22 with the data in
// IntuiLATHE `mechanics/params/tools.yaml`. Closed form: a corner radius r at the floor
// radius 8.4 puts the tooth's edge there.
#[test]
fn the_bar_cuts_a_circlip_groove() {
    let p = bush(16.0, 16.8, 10.0, 20.0);
    let msgs: Vec<_> = p.warnings.iter().map(|w| &w.message).collect();
    assert!(!uncut(&p), "{msgs:?}");
    let groove = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Grooving)
        .unwrap_or_else(|| panic!("{msgs:?}"));
    assert_eq!(groove.tool_id, "is-groove-in");
    let far = groove
        .path
        .moves
        .iter()
        .filter(|m| m.kind.cuts())
        .map(|m| m.to.r)
        .fold(0.0, f64::max);
    // 0.1 mm: the maker's corner radius
    assert!((far + 0.1 - 8.4).abs() < 0.02, "{far}");
    assert!(p.verification.gouge_area < 1e-4);
}

// Reference: the same bar's limits in its maker's data: 22 mm of reach, and a smallest bore
// of 8.1 mm.
#[test]
fn it_goes_no_deeper_than_its_neck_and_into_no_smaller_bore() {
    assert!(!uncut(&bush(16.0, 16.8, 18.0, 30.0)));
    assert!(uncut(&bush(16.0, 16.8, 24.0, 30.0)));
    assert!(uncut(&bush(8.0, 8.8, 5.0, 12.0)));
    assert!(!uncut(&bush(8.5, 9.3, 5.0, 12.0)));
}
