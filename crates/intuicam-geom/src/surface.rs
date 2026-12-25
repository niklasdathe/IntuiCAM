//! What a 3D view shows of a B-rep: triangles that carry the exact normal of the surface they
//! stand for, and the B-rep's edges. The B-rep stays the geometry. This is made from it for one
//! size of the picture, and made again finer for a larger one.

use crate::mesh::TriMesh;
use crate::{DMat4, DVec3};

/// A B-rep made drawable to a chord tolerance.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfaceMesh {
    /// Points on the surfaces, mm. A point on an edge appears once for each face that meets
    /// there, because the normals differ.
    pub positions: Vec<DVec3>,
    /// The outward unit normal of the exact surface at each position.
    pub normals: Vec<DVec3>,
    /// Triangles as indices into the positions, counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// The B-rep's edges to be drawn, as polylines on the exact curves. Without seams of closed
    /// surfaces and joins between faces that run on smoothly.
    pub edges: Vec<Vec<DVec3>>,
}

impl SurfaceMesh {
    /// The triangles alone, for volumes and distances.
    #[must_use]
    pub fn tri_mesh(&self) -> TriMesh {
        let mut m = TriMesh::new();
        m.positions.clone_from(&self.positions);
        m.triangles.clone_from(&self.triangles);
        m
    }

    /// The same part moved by `by`, a turn and a shift without mirroring or stretching.
    #[must_use]
    pub fn moved(mut self, by: &DMat4) -> Self {
        let points = self.edges.iter_mut().flatten();
        for p in self.positions.iter_mut().chain(points) {
            *p = by.transform_point3(*p);
        }
        for n in &mut self.normals {
            *n = by.transform_vector3(*n);
        }
        self
    }
}
