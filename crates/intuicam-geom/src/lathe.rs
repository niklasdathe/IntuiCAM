//! The lathe half-plane.
//!
//! Turning is rotationally symmetric, so almost all CAM computation happens in a 2D
//! half-plane: `z` along the spindle axis (positive towards the tailstock, `0` at the
//! work zero) and `r >= 0` the radius. G-code later writes `X = 2 r` (diameter mode).

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Sub};

/// A point of the lathe half-plane: axial position `z` and radius `r` (mm).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Zr {
    /// Axial coordinate.
    pub z: f64,
    /// Radial coordinate.
    pub r: f64,
}

impl Zr {
    /// Creates a point.
    #[must_use]
    pub const fn new(z: f64, r: f64) -> Self {
        Self { z, r }
    }

    /// Euclidean length as a vector.
    #[must_use]
    pub fn length(self) -> f64 {
        self.z.hypot(self.r)
    }

    /// Distance to `o`.
    #[must_use]
    pub fn distance(self, o: Self) -> f64 {
        (self - o).length()
    }

    /// 2D cross product (`z1 r2 - r1 z2`).
    #[must_use]
    pub fn cross(self, o: Self) -> f64 {
        self.z * o.r - self.r * o.z
    }

    /// Dot product.
    #[must_use]
    pub fn dot(self, o: Self) -> f64 {
        self.z * o.z + self.r * o.r
    }

    /// Linear interpolation.
    #[must_use]
    pub fn lerp(self, o: Self, t: f64) -> Self {
        self + (o - self) * t
    }

    /// Unit vector (or zero).
    #[must_use]
    pub fn normalized(self) -> Self {
        let l = self.length();
        if l > 0.0 {
            self * (1.0 / l)
        } else {
            Self::default()
        }
    }

    /// Diameter (`2 r`), as written to lathe G-code.
    #[must_use]
    pub fn diameter(self) -> f64 {
        2.0 * self.r
    }
}

impl Add for Zr {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.z + o.z, self.r + o.r)
    }
}
impl Sub for Zr {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.z - o.z, self.r - o.r)
    }
}
impl Mul<f64> for Zr {
    type Output = Self;
    fn mul(self, s: f64) -> Self {
        Self::new(self.z * s, self.r * s)
    }
}

/// An open polyline in the lathe half-plane.
pub type ZrPolyline = Vec<Zr>;

/// Total length of a polyline.
#[must_use]
pub fn polyline_length(p: &[Zr]) -> f64 {
    p.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Distance from `p` to the segment `a`–`b`.
#[must_use]
pub fn point_segment_distance(p: Zr, a: Zr, b: Zr) -> f64 {
    let ab = b - a;
    let l2 = ab.dot(ab);
    if l2 <= 0.0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Douglas–Peucker simplification keeping every point that deviates more than `tol`.
#[must_use]
pub fn simplify(points: &[Zr], tol: f64) -> ZrPolyline {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((s, e)) = stack.pop() {
        let mut best = (0.0, 0usize);
        for i in s + 1..e {
            let d = point_segment_distance(points[i], points[s], points[e]);
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((s, best.1));
            stack.push((best.1, e));
        }
    }
    let mut out: Vec<Zr> = points
        .iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect();
    // Douglas–Peucker keeps the point it splits at, even when several lie equally far
    // from the chord and the one picked (by rounding) lies on a straight run between two
    // others: drop kept points that lie within `tol` of the line through their neighbours.
    let mut i = 1;
    while i + 1 < out.len() {
        if point_segment_distance(out[i], out[i - 1], out[i + 1]) <= tol {
            out.remove(i);
            i = i.saturating_sub(1).max(1);
        } else {
            i += 1;
        }
    }
    out
}

/// Signed area of a closed polygon (positive when counter-clockwise in (z, r)).
#[must_use]
pub fn polygon_area(poly: &[Zr]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| poly[i].cross(poly[(i + 1) % n]))
        .sum::<f64>()
        * 0.5
}

/// Volume of the solid obtained by revolving a closed (z, r) polygon a full turn
/// about the axis (Pappus: `2 pi * centroid_r * area`, evaluated exactly per edge).
#[must_use]
pub fn revolved_volume(poly: &[Zr]) -> f64 {
    // V = pi * | sum over edges of (r_i^2 + r_i r_j + r_j^2)(z_j - z_i) / 3 |
    let n = poly.len();
    let mut s = 0.0;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        s += (a.r * a.r + a.r * b.r + b.r * b.r) * (b.z - a.z);
    }
    (std::f64::consts::PI * s / 3.0).abs()
}

/// Evaluates `r(z)` of a polyline whose `z` is monotonic (either direction) by linear
/// interpolation; `None` outside its range.
#[must_use]
pub fn interpolate_r(poly: &[Zr], z: f64) -> Option<f64> {
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (lo, hi) = if a.z <= b.z { (a.z, b.z) } else { (b.z, a.z) };
        if z >= lo - 1e-12 && z <= hi + 1e-12 {
            if (b.z - a.z).abs() < 1e-12 {
                return Some(a.r.max(b.r));
            }
            let t = (z - a.z) / (b.z - a.z);
            return Some(a.r + (b.r - a.r) * t);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cylinder_volume() {
        // rectangle z 0..10, r 0..5 -> cylinder r5 h10
        let p = [
            Zr::new(0.0, 0.0),
            Zr::new(10.0, 0.0),
            Zr::new(10.0, 5.0),
            Zr::new(0.0, 5.0),
        ];
        let v = revolved_volume(&p);
        assert!((v - std::f64::consts::PI * 25.0 * 10.0).abs() < 1e-9);
    }

    #[test]
    fn simplify_collinear() {
        let p: Vec<Zr> = (0..10).map(|i| Zr::new(f64::from(i), 1.0)).collect();
        assert_eq!(simplify(&p, 1e-6).len(), 2);
    }

    // Reference: construction — a rectangle's outline (axis, front face, cylinder, back
    // face) is four corners; a point on the cylinder that lies, by rounding, a hair further
    // from the chord than the corners must not survive.
    #[test]
    fn simplify_keeps_only_corners() {
        let p = [
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 6.750_000_000_000_002),
            Zr::new(-16.992, 6.750_000_000_000_004),
            Zr::new(-36.0, 6.750_000_000_000_002),
            Zr::new(-36.0, 0.0),
        ];
        let s = simplify(&p, 1e-5);
        assert_eq!(s.len(), 4, "{s:?}");
        assert!(s.iter().all(|q| q.z == 0.0 || q.z == -36.0));
    }
}
