//! Turning-profile extraction.
//!
//! The *outer* profile is the rotational envelope of the part, `r_out(z) = max radius of
//! material at z`: exactly what a lathe can produce, whether or not the part is fully
//! axisymmetric. The *inner* profile is the bore reachable from the front: where the
//! spindle axis is outside material, `r_in(z)` is the smallest radius of material.
//!
//! Radii are taken where the plane `z = const` crosses triangle edges, interpolating the
//! *radii* of the edge's end points rather than their positions. Mesh vertices lie on
//! the true surface, so cylinders, cones and bores come out at their exact radius instead
//! of the chord's (a facet's midpoint lies inside the true surface).

use intuicam_geom::lathe::simplify;
use intuicam_geom::{DVec3, TriMesh, Zr};
use serde::{Deserialize, Serialize};

/// The turning profiles of a part in setup coordinates (`z ≤ 0`, front face at 0).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnProfile {
    /// Outer profile from the front face (`z = 0`) to the back (`z = -length`), starting
    /// and ending on the axis (`r = 0`) unless a bore opens there.
    pub outer: Vec<Zr>,
    /// Bore from the front, as a polyline from the front face inwards, ending on the axis
    /// for a blind hole or at the back for a through bore. Empty when there is none.
    pub inner: Vec<Zr>,
    /// Blind bore that opens at the back (chuck side), front to back like the others: from
    /// its bottom to its mouth on the back face. This setup cannot reach it: it is the
    /// [`Self::inner`] of the part turned end for end. Empty when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub back_inner: Vec<Zr>,
    /// Ring-shaped recesses open to the front, each from its inner to its outer edge
    /// (`r` rising). [`Self::outer`] has one radius per `z` and runs over them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_recesses: Vec<Vec<Zr>>,
    /// Part length (mm).
    pub length: f64,
    /// Largest radius (mm).
    pub max_radius: f64,
    /// `true` when the bore runs through the whole part.
    pub through_bore: bool,
    /// Notes about geometry turning cannot make in this setup.
    pub warnings: Vec<String>,
}

/// Cuts `recess` into the front edge of the counter-clockwise `section` it opens in: the
/// one furthest to the front that spans its radii.
fn cut_recess(section: &mut Vec<Zr>, recess: &[Zr]) {
    let (Some(inner), Some(outer)) = (recess.first(), recess.last()) else {
        return;
    };
    let n = section.len();
    // counter-clockwise with r up and z to the right, a front edge runs outwards
    let mouth = (0..n)
        .filter(|&i| {
            let (a, b) = (section[i], section[(i + 1) % n]);
            a.r <= inner.r + 1e-6 && b.r >= outer.r - 1e-6
        })
        .max_by(|&i, &j| section[i].z.total_cmp(&section[j].z));
    if let Some(i) = mouth {
        section.splice(i + 1..i + 1, recess.iter().copied());
    }
}

impl TurnProfile {
    /// The closed (z, r) polygon of the cross-section this setup makes, counter-clockwise:
    /// outer profile back to front, then the bore (or the axis). A bore that opens at the
    /// back is solid here; [`Self::finished_section`] has it open.
    #[must_use]
    pub fn section(&self) -> Vec<Zr> {
        self.section_with(&[])
    }

    /// The closed (z, r) polygon of the finished part's cross-section, counter-clockwise:
    /// [`Self::section`] with the bore that opens at the back.
    #[must_use]
    pub fn finished_section(&self) -> Vec<Zr> {
        self.section_with(&self.back_inner)
    }

