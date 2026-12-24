//! The order of a setup needs as few tool changes as it can (issue #525).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// A Ø30 sleeve, 20 long, with a Ø`bore` hole.
fn sleeve(bore: f64) -> Plan {
    let section = [
        Zr::new(0.0, bore / 2.0),
        Zr::new(0.0, 15.0),
        Zr::new(-20.0, 15.0),
        Zr::new(-20.0, bore / 2.0),
    ];
    let mesh = revolve(
        &section,
        256,
        &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X),
    );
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
        tools: &ToolLibrary::intui_standard(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

// Reference: closed form: n tools need at least n − 1 changes. The pairs that keep their
// order are those of US Army TC 9-524 (1996) p. 7-22 (face first), 7-29 (rough before
// finish) and 7-33 (part off last).
#[test]
fn a_bored_sleeve_takes_every_tool_once() {
    use OperationKind as K;
    let p = sleeve(20.0);
    let mut tools: Vec<u32> = p.operations.iter().map(|o| o.tool_number).collect();
    tools.dedup();
    let changes = tools.len() - 1;
    tools.sort_unstable();
    tools.dedup();
    let kinds: Vec<_> = p.operations.iter().map(|o| o.kind).collect();
    assert_eq!(changes, tools.len() - 1, "{kinds:?}");
    let at = |k: OperationKind, inside: bool| {
        p.operations
            .iter()
            .position(|o| o.kind == k && o.internal == inside)
            .unwrap_or_else(|| panic!("no {k:?} in {kinds:?}"))
    };
    assert_eq!(at(K::Facing, false), 0);
    assert!(at(K::RoughTurning, false) < at(K::FinishTurning, false));
    assert!(at(K::RoughBoring, true) < at(K::FinishBoring, true));
    assert_eq!(at(K::PartingOff, false), kinds.len() - 1);
}

// Reference: shop practice, unverified (issue #184): a thin wall is bored rough before its
// outside is finished. No outside reference found: regression test.
#[test]
fn a_thin_wall_is_bored_rough_before_its_outside_is_finished() {
    let p = sleeve(26.0);
    let at = |k: OperationKind| p.operations.iter().position(|o| o.kind == k).unwrap();
    assert!(at(OperationKind::RoughBoring) < at(OperationKind::FinishTurning));
}
