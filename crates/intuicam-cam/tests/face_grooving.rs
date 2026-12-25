//! A ring-shaped recess in the front face is cut with a face grooving tool (issue #528).

use intuicam_analysis::{analyze, AnalysisOptions, PartAnalysis};
use intuicam_cam::path::MoveKind;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, MissingTool, Quality, ToolLibrary};

/// A disc Ø40 × 10 with a recess Ø20 to Ø30, 2 mm deep, in its front face; the outside steps
/// down behind it, so that the front is the front.
fn disc(machine: &MachineProfile) -> PartAnalysis {
    let s: Vec<Zr> = [
        (0.0, 0.0),
        (0.0, 10.0),
        (-2.0, 10.0),
        (-2.0, 15.0),
        (0.0, 15.0),
        (0.0, 18.0),
        (-5.0, 18.0),
        (-5.0, 20.0),
        (-10.0, 20.0),
        (-10.0, 0.0),
    ]
    .map(|(z, r)| Zr::new(z, r))
    .to_vec();
    let mesh = revolve(&s, 256, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis")
}

fn planned(tools: &ToolLibrary) -> Plan {
    let machine = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == "intui-lathe")
        .unwrap();
    let a = disc(&machine);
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

// Reference: closed form of the drawing. The recess is 5 mm wide, 2 mm deep and Ø30
// outside; the widest insert asked for is 3 mm. The set has no face grooving tool.
#[test]
fn a_recess_without_a_tool_names_the_tool_to_get() {
    let p = planned(&ToolLibrary::builtin_by_id("intui-standard").unwrap());
    let Some(MissingTool::FaceGrooving {
        width,
        depth,
        diameter,
    }) = p.missing_tool
    else {
        panic!("{:?}", p.missing_tool);
    };
    assert!((width - 3.0).abs() < 1e-9 && (depth - 2.0).abs() < 1e-3);
    assert!((diameter - 30.0).abs() < 0.01, "{diameter}");
    assert!(p
        .operations
        .iter()
        .all(|o| o.kind != OperationKind::FaceGrooving));
    let named = p.warnings.iter().any(|w| w.message.contains("left uncut"));
    assert!(named, "{:?}", p.warnings);
}

// Reference: the drawing, as above: the blade's edge ends on the floor at z −2 and its
// sides stay between r 10 and r 15. The outer wall is cut first: the support of a face
// grooving tool is made for the outside diameter of the first groove (Sandvik Coromant,
// face grooving; **unverified** against the current handbook).
#[test]
fn a_recess_is_plunged_from_its_outer_wall_inwards() {
    let set = ToolLibrary::builtin_by_id("intui-standard").unwrap();
    let without = planned(&set);
    let missing = without.missing_tool.unwrap();
    let p = planned(&set.with_missing(missing));
    assert_eq!(p.missing_tool, None);
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FaceGrooving)
        .expect("face grooving");
    let feeds: Vec<(Zr, Zr)> = op
        .path
        .segments()
        .filter(|(_, m)| matches!(m.kind, MoveKind::Feed { .. }))
        .map(|(a, m)| (a, m.to))
        .collect();
    let (low, high) = op
        .outline
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), q| {
            (l.min(q.r), h.max(q.r))
        });
    let front = op.outline.iter().map(|q| q.z).fold(f64::INFINITY, f64::min);
    let (mut deepest, mut outer, mut inner) = (0.0_f64, 0.0_f64, f64::INFINITY);
    for (_, to) in &feeds {
        deepest = deepest.min(to.z + front);
        outer = outer.max(to.r + high);
        inner = inner.min(to.r + low);
    }
    assert!((deepest + 2.0).abs() < 0.01, "{deepest}");
    assert!((outer - 15.0).abs() < 0.01, "{outer}");
    assert!((inner - 10.0).abs() < 0.01, "{inner}");
    let first = feeds.first().unwrap().1.r + high;
    assert!((first - 15.0).abs() < 0.01, "{first}");
    // nothing of the part is cut and nothing of the recess is left but its corners, whose
    // radius is the insert's: (1 − π/4)·0.2² = 0.009 mm² each
    assert!(p.verification.gouge_area < 1e-3, "{:?}", p.verification);
    let left = p.verification.leftover_area - without.verification.leftover_area;
    let corners = 2.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 0.2 * 0.2;
    // and 1 µm (the accuracy sizes are read from a model with) on the 4 mm of its walls
    assert!(
        (left - corners - 0.004).abs() < 0.001,
        "{left} for {corners}"
    );
    let bad: Vec<_> = p
        .warnings
        .iter()
        .filter(|w| w.severity == Severity::Critical || w.message.contains("recess"))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}
