//! Tailstock support: the centre hole in the front face and the live centre in it.
//!
//! The hole is form A (no protecting chamfer) as ISO 6411 designates it, `A d/D`: a pilot
//! of diameter `d` behind a 60° cone that opens to `D` at the face, `t` deep in all. The
//! sizes are those of IS 2473:1975 clause 2.1 (the Indian Standard for the same holes,
//! read from its public copy); ISO 6411's own table was not available, so its figures are
//! **unverified** against it. Two things tie the values together and are tested: the
//! cone is exactly as deep as 60° makes it, and `t` leaves the tip of a sharp 60° centre
//! clear of the bottom.

use serde::{Deserialize, Serialize};

use intuicam_geom::mesh::revolve;
use intuicam_geom::{Frame, TriMesh, Zr};

/// Half the 60° angle of centre holes and centres (degrees).
const HALF_ANGLE_DEG: f64 = 30.0;

/// Point angle (degrees) of a centre drill's pilot (DIN 333, typical, **unverified**).
pub const PILOT_POINT_ANGLE_DEG: f64 = 118.0;

/// A form A centre hole.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CentreHole {
    /// Pilot diameter `d` (mm), the nominal size.
    pub pilot_diameter: f64,
    /// Diameter `D` of the cone at the face (mm).
    pub diameter: f64,
    /// Depth `t` from the face to the pilot's tip (mm).
    pub depth: f64,
}

/// The preferred sizes, smallest first: `(d, D, t)`, IS 2473:1975 clause 2.1.
const SIZES: [(f64, f64, f64); 8] = [
    (1.0, 2.12, 1.9),
    (1.6, 3.35, 2.9),
    (2.0, 4.25, 3.7),
    (2.5, 5.30, 4.6),
    (3.15, 6.70, 5.9),
    (4.0, 8.50, 7.4),
    (6.3, 13.20, 11.5),
    (10.0, 21.20, 18.4),
];

impl CentreHole {
    /// The preferred sizes, smallest first.
    #[must_use]
    pub fn sizes() -> Vec<Self> {
        SIZES
            .iter()
            .map(|&(pilot_diameter, diameter, depth)| Self {
                pilot_diameter,
                diameter,
                depth,
            })
            .collect()
    }

    /// Depth of the 60° cone (mm).
    #[must_use]
    pub fn cone_depth(&self) -> f64 {
        (self.diameter - self.pilot_diameter) / 2.0 / HALF_ANGLE_DEG.to_radians().tan()
    }

    /// How far behind the face the tip of a sharp 60° centre lies when it bears in the
    /// cone (mm).
    #[must_use]
    pub fn tip_depth(&self) -> f64 {
        self.diameter / 2.0 / HALF_ANGLE_DEG.to_radians().tan()
    }

    /// Height of the pilot's point (mm).
    #[must_use]
    pub fn point_height(&self) -> f64 {
        self.pilot_diameter / 2.0 / (PILOT_POINT_ANGLE_DEG / 2.0).to_radians().tan()
    }

    /// The hole's wall from the face at `z = 0` to the axis.
    #[must_use]
    pub fn wall(&self) -> Vec<Zr> {
        let r = self.pilot_diameter / 2.0;
        vec![
            Zr::new(0.0, self.diameter / 2.0),
            Zr::new(-self.cone_depth(), r),
            Zr::new(-self.depth + self.point_height(), r),
            Zr::new(-self.depth, 0.0),
        ]
    }

    /// The designation ISO 6411 writes on a drawing, `ISO 6411-A2.5/5.3`.
    #[must_use]
    pub fn designation(&self) -> String {
        format!("ISO 6411-A{}/{}", self.pilot_diameter, self.diameter)
    }
}

/// A live centre: its 60° tip, a slimmer cone behind it, and the head that holds the
/// bearings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LiveCentre {
    /// Diameter up to which the tip is a 60° cone (mm).
    pub tip_diameter: f64,
    /// Included angle of the cone behind the tip (degrees).
    pub neck_angle_deg: f64,
    /// Length of the whole point in front of the head (mm).
    pub point_length: f64,
    /// Head diameter (mm).
    pub head_diameter: f64,
    /// Head length (mm).
    pub head_length: f64,
}

