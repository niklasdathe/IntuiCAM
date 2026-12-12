//! Exact 3D triangle-mesh distance and collision detection using a binary AABB BVH.
//!
//! No I/O; builds cleanly for `wasm32-unknown-unknown`.
//!
//! References:
//! - Christer Ericson, *Real-Time Collision Detection* (2005): §5.1.5 point–triangle
//!   closest point (`ClosestPtPointTriangle`) and §5.1.9 segment–segment closest points
//!   (`ClosestPtSegmentSegment`).
//! - Separating Axis Theorem (SAT) in $\mathbb{R}^3$ for two triangles (face normals,
//!   coplanar edge normals, and pairwise edge cross products).

use crate::{Aabb, TriMesh};
use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};

const LEAF_MAX: usize = 4;

/// Closest-pair distance and witness points between two triangle meshes in 3D (mm).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeshDistanceResult {
    /// Minimum Euclidean distance in mm (`0.0` when intersecting or touching).
    pub distance: f64,
    /// Closest / witness point on mesh A (mm).
    pub point_a: DVec3,
    /// Closest / witness point on mesh B (mm).
    pub point_b: DVec3,
    /// Triangle index in mesh A realizing the minimum distance or intersection.
    pub tri_a: usize,
    /// Triangle index in mesh B realizing the minimum distance or intersection.
    pub tri_b: usize,
    /// `true` when triangles touch or intersect (`distance == 0.0`).
    pub intersecting: bool,
}

/// Exact squared Euclidean distance between two [`Aabb`]s (`0.0` when overlapping,
/// `f64::INFINITY` if either is empty).
#[must_use]
pub fn aabb_aabb_distance_sq(a: Aabb, b: Aabb) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    let dx = if a.max.x < b.min.x {
        b.min.x - a.max.x
    } else if b.max.x < a.min.x {
        a.min.x - b.max.x
    } else {
        0.0
    };
    let dy = if a.max.y < b.min.y {
        b.min.y - a.max.y
    } else if b.max.y < a.min.y {
        a.min.y - b.max.y
    } else {
        0.0
    };
    let dz = if a.max.z < b.min.z {
        b.min.z - a.max.z
    } else if b.max.z < a.min.z {
        a.min.z - b.max.z
    } else {
        0.0
    };
    dx * dx + dy * dy + dz * dz
}

fn point_segment_distance_sq(p: DVec3, a: DVec3, b: DVec3) -> (f64, DVec3) {
    let ab = b - a;
    let denom = ab.length_squared();
    if denom <= 1e-24 {
        return (p.distance_squared(a), a);
    }
    let t = ((p - a).dot(ab) / denom).clamp(0.0, 1.0);
    let q = a + ab * t;
    (p.distance_squared(q), q)
}

/// Exact closest point `q` on triangle `(a, b, c)` to point `p` and squared distance
/// `|p - q|²` (Ericson, *Real-Time Collision Detection*, §5.1.5).
#[must_use]
pub fn point_triangle_distance_sq(p: DVec3, a: DVec3, b: DVec3, c: DVec3) -> (f64, DVec3) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (p.distance_squared(a), a);
    }

    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (p.distance_squared(b), b);
    }

    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let denom = d1 - d3;
        if denom.abs() > 1e-24 {
            let v = d1 / denom;
            let q = a + ab * v;
            return (p.distance_squared(q), q);
        }
    }

    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (p.distance_squared(c), c);
    }

    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let denom = d2 - d6;
        if denom.abs() > 1e-24 {
            let w = d2 / denom;
            let q = a + ac * w;
            return (p.distance_squared(q), q);
        }
    }

    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let denom = (d4 - d3) + (d5 - d6);
        if denom.abs() > 1e-24 {
            let w = (d4 - d3) / denom;
            let q = b + (c - b) * w;
            return (p.distance_squared(q), q);
        }
    }

    let denom = va + vb + vc;
    if denom.abs() <= 1e-24 {
        // Degenerate/sliver triangle fallback: minimum over its 3 edges.
        let e0 = point_segment_distance_sq(p, a, b);
        let e1 = point_segment_distance_sq(p, b, c);
        let e2 = point_segment_distance_sq(p, c, a);
        let best = if e0.0 <= e1.0 { e0 } else { e1 };
        return if e2.0 < best.0 { e2 } else { best };
    }

    let v = vb / denom;
    let w = vc / denom;
    let q = a + ab * v + ac * w;
    (p.distance_squared(q), q)
}

