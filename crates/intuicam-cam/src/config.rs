//! Configuration space of a tool in the lathe half-plane.
//!
//! A tool whose outline `K` is placed at reference point `p` collides with material `M`
//! exactly when `p ∈ M ⊕ (−K)`, the Minkowski sum of the material with the mirrored
//! outline (Lozano-Pérez, "Spatial planning: a configuration space approach", IEEE
//! Trans. Computers C-32, 1983). With a convex `K` the sum is the union of `M` with one
//! convex hull per material edge. Every toolpath is planned in this space, so no move
//! can gouge the part as long as it stays outside the obstacle — whatever the tool's
//! shape, including undercuts a tool cannot reach.

use geo::{BooleanOps, ConvexHull, Coord, LineString, MultiPoint, MultiPolygon, Point, Polygon};
use intuicam_geom::lathe::Zr;

/// Converts a (z, r) point to a geo coordinate (`x = z`, `y = r`).
#[must_use]
pub fn coord(p: Zr) -> Coord<f64> {
    Coord { x: p.z, y: p.r }
}

/// Converts a geo coordinate back to (z, r).
#[must_use]
pub fn zr(c: Coord<f64>) -> Zr {
    Zr::new(c.x, c.y)
}

/// A closed (z, r) polygon as a geo polygon.
#[must_use]
pub fn polygon(points: &[Zr]) -> Polygon<f64> {
    Polygon::new(
        LineString::from(points.iter().map(|p| coord(*p)).collect::<Vec<_>>()),
        vec![],
    )
}

/// Axis-aligned rectangle `z ∈ [z0, z1]`, `r ∈ [r0, r1]`.
#[must_use]
pub fn rect(z0: f64, z1: f64, r0: f64, r1: f64) -> Polygon<f64> {
    polygon(&[
        Zr::new(z0, r0),
        Zr::new(z1, r0),
        Zr::new(z1, r1),
        Zr::new(z0, r1),
    ])
}

/// Minkowski sum `material ⊕ (−outline)` for a convex outline.
#[must_use]
pub fn minkowski(material: &MultiPolygon<f64>, outline: &[Zr]) -> MultiPolygon<f64> {
    let neg: Vec<Coord<f64>> = outline.iter().map(|p| Coord { x: -p.z, y: -p.r }).collect();
    let mut pieces: Vec<Polygon<f64>> = material.0.clone();
    for poly in &material.0 {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            for w in ring.0.windows(2) {
                let mut pts: Vec<Point<f64>> = Vec::with_capacity(neg.len() * 2);
                for k in &neg {
                    pts.push(Point::from(w[0] + *k));
                    pts.push(Point::from(w[1] + *k));
                }
                pieces.push(MultiPoint::from(pts).convex_hull());
            }
        }
    }
    union_all(pieces)
}

/// Union of many polygons, merged pairwise for speed.
#[must_use]
pub fn union_all(mut parts: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    let mut layer: Vec<MultiPolygon<f64>> =
        parts.drain(..).map(|p| MultiPolygon(vec![p])).collect();
    if layer.is_empty() {
        return MultiPolygon(vec![]);
    }
    while layer.len() > 1 {
        let mut next = Vec::with_capacity(layer.len() / 2 + 1);
        let mut it = layer.into_iter();
        while let Some(a) = it.next() {
            match it.next() {
                Some(b) => next.push(a.union(&b)),
                None => next.push(a),
            }
        }
        layer = next;
    }
    layer.pop().unwrap_or(MultiPolygon(vec![]))
}

/// The forbidden region for a tool's reference point.
#[derive(Debug, Clone)]
pub struct ConfigSpace {
    /// The obstacle `M ⊕ (−K)`.
    pub obstacle: MultiPolygon<f64>,
    edges: Vec<(Zr, Zr)>,
}

impl ConfigSpace {
    /// Builds the configuration space of `outline` among `material`.
    #[must_use]
    pub fn new(material: &MultiPolygon<f64>, outline: &[Zr]) -> Self {
        Self::from_obstacle(minkowski(material, outline))
    }

