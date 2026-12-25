//! A thin wall round a drilled hole is turned while the material inside still stands
//! (issue #545), and a hole the tool set has no drill for names the drill to get (#544).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, MissingTool, Quality, ToolLibrary};

/// A tube `d` outside, `bore` inside and `length` long.
fn tube(d: f64, bore: f64, length: f64, tools: &ToolLibrary) -> Plan {
    chamfered(d, bore, length, 0.0, tools)
}

/// The same with the front edge of the hole broken by `c` at 45°.
fn chamfered(d: f64, bore: f64, length: f64, c: f64, tools: &ToolLibrary) -> Plan {
    let mut s = vec![
        Zr::new(0.0, bore / 2.0 + c),
        Zr::new(0.0, d / 2.0),
        Zr::new(-length, d / 2.0),
        Zr::new(-length, bore / 2.0),
    ];
    if c > 0.0 {
        s.push(Zr::new(-c, bore / 2.0));
    }
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == "intui-lathe")
        .unwrap();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

/// The Intui set without one of its tools.
fn set_without(id: &str) -> ToolLibrary {
    let mut set = ToolLibrary::intui_standard();
    let n = set.get(id).expect("in the set").number;
    set.tools.retain(|t| t.id != id);
    set.stations.retain(|s| s.tool != n);
    set
}

fn at(p: &Plan, kind: OperationKind) -> usize {
    p.operations.iter().position(|o| o.kind == kind).unwrap()
}

fn worst(p: &Plan) -> Option<Severity> {
    p.warnings.iter().map(|w| w.severity).max()
}

// Reference: the shape of Curta part 10051 (Ø2.7 × 1.9, hole Ø2.3), whose 0.2 mm wall the
// finishing cut would bend beyond the 340 N/mm² of C45 (EN ISO 683-1) by the plate-on-shell
// model of `intuicam_tooling::wall`. That turning the outside on solid material avoids it is
// statics: no wall is there yet. No outside reference for the order itself.
#[test]
fn a_thin_wall_is_turned_before_its_hole_is_drilled() {
    let set = set_without("is-drill-2.3");
    let without = tube(2.7, 2.3, 1.9, &set);
    // ISO 2768-1 class m: ±0.1 mm up to 6 mm, so neither Ø2.5 nor any other drill makes it
    assert!(without.bore_unmade);
    assert_eq!(
        without.missing_tool,
        Some(MissingTool::Drill { diameter: 2.3 })
    );
    assert_eq!(worst(&without), Some(Severity::Incomplete));

    let p = tube(2.7, 2.3, 1.9, &ToolLibrary::intui_standard());
    assert_eq!(p.missing_tool, None);
    assert!(worst(&p) < Some(Severity::Incomplete), "{:?}", p.warnings);
    assert!(at(&p, OperationKind::FinishTurning) < at(&p, OperationKind::Drilling));
    assert!(at(&p, OperationKind::Drilling) < at(&p, OperationKind::PartingOff));
    assert!(p.verification.gouge_area < 1e-4);
}

// Reference: as above; a wall the cut does not bend keeps the usual order, the hole first
// (Virasak, Manufacturing Processes 4-5, unit 4).
#[test]
fn a_thick_wall_does_not_tie_the_drill_to_the_outside() {
    let p = tube(12.0, 5.0, 10.0, &ToolLibrary::intui_standard());
    let drill = &p.operations[at(&p, OperationKind::Drilling)];
    assert!(!drill.reason.contains("thin wall"), "{}", drill.reason);
}

// Reference: closed form of a 90° point: with its tip at z −r it is as wide as the mouth of
// radius r in the front face and follows a 45° chamfer from there. The spotting drill is
// Hoffmann Group article 112000-10.
#[test]
fn a_spotting_drill_breaks_the_edge_of_a_drilled_hole() {
    let set = set_without("is-spot");
    let without = chamfered(12.0, 5.0, 10.0, 0.2, &set);
    assert_eq!(without.missing_tool, Some(MissingTool::SpottingDrill));
    assert_eq!(worst(&without), Some(Severity::Incomplete));

    let bought = set.with_missing(MissingTool::SpottingDrill);
    for (with, id) in [
        (bought, "spotting-drill-90"),
        (ToolLibrary::intui_standard(), "is-spot"),
    ] {
        let p = chamfered(12.0, 5.0, 10.0, 0.2, &with);
        assert_eq!(p.missing_tool, None);
        assert!(worst(&p) < Some(Severity::Incomplete), "{:?}", p.warnings);
        assert!(p.verification.gouge_area < 1e-4);
        let drills: Vec<_> = p
            .operations
            .iter()
            .filter(|o| o.kind == OperationKind::Drilling)
            .collect();
        assert_eq!(drills.len(), 2);
        assert_eq!(drills[1].tool_id, id);
        let tip = drills[1]
            .path
            .moves
            .iter()
            .map(|m| m.to.z)
            .fold(0.0, f64::min);
        assert!((tip + 2.7).abs() < 0.01, "{tip}");
    }
}
