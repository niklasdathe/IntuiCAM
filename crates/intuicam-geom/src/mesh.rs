//! Indexed triangle meshes.

use crate::{Aabb, Frame, Zr};
use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};

/// An indexed triangle mesh with counter-clockwise (outward) winding.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TriMesh {
    /// Vertex positions.
    pub positions: Vec<DVec3>,
    /// Triangles as vertex index triples.
    pub triangles: Vec<[u32; 3]>,
}

impl TriMesh {
    /// An empty mesh.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `true` when the mesh has no triangle.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// Adds a vertex and returns its index.
    pub fn push_vertex(&mut self, p: DVec3) -> u32 {
        self.positions.push(p);
        u32::try_from(self.positions.len() - 1).expect("mesh too large")
    }

    /// Adds a triangle.
    pub fn push_triangle(&mut self, a: u32, b: u32, c: u32) {
        self.triangles.push([a, b, c]);
    }

    /// Appends another mesh.
    pub fn append(&mut self, other: &TriMesh) {
        let base = u32::try_from(self.positions.len()).expect("mesh too large");
        self.positions.extend_from_slice(&other.positions);
        self.triangles.extend(
            other
                .triangles
                .iter()
                .map(|t| [t[0] + base, t[1] + base, t[2] + base]),
        );
    }

    /// Bounding box of all vertices.
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        Aabb::from_points(&self.positions)
    }

    /// Iterates triangles as vertex triples.
    pub fn triangle_points(&self) -> impl Iterator<Item = [DVec3; 3]> + '_ {
        self.triangles.iter().map(|t| {
            [
                self.positions[t[0] as usize],
                self.positions[t[1] as usize],
                self.positions[t[2] as usize],
            ]
        })
    }

    /// Applies an affine transformation in place.
    pub fn transform(&mut self, m: &DMat4) {
        for p in &mut self.positions {
            *p = m.transform_point3(*p);
        }
    }

    /// Returns a copy expressed in `frame`'s local coordinates.
    #[must_use]
    pub fn to_local(&self, frame: &Frame) -> Self {
        let mut m = self.clone();
        for p in &mut m.positions {
            *p = frame.to_local(*p);
        }
        m
    }

    /// Reverses the winding of every triangle.
    pub fn flip(&mut self) {
        for t in &mut self.triangles {
            t.swap(1, 2);
        }
    }

    /// Total surface area.
    #[must_use]
    pub fn area(&self) -> f64 {
        self.triangle_points()
            .map(|[a, b, c]| (b - a).cross(c - a).length() * 0.5)
            .sum()
    }

    /// Enclosed volume (divergence theorem); meaningful for closed, outward meshes.
    #[must_use]
    pub fn volume(&self) -> f64 {
        self.triangle_points()
            .map(|[a, b, c]| a.dot(b.cross(c)) / 6.0)
            .sum()
    }

    /// Per-vertex normals: area-weighted average of the incident face normals.
    #[must_use]
    pub fn vertex_normals(&self) -> Vec<DVec3> {
        let mut n = vec![DVec3::ZERO; self.positions.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.positions[i as usize]);
            let fnrm = (b - a).cross(c - a);
            for &i in t {
                n[i as usize] += fnrm;
            }
        }
        n.into_iter().map(|v| v.normalize_or_zero()).collect()
    }

    /// Duplicates vertices so every triangle has its own three: gives flat shading
    /// with [`TriMesh::vertex_normals`] and makes sharp CAD edges look crisp.
    #[must_use]
    pub fn unwelded(&self) -> Self {
        let mut out = Self::new();
        out.positions.reserve(self.triangles.len() * 3);
        for [a, b, c] in self.triangle_points() {
            let i = out.push_vertex(a);
            out.push_vertex(b);
            out.push_vertex(c);
            out.push_triangle(i, i + 1, i + 2);
        }
        out
    }

    /// Edges that border exactly one triangle once vertices closer than `tol` are merged:
    /// none for a closed (watertight) surface, whose every edge borders two triangles
    /// (the 2-manifold condition of a solid's boundary).
    #[must_use]
    pub fn open_edges(&self, tol: f64) -> usize {
        use std::collections::HashMap;
        let w = self.welded(tol);
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &w.triangles {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        edges.values().filter(|&&c| c == 1).count()
    }

    /// Merges vertices closer than `tol` (grid hashing), dropping degenerate triangles.
    #[must_use]
    pub fn welded(&self, tol: f64) -> Self {
        use std::collections::HashMap;
        let inv = 1.0 / tol.max(1e-12);
        let mut map: HashMap<(i64, i64, i64), u32> = HashMap::new();
        let mut remap = Vec::with_capacity(self.positions.len());
        let mut out = Self::new();
        for p in &self.positions {
            #[allow(clippy::cast_possible_truncation)]
            let key = (
                (p.x * inv).round() as i64,
                (p.y * inv).round() as i64,
                (p.z * inv).round() as i64,
            );
            let idx = *map.entry(key).or_insert_with(|| out.push_vertex(*p));
            remap.push(idx);
        }
        for t in &self.triangles {
            let t2 = t.map(|i| remap[i as usize]);
            if t2[0] != t2[1] && t2[1] != t2[2] && t2[0] != t2[2] {
                out.triangles.push(t2);
            }
        }
        out
    }
}