    fn section_with(&self, back_bore: &[Zr]) -> Vec<Zr> {
        let mut poly: Vec<Zr> = Vec::new();
        // outer is front→back with r ≥ 0; walk it back→front along the top, then come
        // back along the bore or the axis.
        let mut top: Vec<Zr> = self.outer.iter().copied().filter(|p| p.r > 0.0).collect();
        top.reverse();
        if top.is_empty() {
            return poly;
        }
        let z_back = top.first().map_or(0.0, |p| p.z);
        let z_front = top.last().map_or(0.0, |p| p.z);
        // bottom: front→back along the bore (if any), then along the axis
        let mut bottom: Vec<Zr> = self.inner.clone();
        if bottom.is_empty() {
            bottom.push(Zr::new(z_front, 0.0));
        }
        if !self.through_bore {
            if let Some(last) = bottom.last().copied() {
                if last.r > 0.0 {
                    bottom.push(Zr::new(last.z, 0.0));
                }
            }
            if back_bore.is_empty() {
                bottom.push(Zr::new(z_back, 0.0));
            } else {
                bottom.extend_from_slice(back_bore);
            }
        }
        // bottom front→back then top back→front runs clockwise: reverse for CCW.
        poly.extend(bottom);
        poly.extend(top);
        dedup(&mut poly);
        poly.reverse();
        for recess in &self.face_recesses {
            cut_recess(&mut poly, recess);
        }
        poly
    }

    /// Radius of the outer profile at `z` (the largest where it is vertical).
    #[must_use]
    pub fn outer_radius_at(&self, z: f64) -> Option<f64> {
        radius_at(&self.outer, z, true)
    }

    /// Radius of the bore at `z`, `None` where there is no bore.
    #[must_use]
    pub fn inner_radius_at(&self, z: f64) -> Option<f64> {
        radius_at(&self.inner, z, false)
    }
}

fn radius_at(poly: &[Zr], z: f64, largest: bool) -> Option<f64> {
    let mut best: Option<f64> = None;
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (lo, hi) = if a.z <= b.z { (a.z, b.z) } else { (b.z, a.z) };
        if z < lo - 1e-9 || z > hi + 1e-9 {
            continue;
        }
        let r = if (b.z - a.z).abs() < 1e-12 {
            if largest {
                a.r.max(b.r)
            } else {
                a.r.min(b.r)
            }
        } else {
            a.r + (b.r - a.r) * (z - a.z) / (b.z - a.z)
        };
        best = Some(match best {
            None => r,
            Some(x) if largest => x.max(r),
            Some(x) => x.min(r),
        });
    }
    best
}

fn dedup(p: &mut Vec<Zr>) {
    p.dedup_by(|a, b| a.distance(*b) < 1e-9);
    while p.len() > 1
        && p.first()
            .zip(p.last())
            .is_some_and(|(a, b)| a.distance(*b) < 1e-9)
    {
        p.pop();
    }
}

