//! Details that are not rotationally symmetric: flats, cross holes, keyways, slots.
//!
//! The turning profile is the envelope of the part about its axis. Every point of a
//! solid of revolution lies on the boundary of its axial section (a surface of
//! revolution is the sweep of that boundary), so a mesh vertex whose `(z, r)` lies
//! *inside* the section, away from its boundary, belongs to a detail the lathe cannot
//! make. Reference: the definition of a surface of revolution (ISO 14649-12 §4 builds
//! every turning feature from such a sweep of a planar profile).

use intuicam_geom::lathe::{point_segment_distance, simplify, Zr};
use intuicam_geom::{DVec2, DVec3, TriMesh};

use crate::profile::TurnProfile;

/// Where the mesh leaves the surface of revolution of its profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OffProfile {
    /// Axial range of the vertices off the profile.
    pub z_min: f64,
    /// See `z_min`.
    pub z_max: f64,
    /// Largest distance (mm) of such a vertex inside the section.
    pub depth: f64,
    /// Share of the vertices off the profile.
    pub fraction: f64,
}

/// How far (mm) a vertex may lie from the section's boundary and still count as on it:
/// the profile is simplified to 0.5 µm, and an axis fitted to
/// 1e-6 rad moves points by `1e-6·size`; 0.01 mm stays well above both and well below
/// any detail that matters for the plan.
#[must_use]
pub fn tolerance(profile: &TurnProfile) -> f64 {
    (1e-4 * profile.length.max(2.0 * profile.max_radius)).max(0.01)
}

/// Vertices of `mesh` (in setup coordinates) that lie inside the section of `profile`,
/// further than [`tolerance`] from its boundary; `None` when there are none.
#[must_use]
pub fn off_profile(mesh: &TriMesh, profile: &TurnProfile) -> Option<OffProfile> {
    off_profile_except(mesh, profile, &[])
}

/// [`off_profile`], not counting vertices on `contacts`: `(z, r)` segments where bodies of
/// the file touch (`ExactSection::contacts`), whose faces are inside the part.
#[must_use]
pub fn off_profile_except(
    mesh: &TriMesh,
    profile: &TurnProfile,
    contacts: &[(Zr, Zr)],
) -> Option<OffProfile> {
    let section = profile.finished_section();
    if section.len() < 3 || mesh.positions.is_empty() {
        return None;
    }
    let tol = tolerance(profile);
    let n = section.len();
    let (mut z_min, mut z_max, mut depth, mut count) =
        (f64::INFINITY, f64::NEG_INFINITY, 0.0f64, 0usize);
    for p in &mesh.positions {
        let q = Zr::new(p.z, p.x.hypot(p.y));
        if contacts
            .iter()
            .any(|&(a, b)| point_segment_distance(q, a, b) <= tol)
        {
            continue;
        }
        let d = (0..n)
            .map(|i| point_segment_distance(q, section[i], section[(i + 1) % n]))
            .fold(f64::INFINITY, f64::min);
        if d > tol {
            z_min = z_min.min(q.z);
            z_max = z_max.max(q.z);
            depth = depth.max(d);
            count += 1;
        }
    }
    (count > 0).then(|| OffProfile {
        z_min,
        z_max,
        depth,
        fraction: count as f64 / mesh.positions.len() as f64,
    })
}

/// A ring-shaped recess open to one end (in the end face or a shoulder): no material at any angle between two radii.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceRecess {
    /// Open to the front; otherwise to the back.
    pub front: bool,
    /// Radius (mm) of the inner wall at the mouth.
    pub r_inner: f64,
    /// Radius (mm) of the outer wall at the mouth.
    pub r_outer: f64,
    /// Greatest depth (mm) below the turned outline.
    pub depth: f64,
    /// Its section from the inner edge of its mouth over the floor to the outer edge.
    pub section: Vec<Zr>,
}

/// Radii at which [`face_recesses`] looks for the ends of the material. A recess narrower
/// than a 256th of the radius can fall between them.
const RECESS_RADII: usize = 256;
/// Steps its floor is followed in.
const RECESS_FLOOR: usize = 200;

