//! # intuicam-geom
//!
//! Kernel-independent geometry shared by every IntuiCAM crate:
//!
//! - [`Aabb`]: axis-aligned bounding boxes,
//! - [`arc_fit`]: circular arcs fitted to polylines (for `G02`/`G03` output),
//! - [`exact`]: the exact turning section of a part from its analytic B-rep faces,
//! - [`Frame`]: rigid placements (origin + orthonormal axes),
//! - [`TriMesh`]: indexed triangle meshes used for display and analysis,
//! - [`lathe`]: the 2D half-plane (`z`, `r`) world in which turning happens,
//! - [`stl`]: STL import and export,
//! - [`surface`]: what a 3D view shows of a B-rep.
//!
//! All lengths are millimetres and all computation is `f64`. Conversion to `f32`
//! happens only at the GPU boundary.

pub mod aabb;
pub mod arc_fit;
pub mod distance;
pub mod exact;
pub mod frame;
pub mod lathe;
pub mod mesh;
pub mod stl;
pub mod surface;

pub use aabb::Aabb;
pub use distance::{
    mesh_distance_at, mesh_mesh_distance, prepared_distance, MeshDistanceResult, PreparedMesh,
};
pub use frame::Frame;
pub use glam::{DMat3, DMat4, DQuat, DVec2, DVec3};
pub use lathe::{Zr, ZrPolyline};
pub use mesh::TriMesh;
pub use surface::SurfaceMesh;

/// Default linear tolerance in millimetres.
pub const LINEAR_TOL: f64 = 1e-6;
