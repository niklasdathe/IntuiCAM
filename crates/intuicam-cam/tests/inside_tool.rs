//! What an inside tool does on the far side of its hole (issues #713 and #714): its bar and
//! the heel of its insert, in the simulation and in the plan.

use geo::MultiPolygon;
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::config::rect;
use intuicam_cam::simulate::{verify_with, Cut, Verification};
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn rows(p: &[(f64, f64)]) -> Vec<Zr> {
    p.iter().map(|&(z, r)| Zr::new(z, r)).collect()
}

/// A tool in a hole of radius 10 with its reference point at radius `tip`, going 5 mm along
/// it: a bar from `lo` to `hi` about that point.
fn along_the_hole(outline: &[Zr], lo: f64, hi: f64, half_height: f64, tip: f64) -> Verification {
    let wall = MultiPolygon(vec![rect(-30.0, 0.0, 10.0, 20.0)]);
    let none = MultiPolygon(vec![]);
    let mut path = Toolpath::new(Zr::new(-5.0, tip));
    path.feed(Zr::new(-10.0, tip), 0.1);
    let cut = Cut {
        outline: outline.to_vec(),
        holder: vec![rows(&[(1.0, lo), (40.0, lo), (40.0, hi), (1.0, hi)])],
        bar: Some(half_height),
        path,
        centre: Vec::new(),
    };
    verify_with(&wall, &none, &none, &none, &[cut]).0
}

// Reference: closed form. A point (x, y) of a bar parallel to the axis lies √(x² + y²) from
// it. With the tip at radius 8 a bar reaching 17 mm back from it stands at x = −9 and clears
// the Ø20 hole by 1 mm; one reaching 19.5 mm back stands at x = −11.5, 1.5 mm in the wall.
// With its top edge 5 mm up the first one is √(81 + 25) = 10.296 from the axis, 0.296 in it.
#[test]
fn the_bar_meets_the_far_wall_where_the_circle_says() {
    let insert = rows(&[(0.0, 0.0), (1.0, -1.0), (1.0, 0.0)]);
    let depth =
        |back: f64, h: f64| along_the_hole(&insert, -back, -1.0, h, 8.0).holder_collision_depth;
    assert!(depth(17.0, 0.0) < 1e-9);
    assert!(
        (depth(19.5, 0.0) - 1.5).abs() < 0.01,
        "{}",
        depth(19.5, 0.0)
    );
    let top = 106.0_f64.sqrt() - 10.0;
    assert!(
        (depth(17.0, 5.0) - top).abs() < 0.01,
        "{}",
        depth(17.0, 5.0)
    );
}

// Reference: closed form as above: an insert whose heel lies 12 mm back from the tip at
// radius 1 reaches x = −11, 1 mm into the far wall, where it does not cut.
#[test]
fn the_heel_of_the_insert_does_not_cut_the_far_wall() {
    let heel = |back: f64| {
        let insert = rows(&[(0.0, 0.0), (0.5, -back), (1.0, -back), (1.0, 0.0)]);
        along_the_hole(&insert, -2.0, -1.0, 0.0, 1.0).holder_collision_depth
    };
    assert!(heel(10.9) < 1e-9);
    assert!((heel(12.0) - 1.0).abs() < 0.01, "{}", heel(12.0));
}

fn plan_on_the_intui_lathe(profile: &[(f64, f64)]) -> Plan {
    let mut v = rows(profile);
    v.reverse();
    let mesh = revolve(&v, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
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

// Reference: IntuiLATHE, mechanics/params/tools.yaml 0.3.1: the sleeve of the 8 mm bar begins
// 31.6 mm behind the nose centre and is Ø26. It goes into the Ø32 mouth of this sleeve only
// once that is bored, and the turret disc behind it (assets/machines/intui-lathe-clearance.json,
// its face at 5.5 mm, the collar's seat at 8 mm) stays outside: the nose centre goes no
// deeper than 36.6 − 2.5 = 34.1 mm, less the 1 mm kept.
#[test]
fn the_sleeve_of_the_bar_waits_for_the_mouth_and_the_disc_stays_out() {
    let p = plan_on_the_intui_lathe(&[
        (-45.0, 12.0),
        (-45.0, 25.0),
        (0.0, 25.0),
        (0.0, 16.0),
        (-6.0, 16.0),
        (-6.0, 12.0),
    ]);
    let v = &p.verification;
    assert!(
        v.holder_collision_depth < 1e-3 && v.rapid_collision_depth < 1e-3,
        "{v:?}"
    );
    let bars = p.operations.iter().filter(|o| {
        matches!(
            o.kind,
            OperationKind::RoughBoring | OperationKind::FinishBoring
        )
    });
    let deepest = bars
        .flat_map(|o| o.path.segments().map(|(_, m)| m.to.z).collect::<Vec<_>>())
        .fold(0.0, f64::min);
    assert!((-33.1 - 1e-6..-31.6).contains(&deepest), "{deepest}");
    assert!(
        p.warnings.iter().any(|w| w.message.contains("mm² left")),
        "what the bar does not reach is said: {:?}",
        p.warnings
    );
}