/// Revolves a closed polygon of the lathe half-plane about the Z axis of `frame`.
///
/// `segments` is the number of angular steps for a full turn. Edges on the axis
/// (`r == 0` at both ends) produce no triangles. Winding follows the polygon: a
/// counter-clockwise (z, r) polygon gives an outward-facing mesh.
#[must_use]
pub fn revolve(poly: &[Zr], segments: usize, frame: &Frame) -> TriMesh {
    let mut mesh = TriMesh::new();
    let n = poly.len();
    if n < 2 {
        return mesh;
    }
    for i in 0..n {
        revolve_edge(&mut mesh, poly[i], poly[(i + 1) % n], segments, frame);
    }
    mesh
}

/// Revolves an open polyline into a surface of revolution (no caps).
#[must_use]
pub fn revolve_open(line: &[Zr], segments: usize, frame: &Frame) -> TriMesh {
    let mut mesh = TriMesh::new();
    for w in line.windows(2) {
        revolve_edge(&mut mesh, w[0], w[1], segments, frame);
    }
    mesh
}

/// Appends the surface swept by the segment `a`-`b` rotating about the frame's Z axis.
fn revolve_edge(mesh: &mut TriMesh, a: Zr, b: Zr, segments: usize, frame: &Frame) {
    const EPS: f64 = 1e-12;
    let segments = segments.max(3);
    if (a.r <= EPS && b.r <= EPS) || a.distance(b) <= EPS {
        return;
    }
    let ring = |m: &mut TriMesh, p: Zr| -> Vec<u32> {
        (0..segments)
            .map(|k| {
                #[allow(clippy::cast_precision_loss)]
                let ang = std::f64::consts::TAU * k as f64 / segments as f64;
                m.push_vertex(frame.to_world(DVec3::new(p.r * ang.cos(), p.r * ang.sin(), p.z)))
            })
            .collect()
    };
    let ra = ring(mesh, a);
    let rb = ring(mesh, b);
    for k in 0..segments {
        let k2 = (k + 1) % segments;
        if a.r > EPS {
            mesh.push_triangle(ra[k], rb[k], ra[k2]);
        }
        if b.r > EPS {
            mesh.push_triangle(rb[k], rb[k2], ra[k2]);
        }
    }
}

/// Builds a closed, outward-facing axis-aligned box mesh spanning `min..=max` (mm).
///
/// Returns an empty mesh if any axis extent is zero or negative.
#[must_use]
pub fn box_mesh(min: DVec3, max: DVec3) -> TriMesh {
    let lo = min.min(max);
    let hi = min.max(max);
    if (hi.x - lo.x) <= 1e-12 || (hi.y - lo.y) <= 1e-12 || (hi.z - lo.z) <= 1e-12 {
        return TriMesh::new();
    }
    let mut m = TriMesh::new();
    let v = [
        DVec3::new(lo.x, lo.y, lo.z),
        DVec3::new(hi.x, lo.y, lo.z),
        DVec3::new(hi.x, hi.y, lo.z),
        DVec3::new(lo.x, hi.y, lo.z),
        DVec3::new(lo.x, lo.y, hi.z),
        DVec3::new(hi.x, lo.y, hi.z),
        DVec3::new(hi.x, hi.y, hi.z),
        DVec3::new(lo.x, hi.y, hi.z),
    ];
    for p in v {
        m.push_vertex(p);
    }
    for [a, b, c] in [
        [0, 3, 2],
        [0, 2, 1],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [3, 7, 6],
        [3, 6, 2],
        [0, 4, 7],
        [0, 7, 3],
        [1, 2, 6],
        [1, 6, 5],
    ] {
        m.push_triangle(a, b, c);
    }
    m
}

