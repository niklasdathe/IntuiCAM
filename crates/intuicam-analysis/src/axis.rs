//! Detecting the axis of rotational symmetry.
//!
//! Every normal of a surface of revolution lies in a plane through the axis (planar end
//! faces are parallel to it). So for a candidate axis the tangential component of each
//! triangle normal measures how well that triangle fits; and the normal lines of the
//! non-planar triangles all pass through the axis, which pins down its position by
//! linear least squares.

use crate::math::symmetric_eigen;
use crate::AnalysisError;
use intuicam_geom::{DMat3, DVec2, DVec3, TriMesh};
use serde::{Deserialize, Serialize};

/// A fitted spindle axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxisFit {
    /// A point on the axis (world coordinates).
    pub origin: DVec3,
    /// Unit direction (world coordinates); its sign is fixed later by the setup.
    pub direction: DVec3,
    /// Area fraction of the surface consistent with rotation about this axis (0..1).
    pub symmetry: f64,
    /// Area fraction of the faces *not* perpendicular to the axis that are consistent
    /// with it: the evidence used to choose between candidate axes (planar faces
    /// perpendicular to any axis fit it trivially).
    pub evidence: f64,
}

/// Normals whose tangential component (sine) stays below this count as symmetric.
const TANGENTIAL_TOL: f64 = 0.02;
/// The same at a facet's corners: a facet of a surface of revolution spans an angle
/// Δθ about the axis, and its normal leans by up to Δθ/2 from the radial plane at its
/// corners. 0.5 (30°) admits tessellations of six or more facets around; the corners
/// of a box's faces lean far more about any axis, so a box with few facets, whose
/// centroids happen to fit an axis (a cube's diagonal), is not taken for a turned part.
const CORNER_TANGENTIAL_TOL: f64 = 0.5;
/// Minimum symmetric area fraction for a part to count as turnable.
pub const MIN_SYMMETRY: f64 = 0.6;

struct Facet {
    centroid: DVec3,
    corners: [DVec3; 3],
    normal: DVec3,
    area: f64,
}

fn facets(mesh: &TriMesh) -> Vec<Facet> {
    mesh.triangle_points()
        .filter_map(|[a, b, c]| {
            let n = (b - a).cross(c - a);
            let l = n.length();
            (l > 1e-14 && l.is_finite()).then(|| Facet {
                centroid: (a + b + c) / 3.0,
                corners: [a, b, c],
                normal: n / l,
                area: l * 0.5,
            })
        })
        .collect()
}

/// Detects the axis of rotational symmetry of a mesh.
///
/// # Errors
///
/// [`AnalysisError::Empty`] for a mesh without area, [`AnalysisError::NoAxis`] when no
/// candidate reaches [`MIN_SYMMETRY`].
pub fn detect_axis(mesh: &TriMesh) -> Result<AxisFit, AnalysisError> {
    let f = facets(mesh);
    let total: f64 = f.iter().map(|x| x.area).sum();
    if total <= 0.0 {
        return Err(AnalysisError::Empty);
    }
    // Candidate directions: principal axes of the surface's second moment and of the
    // normal distribution, plus the world axes (CAD parts are usually modelled aligned).
    let centroid = f.iter().map(|x| x.centroid * x.area).sum::<DVec3>() / total;
    let mut moment = DMat3::ZERO;
    let mut normals = DMat3::ZERO;
    for x in &f {
        let d = x.centroid - centroid;
        moment += outer(d, d) * x.area;
        normals += outer(x.normal, x.normal) * x.area;
    }
    let mut candidates: Vec<DVec3> = Vec::new();
    for (_, v) in symmetric_eigen(moment)
        .into_iter()
        .chain(symmetric_eigen(normals))
    {
        candidates.push(v);
    }
    candidates.extend([DVec3::X, DVec3::Y, DVec3::Z]);
    let mut best: Option<AxisFit> = None;
    for d in candidates {
        if d.length_squared() < 0.5 {
            continue;
        }
        let fit = fit_with(&f, total, d.normalize(), centroid);
        if best.is_none_or(|b| fit.evidence > b.evidence + 1e-9) {
            best = Some(fit);
        }
    }
    let best = best.ok_or(AnalysisError::Empty)?;
    if best.evidence < MIN_SYMMETRY {
        return Err(AnalysisError::NoAxis(best.evidence * 100.0));
    }
    Ok(snap(refine(&f, total, best, centroid)))
}

