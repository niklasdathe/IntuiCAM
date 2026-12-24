//! A ring-shaped recess in an end face is named (issue #528).

use intuicam_analysis::detail::face_recesses;
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame, TriMesh};
use intuicam_tooling::MachineProfile;

/// A disc Ø60 × 10 with a recess Ø30 to Ø40, 2 mm deep, in the face at z 0.
fn disc() -> TriMesh {
    let s: Vec<Zr> = [
        (0.0, 0.0),
        (0.0, 15.0),
        (-2.0, 15.0),
        (-2.0, 20.0),
        (0.0, 20.0),
        (0.0, 30.0),
        (-10.0, 30.0),
        (-10.0, 0.0),
    ]
    .map(|(z, r)| Zr::new(z, r))
    .to_vec();
    revolve(&s, 256, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X))
}

// Reference: closed form: the recess is Ø30 to Ø40 and 2 mm deep as drawn; a circle's chords
// of 256 facets lie up to r·(1 − cos(π/256)) = 0.0015 mm inside it.
#[test]
fn a_ring_shaped_recess_is_measured() {
    let machine = &MachineProfile::builtin()[0];
    let a = analyze(&disc(), &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let local = disc().to_local(&a.setup.frame);
    let g = face_recesses(&local, &a.profile);
    assert_eq!(g.len(), 1, "{g:?}");
    assert!((g[0].r_inner - 15.0).abs() < 0.005, "{g:?}");
    assert!((g[0].r_outer - 20.0).abs() < 0.005, "{g:?}");
    assert!((g[0].depth - 2.0).abs() < 1e-6, "{g:?}");
    let named = a
        .warnings
        .iter()
        .filter(|w| w.contains("ring-shaped recess"));
    assert_eq!(named.count(), 1, "{:?}", a.warnings);
    assert!(
        !a.warnings.iter().any(|w| w.contains("keyway")),
        "{:?}",
        a.warnings
    );
}
