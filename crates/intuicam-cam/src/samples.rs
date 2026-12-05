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