/// z values where the local Z axis pierces the mesh, sorted, coincident hits merged.
pub(crate) fn axis_crossings(mesh: &TriMesh) -> Vec<f64> {
    let scale = mesh.bounds().diagonal().max(1e-9);
    let eps = 1e-9 * scale;
    // (z, which way the triangle faces along the axis)
    let mut hits: Vec<(f64, bool)> = Vec::new();
    for [a, b, c] in mesh.triangle_points() {
        // barycentric coordinates of the origin in the xy projection
        let det = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        if det.abs() < 1e-18 * scale * scale {
            continue; // triangle parallel to the axis
        }
        let l1 = ((0.0 - a.x) * (c.y - a.y) - (c.x - a.x) * (0.0 - a.y)) / det;
        let l2 = ((b.x - a.x) * (0.0 - a.y) - (0.0 - a.x) * (b.y - a.y)) / det;
        let l0 = 1.0 - l1 - l2;
        let tol = 1e-9;
        let up = det > 0.0;
        if l0 >= -tol && l1 >= -tol && l2 >= -tol {
            hits.push((a.z * l0 + b.z * l1 + c.z * l2, up));
        } else if let Some(z) = near_axis(a, b, c, eps) {
            // the axis passes within `eps` of the triangle: through a pinhole no tool
            // could enter (a pole built from sin π ≈ 1e-16 rather than 0), not a bore
            hits.push((z, up));
        }
    }
    // The axis through an edge or vertex hits each triangle there: one crossing. Two
    // faces at one z facing opposite ways are two crossings: bodies touching there (each
    // body's own end face), so the axis leaves one and enters the next.
    hits.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let tol = eps.max(1e-7);
    let mut out: Vec<(f64, bool)> = Vec::with_capacity(hits.len());
    for h in hits {
        if !out
            .iter()
            .rev()
            .take_while(|o| (o.0 - h.0).abs() < tol)
            .any(|o| o.1 == h.1)
        {
            out.push(h);
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out.into_iter().map(|h| h.0).collect()
}

/// `z` of the point of the triangle's edges nearest the axis, when that point lies
/// within `eps` of it.
fn near_axis(a: DVec3, b: DVec3, c: DVec3, eps: f64) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for (p, q) in [(a, b), (b, c), (c, a)] {
        let d = q - p;
        let l2 = d.x * d.x + d.y * d.y;
        let t = if l2 > 0.0 {
            (-(p.x * d.x + p.y * d.y) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let x = p + d * t;
        let r = x.x.hypot(x.y);
        if r <= eps && best.is_none_or(|(br, _)| r < br) {
            best = Some((r, x.z));
        }
    }
    best.map(|(_, z)| z)
}

fn inside_material(crossings: &[f64], z: f64) -> bool {
    crossings
        .chunks(2)
        .any(|c| c.len() == 2 && z > c[0] && z < c[1])
}

/// How far (mm) a profile point may lie from the line through its neighbours and still
/// be dropped by the simplification: half the model's accuracy (1 µm). Slices of a
/// moved mesh cut its facets obliquely, so a cylinder's radius envelope ripples by the
/// facets' chord height, a fraction of a µm; kept, that ripple splits the cylinder in
/// two. Half a µm leaves the other half for the tool before a cut counts as a gouge.
const PROFILE_TOL: f64 = 5e-4;

/// Largest angle (rad) between a triangle's plane and the plane perpendicular to the
/// axis for the triangle to count as part of a face.
const FACE_ANGLE_TOL: f64 = 1e-4;
/// How far (mm) from the front face the bore's rim may lie, and how thin a wall may be
/// still taken for one surface, when the face is a few µm out of square.
const FACE_Z_TOL: f64 = 1e-3;

/// The warning of a part with a bore that opens at the back ([`TurnProfile::back_inner`]).
pub const BACK_BORE_WARNING: &str =
    "a bore opens at the back (chuck side): it needs a second setup";

/// Extracts the turning profiles from a mesh given in setup coordinates.
#[must_use]
pub fn extract_profile(mesh: &TriMesh) -> TurnProfile {
    let bounds = mesh.bounds();
    if mesh.is_empty() || bounds.is_empty() {
        return TurnProfile::default();
    }
    let (z_lo, z_hi) = (bounds.min.z, bounds.max.z);
    let length = z_hi - z_lo;
    let eps = (length * 1e-7).max(1e-9);

    // Stations: every vertex height, just above and below it, plus a regular grid.
    let mut stations: Vec<f64> = Vec::new();
    for p in &mesh.positions {
        stations.push(p.z - eps);
        stations.push(p.z + eps);
    }
    let grid = 2000usize;
    #[allow(clippy::cast_precision_loss)]
    for i in 0..=grid {
        stations.push(z_lo + length * i as f64 / grid as f64);
    }
    stations.retain(|z| *z > z_lo + eps * 0.5 && *z < z_hi - eps * 0.5);
    stations.push(z_lo + eps);
    stations.push(z_hi - eps);
    stations.sort_by(f64::total_cmp);
    stations.dedup_by(|a, b| (*a - *b).abs() < eps * 0.5);

    // Bucket triangles by z for speed.
    let nb = 1024usize;
    let bucket = |z: f64| -> usize {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let i = ((z - z_lo) / length.max(1e-12) * nb as f64) as usize;
        i.min(nb - 1)
    };
    let tris: Vec<[intuicam_geom::DVec3; 3]> = mesh.triangle_points().collect();
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); nb];
    for (i, t) in tris.iter().enumerate() {
        let lo = t.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
        let hi = t.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
        // perpendicular to the axis (a face or shoulder): seen as a jump between
        // stations. Judged by the normal, so that a face a few µrad out of square (the
        // axis fitted to a moved mesh) does not spread over the stations beside it.
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        if hi - lo < eps * 0.5 || n.x.hypot(n.y) <= FACE_ANGLE_TOL * n.length() {
            continue;
        }
        #[allow(clippy::cast_possible_truncation)]
        for b in &mut buckets[bucket(lo)..=bucket(hi)] {
            b.push(i as u32);
        }
    }
    let crossings = axis_crossings(mesh);

    // (z, r_max, r_min) per station that meets material
    let mut samples: Vec<(f64, f64, f64)> = Vec::with_capacity(stations.len());
    for &z in &stations {
        let mut rmax = f64::NEG_INFINITY;
        let mut rmin = f64::INFINITY;
        for &ti in &buckets[bucket(z)] {
            let t = &tris[ti as usize];
            for k in 0..3 {
                let (p, q) = (t[k], t[(k + 1) % 3]);
                if (p.z - z) * (q.z - z) > 0.0 || (p.z - q.z).abs() < eps * 0.5 {
                    continue;
                }
                let s = (z - p.z) / (q.z - p.z);
                let r = p.x.hypot(p.y) * (1.0 - s) + q.x.hypot(q.y) * s;
                rmax = rmax.max(r);
                rmin = rmin.min(r);
            }
        }
        if rmax.is_finite() {
            samples.push((z, rmax, rmin));
        }
    }

    let mut warnings = Vec::new();
    // Outer profile, front (z_hi) to back (z_lo), shifted so the front face is z = 0.
    let mut outer: Vec<Zr> = Vec::with_capacity(samples.len() + 2);
    // An end is open (a bore starts there) when the axis is still outside material
    // `open_tol` in from it. Less than that is the sag of the facets of a curved end
    // (a dome, a sphere about any of its axes) that the axis misses the pole of.
    let size = length.max(bounds.size().x.abs().max(bounds.size().y.abs()));
    let open_tol = (1e-3 * size).max(eps * 10.0);
    let front_bore = !inside_material(&crossings, z_hi - open_tol);
    // A face a few µm out of square (a moved mesh, an axis fitted to it) leaves stations
    // in front of the bore's rim that meet only the outside: no bore there yet.
    let rimless = |s: &(f64, f64, f64)| s.0 > z_hi - FACE_Z_TOL && s.1 - s.2 < FACE_Z_TOL;
    let lead = if front_bore {
        samples.iter().rev().take_while(|s| rimless(s)).count()
    } else {
        0
    };
    let back_open = !inside_material(&crossings, z_lo + open_tol);
    // likewise behind the rim of a bore that opens at the back
    let rimless_back = |s: &(f64, f64, f64)| s.0 < z_lo + FACE_Z_TOL && s.1 - s.2 < FACE_Z_TOL;
    let tail = if back_open {
        samples[..samples.len() - lead]
            .iter()
            .take_while(|s| rimless_back(s))
            .count()
    } else {
        0
    };
    let bore_samples = &samples[tail..samples.len() - lead];
    let first_inner_r = bore_samples.last().map_or(0.0, |s| s.2);
    outer.push(Zr::new(0.0, if front_bore { first_inner_r } else { 0.0 }));
    for &(z, rmax, _) in samples.iter().rev() {
        outer.push(Zr::new(z - z_hi, rmax));
    }
    let last_inner_r = bore_samples.first().map_or(0.0, |s| s.2);
    outer.push(Zr::new(-length, if back_open { last_inner_r } else { 0.0 }));

    // Bore from the front: follow it while the axis is outside material.
    let mut inner: Vec<Zr> = Vec::new();
    let mut through_bore = false;
    if front_bore {
        let mut ended = false;
        for &(z, _, rmin) in bore_samples.iter().rev() {
            if inside_material(&crossings, z) {
                // bottom of a blind hole: close on the axis
                inner.push(Zr::new(z - z_hi, 0.0));
                ended = true;
                break;
            }
            inner.push(Zr::new(z - z_hi, rmin));
        }
        if !ended {
            through_bore = true;
        }
        if let Some(f) = inner.first() {
            let f = *f;
            inner.insert(0, Zr::new(0.0, f.r));
        }
    }
    // A bore reachable only from the back needs a second setup: follow it likewise.
    let mut back_inner: Vec<Zr> = Vec::new();
    if back_open && !through_bore {
        back_inner.push(Zr::new(-length, last_inner_r));
        for &(z, _, rmin) in bore_samples {
            if inside_material(&crossings, z) {
                back_inner.push(Zr::new(z - z_hi, 0.0));
                break;
            }
            back_inner.push(Zr::new(z - z_hi, rmin));
        }
        back_inner.reverse();
        warnings.push(BACK_BORE_WARNING.to_string());
    }

    // Stations sit just beside vertex heights: snap them back onto those heights.
    let mut levels: Vec<f64> = mesh.positions.iter().map(|p| p.z - z_hi).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < eps * 0.5);
    let snap = |poly: &mut Vec<Zr>| {
        for p in poly.iter_mut() {
            let i = levels.partition_point(|l| *l < p.z);
            for l in levels
                .get(i.saturating_sub(1)..(i + 1).min(levels.len()))
                .unwrap_or(&[])
            {
                if (p.z - l).abs() <= eps * 2.0 {
                    p.z = *l;
                }
            }
        }
    };
    snap(&mut outer);
    snap(&mut inner);
    snap(&mut back_inner);

    let tol = PROFILE_TOL;
    let outer = simplify(&outer, tol);
    let inner = simplify(&inner, tol);
    let back_inner = simplify(&back_inner, tol);
    let max_radius = outer.iter().map(|p| p.r).fold(0.0, f64::max);
    TurnProfile {
        face_recesses: Vec::new(),
        outer,
        inner,
        length,
        max_radius,
        through_bore,
        back_inner,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::revolved_volume;
    use intuicam_geom::mesh::revolve;
    use intuicam_geom::Frame;

    /// A stepped shaft with a chamfer, a groove and a blind bore, as a CCW (z, r) section.
    pub(crate) fn sample_section() -> Vec<Zr> {
        vec![
            // bore bottom on the axis, then the bore wall to the front
            Zr::new(-12.0, 0.0),
            Zr::new(-60.0, 0.0),
            Zr::new(-60.0, 15.0),
            Zr::new(-30.0, 15.0),
            Zr::new(-30.0, 10.0),
            Zr::new(-24.0, 10.0),
            Zr::new(-24.0, 8.5),
            Zr::new(-21.0, 8.5),
            Zr::new(-21.0, 10.0),
            Zr::new(-1.0, 10.0),
            Zr::new(0.0, 9.0),
            Zr::new(0.0, 4.0),
            Zr::new(-10.0, 4.0),
        ]
    }

    // Reference: the analytic section above is the ground truth (exact radii and depths
    // by construction); volumes are checked with the closed-form Pappus integral.
    #[test]
    fn recovers_stepped_shaft() {
        let mut sec = sample_section();
        sec.reverse(); // revolve() wants the (z, r) polygon CCW in its own sense
        let mesh = revolve(&sec, 128, &Frame::WORLD);
        assert!(mesh.volume() > 0.0, "test mesh must face outwards");
        let p = extract_profile(&mesh);
        assert!((p.length - 60.0).abs() < 1e-9);
        assert!((p.max_radius - 15.0).abs() < 1e-6);
        assert!(!p.through_bore);
        // groove bottom
        assert!((p.outer_radius_at(-22.5).unwrap() - 8.5).abs() < 1e-6);
        // chamfer midway
        assert!((p.outer_radius_at(-0.5).unwrap() - 9.5).abs() < 1e-3);
        // bore radius and depth
        assert!((p.inner_radius_at(-5.0).unwrap() - 4.0).abs() < 1e-6);
        let deepest = p.inner.iter().map(|q| q.z).fold(0.0, f64::min);
        assert!((deepest + 12.0).abs() < 0.05, "bore depth {deepest}");
        // the reconstructed section has the same volume as the source
        let v = revolved_volume(&p.section());
        let exact = revolved_volume(&sample_section());
        assert!((v - exact).abs() / exact < 1e-6, "{v} vs {exact}");
    }

    // Reference: the analytic section above under the rigid map z → −L − z (ISO 841, the part
    // turned end for end), and the closed-form Pappus integral of it. The bore then opens at
    // the back; `section` leaves it solid, so it is larger by exactly the bore's volume
    // π·4²·10 + π/3·4²·2 (issue #436).
    #[test]
    fn a_blind_bore_from_the_back_is_the_front_bore_turned_round() {
        let turned: Vec<Zr> = sample_section()
            .iter()
            .map(|p| Zr::new(-60.0 - p.z, p.r))
            .collect(); // the map turns the order round, as revolve() wants it
        let p = extract_profile(&revolve(&turned, 128, &Frame::WORLD));
        assert!(p.inner.is_empty() && !p.through_bore);
        assert_eq!(p.warnings, [BACK_BORE_WARNING]);
        let want = [
            Zr::new(-48.0, 0.0),
            Zr::new(-50.0, 4.0),
            Zr::new(-60.0, 4.0),
        ];
        assert_eq!(p.back_inner.len(), want.len(), "{:?}", p.back_inner);
        for (a, b) in p.back_inner.iter().zip(want) {
            assert!(a.distance(b) < 2e-3, "{a:?} vs {b:?}");
        }
        assert!(p.outer.last().unwrap().distance(want[2]) < 1e-6);
        let exact = revolved_volume(&sample_section());
        let whole = revolved_volume(&p.finished_section());
        assert!((whole - exact).abs() / exact < 1e-6, "{whole} vs {exact}");
        let bore = std::f64::consts::PI * (16.0 * 10.0 + 16.0 * 2.0 / 3.0);
        let solid = revolved_volume(&p.section());
        assert!(
            (solid - whole - bore).abs() / bore < 1e-3,
            "{solid} - {whole} vs {bore}"
        );
    }

    // Reference: geometry of two solids touching at a plane (no outside reference beyond
    // that): a Ø20 × 20 and a Ø30 × 30 cylinder stacked at z = -20, as two meshes merged
    // into one (a STEP file of two bodies). Each body's end disc crosses the axis at z = -20,
    // facing opposite ways: the axis leaves one body and enters the other, so the part is
    // solid on the axis throughout (no bore), and its volume is π(10²·20 + 15²·30).
    #[test]
    fn touching_bodies_are_solid_where_they_meet() {
        // revolve() wants the (z, r) polygon in the reverse of the CCW section order
        let a = [
            Zr::new(-20.0, 0.0),
            Zr::new(-20.0, 10.0),
            Zr::new(0.0, 10.0),
            Zr::new(0.0, 0.0),
        ];
        let b = [
            Zr::new(-50.0, 0.0),
            Zr::new(-50.0, 15.0),
            Zr::new(-20.0, 15.0),
            Zr::new(-20.0, 0.0),
        ];
        let mut mesh = TriMesh::new();
        for sec in [a, b] {
            let mut s = sec.to_vec();
            s.reverse();
            mesh.append(&revolve(&s, 96, &Frame::WORLD));
        }
        let p = extract_profile(&mesh);
        assert!(p.inner.is_empty(), "no bore: {:?}", p.inner);
        assert!(!p.through_bore);
        let want = std::f64::consts::PI * (100.0 * 20.0 + 225.0 * 30.0);
        let v = revolved_volume(&p.section());
        assert!((v - want).abs() / want < 1e-6, "{v} vs {want}");
    }
}