impl Default for LiveCentre {
    /// Röhm 058669, 60°/30° extended point, MK2: head Ø43, point 34 mm long, 75 mm in
    /// front of the taper (Hoffmann Group article 320670 size 2). Where the 60° tip turns
    /// into the 30° neck is not given: Ø12 is **unverified**.
    fn default() -> Self {
        Self {
            tip_diameter: 12.0,
            neck_angle_deg: 30.0,
            point_length: 34.0,
            head_diameter: 43.0,
            head_length: 41.0,
        }
    }
}

impl LiveCentre {
    /// The centre bearing in `hole`, in convex parts about the axis: `z = 0` is the front
    /// face of the work, `+z` towards the tailstock.
    #[must_use]
    pub fn placed(&self, hole: &CentreHole) -> Vec<Vec<Zr>> {
        self.parts_from(-hole.tip_depth())
    }

    /// The centre with its tip at `z = tip`: the tip's cone, what is behind it and the head.
    pub(crate) fn parts_from(&self, tip: f64) -> Vec<Vec<Zr>> {
        let r1 = self.tip_diameter / 2.0;
        let z1 = tip + r1 / HALF_ANGLE_DEG.to_radians().tan();
        let z2 = tip + self.point_length;
        let r2 = r1 + (z2 - z1) * (self.neck_angle_deg / 2.0).to_radians().tan();
        let z3 = z2 + self.head_length;
        let rh = self.head_diameter / 2.0;
        vec![
            vec![Zr::new(tip, 0.0), Zr::new(z1, 0.0), Zr::new(z1, r1)],
            vec![
                Zr::new(z1, 0.0),
                Zr::new(z2, 0.0),
                Zr::new(z2, r2),
                Zr::new(z1, r1),
            ],
            vec![
                Zr::new(z2, 0.0),
                Zr::new(z3, 0.0),
                Zr::new(z3, rh),
                Zr::new(z2, rh),
            ],
        ]
    }
}

/// The solid of a centre's half sections ([`LiveCentre::placed`]) turned about the axis.
#[must_use]
pub fn centre_mesh(parts: &[Vec<Zr>]) -> TriMesh {
    let mut mesh = TriMesh::new();
    for part in parts {
        let mut m = revolve(part, 48, &Frame::WORLD).welded(1e-9);
        if m.volume() < 0.0 {
            m.flip();
        }
        mesh.append(&m);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: IS 2473:1975 clause 2.1: the depth `t` must keep the point of the centre
    // off the bottom of the hole. Closed form: a sharp 60° cone of base D is
    // D/2/tan 30° deep. The tabulated D, d and t are independent columns, so a value
    // copied wrong breaks one of the two. `t` is printed to 0.1 mm, so it is known to 0.05.
    #[test]
    fn the_centre_bears_on_the_cone_not_on_the_bottom() {
        for h in CentreHole::sizes() {
            let clear = h.depth - h.tip_depth();
            assert!((-0.05..0.11).contains(&clear), "{h:?}: {clear}");
            assert!(h.cone_depth() < h.depth - h.point_height(), "{h:?}");
        }
    }

    // Reference: cone depths l2 of ISO 6411 type A as handbooks give them (d 2.5: 2.42,
    // d 4: 3.90; unverified against the standard), and the closed form of a 60° cone.
    #[test]
    fn cone_depth_is_that_of_a_sixty_degree_cone() {
        let of = |d: f64| {
            let h = CentreHole::sizes();
            h.into_iter()
                .find(|h| h.pilot_diameter == d)
                .unwrap()
                .cone_depth()
        };
        assert!((of(2.5) - 2.42).abs() < 0.01);
        assert!((of(4.0) - 3.90).abs() < 0.01);
    }

    // Reference: Röhm 058669 data (point 34 mm, head Ø43, 75 mm in front of the taper).
    // At the face the 60° tip is as wide as the hole's mouth: it bears on the cone's edge.
    #[test]
    fn the_centre_sits_in_the_hole() {
        let hole = CentreHole::sizes()[3];
        let parts = LiveCentre::default().placed(&hole);
        let (tip, end) = (parts[0][0].z, parts[2][1].z);
        assert!((end - tip - 75.0).abs() < 1e-9);
        assert!((parts[2][2].r - 21.5).abs() < 1e-9);
        let (a, b) = (parts[0][0], parts[0][2]);
        let r_at_face = a.r + (b.r - a.r) * (0.0 - a.z) / (b.z - a.z);
        assert!((r_at_face - hole.diameter / 2.0).abs() < 1e-9);
    }
}