/// Exact closest points `(c1, c2)` and squared distance between 3D line segments `p1–q1`
/// and `p2–q2` (Ericson, *Real-Time Collision Detection*, §5.1.9).
#[must_use]
pub fn segment_segment_distance_sq(
    p1: DVec3,
    q1: DVec3,
    p2: DVec3,
    q2: DVec3,
) -> (f64, DVec3, DVec3) {
    const EPS: f64 = 1e-14;
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.length_squared();
    let e = d2.length_squared();
    let f = d2.dot(r);

    let (s, t) = if a <= EPS && e <= EPS {
        (0.0, 0.0)
    } else if a <= EPS {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= EPS {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s = if denom.abs() > EPS * a * e {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };

    let c1 = p1 + d1 * s;
    let c2 = p2 + d2 * t;
    (c1.distance_squared(c2), c1, c2)
}

fn sat_separated(axis: DVec3, t1: &[DVec3; 3], t2: &[DVec3; 3]) -> bool {
    let len = axis.length();
    if len <= 1e-12 {
        return false;
    }
    let u = axis / len;
    let p0 = t1[0].dot(u);
    let p1 = t1[1].dot(u);
    let p2 = t1[2].dot(u);
    let q0 = t2[0].dot(u);
    let q1 = t2[1].dot(u);
    let q2 = t2[2].dot(u);

    let a_min = p0.min(p1).min(p2);
    let a_max = p0.max(p1).max(p2);
    let b_min = q0.min(q1).min(q2);
    let b_max = q0.max(q1).max(q2);
    let scale = a_max
        .abs()
        .max(a_min.abs())
        .max(b_max.abs())
        .max(b_min.abs())
        .max(1.0);
    let tol = 1e-11 * scale;
    a_max < b_min - tol || b_max < a_min - tol
}

/// Exact 3D triangle–triangle intersection test via 17-axis Separating Axis Theorem
/// (face normals, coplanar edge normals, and all 9 edge cross products).
#[must_use]
pub fn triangle_triangle_intersect(t1: [DVec3; 3], t2: [DVec3; 3]) -> bool {
    let e1 = [t1[1] - t1[0], t1[2] - t1[1], t1[0] - t1[2]];
    let e2 = [t2[1] - t2[0], t2[2] - t2[1], t2[0] - t2[2]];
    let n1 = e1[0].cross(t1[2] - t1[0]);
    let n2 = e2[0].cross(t2[2] - t2[0]);

    if sat_separated(n1, &t1, &t2) || sat_separated(n2, &t1, &t2) {
        return false;
    }
    for &u in &e1 {
        for &v in &e2 {
            if sat_separated(u.cross(v), &t1, &t2) {
                return false;
            }
        }
    }
    // Needed when both triangles are coplanar (`e1[i] × e2[j]` are collinear with normal).
    for &u in &e1 {
        if sat_separated(n1.cross(u), &t1, &t2) {
            return false;
        }
    }
    for &v in &e2 {
        if sat_separated(n2.cross(v), &t1, &t2) {
            return false;
        }
    }
    true
}

fn segment_triangle_hit(p: DVec3, q: DVec3, tri: [DVec3; 3]) -> Option<DVec3> {
    let n = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
    let d_p = (p - tri[0]).dot(n);
    let d_q = (q - tri[0]).dot(n);
    if (d_p > 1e-10 && d_q > 1e-10) || (d_p < -1e-10 && d_q < -1e-10) {
        return None;
    }
    let denom = d_p - d_q;
    if denom.abs() <= 1e-18 {
        return None;
    }
    let t = (d_p / denom).clamp(0.0, 1.0);
    let cand = p + (q - p) * t;
    let (d_sq, closest) = point_triangle_distance_sq(cand, tri[0], tri[1], tri[2]);
    (d_sq <= 1e-16).then_some(closest)
}

/// Exact squared distance and closest witness points `(dist_sq, point_a, point_b)`
/// between triangles `t1` and `t2`.
#[must_use]
pub fn triangle_triangle_distance_sq(t1: [DVec3; 3], t2: [DVec3; 3]) -> (f64, DVec3, DVec3) {
    if triangle_triangle_intersect(t1, t2) {
        for i in 0..3 {
            if let Some(hit) = segment_triangle_hit(t1[i], t1[(i + 1) % 3], t2) {
                return (0.0, hit, hit);
            }
            if let Some(hit) = segment_triangle_hit(t2[i], t2[(i + 1) % 3], t1) {
                return (0.0, hit, hit);
            }
        }
        // Coplanar / nested fallback: find minimum point-triangle pair (dist ~ 0).
        let mut best_sq = f64::INFINITY;
        let mut best_a = t1[0];
        let mut best_b = t2[0];
        for &p in &t1 {
            let (d, q) = point_triangle_distance_sq(p, t2[0], t2[1], t2[2]);
            if d < best_sq {
                best_sq = d;
                best_a = p;
                best_b = q;
            }
        }
        for &q in &t2 {
            let (d, p) = point_triangle_distance_sq(q, t1[0], t1[1], t1[2]);
            if d < best_sq {
                best_sq = d;
                best_a = p;
                best_b = q;
            }
        }
        let mid = (best_a + best_b) * 0.5;
        return (0.0, mid, mid);
    }

    let mut best_sq = f64::INFINITY;
    let mut best_a = t1[0];
    let mut best_b = t2[0];

    for &p in &t1 {
        let (d, q) = point_triangle_distance_sq(p, t2[0], t2[1], t2[2]);
        if d < best_sq {
            best_sq = d;
            best_a = p;
            best_b = q;
        }
    }
    for &q in &t2 {
        let (d, p) = point_triangle_distance_sq(q, t1[0], t1[1], t1[2]);
        if d < best_sq {
            best_sq = d;
            best_a = p;
            best_b = q;
        }
    }
    for i in 0..3 {
        let p1 = t1[i];
        let q1 = t1[(i + 1) % 3];
        for j in 0..3 {
            let p2 = t2[j];
            let q2 = t2[(j + 1) % 3];
            let (d, a, b) = segment_segment_distance_sq(p1, q1, p2, q2);
            if d < best_sq {
                best_sq = d;
                best_a = a;
                best_b = b;
            }
        }
    }

    (best_sq, best_a, best_b)
}

#[derive(Debug, Clone, Copy)]
struct TriData {
    pts: [DVec3; 3],
    bounds: Aabb,
    centroid: DVec3,
    orig_idx: usize,
}

#[derive(Debug, Clone, Copy)]
struct BvhNode {
    bounds: Aabb,
    left: u32,
    right: u32,
    start: u32,
    count: u32,
}

impl BvhNode {
    fn is_leaf(self) -> bool {
        self.count > 0
    }
}

struct MeshBvh {
    tris: Vec<TriData>,
    nodes: Vec<BvhNode>,
}

impl MeshBvh {
    fn build(mesh: &TriMesh) -> Option<Self> {
        if mesh.triangles.is_empty() {
            return None;
        }
        let mut tris: Vec<TriData> = mesh
            .triangles
            .iter()
            .enumerate()
            .map(|(orig_idx, &[i, j, k])| {
                let a = mesh.positions[i as usize];
                let b = mesh.positions[j as usize];
                let c = mesh.positions[k as usize];
                let mut bounds = Aabb::EMPTY;
                bounds.extend(a);
                bounds.extend(b);
                bounds.extend(c);
                TriData {
                    pts: [a, b, c],
                    bounds,
                    centroid: (a + b + c) / 3.0,
                    orig_idx,
                }
            })
            .collect();
        let n = tris.len();
        let mut nodes = Vec::with_capacity(2 * n);
        build_node(&mut tris, &mut nodes, 0, n);
        Some(Self { tris, nodes })
    }
}

fn build_node(tris: &mut [TriData], nodes: &mut Vec<BvhNode>, start: usize, end: usize) -> u32 {
    let mut bounds = Aabb::EMPTY;
    let mut c_bounds = Aabb::EMPTY;
    for t in &tris[start..end] {
        bounds = bounds.union(&t.bounds);
        c_bounds.extend(t.centroid);
    }
    let count = end - start;
    let node_idx = u32::try_from(nodes.len()).expect("BVH too large");
    if count <= LEAF_MAX {
        nodes.push(BvhNode {
            bounds,
            left: 0,
            right: 0,
            start: u32::try_from(start).unwrap(),
            count: u32::try_from(count).unwrap(),
        });
        return node_idx;
    }

    let c_size = c_bounds.size();
    let axis = if c_size.x >= c_size.y && c_size.x >= c_size.z {
        0
    } else if c_size.y >= c_size.z {
        1
    } else {
        2
    };
    let mid = start + count / 2;
    let (_, _, _) = tris[start..end].select_nth_unstable_by(count / 2, |a, b| {
        a.centroid[axis].total_cmp(&b.centroid[axis])
    });

    nodes.push(BvhNode {
        bounds,
        left: 0,
        right: 0,
        start: 0,
        count: 0,
    });
    let left = build_node(tris, nodes, start, mid);
    let right = build_node(tris, nodes, mid, end);
    nodes[node_idx as usize].left = left;
    nodes[node_idx as usize].right = right;
    node_idx
}

struct SearchState {
    best_sq: f64,
    point_a: DVec3,
    point_b: DVec3,
    tri_a: usize,
    tri_b: usize,
}

fn traverse_bvh(
    bvh_a: &MeshBvh,
    bvh_b: &MeshBvh,
    na_idx: u32,
    nb_idx: u32,
    state: &mut SearchState,
) {
    if state.best_sq == 0.0 {
        return;
    }
    let na = bvh_a.nodes[na_idx as usize];
    let nb = bvh_b.nodes[nb_idx as usize];
    if aabb_aabb_distance_sq(na.bounds, nb.bounds) >= state.best_sq {
        return;
    }

    if na.is_leaf() && nb.is_leaf() {
        let a_slice = &bvh_a.tris[na.start as usize..(na.start + na.count) as usize];
        let b_slice = &bvh_b.tris[nb.start as usize..(nb.start + nb.count) as usize];
        for ta in a_slice {
            for tb in b_slice {
                if aabb_aabb_distance_sq(ta.bounds, tb.bounds) >= state.best_sq {
                    continue;
                }
                let (d_sq, pa, pb) = triangle_triangle_distance_sq(ta.pts, tb.pts);
                if d_sq < state.best_sq {
                    state.best_sq = d_sq;
                    state.point_a = pa;
                    state.point_b = pb;
                    state.tri_a = ta.orig_idx;
                    state.tri_b = tb.orig_idx;
                    if state.best_sq == 0.0 {
                        return;
                    }
                }
            }
        }
        return;
    }

    let split_a = !na.is_leaf() && (nb.is_leaf() || na.bounds.diagonal() >= nb.bounds.diagonal());
    if split_a {
        let l = na.left;
        let r = na.right;
        let dl = aabb_aabb_distance_sq(bvh_a.nodes[l as usize].bounds, nb.bounds);
        let dr = aabb_aabb_distance_sq(bvh_a.nodes[r as usize].bounds, nb.bounds);
        if dl <= dr {
            traverse_bvh(bvh_a, bvh_b, l, nb_idx, state);
            traverse_bvh(bvh_a, bvh_b, r, nb_idx, state);
        } else {
            traverse_bvh(bvh_a, bvh_b, r, nb_idx, state);
            traverse_bvh(bvh_a, bvh_b, l, nb_idx, state);
        }
    } else {
        let l = nb.left;
        let r = nb.right;
        let dl = aabb_aabb_distance_sq(na.bounds, bvh_b.nodes[l as usize].bounds);
        let dr = aabb_aabb_distance_sq(na.bounds, bvh_b.nodes[r as usize].bounds);
        if dl <= dr {
            traverse_bvh(bvh_a, bvh_b, na_idx, l, state);
            traverse_bvh(bvh_a, bvh_b, na_idx, r, state);
        } else {
            traverse_bvh(bvh_a, bvh_b, na_idx, r, state);
            traverse_bvh(bvh_a, bvh_b, na_idx, l, state);
        }
    }
}

/// Computes exact minimum Euclidean distance between two [`TriMesh`] objects in 3D (mm).
/// Returns `None` if either mesh has no triangles.
#[must_use]
pub fn mesh_mesh_distance(a: &TriMesh, b: &TriMesh) -> Option<MeshDistanceResult> {
    let bvh_a = MeshBvh::build(a)?;
    let bvh_b = MeshBvh::build(b)?;
    let mut state = SearchState {
        best_sq: f64::INFINITY,
        point_a: DVec3::ZERO,
        point_b: DVec3::ZERO,
        tri_a: 0,
        tri_b: 0,
    };
    traverse_bvh(&bvh_a, &bvh_b, 0, 0, &mut state);
    let intersecting = state.best_sq == 0.0;
    Some(MeshDistanceResult {
        distance: if intersecting {
            0.0
        } else {
            state.best_sq.sqrt()
        },
        point_a: state.point_a,
        point_b: state.point_b,
        tri_a: state.tri_a,
        tri_b: state.tri_b,
        intersecting,
    })
}

/// Computes exact minimum Euclidean distance between transformed meshes `tf_a * a` and
/// `tf_b * b` in 3D world coordinates (mm). Returns `None` if either mesh is empty.
#[must_use]
pub fn mesh_distance_at(
    a: &TriMesh,
    tf_a: &DMat4,
    b: &TriMesh,
    tf_b: &DMat4,
) -> Option<MeshDistanceResult> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let mut ta = a.clone();
    ta.transform(tf_a);
    let mut tb = b.clone();
    tb.transform(tf_b);
    mesh_mesh_distance(&ta, &tb)
}

/// A mesh with its bounding volume hierarchy built once, for many distance queries at
/// different placements (a machine slide's parts over its travel).
pub struct PreparedMesh {
    bvh: Option<MeshBvh>,
}

impl PreparedMesh {
    /// Builds the hierarchy of `mesh` (in its own frame).
    #[must_use]
    pub fn new(mesh: &TriMesh) -> Self {
        Self {
            bvh: MeshBvh::build(mesh),
        }
    }

    /// The bounds of the mesh in its own frame (`Aabb::EMPTY` when it has no triangles).
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        self.bvh.as_ref().map_or(Aabb::EMPTY, |b| b.nodes[0].bounds)
    }
}

