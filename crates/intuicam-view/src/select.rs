//! What the user points at in the 3D view, in the part's own terms: a face of the
//! turned profile (a cylinder, a cone, a plane face) or an edge between two faces.
//!
//! The view's mesh is in setup coordinates, so a point `(x, y, z)` of it lies at
//! `(z, √(x² + y²))` in the profile's half-plane, and its normal's radial and axial
//! parts say which way the face looks.

use intuicam_analysis::edges::{corners, Corner};
use intuicam_analysis::features::Side;
use intuicam_analysis::TurnProfile;
use intuicam_geom::lathe::{point_segment_distance, Zr};
use intuicam_geom::DVec3;

use crate::view3d::Hit;

/// Below this a length counts as zero (mm).
const TOL: f64 = 1e-6;

/// Kind of a face of the profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceKind {
    /// Parallel to the axis.
    Cylinder,
    /// Perpendicular to the axis (a front face, a shoulder).
    Plane,
    /// Inclined (a chamfer, a taper).
    Cone,
}

/// A face or an edge of the part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pick {
    /// A segment `a`–`b` of the outer profile or the bore.
    Face {
        /// Outer profile or bore.
        side: Side,
        /// Start of the segment, in the profile's order.
        a: Zr,
        /// End of the segment.
        b: Zr,
    },
    /// An edge of the profile.
    Edge(Corner),
}

impl Pick {
    /// The face's kind, `None` for an edge.
    #[must_use]
    pub fn face_kind(&self) -> Option<FaceKind> {
        match *self {
            Self::Face { a, b, .. } => Some(face_kind(a, b)),
            Self::Edge(_) => None,
        }
    }

    /// A short description for the user, e.g. `Ø20.000 cylinder, z −1.00 to −21.00`.
    #[must_use]
    pub fn describe(&self) -> String {
        match *self {
            Self::Face { side, a, b } => {
                let (front, back) = if a.z >= b.z { (a, b) } else { (b, a) };
                let bore = if side == Side::Inner { "bore " } else { "" };
                match face_kind(a, b) {
                    FaceKind::Cylinder => format!(
                        "{bore}Ø{:.3} cylinder, z {:.2} to {:.2}",
                        a.diameter(),
                        front.z,
                        back.z
                    ),
                    FaceKind::Plane => format!(
                        "{bore}plane face at z {:.2}, Ø{:.3} to Ø{:.3}",
                        a.z,
                        a.diameter().min(b.diameter()),
                        a.diameter().max(b.diameter())
                    ),
                    FaceKind::Cone => format!(
                        "{bore}conical face Ø{:.3} to Ø{:.3}, z {:.2} to {:.2} ({:.2} × {:.2})",
                        front.diameter(),
                        back.diameter(),
                        front.z,
                        back.z,
                        (a.z - b.z).abs(),
                        (a.r - b.r).abs()
                    ),
                }
            }
            Self::Edge(c) => format!(
                "{}edge Ø{:.3} at z {:.2}, {:.0}°{}",
                if c.side == Side::Inner { "bore " } else { "" },
                c.at.diameter(),
                c.at.z,
                c.angle_deg,
                if c.is_convex() {
                    ""
                } else {
                    " (inside corner)"
                }
            ),
        }
    }

    /// Whether the mesh triangle with centroid `c` and outward normal `n` (setup
    /// coordinates) belongs to this face. Edges own no triangles.
    #[must_use]
    pub fn owns(&self, c: DVec3, n: DVec3) -> bool {
        let Self::Face { a, b, .. } = *self else {
            return false;
        };
        let (q, nq) = half_plane(c, n);
        let d = b - a;
        let len = d.length();
        if len <= TOL {
            return false;
        }
        // the face's outward normal in the half-plane, either way round, against the
        // triangle's; a facet's centroid lies inside the true surface by its sag
        let perp = Zr::new(-d.r / len, d.z / len);
        let sag = 2e-3 * a.r.max(b.r) + 1e-3;
        perp.dot(nq).abs() > 0.9 && point_segment_distance(q, a, b) <= sag
    }
}

fn face_kind(a: Zr, b: Zr) -> FaceKind {
    let (dz, dr) = ((b.z - a.z).abs(), (b.r - a.r).abs());
    if dr <= 1e-3 * dz.max(TOL) {
        FaceKind::Cylinder
    } else if dz <= 1e-3 * dr.max(TOL) {
        FaceKind::Plane
    } else {
        FaceKind::Cone
    }
}

/// A point and its normal in the profile's half-plane.
fn half_plane(p: DVec3, n: DVec3) -> (Zr, Zr) {
    let r = p.x.hypot(p.y);
    let radial = if r > TOL {
        (n.x * p.x + n.y * p.y) / r
    } else {
        0.0
    };
    (Zr::new(p.z, r), Zr::new(n.z, radial))
}

