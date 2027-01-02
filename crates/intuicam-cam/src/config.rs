//! Configuration space of a tool in the lathe half-plane.
//!
//! A tool whose outline `K` is placed at reference point `p` collides with material `M`
//! exactly when `p ∈ M ⊕ (−K)`, the Minkowski sum of the material with the mirrored
//! outline (Lozano-Pérez, "Spatial planning: a configuration space approach", IEEE
//! Trans. Computers C-32, 1983). With a convex `K` the sum is the union of `M` with one
//! convex hull per material edge. Every toolpath is planned in this space, so no move
//! can gouge the part as long as it stays outside the obstacle — whatever the tool's
//! shape, including undercuts a tool cannot reach.

use geo::{BoundingRect, ConvexHull, Coord, LineString, MultiPoint, MultiPolygon, Point, Polygon};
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

/// Translates every vertex of `poly` (exterior and interiors) by `delta`.
fn translate_poly(poly: &Polygon<f64>, delta: Coord<f64>) -> Polygon<f64> {
    let shift_ring = |ring: &LineString<f64>| -> LineString<f64> {
        LineString::from(ring.0.iter().map(|c| *c + delta).collect::<Vec<_>>())
    };
    Polygon::new(
        shift_ring(poly.exterior()),
        poly.interiors().iter().map(shift_ring).collect(),
    )
}

/// Minkowski sum `material ⊕ (−outline)` for a convex outline.
#[must_use]
pub fn minkowski(material: &MultiPolygon<f64>, outline: &[Zr]) -> MultiPolygon<f64> {
    union_all(minkowski_pieces(material, outline))
}

/// The convex pieces whose union is [`minkowski`]: the material shifted by the
/// outline's first vertex and one hull per material edge.
fn minkowski_pieces(material: &MultiPolygon<f64>, outline: &[Zr]) -> Vec<Polygon<f64>> {
    if outline.is_empty() {
        return vec![];
    }
    let neg: Vec<Coord<f64>> = outline.iter().map(|p| Coord { x: -p.z, y: -p.r }).collect();
    let shift = neg[0];
    let mut pieces: Vec<Polygon<f64>> = material
        .0
        .iter()
        .map(|p| translate_poly(p, shift))
        .collect();
    pieces.extend(edge_hulls(material, &neg));
    pieces
}

/// The convex hull of each edge of `material` swept by the convex outline `neg`.
fn edge_hulls(material: &MultiPolygon<f64>, neg: &[Coord<f64>]) -> Vec<Polygon<f64>> {
    let mut hulls = Vec::new();
    for poly in &material.0 {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            for w in ring.0.windows(2) {
                let mut pts: Vec<Point<f64>> = Vec::with_capacity(neg.len() * 2);
                for k in neg {
                    pts.push(Point::from(w[0] + *k));
                    pts.push(Point::from(w[1] + *k));
                }
                hulls.push(MultiPoint::from(pts).convex_hull());
            }
        }
    }
    hulls
}

/// The steepest descent towards −z (degrees below `−z`) along which a holder's parts
/// trailing behind the nose (towards +z) stay clear of the surface the nose follows:
/// for each vertex `p` of the parts behind the nose and outside the nose circle, the
/// line through `p` tangent to the nose circle on its underside falls at
/// `atan2(p.r, p.z) + asin(rε/|p|)` (on the minor cutting edge's tangent line this is
/// exactly κr'); the smallest over the vertices, at least 0. 90 when no part trails.
#[must_use]
pub fn trailing_clearance_deg(parts: &[&Vec<Zr>], nose_radius: f64) -> f64 {
    let rn = nose_radius.max(0.0);
    parts
        .iter()
        .flat_map(|p| p.iter())
        .filter(|p| p.z > 1e-9 && p.z.hypot(p.r) > rn + 1e-9)
        .map(|p| (p.r.atan2(p.z) + (rn / p.z.hypot(p.r)).asin()).to_degrees())
        .fold(90.0, f64::min)
        .max(0.0)
}