/// Builds a closed, outward-facing Z-aligned cylinder spanning `z_min..=z_max` with
/// `radius` (mm) and `segments` circumferential steps.
#[must_use]
pub fn cylinder(z_min: f64, z_max: f64, radius: f64, segments: usize) -> TriMesh {
    let z0 = z_min.min(z_max);
    let z1 = z_min.max(z_max);
    let r = radius.abs();
    if (z1 - z0) <= 1e-12 || r <= 1e-12 {
        return TriMesh::new();
    }
    let mut m = revolve(
        &[
            Zr::new(z0, 0.0),
            Zr::new(z1, 0.0),
            Zr::new(z1, r),
            Zr::new(z0, r),
        ],
        segments.max(3),
        &Frame::WORLD,
    )
    .welded(1e-9);
    if m.volume() < 0.0 {
        m.flip();
    }
    m
}

/// Extrudes a closed simple polygon in the `(z, x)` plane across `y ∈ [y_min, y_max]`
/// into a closed, outward-facing [`TriMesh`].
///
/// Works for both convex and concave profiles (e.g. stepped lathe chuck jaws).
#[must_use]
pub fn extrude_polygon_y(poly_zx: &[(f64, f64)], y_min: f64, y_max: f64) -> TriMesh {
    let y0 = y_min.min(y_max);
    let y1 = y_min.max(y_max);
    if (y1 - y0) <= 1e-12 || poly_zx.len() < 3 {
        return TriMesh::new();
    }
    // Deduplicate consecutive identical points.
    let mut pts: Vec<(f64, f64)> = Vec::with_capacity(poly_zx.len());
    for &(z, x) in poly_zx {
        if pts
            .last()
            .is_none_or(|&(pz, px)| (z - pz).hypot(x - px) > 1e-9)
        {
            pts.push((z, x));
        }
    }
    if pts.len() >= 2 {
        let (z0, x0) = pts[0];
        let (zn, xn) = *pts.last().unwrap();
        if (zn - z0).hypot(xn - x0) <= 1e-9 {
            pts.pop();
        }
    }
    if pts.len() < 3 {
        return TriMesh::new();
    }

    // Orient CCW in (z, x) so (z1-z0)*(x2-x0) - (x1-x0)*(z2-z0) > 0 for convex corners.
    let signed_area: f64 = (0..pts.len())
        .map(|i| {
            let (z_a, x_a) = pts[i];
            let (z_b, x_b) = pts[(i + 1) % pts.len()];
            z_a * x_b - z_b * x_a
        })
        .sum::<f64>()
        * 0.5;
    if signed_area.abs() <= 1e-12 {
        return TriMesh::new();
    }
    if signed_area < 0.0 {
        pts.reverse();
    }

    let caps = triangulate_ear_clip_2d(&pts);
    if caps.is_empty() {
        return TriMesh::new();
    }

    let n = pts.len();
    let mut m = TriMesh::new();
    for &(z, x) in &pts {
        m.push_vertex(DVec3::new(x, y0, z));
    }
    for &(z, x) in &pts {
        m.push_vertex(DVec3::new(x, y1, z));
    }
    let off = u32::try_from(n).expect("polygon too large");

    // Bottom (y0, normal -Y) and top (y1, normal +Y) caps.
    for [a, b, c] in caps {
        let (a, b, c) = (
            u32::try_from(a).unwrap(),
            u32::try_from(b).unwrap(),
            u32::try_from(c).unwrap(),
        );
        m.push_triangle(a, c, b);
        m.push_triangle(off + a, off + b, off + c);
    }

    // Side faces around boundary.
    for i in 0..n {
        let j = (i + 1) % n;
        let bi = u32::try_from(i).unwrap();
        let bj = u32::try_from(j).unwrap();
        m.push_triangle(bi, bj, off + bj);
        m.push_triangle(bi, off + bj, off + bi);
    }

    if m.volume() < 0.0 {
        m.flip();
    }
    m
}

