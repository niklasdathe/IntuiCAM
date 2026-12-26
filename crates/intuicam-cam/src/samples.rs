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

/// Section of a disc Ø40 × 10 with a ring recess Ø20 to Ø30, 2 mm deep, in its front face
/// (issue #528), as a seal or a spring seat has: it takes a face grooving tool. The outside
/// steps down to Ø36 over the first 5 mm.
#[must_use]
pub fn recessed_disc_section() -> Vec<Zr> {
    [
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
    .to_vec()
}

/// The recessed disc as a mesh.
#[must_use]
pub fn recessed_disc_mesh() -> TriMesh {
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    revolve(&recessed_disc_section(), 256, &frame)
}

/// A ring Ø30 × 8 whose bore is Ø17 over the first 1.5 mm and Ø22 behind, as the worm
/// carrier of the IntuiLATHE's tool setter has: it is made with the wide end in front.
#[must_use]
pub fn stepped_ring_mesh() -> TriMesh {
    let section = [
        (0.0, 8.5),
        (0.0, 15.0),
        (-8.0, 15.0),
        (-8.0, 11.0),
        (-1.5, 11.0),
        (-1.5, 8.5),
    ]
    .map(|(z, r)| Zr::new(z, r));
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    revolve(&section, 160, &frame)
}

/// A pin Ø3 × 30 with a 0.3 × 45° chamfer in front (issue #578): ten times as long as it is
/// thick, it is turned in sections out of thicker bar.
#[must_use]
pub fn thin_pin_mesh() -> TriMesh {
    let section = [
        (0.0, 0.0),
        (0.0, 1.2),
        (-0.3, 1.5),
        (-30.0, 1.5),
        (-30.0, 0.0),
    ]
    .map(|(z, r)| Zr::new(z, r));
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    revolve(&section, 160, &frame)
}

/// Section of the "showcase shaft", the first sample part (`assets/models/`), drawn to
/// use every outside feature the planner has, in two setups. Front to back (setup 1):
/// a Ø30 × 14 collar with a 1 × 45° chamfer, which setup 2 grips; a Ø12 × 6 counterbore
/// opening a Ø8.5 hole 16 mm deep with a 118° drill-point bottom (a stepped blind bore);
/// a Ø20 bearing seat (`Ø20 k5` in the STEP file's PMI); a Ø30 × 12 collar; a 4.5 mm wide thread
/// undercut to Ø21.7 (`d − 2.3`, DIN 76-1 form A for P = 1.5); and a Ø24 spigot for
/// `M24×1.5-6g` with a 1.5 × 45° chamfer. 74 mm long. Counter-clockwise, front face at
/// `z = 0`.
///
/// Its bearing seat is `k5` (IT5), finer than finish turning holds, so the plan asks for
/// a fine finishing or grinding step: the sample with a warning.
#[must_use]
pub fn showcase_shaft_section() -> Vec<Zr> {
    let apex = -16.0 - 4.25 / 59f64.to_radians().tan();
    let pts = [
        (apex, 0.0),
        (-74.0, 0.0),
        (-74.0, 10.5),
        (-72.5, 12.0),
        (-58.5, 12.0),
        (-58.5, 10.85),
        (-54.0, 10.85),
        (-54.0, 15.0),
        (-42.0, 15.0),
        (-42.0, 10.0),
        (-14.0, 10.0),
        (-14.0, 15.0),
        (-1.0, 15.0),
        (0.0, 14.0),
        (0.0, 6.0),
        (-6.0, 6.0),
        (-6.0, 4.25),
        (-16.0, 4.25),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    v.reverse();
    v
}

/// Section of the "showcase sleeve", the second sample part, drawn to be made with no
/// finding at all, in two setups. Front to back (setup 1): a Ø28 × 14 spigot, which
/// setup 2 grips; Ø30 (`Ø30 g6` in the STEP file's PMI) with a 4 mm wide groove to Ø26;
/// and a Ø29 × 12 rear end, which setup 2 turns. A stepped through bore: 20 deep at the
/// minor diameter `D1 = D − 1.0825·P = 22.917` of `M24×1-6H` (ISO 724), wide enough for
/// the LN12R-04 inside threading tool (Ø22.6 minimum bore), then Ø20, which keeps the
/// wall the chuck grips thick enough. 40 mm long.
/// Counter-clockwise, front face at `z = 0`.
#[must_use]
pub fn showcase_sleeve_section() -> Vec<Zr> {
    let d1 = 24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.0;
    let pts = [
        (-40.0, 10.0),
        (-40.0, 14.5),
        (-28.0, 14.5),
        (-28.0, 15.0),
        (-23.0, 15.0),
        (-23.0, 13.0),
        (-19.0, 13.0),
        (-19.0, 15.0),
        (-14.0, 15.0),
        (-14.0, 14.0),
        (0.0, 14.0),
        (0.0, d1 / 2.0),
        (-20.0, d1 / 2.0),
        (-20.0, 10.0),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    v.reverse();
    v
}