/// Ring-shaped recesses in the end faces of `mesh` (in setup coordinates) that the outline of
/// `profile`, with its one radius per z, cannot hold (issue #528). At a radius inside the
/// outline the material of a turned part reaches the outline's end; where it ends deeper
/// all the way round, a ring is missing.
#[must_use]
pub fn face_recesses(mesh: &TriMesh, profile: &TurnProfile) -> Vec<FaceRecess> {
    let section = profile.finished_section();
    let tol = tolerance(profile);
    let mut out = Vec::new();
    if section.len() < 3 {
        return out;
    }
    for front in [true, false] {
        let side = if front { 1.0 } else { -1.0 };
        // side · z of the outline's end and of the material's at `r`, where a ring is missing
        let ends_at = |r: f64| {
            let outline = (0..section.len())
                .filter_map(|i| {
                    let (a, b) = (section[i], section[(i + 1) % section.len()]);
                    ((a.r - r) * (b.r - r) < 0.0)
                        .then(|| side * (a.z + (r - a.r) / (b.r - a.r) * (b.z - a.z)))
                })
                .reduce(f64::max)?;
            let solid = mesh
                .triangles
                .iter()
                .filter_map(|t| {
                    let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
                    end_on_cylinder([a, b, c], r, side)
                })
                .reduce(f64::max)?;
            (outline - solid > tol).then_some((outline, solid))
        };
        let depth_at = |r: f64| ends_at(r).map(|(outline, solid)| outline - solid);
        #[allow(clippy::cast_precision_loss)]
        let radius = |i: usize| profile.max_radius * (i as f64 + 0.5) / RECESS_RADII as f64;
        // the wall between a radius in the recess and one outside it, halved to 1 µm
        let wall = |mut within: f64, mut beyond: f64| {
            while (within - beyond).abs() > 1e-3 {
                let mid = 0.5 * (within + beyond);
                if depth_at(mid).is_some() {
                    within = mid;
                } else {
                    beyond = mid;
                }
            }
            within
        };
        // from edge to edge, the floor at even radii between
        let section = |inner: f64, outer: f64| {
            let radii = (0..=RECESS_FLOOR).map(|k| {
                #[allow(clippy::cast_precision_loss)]
                let share = k as f64 / RECESS_FLOOR as f64;
                inner + (outer - inner) * share
            });
            let floor: Vec<(f64, f64, f64)> = radii
                .filter_map(|r| ends_at(r).map(|(outline, solid)| (r, outline, solid)))
                .collect();
            let mut s = Vec::new();
            if let (Some(a), Some(b)) = (floor.first(), floor.last()) {
                s.push(Zr::new(side * a.1, a.0));
                s.extend(floor.iter().map(|&(r, _, solid)| Zr::new(side * solid, r)));
                s.push(Zr::new(side * b.1, b.0));
            }
            simplify(&s, 1e-4)
        };
        let mut open: Option<FaceRecess> = None;
        for i in 0..RECESS_RADII {
            let d = depth_at(radius(i));
            match (d, &mut open) {
                (Some(d), Some(g)) => g.depth = g.depth.max(d),
                (Some(d), None) => {
                    let before = if i == 0 { 0.0 } else { radius(i - 1) };
                    open = Some(FaceRecess {
                        front,
                        r_inner: wall(radius(i), before),
                        r_outer: 0.0,
                        depth: d,
                        section: Vec::new(),
                    });
                }
                (None, Some(g)) => {
                    g.r_outer = wall(radius(i - 1), radius(i));
                    g.section = section(g.r_inner, g.r_outer);
                    out.extend(open.take());
                }
                (None, None) => {}
            }
        }
    }
    out
}

/// The greatest `side · z` of the triangle where it meets the cylinder of radius `r` about
/// the z axis. The height is linear over the triangle, so it is greatest where the circle
/// crosses an edge, or at the circle's own highest point on the plane when that lies inside.
fn end_on_cylinder(t: [DVec3; 3], r: f64, side: f64) -> Option<f64> {
    let far = t.iter().map(|p| p.truncate().length_squared());
    if far.fold(0.0, f64::max) < r * r {
        return None;
    }
    let mut best: Option<f64> = None;
    let mut take = |z: f64| best = Some(best.map_or(side * z, |b: f64| b.max(side * z)));
    for i in 0..3 {
        let (a, b) = (t[i], t[(i + 1) % 3]);
        let d = b - a;
        let (p, q) = (a.truncate(), d.truncate());
        let (qa, qb, qc) = (q.length_squared(), p.dot(q), p.length_squared() - r * r);
        let disc = qb * qb - qa * qc;
        if qa < 1e-18 || disc < 0.0 {
            continue;
        }
        for s in [-1.0, 1.0] {
            let u = (-qb + s * disc.sqrt()) / qa;
            if (0.0..=1.0).contains(&u) {
                take(a.z + u * d.z);
            }
        }
    }
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    if n.z.abs() > 1e-12 * n.length() {
        // the plane rises fastest along −n.xy/n.z
        let up = (n.truncate() * (-side / n.z)).normalize_or(DVec2::X) * r;
        let turn = |a: DVec3, b: DVec3| (b - a).truncate().perp_dot(up - a.truncate());
        let w = [turn(t[0], t[1]), turn(t[1], t[2]), turn(t[2], t[0])];
        if w.iter().all(|x| *x >= 0.0) || w.iter().all(|x| *x <= 0.0) {
            let at = up - t[0].truncate();
            take(t[0].z - (n.x * at.x + n.y * at.y) / n.z);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::mesh::revolve;
    use intuicam_geom::Frame;

    /// A Ø20 × 60 shaft with a ring of vertices every 5 mm.
    fn shaft() -> Vec<Zr> {
        let mut s = vec![Zr::new(0.0, 0.0)];
        s.extend((0..=12).map(|i| Zr::new(-5.0 * f64::from(i), 10.0)));
        s.push(Zr::new(-60.0, 0.0));
        s
    }

    // Reference: definition — every point of a solid of revolution lies on the boundary
    // of its axial section.
    #[test]
    fn a_turned_part_has_no_detail() {
        let mesh = revolve(&shaft(), 96, &Frame::default());
        let profile = crate::extract_profile(&mesh);
        assert_eq!(off_profile(&mesh, &profile), None);
    }

    // Reference: construction — a flat cut at x = 8 on a Ø20 shaft, z ∈ (-30, 0], is
    // 2 mm deep (R − 8) and lies within that z range.
    #[test]
    fn a_flat_is_found_where_it_is() {
        let mut mesh = revolve(&shaft(), 96, &Frame::default());
        for p in &mut mesh.positions {
            if p.z > -30.0 && p.x > 8.0 {
                p.x = 8.0;
            }
        }
        let profile = crate::extract_profile(&mesh);
        let off = off_profile(&mesh, &profile).expect("the flat is found");
        assert!(off.z_min > -30.0 && off.z_max <= 0.0, "{off:?}");
        // the deepest vertex on the flat is at the middle of the chord, 2 mm in
        assert!((off.depth - 2.0).abs() < 0.05, "{off:?}");
    }
}