/// `material` with its shadow for a holder of trailing clearance `theta_deg`: below the
/// lines falling at that angle towards −z from every point of it. Material there stands
/// behind (+z of) a tool turning towards −z, under its holder: no pass reaches it
/// without the holder meeting the part or that same material, so it is an obstacle to
/// the holder as much as the part is.
#[must_use]
pub fn shadow(material: &MultiPolygon<f64>, theta_deg: f64) -> MultiPolygon<f64> {
    if theta_deg >= 89.9 {
        return material.clone();
    }
    // long enough to leave the part, along −z and down past the axis, but no longer:
    // the Boolean operations work on a grid scaled to the extent, so a needlessly long
    // shadow costs precision
    let Some(bb) = material.bounding_rect() else {
        return material.clone();
    };
    let reach = 2.0 * (bb.width() + bb.height()) + 10.0;
    let t = theta_deg.to_radians();
    let away = Coord {
        x: -t.cos() * reach,
        y: -t.sin() * reach,
    };
    let down = Coord { x: 0.0, y: -reach };
    let mut pieces: Vec<Polygon<f64>> = material.0.clone();
    for poly in &material.0 {
        for w in poly.exterior().0.windows(2) {
            let mut pts = Vec::with_capacity(6);
            for c in [w[0], w[1]] {
                pts.extend([Point::from(c), Point::from(c + away), Point::from(c + down)]);
            }
            pieces.push(MultiPoint::from(pts).convex_hull());
        }
    }
    union_all(pieces)
}

/// Largest step (mm) along an edge of [`at_height`]'s section: between two points the true
/// curve leaves the straight line by less than `step²/(8·height)`.
const HEIGHT_STEP: f64 = 0.2;

/// The section of the turned `material` (both sides of the axis) in the plane `height`
/// above it: what stands at the radius `r` there stands at `√(r² − height²)` in the plane,
/// and what is nearer to the axis than `height` does not reach it.
#[must_use]
pub fn at_height(material: &MultiPolygon<f64>, height: f64) -> MultiPolygon<f64> {
    let ring = |ring: &LineString<f64>| -> LineString<f64> {
        let mut out: Vec<Coord<f64>> = Vec::new();
        for w in ring.0.windows(2) {
            let (a, b) = (w[0], w[1]);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = ((b.y - a.y).abs() / HEIGHT_STEP).ceil().max(1.0) as usize;
            #[allow(clippy::cast_precision_loss)]
            out.extend((0..n).map(|k| {
                let c = a + (b - a) * (k as f64 / n as f64);
                let y = (c.y * c.y - height * height).max(0.0).sqrt();
                Coord {
                    x: c.x,
                    y: y.copysign(c.y),
                }
            }));
        }
        LineString::from(out)
    };
    MultiPolygon(
        material
            .0
            .iter()
            .map(|p| Polygon::new(ring(p.exterior()), p.interiors().iter().map(ring).collect()))
            .collect(),
    )
}

