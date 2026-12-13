//! The posted program against the plan's own toolpaths (issue #310): the post places
//! the program up to its stated tolerance off the plan (arcs fitted, words rounded to
//! 0.001 mm, ISO 6983-1 format), so a holder that grazes material by less than that is a
//! quality note, as a cut into the part that shallow already is.

use intuicam_cam::Severity;
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_project::{Job, Settings};

/// Random part seed 445 of the adversarial generator (`gen.py 445`), section in setup
/// coordinates.
const SEED_445: &[(f64, f64)] = &[
    (0.0, 0.0),
    (0.0, 8.471),
    (-1.263, 8.047),
    (-1.263, 5.805),
    (-2.783, 5.805),
    (-2.783, 8.047),
    (-2.783, 4.387),
    (-6.197, 5.501),
    (-6.298, 5.115),
    (-6.597, 4.008),
    (-7.071, 3.389),
    (-7.69, 4.208),
    (-8.41, 2.616),
    (-9.183, 2.515),
    (-9.956, 2.616),
    (-10.68, 4.208),
    (-11.29, 3.389),
    (-11.77, 4.008),
    (-12.07, 4.728),
    (-12.17, 5.501),
    (-13.48, 5.501),
    (-15.19, 5.501),
    (-18.69, 5.501),
    (-18.69, 0.0),
];

#[test]
fn a_holder_graze_within_the_post_tolerance_does_not_refuse_the_program() {
    // Reference: the post's own tolerance (0.0035 mm here, its arc tolerance) and the
    // 0.001 mm resolution of the written words; the same rule already applies to cuts
    // into the part. Before #310 this part was refused for a 0.002 mm holder graze.
    let mut s: Vec<Zr> = SEED_445.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    let area: f64 = s
        .iter()
        .zip(s.iter().cycle().skip(1))
        .map(|(a, b)| a.z * b.r - b.z * a.r)
        .sum();
    if area < 0.0 {
        s.reverse();
    }
    let mesh = revolve(&s, 96, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let mut settings = Settings::default();
    settings.edges.deburr = false;
    let mut j = Job::new(settings);
    j.set_part("p445", mesh);
    let report = j.readback().expect("released").clone();
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.severity != Severity::Critical),
        "{:?}",
        report.findings
    );
    j.program().expect("released");
}
