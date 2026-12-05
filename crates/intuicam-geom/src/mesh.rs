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
}