/// Refines direction and position together so that the normal lines of the agreeing
/// facets meet the axis: on a surface of revolution every normal line lies in a plane
/// through the axis (a meridian plane), so `(p − c)·(n × d) = 0` for each surface point
/// `p` with normal `n` (end faces, whose normals are parallel to the axis, hold the
/// direction). Gauss–Newton on that residual, linearised in two tilts of `d` and two
/// shifts of `c`; the principal axes the candidates come from are only as good as the
/// mesh is even, and lose 1e-5 rad on squat parts whose moments nearly tie.
fn refine(f: &[Facet], total: f64, start: AxisFit, centroid: DVec3) -> AxisFit {
    let mut fit = start;
    for _ in 0..4 {
        let (d, c) = (fit.direction, fit.origin);
        let (u, v) = basis(d);
        let mut a = [[0.0f64; 4]; 4];
        let mut b = [0.0f64; 4];
        for x in f {
            if tangential(x, d, c) > TANGENTIAL_TOL {
                continue;
            }
            let rel = x.centroid - c;
            let n = x.normal;
            let r0 = rel.dot(n.cross(d));
            // ∂r/∂(α, β, γ, δ) for d + αu + βv, c + γu + δv
            let j = [
                rel.dot(n.cross(u)),
                rel.dot(n.cross(v)),
                -u.dot(n.cross(d)),
                -v.dot(n.cross(d)),
            ];
            for i in 0..4 {
                for k in 0..4 {
                    a[i][k] += x.area * j[i] * j[k];
                }
                b[i] -= x.area * j[i] * r0;
            }
        }
        let Some(step) = solve4(a, b) else {
            break;
        };
        if step.iter().any(|s| !s.is_finite()) {
            break;
        }
        let d_new = (d + u * step[0] + v * step[1]).normalize();
        let c_new = c + u * step[2] + v * step[3];
        let next = fit_with_center(f, total, d_new, c_new, centroid);
        // keep a step only when as many facets agree with it
        if next.evidence + 1e-9 < fit.evidence {
            break;
        }
        let small = step[0].abs() + step[1].abs() < 1e-12;
        fit = next;
        if small {
            break;
        }
    }
    fit
}

/// Solves the 4 × 4 system `a x = b` (Gaussian elimination with partial pivoting).
fn solve4(mut a: [[f64; 4]; 4], mut b: [f64; 4]) -> Option<[f64; 4]> {
    for col in 0..4 {
        let piv = (col..4).max_by(|&i, &k| a[i][col].abs().total_cmp(&a[k][col].abs()))?;
        if a[piv][col].abs() < 1e-300 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for row in col + 1..4 {
            let m = a[row][col] / a[col][col];
            let pivot_row = a[col];
            for (x, p) in a[row].iter_mut().zip(pivot_row).skip(col) {
                *x -= m * p;
            }
            b[row] -= m * b[col];
        }
    }
    let mut x = [0.0; 4];
    for row in (0..4).rev() {
        let s: f64 = (row + 1..4).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - s) / a[row][row];
    }
    Some(x)
}

/// Fits the axis position for a given direction (used when the user forces one).
#[must_use]
pub fn fit_axis_with_direction(mesh: &TriMesh, direction: DVec3) -> AxisFit {
    let f = facets(mesh);
    let total: f64 = f.iter().map(|x| x.area).sum::<f64>().max(1e-300);
    let centroid = f.iter().map(|x| x.centroid * x.area).sum::<DVec3>() / total;
    snap(fit_with(
        &f,
        total,
        direction.normalize_or(DVec3::Z),
        centroid,
    ))
}

