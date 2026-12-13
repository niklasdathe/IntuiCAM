//! A fin too thin to turn (issue #304): left out of the profile with a warning.

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_project::{Job, Settings};

#[test]
fn a_fin_too_thin_to_turn_is_left_out_and_the_part_released() {
    // Reference: closed form (#304): a fin 0.001 mm thick and 4 mm high on a Ø20
    // shaft cannot carry any cutting force; it is left out with a warning, and the
    // shaft is turned and released (it was refused for a 0.65 mm deep rapid).
    let mut s: Vec<Zr> = [
        (0.0, 0.0),
        (0.0, 10.0),
        (20.0, 10.0),
        (20.0005, 14.0),
        (20.001, 10.0),
        (40.0, 10.0),
        (40.0, 0.0),
    ]
    .iter()
    .map(|(z, r)| Zr::new(*z, *r))
    .collect();
    let area: f64 = s
        .iter()
        .zip(s.iter().cycle().skip(1))
        .map(|(a, b)| a.z * b.r - b.z * a.r)
        .sum();
    if area < 0.0 {
        s.reverse();
    }
    let mesh = revolve(&s, 256, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let mut settings = Settings::default();
    settings.edges.deburr = false;
    let mut j = Job::new(settings);
    j.set_part("fin", mesh);
    let a = j.analysis().unwrap().clone();
    assert!(
        a.profile.outer.iter().all(|q| q.r < 10.01),
        "{:?}",
        a.profile.outer
    );
    assert!(
        a.warnings
            .iter()
            .any(|w| w.contains("a fin 0.001 mm thick")),
        "{:?}",
        a.warnings
    );
    j.program().expect("released");
}
