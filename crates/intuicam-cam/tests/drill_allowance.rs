//! A drill larger than the hole it makes (issue #527): within the hole's tolerance it
//! takes the excess from the wall on purpose, which is no gouge; a fit is narrower than
//! that and is not drilled oversize.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::fit::FitRequest;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolKind, ToolLibrary};

/// Ø15 × 15.5 with a flat Ø10.1 hole 7 deep, its mouth broken by `chamfer`.
fn planned(chamfer: f64, fits: &[FitRequest]) -> Plan {
    let mut s = vec![Zr::new(-15.5, 0.0), Zr::new(-15.5, 7.5), Zr::new(0.0, 7.5)];
    s.push(Zr::new(0.0, 5.05 + chamfer));
    if chamfer > 0.0 {
        s.push(Zr::new(-chamfer, 5.05));
    }
    s.extend([Zr::new(-7.0, 5.05), Zr::new(-7.0, 0.0)]);
    // counter-clockwise in (z, r), as `revolve` takes it
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == "intui-lathe")
        .unwrap();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let tools = ToolLibrary::builtin_by_id("intui-standard").unwrap();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        fits,
        threads: &[],
    })
    .expect("plan")
}

fn drill_diameters(p: &Plan) -> Vec<f64> {
    let tools = ToolLibrary::builtin_by_id("intui-standard").unwrap();
    p.operations
        .iter()
        .filter(|o| o.kind == OperationKind::Drilling)
        .filter_map(|o| match tools.get(&o.tool_id)?.kind {
            ToolKind::Drill { diameter, .. } => Some(diameter),
            _ => None,
        })
        .collect()
}

// Reference: ISO 2768-1 class m (the default general tolerance): ±0.2 mm for sizes over 6
// up to 30 mm, so a Ø10.2 drill makes a Ø10.1 hole. The excess it takes from the wall is
// closed-form: (10.2 − 10.1)/2 = 0.05 mm.
#[test]
fn a_drill_within_the_holes_tolerance_is_no_gouge() {
    for chamfer in [0.0, 0.3] {
        let p = planned(chamfer, &[]);
        assert_eq!(drill_diameters(&p), [10.2], "chamfer {chamfer}");
        let critical: Vec<_> = p
            .warnings
            .iter()
            .filter(|w| w.severity == Severity::Critical)
            .collect();
        assert!(critical.is_empty(), "chamfer {chamfer}: {critical:?}");
        assert!(p.verification.gouge_area < 1e-4);
        assert_eq!(p.drill_allowances.len(), 1, "{:?}", p.drill_allowances);
        let [z0, z1, r0, r1] = p.drill_allowances[0];
        assert!((r0 - 5.05).abs() < 0.01 && (r1 - 5.1).abs() < 0.01);
        // the hole's wall, and of the chamfer only what is narrower than the drill
        let mouth = if chamfer > 0.0 { -chamfer + 0.05 } else { 0.0 };
        assert!(
            (z0 + 7.0).abs() < 0.01 && (z1 - mouth).abs() < 0.01,
            "{z0} {z1}"
        );
    }
}

// Reference: ISO 286-2, IT7 over 10 up to 18 mm is 18 µm: H7 is 0 … +0.018 mm, and a Ø10.2
// drill leaves the Ø10.1 hole 0.1 mm too wide.
#[test]
fn a_fit_is_not_drilled_oversize() {
    let p = planned(0.0, &[FitRequest::parse("Ø10.1 H7").unwrap()]);
    assert!(drill_diameters(&p).iter().all(|d| *d <= 10.1));
    assert!(p.drill_allowances.is_empty());
    assert!(p.verification.gouge_area < 1e-4);
}