fn moved_aabb(b: Aabb, m: &DMat4) -> Aabb {
    let mut o = Aabb::EMPTY;
    for i in 0..8 {
        o.extend(m.transform_point3(DVec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        )));
    }
    o
}

/// Exact minimum distance between the rigidly placed meshes `tf_a * a` and `tf_b * b`
/// (mm), with both hierarchies reused: the query runs in `a`'s frame, `b`'s nodes are
/// carried over by `tf_a⁻¹ · tf_b` (their boxes enlarged to the box of the moved box,
/// which keeps them a lower bound), and the witness points are returned in world
/// coordinates. The same result as [`mesh_distance_at`] for rigid transforms. `None` if
/// either mesh is empty.
#[must_use]
pub fn prepared_distance(
    a: &PreparedMesh,
    tf_a: &DMat4,
    b: &PreparedMesh,
    tf_b: &DMat4,
) -> Option<MeshDistanceResult> {
    let (bvh_a, bvh_b) = (a.bvh.as_ref()?, b.bvh.as_ref()?);
    let rel = tf_a.inverse() * *tf_b;
    let mut state = SearchState {
        best_sq: f64::INFINITY,
        point_a: DVec3::ZERO,
        point_b: DVec3::ZERO,
        tri_a: 0,
        tri_b: 0,
    };
    traverse_moved(bvh_a, bvh_b, &rel, 0, 0, &mut state);
    let intersecting = state.best_sq == 0.0;
    Some(MeshDistanceResult {
        distance: if intersecting {
            0.0
        } else {
            state.best_sq.sqrt()
        },
        point_a: tf_a.transform_point3(state.point_a),
        point_b: tf_a.transform_point3(state.point_b),
        tri_a: state.tri_a,
        tri_b: state.tri_b,
        intersecting,
    })
}