/// What `hit` points at on `profile`: an edge when it lies within `edge_tol` (mm) of
/// one, otherwise the face it lies on.
#[must_use]
pub fn pick(profile: &TurnProfile, hit: &Hit, edge_tol: f64) -> Option<Pick> {
    let (q, nq) = half_plane(hit.point, hit.normal);
    let edge = corners(profile)
        .into_iter()
        .map(|c| (c.at.distance(q), c))
        .filter(|(d, _)| *d <= edge_tol)
        .min_by(|x, y| x.0.total_cmp(&y.0));
    if let Some((_, c)) = edge {
        return Some(Pick::Edge(c));
    }
    let mut best: Option<(f64, Pick)> = None;
    for (side, poly) in [
        (Side::Outer, &profile.outer),
        (Side::Inner, &profile.inner),
        (Side::Inner, &profile.back_inner),
    ] {
        for w in poly.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = a.distance(b);
            if len <= TOL || (a.r <= TOL && b.r <= TOL) {
                continue;
            }
            let d = point_segment_distance(q, a, b);
            // a face turned away from the triangle's normal is a worse match
            let perp = Zr::new(-(b.r - a.r) / len, (b.z - a.z) / len);
            let score = d + if perp.dot(nq).abs() < 0.7 { 1.0 } else { 0.0 };
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, Pick::Face { side, a, b }));
            }
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(z: f64, r: f64) -> Zr {
        Zr::new(z, r)
    }

    /// The collar shaft's drawing (`intuicam_cam::samples::collar_shaft_section`) as
    /// profiles.
    fn collar() -> TurnProfile {
        let apex = -10.0 - 6.0 / 59f64.to_radians().tan();
        TurnProfile {
            outer: vec![
                z(0.0, 6.0),
                z(0.0, 9.0),
                z(-1.0, 10.0),
                z(-21.0, 10.0),
                z(-21.0, 8.5),
                z(-24.0, 8.5),
                z(-24.0, 10.0),
                z(-30.0, 10.0),
                z(-30.0, 15.0),
                z(-60.0, 15.0),
                z(-60.0, 0.0),
            ],
            inner: vec![z(0.0, 6.0), z(-10.0, 6.0), z(apex, 0.0)],
            length: 60.0,
            max_radius: 15.0,
            ..TurnProfile::default()
        }
    }

    /// A hit at `(z, r)` turned by `angle` about the axis, with the face normal
    /// `(n_z, n_r)` in the half-plane.
    fn hit(q: Zr, nq: Zr, angle: f64) -> Hit {
        let (s, c) = angle.sin_cos();
        Hit {
            point: DVec3::new(q.r * c, q.r * s, q.z),
            normal: DVec3::new(nq.r * c, nq.r * s, nq.z).normalize(),
        }
    }

    // Reference: the collar shaft's drawing; a point on each face, seen at any angle
    // about the axis, names that face; near an edge of the drawing it names the edge.
    #[test]
    fn picks_name_the_drawings_faces_and_edges() {
        let p = collar();
        for angle in [0.0, 1.0, 4.0] {
            let on = |q, n| pick(&p, &hit(q, n, angle), 0.3);
            assert_eq!(
                on(z(-10.0, 10.0), z(0.0, 1.0)),
                Some(Pick::Face {
                    side: Side::Outer,
                    a: z(-1.0, 10.0),
                    b: z(-21.0, 10.0)
                })
            );
            let bore = on(z(-5.0, 6.0), z(0.0, -1.0)).unwrap();
            assert_eq!(bore.face_kind(), Some(FaceKind::Cylinder));
            assert!(matches!(
                bore,
                Pick::Face {
                    side: Side::Inner,
                    ..
                }
            ));
            let cone = on(z(-0.5, 9.5), Zr::new(1.0, 1.0).normalized()).unwrap();
            assert_eq!(cone.face_kind(), Some(FaceKind::Cone));
            let shoulder = on(z(-30.0, 12.5), z(1.0, 0.0)).unwrap();
            assert_eq!(shoulder.face_kind(), Some(FaceKind::Plane));
            // the groove's front rim, a square convex edge
            match on(z(-21.05, 9.9), z(0.0, 1.0)) {
                Some(Pick::Edge(c)) => {
                    assert_eq!(c.at, z(-21.0, 10.0));
                    assert!((c.angle_deg - 90.0).abs() < 1e-9 && c.is_sharp());
                }
                other => panic!("{other:?}"),
            }
            // the groove's floor corner is an inside corner
            match on(z(-21.05, 8.55), z(0.0, 1.0)) {
                Some(Pick::Edge(c)) => assert!(!c.is_convex()),
                other => panic!("{other:?}"),
            }
        }
    }

    // Reference: construction. A facet of a revolved Ø20 cylinder (centroid inside the
    // circle by its sag) belongs to that cylinder, not to the shoulder beside it.
    #[test]
    fn faces_own_their_facets() {
        let face = Pick::Face {
            side: Side::Outer,
            a: z(-1.0, 10.0),
            b: z(-21.0, 10.0),
        };
        let sag = 10.0 * (1.0 - (std::f64::consts::PI / 160.0).cos());
        assert!(face.owns(DVec3::new(10.0 - sag, 0.0, -5.0), DVec3::X));
        assert!(!face.owns(DVec3::new(10.0 - sag, 0.0, -25.0), DVec3::X));
        assert!(!face.owns(DVec3::new(10.0, 0.0, -21.0), DVec3::Z));
    }
}