    /// Wraps a ready obstacle.
    #[must_use]
    pub fn from_obstacle(obstacle: MultiPolygon<f64>) -> Self {
        let mut edges = Vec::new();
        for poly in &obstacle.0 {
            for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
                for w in ring.0.windows(2) {
                    edges.push((zr(w[0]), zr(w[1])));
                }
            }
        }
        Self { obstacle, edges }
    }

    /// z values where the horizontal line at `r` crosses the obstacle boundary, sorted.
    fn crossings_at_r(&self, r: f64) -> Vec<f64> {
        let mut zs: Vec<f64> = self
            .edges
            .iter()
            .filter(|(a, b)| (a.r <= r) != (b.r <= r))
            .map(|(a, b)| a.z + (b.z - a.z) * (r - a.r) / (b.r - a.r))
            .collect();
        zs.sort_by(f64::total_cmp);
        zs
    }

    /// z values where the vertical line at `z` crosses the obstacle boundary, sorted.
    fn crossings_at_z(&self, z: f64) -> Vec<f64> {
        let mut rs: Vec<f64> = self
            .edges
            .iter()
            .filter(|(a, b)| (a.z <= z) != (b.z <= z))
            .map(|(a, b)| a.r + (b.r - a.r) * (z - a.z) / (b.z - a.z))
            .collect();
        rs.sort_by(f64::total_cmp);
        rs
    }

    /// `true` when `p` is inside the obstacle (even–odd rule over all rings).
    #[must_use]
    pub fn contains(&self, p: Zr) -> bool {
        self.crossings_at_r(p.r)
            .iter()
            .filter(|z| **z > p.z)
            .count()
            % 2
            == 1
    }

    /// Free z-intervals of the horizontal line at `r` within `[z_lo, z_hi]`, from the
    /// largest z (the front) to the smallest.
    #[must_use]
    pub fn free_intervals_at_r(&self, r: f64, z_lo: f64, z_hi: f64) -> Vec<(f64, f64)> {
        free_intervals(&self.crossings_at_r(r), z_lo, z_hi)
    }

    /// Free r-intervals of the vertical line at `z` within `[r_lo, r_hi]`, from the
    /// largest r down.
    #[must_use]
    pub fn free_intervals_at_z(&self, z: f64, r_lo: f64, r_hi: f64) -> Vec<(f64, f64)> {
        free_intervals(&self.crossings_at_z(z), r_lo, r_hi)
    }

    /// `true` when the straight move `a → b` stays outside the obstacle.
    #[must_use]
    pub fn segment_is_free(&self, a: Zr, b: Zr) -> bool {
        if self.contains(a) || self.contains(b) || self.contains(a.lerp(b, 0.5)) {
            return false;
        }
        !self.edges.iter().any(|(p, q)| segments_cross(a, b, *p, *q))
    }

    /// The boundary rings of the obstacle, each counter-clockwise for exteriors.
    #[must_use]
    pub fn rings(&self) -> Vec<Vec<Zr>> {
        let mut out = Vec::new();
        for poly in &self.obstacle.0 {
            let mut ext: Vec<Zr> = poly.exterior().0.iter().map(|c| zr(*c)).collect();
            ext.pop();
            if intuicam_geom::lathe::polygon_area(&ext) < 0.0 {
                ext.reverse();
            }
            out.push(ext);
        }
        out
    }
}

/// Complement of the even–odd inside intervals given by sorted crossings, clipped to
/// `[lo, hi]` and listed from `hi` down.
fn free_intervals(crossings: &[f64], lo: f64, hi: f64) -> Vec<(f64, f64)> {
    let mut inside: Vec<(f64, f64)> = crossings
        .chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| (c[0], c[1]))
        .collect();
    inside.retain(|(a, b)| *b > lo && *a < hi);
    let mut free = Vec::new();
    let mut top = hi;
    for (a, b) in inside.iter().rev() {
        if *b < top {
            free.push((b.max(lo), top));
        }
        top = top.min(*a);
        if top <= lo {
            break;
        }
    }
    if top > lo {
        free.push((lo, top));
    }
    free.retain(|(a, b)| b - a > 1e-9);
    free
}

/// Proper crossing of segments `a–b` and `p–q` (touching does not count).
fn segments_cross(a: Zr, b: Zr, p: Zr, q: Zr) -> bool {
    let d1 = (b - a).cross(p - a);
    let d2 = (b - a).cross(q - a);
    let d3 = (q - p).cross(a - p);
    let d4 = (q - p).cross(b - p);
    let eps = 1e-12;
    ((d1 > eps && d2 < -eps) || (d1 < -eps && d2 > eps))
        && ((d3 > eps && d4 < -eps) || (d3 < -eps && d4 > eps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::Area;

    // Reference: the Minkowski sum of two convex polygons has area
    // A(P) + A(K) + 2·V(P, K) (mixed area); for two axis-aligned rectangles a×b and c×d it
    // is the rectangle (a+c)×(b+d).
    #[test]
    fn minkowski_of_rectangles() {
        let m = MultiPolygon(vec![rect(0.0, 4.0, 0.0, 2.0)]);
        let k = [
            Zr::new(0.0, 0.0),
            Zr::new(1.0, 0.0),
            Zr::new(1.0, 3.0),
            Zr::new(0.0, 3.0),
        ];
        let s = minkowski(&m, &k);
        assert!(
            (s.unsigned_area() - 5.0 * 5.0).abs() < 1e-9,
            "{}",
            s.unsigned_area()
        );
        let cs = ConfigSpace::from_obstacle(s);
        assert!(cs.contains(Zr::new(-0.5, -2.5)));
        assert!(!cs.contains(Zr::new(4.5, 1.0)));
        assert_eq!(
            cs.free_intervals_at_r(1.0, -10.0, 10.0),
            vec![(4.0, 10.0), (-10.0, -1.0)]
        );
    }

    // Reference: Steiner's formula — a convex set dilated by a disc of radius ρ has area
    // A + P·ρ + π·ρ² (P the perimeter). With a circumscribed disc polygon the result
    // exceeds it by at most P·ARC_TOLERANCE plus the polygon's own excess.
    #[test]
    fn dilation_by_a_nose_matches_steiner() {
        let m = MultiPolygon(vec![rect(-30.0, 0.0, 0.0, 10.0)]);
        let rho = 0.8;
        // circumscribed 720-gon about a disc of radius ρ
        let full: Vec<Zr> = (0..720)
            .map(|k| {
                let a = f64::from(k) * 0.5_f64.to_radians();
                let rr = rho / (0.25_f64.to_radians()).cos();
                Zr::new(rr * a.cos(), rr * a.sin())
            })
            .collect();
        let s = minkowski(&m, &full);
        let steiner = 300.0 + 80.0 * rho + std::f64::consts::PI * rho * rho;
        let a = s.unsigned_area();
        assert!(
            a >= steiner - 1e-6 && a - steiner < 80.0 * 1e-4,
            "{a} vs {steiner}"
        );
    }
}
