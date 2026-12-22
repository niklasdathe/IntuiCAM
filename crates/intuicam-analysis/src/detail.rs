//! Details that are not rotationally symmetric: flats, cross holes, keyways, slots.
//!
//! The turning profile is the envelope of the part about its axis. Every point of a
//! solid of revolution lies on the boundary of its axial section (a surface of
//! revolution is the sweep of that boundary), so a mesh vertex whose `(z, r)` lies
//! *inside* the section, away from its boundary, belongs to a detail the lathe cannot
//! make. Reference: the definition of a surface of revolution (ISO 14649-12 §4 builds
//! every turning feature from such a sweep of a planar profile).

use intuicam_geom::lathe::{point_segment_distance, Zr};
use intuicam_geom::TriMesh;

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