/// Union of many polygons on the fixed grid of [`crate::grid`]: the obstacle near the part
/// then depends on pieces far from it, and on the order the pieces come in, by no more
/// than the grid's step (issue #322).
#[must_use]
pub fn union_all(parts: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    crate::grid::union_all(parts)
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

    /// Builds the configuration space of a tool with a holder, turning towards −z: the
    /// reference points where the insert's `outline` stays off `material` and none of
    /// the holder's convex `parts` meets it or its shadow (see [`shadow`]) — the union of
    /// their Minkowski obstacles (each part convex, so each obstacle is exact; see
    /// [`minkowski`]).
    #[must_use]
    pub fn with_holder(
        material: &MultiPolygon<f64>,
        outline: &[Zr],
        parts: &[Vec<Zr>],
        nose_radius: f64,
    ) -> Self {
        // all pieces in one union, so that the obstacle near the part does not depend on
        // the order of pieces far from it (#322)
        let mut pieces = minkowski_pieces(material, outline);
        let parts: Vec<&Vec<Zr>> = parts.iter().filter(|p| p.len() >= 3).collect();
        if !parts.is_empty() {
            let behind = shadow(material, trailing_clearance_deg(&parts, nose_radius));
            for part in parts {
                pieces.extend(minkowski_pieces(&behind, part));
            }
        }
        Self::from_obstacle(union_all(pieces))
    }

    /// Builds the configuration space of an axial tool (such as a twist drill) whose
    /// convex holder `parts` must clear `material` directly, without a turning
    /// trailing-edge shadow.
    #[must_use]
    pub fn with_axial_holder(
        material: &MultiPolygon<f64>,
        outline: &[Zr],
        parts: &[Vec<Zr>],
    ) -> Self {
        Self::with_holder_obstacle(material, material, outline, parts)
    }

    /// Like [`Self::with_axial_holder`], when the holder must also clear a separate
    /// obstacle `holder_material` (e.g. un-turned bar stock standing at the front face
    /// while the drill itself enters the bore).
    #[must_use]
    pub fn with_holder_obstacle(
        cutting_material: &MultiPolygon<f64>,
        holder_material: &MultiPolygon<f64>,
        outline: &[Zr],
        parts: &[Vec<Zr>],
    ) -> Self {
        let mut pieces = minkowski_pieces(cutting_material, outline);
        for part in parts.iter().filter(|p| p.len() >= 3) {
            pieces.extend(minkowski_pieces(holder_material, part));
        }
        Self::from_obstacle(union_all(pieces))
    }

    /// Builds the configuration space of an inside tool, planned mirrored in `material`
    /// that holds both sides of the bore: where its cutting `outline` and the plan `parts`
    /// of its bar stay off it. A bar that is not round (`half_height` > 0) also meets the
    /// bore with its top edges, where the bore is narrower ([`at_height`]).
    #[must_use]
    pub fn with_bar(
        material: &MultiPolygon<f64>,
        outline: &[Zr],
        parts: &[Vec<Zr>],
        half_height: Option<f64>,
    ) -> Self {
        let mut pieces = minkowski_pieces(material, outline);
        let above = half_height
            .filter(|h| *h > 0.0)
            .map(|h| at_height(material, h));
        for part in parts.iter().filter(|p| p.len() >= 3) {
            for m in std::iter::once(material).chain(&above) {
                pieces.extend(minkowski_pieces(m, part));
            }
        }
        Self::from_obstacle(union_all(pieces))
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

    /// The same obstacle with `z` and `r` swapped (a reflection in the line `z = r`).
    ///
    /// A generator that steps along one axis runs unchanged in the transposed space to
    /// step along the other: longitudinal passes there are transverse passes here
    /// ([`crate::ops::rough_face`]). Free space, intervals and segment tests are
    /// preserved by the reflection, since it is an isometry.
    #[must_use]
    pub fn transposed(&self) -> Self {
        use geo::MapCoords;
        Self::from_obstacle(self.obstacle.map_coords(|c| Coord { x: c.y, y: c.x }))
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

/// Where the tool's reference point may move in a straight line.
pub trait FreeSpace {
    /// `true` when the straight move `a → b` stays outside the obstacle.
    fn segment_is_free(&self, a: Zr, b: Zr) -> bool;
}

impl FreeSpace for ConfigSpace {
    fn segment_is_free(&self, a: Zr, b: Zr) -> bool {
        Self::segment_is_free(self, a, b)
    }
}

/// How deep (mm) a line runs inside a convex piece before it counts as in it: touching
/// does not, as in [`ConfigSpace::segment_is_free`].
const TOUCH: f64 = 1e-9;

/// A forbidden region as the pieces it is the union of, never merged. Merging thousands
/// of pieces costs far more than testing a few lines against each of them, so this is for
/// regions that change with every pass (#472). It has no boundary to follow; that takes a
/// [`ConfigSpace`].
#[derive(Debug, Clone)]
pub struct PieceSpace<'a> {
    base: &'a ConfigSpace,
    solids: Vec<ConfigSpace>,
    hulls: Vec<Vec<Zr>>,
}

impl<'a> PieceSpace<'a> {
    /// `base` and the Minkowski obstacles `material ⊕ (−part)` of the convex `parts`.
    #[must_use]
    pub fn new(base: &'a ConfigSpace, material: &MultiPolygon<f64>, parts: &[Vec<Zr>]) -> Self {
        let (mut solids, mut hulls) = (Vec::new(), Vec::new());
        for part in parts.iter().filter(|p| p.len() >= 3) {
            let neg: Vec<Coord<f64>> = part.iter().map(|p| Coord { x: -p.z, y: -p.r }).collect();
            // The material shifted by any point of the outline fills what its edges'
            // hulls leave. A middle point keeps its boundary inside the hulls, so that no
            // line can run between the two.
            #[allow(clippy::cast_precision_loss)]
            let middle =
                neg.iter().fold(Coord { x: 0.0, y: 0.0 }, |s, c| s + *c) / neg.len() as f64;
            let shifted = material.0.iter().map(|p| translate_poly(p, middle));
            solids.push(ConfigSpace::from_obstacle(MultiPolygon(shifted.collect())));
            hulls.extend(edge_hulls(material, &neg).iter().map(|h| {
                let mut ring: Vec<Zr> = h.exterior().0.iter().map(|c| zr(*c)).collect();
                ring.pop();
                ring
            }));
        }
        Self {
            base,
            solids,
            hulls,
        }
    }

    /// As [`ConfigSpace::free_intervals_at_r`].
    #[must_use]
    pub fn free_intervals_at_r(&self, r: f64, z_lo: f64, z_hi: f64) -> Vec<(f64, f64)> {
        let (a, b) = (Zr::new(z_lo, r), Zr::new(z_hi, r));
        let mut inside: Vec<(f64, f64)> = std::iter::once(self.base)
            .chain(&self.solids)
            .flat_map(|s| {
                let zs = s.crossings_at_r(r);
                zs.chunks(2)
                    .filter(|c| c.len() == 2)
                    .map(|c| (c[0], c[1]))
                    .collect::<Vec<_>>()
            })
            .chain(self.hulls.iter().filter_map(|h| {
                let (t0, t1) = clip_convex(h, a, b)?;
                Some((a.lerp(b, t0).z, a.lerp(b, t1).z))
            }))
            .collect();
        inside.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (lo, hi) in inside {
            match merged.last_mut() {
                // pieces that touch leave a gap of TOUCH over the sine of their angle
                Some(last) if lo <= last.1 + 100.0 * TOUCH => last.1 = last.1.max(hi),
                _ => merged.push((lo, hi)),
            }
        }
        let crossings: Vec<f64> = merged.iter().flat_map(|&(lo, hi)| [lo, hi]).collect();
        free_intervals(&crossings, z_lo, z_hi)
    }
}

impl FreeSpace for PieceSpace<'_> {
    fn segment_is_free(&self, a: Zr, b: Zr) -> bool {
        self.base.segment_is_free(a, b)
            && self.solids.iter().all(|s| s.segment_is_free(a, b))
            && !self.hulls.iter().any(|h| clip_convex(h, a, b).is_some())
    }
}

/// The part `(t0, t1)` of the segment `a → b` more than [`TOUCH`] inside a convex,
/// counter-clockwise ring (Cyrus–Beck clipping).
fn clip_convex(ring: &[Zr], a: Zr, b: Zr) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        let len = p.distance(q);
        if len < 1e-12 {
            continue;
        }
        let depth = |x: Zr| (q - p).cross(x - p) / len - TOUCH;
        let (da, db) = (depth(a), depth(b));
        if da <= 0.0 && db <= 0.0 {
            return None;
        }
        if da < 0.0 {
            t0 = t0.max(da / (da - db));
        } else if db < 0.0 {
            t1 = t1.min(da / (da - db));
        }
        if t0 >= t1 {
            return None;
        }
    }
    (ring.len() >= 3).then_some((t0, t1))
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
    use crate::grid::GridOps;
    use geo::{Area, Contains};

    // Reference: closed form — a point on the minor cutting edge's tangent line (the line
    // tangent to the nose circle that falls at κr' towards −z) gives exactly κr'
    // (ISO 3002-1 tool minor cutting edge angle); a point straight above the nose centre
    // gives 90° + asin(rε/h) and so does not limit.
    #[test]
    fn trailing_clearance_of_the_minor_edge_line() {
        let (rn, kr2) = (0.4_f64, 32f64.to_radians());
        // the tangent point at the nose circle's underside, then 5 mm up the line
        let t = Zr::new(rn * kr2.sin(), -rn * kr2.cos());
        let on_line = Zr::new(t.z + 5.0 * kr2.cos(), t.r + 5.0 * kr2.sin());
        let above = Zr::new(0.0, 3.0);
        let part = vec![on_line, above, Zr::new(-1.0, 3.0)];
        let theta = trailing_clearance_deg(&[&part], rn);
        assert!((theta - 32.0).abs() < 1e-9, "{theta}");
        assert!((trailing_clearance_deg(&[&vec![above]], rn) - 90.0).abs() < 1e-12);
    }

    // Reference: closed form — the shadow of the rectangle [0, 4] × [0, 2] at θ is
    // bounded above, for z < 0, by the line through its corner (0, 2) falling at θ.
    #[test]
    fn shadow_falls_from_the_corner() {
        let m = MultiPolygon(vec![rect(0.0, 4.0, 0.0, 2.0)]);
        let theta = 10f64;
        let s = shadow(&m, theta);
        let line = |z: f64| 2.0 + z * theta.to_radians().tan();
        for z in [-1.0, -5.0, -20.0] {
            assert!(s.contains(&Point::new(z, line(z) - 1e-3)), "{z}");
            assert!(!s.contains(&Point::new(z, line(z) + 1e-3)), "{z}");
        }
        // over the rectangle and in front of it nothing is added
        assert!(!s.contains(&Point::new(2.0, 2.001)));
        assert!(!s.contains(&Point::new(4.001, 1.0)));
        assert!((shadow(&m, 90.0).unsigned_area() - 8.0).abs() < 1e-12);
    }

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

    // Reference: closed form — [0, 4] × [0, 2] ⊕ (-[10, 12] × [5, 8]) = [-12, -6] × [-8, -3], area 30.
    #[test]
    fn minkowski_of_offset_rectangle() {
        let m = MultiPolygon(vec![rect(0.0, 4.0, 0.0, 2.0)]);
        let k = [
            Zr::new(10.0, 5.0),
            Zr::new(12.0, 5.0),
            Zr::new(12.0, 8.0),
            Zr::new(10.0, 8.0),
        ];
        let s = minkowski(&m, &k);
        assert!(
            (s.unsigned_area() - 30.0).abs() < 1e-9,
            "{}",
            s.unsigned_area()
        );
        let cs = ConfigSpace::from_obstacle(s);
        assert!(cs.contains(Zr::new(-9.0, -5.0)));
        assert!(!cs.contains(Zr::new(2.0, 1.0)));
    }

    // Reference: the merged obstacle ([`minkowski`], tested against closed forms above) is
    // the same set of points, so both must answer alike. The material has a notch the
    // holder fits into and a hole it does not.
    #[test]
    fn unmerged_pieces_answer_like_the_merged_obstacle() {
        let mut m = MultiPolygon(vec![rect(-30.0, 0.0, 0.0, 10.0)]);
        m = m.difference(&rect(-20.0, -12.0, 6.0, 20.0));
        m = m.difference(&rect(-9.0, -7.0, 3.0, 5.0));
        let wedge = vec![Zr::new(0.0, 0.0), Zr::new(4.0, 1.0), Zr::new(1.0, 7.0)];
        let block = vec![
            Zr::new(1.0, 5.0),
            Zr::new(6.0, 5.0),
            Zr::new(6.0, 30.0),
            Zr::new(1.0, 30.0),
        ];
        let base = MultiPolygon(vec![rect(-40.0, -32.0, 0.0, 12.0)]);
        let merged = ConfigSpace::from_obstacle(
            base.union(&minkowski(&m, &wedge))
                .union(&minkowski(&m, &block)),
        );
        let base = ConfigSpace::from_obstacle(base);
        let pieces = PieceSpace::new(&base, &m, &[wedge, block]);
        let (mut free, mut blocked) = (0, 0);
        for i in 0..60 {
            let r = 0.05 + 0.27 * f64::from(i);
            let (a, b) = (
                merged.free_intervals_at_r(r, -45.0, 8.0),
                pieces.free_intervals_at_r(r, -45.0, 8.0),
            );
            assert_eq!(a.len(), b.len(), "r {r}: {a:?} {b:?}");
            for (x, y) in a.iter().zip(&b) {
                assert!((x.0 - y.0).abs() < 1e-7 && (x.1 - y.1).abs() < 1e-7);
            }
            for j in 0..60 {
                let p = Zr::new(-44.0 + 0.83 * f64::from(j), r);
                for q in [
                    Zr::new(p.z, 18.0),
                    Zr::new(p.z + 2.3, r),
                    Zr::new(-3.0, 16.5),
                ] {
                    let want = merged.segment_is_free(p, q);
                    assert_eq!(pieces.segment_is_free(p, q), want, "{p:?} {q:?}");
                    if want {
                        free += 1;
                    } else {
                        blocked += 1;
                    }
                }
            }
        }
        assert!(free > 1000 && blocked > 1000, "{free} {blocked}");
        // the wedge's tip slides along the material's top, r 10, but not below it
        let (a, b) = (Zr::new(-10.0, 10.0), Zr::new(-2.0, 10.0));
        assert!(pieces.segment_is_free(a, b));
        assert!(!pieces.segment_is_free(a - Zr::new(0.0, 1e-3), b));
    }
}
