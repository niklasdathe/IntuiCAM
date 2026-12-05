//! Sample parts for examples, tests and demos, built from their drawings.

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{DVec3, Frame};

/// Section of the "collar shaft": a Ø20 shaft with a 1×45° chamfer, a 3 mm wide groove
/// to Ø17, a Ø30 collar and a Ø12 blind bore 10 mm deep with a 118° drill-point
/// bottom; 60 mm long. Counter-clockwise, front face at `z = 0`.
#[must_use]
pub fn collar_shaft_section() -> Vec<Zr> {
    let apex = -10.0 - 6.0 / 59f64.to_radians().tan();
    let pts = [
        (apex, 0.0),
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
        (0.0, 6.0),
        (-10.0, 6.0),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    v.reverse();
    v
}

/// The collar shaft as a mesh, placed at an arbitrary tilted position in model space
/// (as a CAD file would place it), so that analysis has to find its axis.
#[must_use]
pub fn collar_shaft_mesh() -> TriMesh {
    let frame = Frame::from_z(
        DVec3::new(40.0, 7.0, -3.0),
        -DVec3::new(1.0, -2.0, 0.5).normalize(),
        DVec3::X,
    );
    revolve(&collar_shaft_section(), 160, &frame)
}

/// Section of the "threaded sleeve": Ø36 × 30 with a 1×45° chamfer outside, tapped
/// M24×1.5 from the front. The tapped bore is drawn at the thread's minor diameter
/// `D1 = D − (5/4)·H = 22.376` (ISO 68-1) behind a 45° countersink to Ø24, 16 mm deep,
/// and ends in a 3 mm wide thread undercut to Ø24.5 (`D + 0.5`, DIN 76-1), behind which
/// a Ø16 bore runs through. Counter-clockwise, front face at `z = 0`.
#[must_use]
pub fn threaded_sleeve_section() -> Vec<Zr> {
    let d1 = 24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.5;
    let sink = 12.0 - d1 / 2.0;
    let pts = [
        (-30.0, 8.0),
        (-30.0, 18.0),
        (-1.0, 18.0),
        (0.0, 17.0),
        (0.0, 12.0),
        (-sink, d1 / 2.0),
        (-16.0, d1 / 2.0),
        (-16.0, 12.25),
        (-19.0, 12.25),
        (-19.0, 8.0),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    v.reverse();
    v
}

/// The threaded sleeve as a mesh, tilted in model space like [`collar_shaft_mesh`].
#[must_use]
pub fn threaded_sleeve_mesh() -> TriMesh {
    let frame = Frame::from_z(
        DVec3::new(-12.0, 30.0, 5.0),
        DVec3::new(0.3, 1.0, -0.6).normalize(),
        DVec3::Z,
    );
    revolve(&threaded_sleeve_section(), 160, &frame)
}