fn cross_2d(o: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

fn point_in_tri_2d(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let eps = -1e-11;
    cross_2d(a, b, p) >= eps && cross_2d(b, c, p) >= eps && cross_2d(c, a, p) >= eps
}

fn triangulate_ear_clip_2d(pts: &[(f64, f64)]) -> Vec<[usize; 3]> {
    let mut rem: Vec<usize> = (0..pts.len()).collect();
    let mut tris = Vec::with_capacity(pts.len().saturating_sub(2));
    let mut guard = 0usize;
    while rem.len() > 3 && guard <= pts.len() * pts.len() {
        let mut clipped = false;
        for k in 0..rem.len() {
            let prev = rem[(k + rem.len() - 1) % rem.len()];
            let curr = rem[k];
            let next = rem[(k + 1) % rem.len()];
            if cross_2d(pts[prev], pts[curr], pts[next]) <= 1e-11 {
                continue;
            }
            let any_inside = rem.iter().copied().any(|idx| {
                idx != prev
                    && idx != curr
                    && idx != next
                    && point_in_tri_2d(pts[idx], pts[prev], pts[curr], pts[next])
            });
            if !any_inside {
                tris.push([prev, curr, next]);
                rem.remove(k);
                clipped = true;
                break;
            }
        }
        guard += 1;
        if !clipped {
            break;
        }
    }
    if rem.len() == 3 {
        tris.push([rem[0], rem[1], rem[2]]);
    }
    tris
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: topology — a closed polyhedral surface has every edge shared by two
    // faces; removing one face of a box opens the four edges around it.
    #[test]
    fn open_edges_of_a_box_with_a_face_removed() {
        let mut m = revolve(
            &[
                Zr::new(0.0, 0.0),
                Zr::new(0.0, 1.0),
                Zr::new(-1.0, 1.0),
                Zr::new(-1.0, 0.0),
            ],
            4,
            &Frame::default(),
        );
        assert_eq!(m.open_edges(1e-9), 0);
        let front: Vec<usize> = (0..m.triangles.len())
            .filter(|&i| {
                m.triangles[i]
                    .iter()
                    .all(|&v| m.positions[v as usize].z.abs() < 1e-12)
            })
            .collect();
        for i in front.into_iter().rev() {
            m.triangles.remove(i);
        }
        assert_eq!(m.open_edges(1e-9), 4);
    }

    #[test]
    fn revolved_cylinder_volume() {
        let p = [
            Zr::new(0.0, 0.0),
            Zr::new(10.0, 0.0),
            Zr::new(10.0, 5.0),
            Zr::new(0.0, 5.0),
        ];
        let m = revolve(&p, 256, &Frame::WORLD);
        let exact = std::f64::consts::PI * 25.0 * 10.0;
        let v = m.volume();
        assert!(v > 0.0, "mesh should be outward facing, got {v}");
        assert!((v - exact).abs() / exact < 1e-3, "{v} vs {exact}");
    }

    #[test]
    fn weld_removes_duplicates() {
        let p = [
            Zr::new(0.0, 0.0),
            Zr::new(10.0, 0.0),
            Zr::new(10.0, 5.0),
            Zr::new(0.0, 5.0),
        ];
        let m = revolve(&p, 16, &Frame::WORLD);
        let w = m.welded(1e-9);
        assert!(w.positions.len() < m.positions.len());
        assert!((w.volume() - m.volume()).abs() < 1e-9);
    }

    // Reference: closed-form box, prism, and regular n-gon prism volumes + 2-manifold
    // watertightness (`open_edges == 0`).
    #[test]
    fn primitives_are_watertight_with_exact_volumes() {
        let b = box_mesh(DVec3::new(-2.0, -3.0, -4.0), DVec3::new(3.0, 5.0, 6.0));
        assert_eq!(b.open_edges(1e-9), 0);
        assert!((b.volume() - 5.0 * 8.0 * 10.0).abs() < 1e-9);

        let c = cylinder(-10.0, 15.0, 8.0, 64);
        assert_eq!(c.open_edges(1e-9), 0);
        let n_gon = 64.0 * 0.5 * 64.0 * (std::f64::consts::TAU / 64.0).sin() * 25.0;
        assert!((c.volume() - n_gon).abs() < 1e-6);

        // Concave L-shaped jaw profile extruded along Y: 10×10 minus 5×5 corner = 75 mm² × 6 mm = 450 mm³.
        let l_poly = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 5.0),
            (5.0, 5.0),
            (5.0, 10.0),
            (0.0, 10.0),
        ];
        let jaw = extrude_polygon_y(&l_poly, -3.0, 3.0);
        assert_eq!(jaw.open_edges(1e-9), 0);
        assert!((jaw.volume() - 450.0).abs() < 1e-9);
    }
}
