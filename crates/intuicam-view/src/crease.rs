//! What a bare triangle mesh (an STL, a turned section) most likely stands for: facets that
//! meet at a small angle approximate one curved surface, those that meet at a larger one meet
//! at an edge. No standard says where the limit lies. A B-rep needs none of this: it brings its
//! own normals and edges.

use std::collections::HashMap;

use intuicam_geom::DVec3;

/// Cosine of the angle from which two facets meet at an edge: 30°, twice the step of a circle
/// of 24 sides.
const SMOOTH: f64 = 0.866;
/// Corners closer than this are one, mm.
const WELD: f64 = 1e-5;

/// The normals at the corners of each triangle, and the edges as straight pieces.
pub(crate) fn corners_and_edges(
    tris: &[[DVec3; 3]],
    normals: &[DVec3],
) -> (Vec<[DVec3; 3]>, Vec<[DVec3; 2]>) {
    let mut vertices: HashMap<[i64; 3], u32> = HashMap::with_capacity(tris.len() / 2);
    let indices: Vec<[u32; 3]> = tris
        .iter()
        .map(|t| {
            t.map(|p| {
                let next = vertices.len() as u32;
                let key = (p / WELD).round().to_array().map(|v| v as i64);
                *vertices.entry(key).or_insert(next)
            })
        })
        .collect();

    // the triangles around each vertex: those of vertex v are around[first[v]..first[v + 1]]
    let mut first = vec![0_usize; vertices.len() + 1];
    for v in indices.iter().flatten() {
        first[*v as usize + 1] += 1;
    }
    for v in 1..first.len() {
        first[v] += first[v - 1];
    }
    let mut free = first.clone();
    let mut around = vec![(0_usize, 0.0); tris.len() * 3];
    for (i, (t, p)) in indices.iter().zip(tris).enumerate() {
        for (k, v) in t.iter().enumerate() {
            let (a, b) = (p[(k + 1) % 3] - p[k], p[(k + 2) % 3] - p[k]);
            // weighed by the angle there, so that it does not matter how a face is cut up
            let angle = a.cross(b).length().atan2(a.dot(b));
            around[free[*v as usize]] = (i, angle);
            free[*v as usize] += 1;
        }
    }
    let corners = indices.iter().zip(normals).map(|(t, own)| {
        t.map(|v| {
            around[first[v as usize]..first[v as usize + 1]]
                .iter()
                .filter(|(i, _)| normals[*i].dot(*own) > SMOOTH)
                .map(|(i, angle)| normals[*i] * *angle)
                .sum::<DVec3>()
                .try_normalize()
                .unwrap_or(*own)
        })
    });

    let mut edges = Vec::new();
    let mut open: HashMap<[u32; 2], usize> = HashMap::with_capacity(tris.len());
    for (i, t) in indices.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            // a triangle without area bounds nothing
            if a == b || normals[i] == DVec3::ZERO {
                continue;
            }
            let Some(other) = open.remove(&[a.min(b), a.max(b)]) else {
                open.insert([a.min(b), a.max(b)], i);
                continue;
            };
            if normals[i].dot(normals[other]) <= SMOOTH {
                edges.push([tris[i][k], tris[i][(k + 1) % 3]]);
            }
        }
    }
    (corners.collect(), edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: closed form. A cylinder of radius r and height h has the normal (x, y, 0) / r
    // on its side, (0, 0, ±1) on its ends, and two edges, circles of length 2πr each; with n
    // sides 2nr·sin(π/n).
    #[test]
    fn a_faceted_cylinder_gets_the_cylinders_normals_and_its_two_edges() {
        let (r, h, n) = (10.0, 30.0, 24);
        let at = |i: usize, z: f64| {
            let (s, c) = (std::f64::consts::TAU * (i % n) as f64 / n as f64).sin_cos();
            DVec3::new(r * c, r * s, z)
        };
        let mut tris = Vec::new();
        for i in 0..n {
            let (a, b, c, d) = (at(i, 0.0), at(i + 1, 0.0), at(i + 1, h), at(i, h));
            tris.extend([[a, b, c], [a, c, d]]);
            tris.extend([[DVec3::ZERO, b, a], [DVec3::Z * h, d, c]]);
        }
        let normals: Vec<DVec3> = tris
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).normalize())
            .collect();
        let (corners, edges) = corners_and_edges(&tris, &normals);
        for ((t, own), found) in tris.iter().zip(&normals).zip(&corners) {
            for (p, n) in t.iter().zip(found) {
                let side = DVec3::new(p.x, p.y, 0.0) / r;
                let want = if own.z.abs() > 0.5 { *own } else { side };
                assert!(n.distance(want) < 1e-9, "{p}: {n}, not {want}");
            }
        }
        let length: f64 = edges.iter().map(|[a, b]| a.distance(*b)).sum();
        let want = 2.0 * 2.0 * n as f64 * r * (std::f64::consts::PI / n as f64).sin();
        assert!((length - want).abs() < 1e-9, "{length}, not {want}");
    }
}