fn outer(a: DVec3, b: DVec3) -> DMat3 {
    DMat3::from_cols(a * b.x, a * b.y, a * b.z)
}

/// Least-squares axis position for direction `d`, refined twice with the triangles that
/// agree, and its symmetry score.
fn fit_with(f: &[Facet], total: f64, d: DVec3, centroid: DVec3) -> AxisFit {
    let (u, v) = basis(d);
    let mut center = centroid - d * centroid.dot(d);
    let mut use_all = true;
    for _ in 0..3 {
        // Normal lines in the plane perpendicular to d must pass through the axis point.
        let mut a = [[0.0; 2]; 2];
        let mut b = [0.0; 2];
        let mut any = false;
        for x in f {
            let n2 = DVec2::new(x.normal.dot(u), x.normal.dot(v));
            let len = n2.length();
            if len < 0.2 {
                continue; // nearly parallel to the axis: says nothing about its position
            }
            if !use_all && tangential(x, d, center) > TANGENTIAL_TOL {
                continue;
            }
            let n2 = n2 / len;
            let p = DVec2::new(x.centroid.dot(u), x.centroid.dot(v));
            // projector onto the line's normal space: I - n nᵀ
            let w = x.area * len;
            let m = [
                [1.0 - n2.x * n2.x, -n2.x * n2.y],
                [-n2.x * n2.y, 1.0 - n2.y * n2.y],
            ];
            for i in 0..2 {
                for j in 0..2 {
                    a[i][j] += w * m[i][j];
                }
                b[i] += w * (m[i][0] * p.x + m[i][1] * p.y);
            }
            any = true;
        }
        let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
        if !any || det.abs() < 1e-18 {
            break;
        }
        let cx = (b[0] * a[1][1] - b[1] * a[0][1]) / det;
        let cy = (a[0][0] * b[1] - a[1][0] * b[0]) / det;
        let along = centroid.dot(d);
        center = u * cx + v * cy + d * along;
        use_all = false;
    }
    score(f, total, d, center)
}

/// [`score`] at a given axis point, moved along `d` to the level of `centroid`.
fn fit_with_center(f: &[Facet], total: f64, d: DVec3, c: DVec3, centroid: DVec3) -> AxisFit {
    let center = c - d * (c - centroid).dot(d);
    score(f, total, d, center)
}

/// The symmetry score of the axis through `center` along `d`.
fn score(f: &[Facet], total: f64, d: DVec3, center: DVec3) -> AxisFit {
    let mut symmetric = 0.0;
    let mut side = 0.0;
    let mut side_symmetric = 0.0;
    for x in f {
        let ok = tangential(x, d, center) <= TANGENTIAL_TOL
            && x.corners
                .iter()
                .all(|&p| tangential_at(x.normal, p, d, center) <= CORNER_TANGENTIAL_TOL);
        let axial = x.normal.dot(d).abs() > 0.999;
        if ok {
            symmetric += x.area;
        }
        if !axial {
            side += x.area;
            if ok {
                side_symmetric += x.area;
            }
        }
    }
    // With almost no side surface there is no evidence for this axis.
    let evidence = if side > 0.01 * total {
        side_symmetric / side
    } else {
        0.0
    };
    AxisFit {
        origin: center,
        direction: d,
        symmetry: symmetric / total,
        evidence,
    }
}

/// Sine of the angle between a facet normal and the plane through the axis and the
/// facet: zero for surfaces of revolution.
fn tangential(x: &Facet, d: DVec3, center: DVec3) -> f64 {
    tangential_at(x.normal, x.centroid, d, center)
}

/// [`tangential`] for a facet of normal `normal` at its point `p`.
fn tangential_at(normal: DVec3, p: DVec3, d: DVec3, center: DVec3) -> f64 {
    let rel = p - center;
    let radial = rel - d * rel.dot(d);
    let r = radial.length();
    if r < 1e-9 {
        return 0.0;
    }
    let t = d.cross(radial / r);
    normal.dot(t).abs()
}

