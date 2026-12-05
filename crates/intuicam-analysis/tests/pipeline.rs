//! End-to-end analysis of a part placed arbitrarily in space.
//!
//! Reference: the part is built from an analytic (z, r) section, so its axis, length,
//! diameters and features are known exactly by construction; the volume is checked with
//! the closed-form Pappus integral.

use intuicam_analysis::{analyze, AnalysisOptions, FeatureKind};
use intuicam_geom::lathe::{revolved_volume, Zr};
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::MachineProfile;

/// Clockwise section (as drawn: bore bottom first): Ø20×21 with 1×45° chamfer, a
/// 3 wide 1.5 deep groove, Ø30 collar, Ø8 bore 10 deep with a 118°-ish point.
fn section() -> Vec<Zr> {
    [
        (-12.0, 0.0),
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
        (0.0, 4.0),
        (-10.0, 4.0),
    ]
    .into_iter()
    .map(|(z, r)| Zr::new(z, r))
    .collect()
}

#[test]
fn analyses_a_tilted_part() {
    // Model the part with its front face pointing down a skew axis, away from the origin.
    let dir = DVec3::new(1.0, -2.0, 0.5).normalize();
    let frame = Frame::from_z(DVec3::new(40.0, 7.0, -3.0), -dir, DVec3::X);
    let mut sec = section();
    sec.reverse();
    let mesh = revolve(&sec, 160, &frame);
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("a turned part");

    assert!(a.axis.direction.dot(dir).abs() > 1.0 - 1e-9);
    assert!((a.profile.length - 60.0).abs() < 1e-6);
    assert!((a.profile.max_radius - 15.0).abs() < 1e-6);
    // The blind bore opens at the front, so the bore end faces the tailstock.
    assert!(
        !a.profile.inner.is_empty(),
        "bore expected at the front: {:?}",
        a.setup
    );
    let v = revolved_volume(&a.profile.section());
    let exact = revolved_volume(&section());
    assert!((v - exact).abs() / exact < 1e-6, "{v} vs {exact}");

    let kinds: Vec<FeatureKind> = a.features.iter().map(|f| f.kind).collect();
    assert!(kinds.contains(&FeatureKind::Groove), "{kinds:?}");
    assert!(kinds.contains(&FeatureKind::Chamfer), "{kinds:?}");
    assert!(kinds.contains(&FeatureKind::HoleBottom), "{kinds:?}");
    assert!((a.stock.diameter - 32.0).abs() < 1e-9);
}