fn traverse_moved(
    bvh_a: &MeshBvh,
    bvh_b: &MeshBvh,
    rel: &DMat4,
    na_idx: u32,
    nb_idx: u32,
    state: &mut SearchState,
) {
    if state.best_sq == 0.0 {
        return;
    }
    let na = bvh_a.nodes[na_idx as usize];
    let nb = bvh_b.nodes[nb_idx as usize];
    let nb_bounds = moved_aabb(nb.bounds, rel);
    if aabb_aabb_distance_sq(na.bounds, nb_bounds) >= state.best_sq {
        return;
    }
    if na.is_leaf() && nb.is_leaf() {
        let a_slice = &bvh_a.tris[na.start as usize..(na.start + na.count) as usize];
        let b_slice = &bvh_b.tris[nb.start as usize..(nb.start + nb.count) as usize];
        for tb in b_slice {
            let pts = tb.pts.map(|p| rel.transform_point3(p));
            let mut bb = Aabb::EMPTY;
            for p in pts {
                bb.extend(p);
            }
            for ta in a_slice {
                if aabb_aabb_distance_sq(ta.bounds, bb) >= state.best_sq {
                    continue;
                }
                let (d_sq, pa, pb) = triangle_triangle_distance_sq(ta.pts, pts);
                if d_sq < state.best_sq {
                    state.best_sq = d_sq;
                    state.point_a = pa;
                    state.point_b = pb;
                    state.tri_a = ta.orig_idx;
                    state.tri_b = tb.orig_idx;
                    if state.best_sq == 0.0 {
                        return;
                    }
                }
            }
        }
        return;
    }
    let split_a = !na.is_leaf() && (nb.is_leaf() || na.bounds.diagonal() >= nb.bounds.diagonal());
    let mut kids = if split_a {
        [(na.left, nb_idx), (na.right, nb_idx)]
    } else {
        [(na_idx, nb.left), (na_idx, nb.right)]
    };
    let d = |(ia, ib): (u32, u32)| {
        aabb_aabb_distance_sq(
            bvh_a.nodes[ia as usize].bounds,
            moved_aabb(bvh_b.nodes[ib as usize].bounds, rel),
        )
    };
    if d(kids[1]) < d(kids[0]) {
        kids.swap(0, 1);
    }
    for (ia, ib) in kids {
        traverse_moved(bvh_a, bvh_b, rel, ia, ib, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{box_mesh, cylinder};

    fn brute_force_distance(a: &TriMesh, b: &TriMesh) -> f64 {
        let mut best_sq = f64::INFINITY;
        for ta in a.triangle_points() {
            for tb in b.triangle_points() {
                let (d_sq, _, _) = triangle_triangle_distance_sq(ta, tb);
                best_sq = best_sq.min(d_sq);
            }
        }
        best_sq.sqrt()
    }

    fn barycentric_surface_samples(mesh: &TriMesh, n: usize) -> Vec<DVec3> {
        let mut out = Vec::new();
        for [a, b, c] in mesh.triangle_points() {
            for i in 0..=n {
                for j in 0..=(n - i) {
                    let k = n - i - j;
                    #[allow(clippy::cast_precision_loss)]
                    let inv = 1.0 / n as f64;
                    #[allow(clippy::cast_precision_loss)]
                    let p = a * (i as f64 * inv) + b * (j as f64 * inv) + c * (k as f64 * inv);
                    out.push(p);
                }
            }
        }
        out
    }

    // Reference: closed-form Euclidean distances between axis-aligned boxes (face-to-face,
    // edge-to-edge, corner-to-corner, and overlapping).
    #[test]
    fn box_closed_form_distances_and_overlap() {
        let a = box_mesh(DVec3::ZERO, DVec3::new(10.0, 10.0, 10.0));

        // Face-to-face along +Z: gap = 4.5 mm.
        let b_face = box_mesh(DVec3::new(2.0, 3.0, 14.5), DVec3::new(8.0, 7.0, 20.0));
        let r = mesh_mesh_distance(&a, &b_face).unwrap();
        assert!(!r.intersecting && (r.distance - 4.5).abs() < 1e-12);
        assert!((r.point_a.distance(r.point_b) - r.distance).abs() < 1e-12);

        // Edge-to-edge: dx = 3, dy = 4, dz = 0 -> hypot(3, 4) = 5.0 mm.
        let b_edge = box_mesh(DVec3::new(13.0, 14.0, 2.0), DVec3::new(18.0, 18.0, 8.0));
        let r = mesh_mesh_distance(&a, &b_edge).unwrap();
        assert!(!r.intersecting && (r.distance - 5.0).abs() < 1e-12);

        // Corner-to-corner: (3, 4, 12) -> sqrt(9 + 16 + 144) = 13.0 mm exact Pythagorean quadruple!
        let b_corner = box_mesh(DVec3::new(13.0, 14.0, 22.0), DVec3::new(16.0, 17.0, 25.0));
        let r = mesh_mesh_distance(&a, &b_corner).unwrap();
        assert!(!r.intersecting && (r.distance - 13.0).abs() < 1e-12);

        // Overlapping volume -> 0.0, intersecting = true.
        let b_ov = box_mesh(DVec3::new(5.0, 5.0, 5.0), DVec3::new(15.0, 15.0, 15.0));
        let r = mesh_mesh_distance(&a, &b_ov).unwrap();
        assert!(r.intersecting && r.distance == 0.0);
    }

    // Reference: crossed 3D triangles whose vertices all stay > 10 mm from each other must
    // still report exact intersection (distance = 0.0).
    #[test]
    fn non_coplanar_crossed_triangles_intersect() {
        let mut m1 = TriMesh::new();
        for p in [
            DVec3::new(-20.0, 0.0, 0.0),
            DVec3::new(20.0, 20.0, 0.0),
            DVec3::new(20.0, -20.0, 0.0),
        ] {
            m1.push_vertex(p);
        }
        m1.push_triangle(0, 1, 2);

        let mut m2 = TriMesh::new();
        for p in [
            DVec3::new(5.0, 0.0, -20.0),
            DVec3::new(25.0, 0.0, 20.0),
            DVec3::new(-15.0, 0.0, 20.0),
        ] {
            m2.push_vertex(p);
        }
        m2.push_triangle(0, 1, 2);

        // Every vertex of each triangle is > 14 mm from the other triangle's vertices,
        // yet the segments pierce the Z=0 plane near (5, 0, 0).
        let r = mesh_mesh_distance(&m1, &m2).unwrap();
        assert!(r.intersecting && r.distance == 0.0, "{r:?}");

        // Coplanar nested triangle (t_inner strictly inside t_outer, no edge crossing).
        let mut outer = TriMesh::new();
        for p in [
            DVec3::new(-30.0, -30.0, 0.0),
            DVec3::new(30.0, -30.0, 0.0),
            DVec3::new(0.0, 40.0, 0.0),
        ] {
            outer.push_vertex(p);
        }
        outer.push_triangle(0, 1, 2);
        let mut inner = TriMesh::new();
        for p in [
            DVec3::new(-2.0, -2.0, 0.0),
            DVec3::new(2.0, -2.0, 0.0),
            DVec3::new(0.0, 2.0, 0.0),
        ] {
            inner.push_vertex(p);
        }
        inner.push_triangle(0, 1, 2);
        let r_cop = mesh_mesh_distance(&outer, &inner).unwrap();
        assert!(r_cop.intersecting && r_cop.distance == 0.0);
    }

    // Reference: independent unpruned O(N*M) brute-force oracle AND independent dense
    // barycentric surface point-cloud sampling oracle across rotated/translated cylinders.
    #[test]
    fn bvh_matches_brute_force_and_sampled_oracles_on_rotated_cylinders() {
        let c1 = cylinder(0.0, 30.0, 10.0, 32);
        let c2 = cylinder(0.0, 20.0, 6.0, 28);

        // Parallel radial gap between cylinder axis centers spaced by 25 mm along X:
        // exact cylindrical gap = 25 - 10 - 6 = 9.0 mm (n-gon facet vertices at angle 0 align).
        let tf1 =
            DMat4::from_rotation_x(0.35) * DMat4::from_translation(DVec3::new(1.0, -2.0, 0.5));
        let tf2 = DMat4::from_rotation_x(0.35)
            * DMat4::from_rotation_z(0.21)
            * DMat4::from_translation(DVec3::new(26.0, 3.0, 4.0));

        let mut c1_w = c1.clone();
        c1_w.transform(&tf1);
        let mut c2_w = c2.clone();
        c2_w.transform(&tf2);

        let bvh = mesh_distance_at(&c1, &tf1, &c2, &tf2).unwrap();
        let bf = brute_force_distance(&c1_w, &c2_w);
        assert!(
            (bvh.distance - bf).abs() < 1e-12,
            "BVH {} vs brute force {}",
            bvh.distance,
            bf
        );

        // Independent dense surface point-cloud upper bound check.
        let pts1 = barycentric_surface_samples(&c1_w, 6);
        let pts2 = barycentric_surface_samples(&c2_w, 6);
        let sampled = pts1
            .iter()
            .flat_map(|p| pts2.iter().map(move |q| p.distance(*q)))
            .fold(f64::INFINITY, f64::min);
        assert!(bvh.distance <= sampled + 1e-12);
        assert!(
            sampled - bvh.distance < 1.2,
            "sample bound diff: {sampled} vs {}",
            bvh.distance
        );
    }

    // Reference: `mesh_distance_at` (transform both meshes, then the brute-force-checked
    // BVH query above); the prepared query must give the same distance for rigid moves.
    #[test]
    fn prepared_distance_matches_transformed_meshes() {
        let a = cylinder(0.0, 30.0, 10.0, 24);
        let b = box_mesh(DVec3::new(-3.0, -4.0, -5.0), DVec3::new(6.0, 4.0, 5.0));
        let (pa, pb) = (PreparedMesh::new(&a), PreparedMesh::new(&b));
        for k in 0..40 {
            let t = f64::from(k);
            let tf_a =
                DMat4::from_rotation_z(0.3 * t) * DMat4::from_translation(DVec3::new(0.0, 0.0, -t));
            let tf_b = DMat4::from_translation(DVec3::new(9.0 + 0.5 * t, 2.0, 10.0 - t))
                * DMat4::from_rotation_y(0.1 * t);
            let want = mesh_distance_at(&a, &tf_a, &b, &tf_b).unwrap();
            let got = prepared_distance(&pa, &tf_a, &pb, &tf_b).unwrap();
            assert!(
                (want.distance - got.distance).abs() < 1e-9,
                "{k}: {want:?} {got:?}"
            );
            assert_eq!(want.intersecting, got.intersecting);
            if !got.intersecting {
                assert!(((got.point_a - got.point_b).length() - got.distance).abs() < 1e-9);
            }
        }
    }
}