fn basis(d: DVec3) -> (DVec3, DVec3) {
    let u = d.any_orthonormal_vector();
    (u, d.cross(u))
}

/// Snaps nearly world-aligned directions and tiny coordinates to exact values.
fn snap(mut a: AxisFit) -> AxisFit {
    for w in [DVec3::X, DVec3::Y, DVec3::Z] {
        if a.direction.dot(w).abs() > 1.0 - 1e-9 {
            a.direction = w * a.direction.dot(w).signum();
        }
    }
    let scale = a.origin.length().max(1.0);
    a.origin =
        DVec3::from_array(
            a.origin
                .to_array()
                .map(|c| if c.abs() < 1e-9 * scale { 0.0 } else { c }),
        );
    // keep the origin at the foot of the perpendicular from the world origin
    a.origin -= a.direction * a.origin.dot(a.direction);
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::mesh::revolve;
    use intuicam_geom::{DQuat, Frame, Zr};

    fn shaft() -> Vec<Zr> {
        vec![
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 10.0),
            Zr::new(-20.0, 10.0),
            Zr::new(-22.0, 14.0),
            Zr::new(-40.0, 14.0),
            Zr::new(-40.0, 0.0),
        ]
    }

    #[test]
    fn finds_tilted_axis() {
        let q = DQuat::from_euler(glam::EulerRot::XYZ, 0.3, -0.7, 1.1);
        let dir = q * DVec3::Z;
        let origin = DVec3::new(5.0, -3.0, 12.0);
        let frame = Frame::from_z(origin, dir, q * DVec3::X);
        // revolve() orients a clockwise polygon inward; reverse for an outward mesh
        let mut p = shaft();
        p.reverse();
        let mesh = revolve(&p, 96, &frame);
        let fit = detect_axis(&mesh).unwrap();
        assert!(
            fit.direction.dot(dir).abs() > 1.0 - 1e-9,
            "{:?}",
            fit.direction
        );
        let rel = fit.origin - origin;
        let off_axis = (rel - dir * rel.dot(dir)).length();
        assert!(off_axis < 1e-6, "axis offset {off_axis}");
        assert!(fit.symmetry > 0.999);
    }

    #[test]
    fn rejects_a_box() {
        let mut m = TriMesh::new();
        // a long box: no axis of revolution
        let c = [
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(30.0, 0.0, 0.0),
            DVec3::new(30.0, 10.0, 0.0),
            DVec3::new(0.0, 10.0, 0.0),
            DVec3::new(0.0, 0.0, 5.0),
            DVec3::new(30.0, 0.0, 5.0),
            DVec3::new(30.0, 10.0, 5.0),
            DVec3::new(0.0, 10.0, 5.0),
        ];
        for p in c {
            m.push_vertex(p);
        }
        for t in [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ] {
            m.push_triangle(t[0], t[1], t[2]);
        }
        assert!(matches!(detect_axis(&m), Err(AnalysisError::NoAxis(_))));
    }

    // Reference: a cube has 3-, 4- and 2-fold axes of rotational symmetry (the
    // octahedral group) but no axis of continuous symmetry; its body diagonal is the
    // 3-fold one, about which every face centroid lies in a radial plane, so a test of
    // face centroids alone takes it for a turned part.
    #[test]
    fn rejects_a_cube_on_its_body_diagonal() {
        let mut m = TriMesh::new();
        for i in 0..8u32 {
            m.push_vertex(DVec3::new(
                f64::from(i & 1) * 40.0,
                f64::from((i >> 1) & 1) * 40.0,
                f64::from((i >> 2) & 1) * 40.0,
            ));
        }
        // two triangles per face, outward
        for [a, b, c, d] in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            m.push_triangle(a, b, c);
            m.push_triangle(a, c, d);
        }
        assert!(matches!(detect_axis(&m), Err(AnalysisError::NoAxis(_))));
    }
}
