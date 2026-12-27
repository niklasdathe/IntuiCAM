//! Material-removal simulation in the lathe half-plane.
//!
//! A tool of convex outline `K` translated from `a` to `b` sweeps exactly the convex hull
//! of `K + a` and `K + b`. Removing every swept region from the stock gives the
//! in-process workpiece; intersecting them with the finished part reveals gouges.
//! This is an independent check of the toolpath generators, which never look at it.

use crate::grid::GridOps;
use geo::{
    Area, BoundingRect, ConvexHull, Intersects, MultiPoint, MultiPolygon, Point, Polygon, Rect,
};
use intuicam_geom::lathe::{point_segment_distance, Zr};
use serde::{Deserialize, Serialize};

use crate::config::{coord, polygon, union_all};
use crate::path::Toolpath;

/// Whether a counter-clockwise outline has a notch, such as a centre drill's between its
/// pilot and its shank. Rounding of a convex outline (below 1 µm) is none.
fn is_notched(outline: &[Zr]) -> bool {
    let n = outline.len();
    n > 3
        && (0..n).any(|i| {
            let (a, b, c) = (outline[i], outline[(i + 1) % n], outline[(i + 2) % n]);
            let across = (c - a).length();
            across > 0.0 && (b - a).cross(c - b) < -1e-3 * across
        })
}

/// The region swept by `outline` (about the reference point) along `from → to`.
#[must_use]
pub fn sweep(outline: &[Zr], from: Zr, to: Zr) -> Polygon<f64> {
    if is_notched(outline) {
        // the outline at both ends and what each of its edges passes over
        let at = |p: Zr| polygon(&outline.iter().map(|k| *k + p).collect::<Vec<_>>());
        let mut parts = vec![at(from), at(to)];
        for (i, a) in outline.iter().enumerate() {
            let b = outline[(i + 1) % outline.len()];
            parts.push(
                MultiPoint::from(
                    [*a + from, b + from, *a + to, b + to]
                        .map(|p| Point::from(coord(p)))
                        .to_vec(),
                )
                .convex_hull(),
            );
        }
        parts.retain(|p| p.unsigned_area() > 1e-12);
        return union_all(parts)
            .0
            .into_iter()
            .max_by(|a, b| a.unsigned_area().total_cmp(&b.unsigned_area()))
            .unwrap_or_else(|| at(from));
    }
    let pts: Vec<Point<f64>> = outline
        .iter()
        .flat_map(|k| [Point::from(coord(*k + from)), Point::from(coord(*k + to))])
        .collect();
    MultiPoint::from(pts).convex_hull()
}

/// Regions swept by the feed moves and by the rapid moves of a toolpath.
#[must_use]
pub fn swept(outline: &[Zr], path: &Toolpath) -> (MultiPolygon<f64>, MultiPolygon<f64>) {
    let rapids = straight_moves(path)
        .into_iter()
        .filter(|(_, _, cuts)| !cuts)
        .map(|(a, b, _)| sweep(outline, a, b))
        .collect();
    (swept_feeds(outline, path), union_run(rapids))
}

/// Region swept by the feed moves of a toolpath: what it cuts.
fn swept_feeds(outline: &[Zr], path: &Toolpath) -> MultiPolygon<f64> {
    union_run(
        straight_moves(path)
            .into_iter()
            .filter(|(_, _, cuts)| *cuts)
            .map(|(a, b, _)| sweep(outline, a, b))
            .collect(),
    )
}

/// How far (mm) a point may lie off the line between its neighbours and still be on it:
/// the rounding of a divided line, far below any size on a part.
const ON_LINE: f64 = 1e-9;

/// The moves of `path` as `(from, to, cuts)`, consecutive ones along one line joined.
///
/// A tool of convex outline sweeps the same region in one move as in a hundred along the
/// same line. United piece by piece their edges differ by the rounding of the points, and
/// the snapping of `i_overlay` splits them against each other until the memory is gone
/// (issue #497).
#[must_use]
pub fn straight_moves(path: &Toolpath) -> Vec<(Zr, Zr, bool)> {
    let mut out: Vec<(Zr, Zr, bool)> = Vec::new();
    // the points passed on the way of the last move, for the distance of each from it
    let mut via: Vec<Zr> = Vec::new();
    for (a, m) in path.segments() {
        let cuts = m.kind.cuts();
        if let Some(last) = out.last_mut().filter(|l| l.2 == cuts) {
            let (d, e) = (last.1 - last.0, m.to - a);
            let onward = d.dot(e) > 0.0;
            if onward
                && via
                    .iter()
                    .chain([&last.1])
                    .all(|p| point_segment_distance(*p, last.0, m.to) <= ON_LINE)
            {
                via.push(last.1);
                last.1 = m.to;
                continue;
            }
        }
        via.clear();
        out.push((a, m.to, cuts));
    }
    out
}

/// Consecutive sweeps united at a time by [`union_run`].
const RUN_CHUNK: usize = 16;

/// Union of the sweeps of consecutive moves: neighbours first, then their unions.
///
/// Several passes along one contour leave hundreds of almost parallel edges a few grid
/// steps apart. United in one pass, the snapping of `i_overlay` splits them again and
/// again (each split makes new near-crossings): 64 boring sweeps took 7 s where 32 took
/// 3 ms (issue #422). Neighbouring sweeps share their outline, so most edges are gone
/// before the passes meet.
fn union_run(sweeps: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    if sweeps.len() <= RUN_CHUNK {
        return union_all(sweeps);
    }
    union_all(
        sweeps
            .chunks(RUN_CHUNK)
            .flat_map(|c| union_all(c.to_vec()).0)
            .collect(),
    )
}

/// Outcome of simulating toolpaths against a workpiece.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Verification {
    /// Area (mm²) of the finished part removed by cutting moves: must be ~0.
    pub gouge_area: f64,
    /// Deepest (mm) any cutting move reaches into the finished part, measured from its
    /// boundary: tells a real gouge from a tool of the model's own size cutting a few µm
    /// past a model that is a few µm off (a drilled hole read from a mesh).
    #[serde(default)]
    pub gouge_depth: f64,
    /// Area (mm²) of material hit by rapid moves: must be 0.
    pub rapid_collision_area: f64,
    /// Deepest (mm) a rapid move runs into material: a few µm is a graze within the
    /// model's accuracy, more is a collision.
    #[serde(default)]
    pub rapid_collision_depth: f64,
    /// Area (mm²) of material left after all operations that is neither part nor
    /// material meant to stay (bar in the chuck, parting web).
    pub leftover_area: f64,
    /// Thickest (mm) the material left reaches out from what is meant to remain: tells
    /// material really left from a sliver a few nm thick along the whole outline, the
    /// rounding of the polygon arithmetic.
    #[serde(default)]
    pub leftover_depth: f64,
    /// Area (mm²) of material a tool holder runs through, feeding or rapid: must be 0.
    /// Material its own insert removes in the same move or before does not count: the
    /// holder stands behind the cutting edges.
    #[serde(default)]
    pub holder_collision_area: f64,
    /// Deepest (mm) a holder runs into material.
    #[serde(default)]
    pub holder_collision_depth: f64,
    /// Area (mm²) of the chuck (jaws and body) any tool or holder runs into: must be 0.
    #[serde(default)]
    pub fixture_collision_area: f64,
    /// Deepest (mm) a tool or holder runs into the chuck.
    #[serde(default)]
    pub fixture_collision_depth: f64,
}

/// One operation for [`verify_with`]: the tool's cutting outline and its holder's
/// convex parts (none: no holder modelled), both about the reference point, and the
/// path of the reference point.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    /// Cutting outline (convex).
    pub outline: Vec<Zr>,
    /// Holder, in convex parts.
    pub holder: Vec<Vec<Zr>>,
    /// For an inside tool half the height of its bar
    /// ([`intuicam_tooling::Tool::bar_half_height`]): `holder` is then the bar's plan view,
    /// which may reach past the axis to the far side of the bore ([`holder_sweeps`]).
    pub bar: Option<f64>,
    /// Path of the reference point.
    pub path: Toolpath,
    /// The tailstock centre holding the work during this cut, in parts: no tool or holder
    /// may touch it. Empty when the work is held in the chuck only.
    pub centre: Vec<Vec<Zr>>,
}

/// What a holder part passes over in one move, in the half-plane of the material.
#[derive(Debug, Clone, PartialEq)]
pub struct HolderSweep {
    /// The region swept.
    pub region: Polygon<f64>,
    /// The part about the reference point, mirrored where this is what it does beyond the
    /// axis.
    outline: Vec<Zr>,
    from: Zr,
    to: Zr,
    /// Height (mm) above the plan the region is taken at.
    lift: f64,
}

impl HolderSweep {
    fn hit(&self, inside: &MultiPolygon<f64>, bbox: Option<Rect<f64>>) -> (f64, f64) {
        if !overlap(self.region.bounding_rect(), bbox) {
            return (0.0, 0.0);
        }
        let h = MultiPolygon(vec![self.region.clone()]).intersection(inside);
        let a = h.unsigned_area();
        if a <= 0.0 {
            return (0.0, 0.0);
        }
        let moved = lifted_move_depth(&self.outline, self.from, self.to, self.lift, inside, &h);
        (a, depth_into(&h, inside).max(moved))
    }
}

/// Largest step (mm) along an edge of a bar's plan between the points that are carried to
/// the height of its top edge: over it the true curve leaves the straight line by less
/// than `step²/(8·height)`, 1 µm for a 5 mm half height.
const LIFT_STEP: f64 = 0.2;

/// What the convex `holder` parts of a tool pass over from `from` to `to`.
///
/// An inside tool (`bar` its half height) works on one side of a hole that is all round
/// it. Its bar is parallel to the spindle axis, so a point `(x, y)` of its section lies
/// `√(x² + y²)` from the axis: the plan (`y = 0`) meets the bore at `|x|`, beyond the axis
/// on the far side, and the top edge of a bar that is not round (`y = bar`) at
/// `√(x² + bar²)`. The section spans every radius between the two. Both are taken from the
/// region the plan sweeps, so nothing depends on where along the move the tool is.
#[must_use]
pub fn holder_sweeps(holder: &[Vec<Zr>], bar: Option<f64>, from: Zr, to: Zr) -> Vec<HolderSweep> {
    let of = |outline: &Vec<Zr>, from: Zr, to: Zr| HolderSweep {
        region: sweep(outline, from, to),
        outline: outline.clone(),
        from,
        to,
        lift: 0.0,
    };
    let Some(half_height) = bar else {
        return holder.iter().map(|k| of(k, from, to)).collect();
    };
    let mut out = Vec::new();
    for part in holder {
        let near = of(part, from, to);
        let far = of(&mirrored(part), across_axis(from), across_axis(to));
        for mut side in [near, far] {
            let ring: Vec<Zr> = above_axis(&side.region);
            if ring.len() < 3 {
                continue;
            }
            side.region = polygon(&ring);
            if half_height > 0.0 {
                let mut top = side.clone();
                top.lift = half_height;
                top.region = polygon(&lifted(&ring, half_height));
                out.push(top);
            }
            out.push(side);
        }
    }
    out
}

/// What the insert `outline` of an inside tool passes over beyond the axis. Nothing is cut
/// there: the work comes at its heel from behind, so it counts like the holder.
fn heel_sweep(outline: &[Zr], from: Zr, to: Zr) -> Option<HolderSweep> {
    let outline = mirrored(outline);
    let (from, to) = (across_axis(from), across_axis(to));
    let ring = above_axis(&sweep(&outline, from, to));
    (ring.len() >= 3).then(|| HolderSweep {
        region: polygon(&ring),
        outline,
        from,
        to,
        lift: 0.0,
    })
}

/// `p` on the other side of the axis.
fn across_axis(p: Zr) -> Zr {
    Zr::new(p.z, -p.r)
}

/// A counter-clockwise outline mirrored in the axis.
fn mirrored(outline: &[Zr]) -> Vec<Zr> {
    outline.iter().rev().map(|p| across_axis(*p)).collect()
}

/// The part of a convex region at `r ≥ 0`.
fn above_axis(region: &Polygon<f64>) -> Vec<Zr> {
    let ring: Vec<Zr> = region
        .exterior()
        .0
        .iter()
        .map(|c| Zr::new(c.x, c.y))
        .collect();
    let mut out = Vec::new();
    for w in ring.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a.r >= 0.0 {
            out.push(a);
        }
        if (a.r > 0.0 && b.r < 0.0) || (a.r < 0.0 && b.r > 0.0) {
            out.push(Zr::new(a.z + (b.z - a.z) * a.r / (a.r - b.r), 0.0));
        }
    }
    out
}

/// `ring` (at `r ≥ 0`) carried to the height `h` over the plan.
fn lifted(ring: &[Zr], h: f64) -> Vec<Zr> {
    let mut out = Vec::new();
    for (i, &a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        // only where r changes does a straight edge become a curve
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = ((b.r - a.r).abs() / LIFT_STEP).ceil().max(1.0) as usize;
        #[allow(clippy::cast_precision_loss)]
        out.extend((0..n).map(|k| {
            let q = a.lerp(b, k as f64 / n as f64);
            Zr::new(q.z, q.r.hypot(h))
        }));
    }
    out
}

fn overlap(a: Option<Rect<f64>>, b: Option<Rect<f64>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.min().x <= b.max().x
                && b.min().x <= a.max().x
                && a.min().y <= b.max().y
                && b.min().y <= a.max().y
        }
        _ => false,
    }
}

/// Area and depth of `region ∩ inside`, after a bounding-box test.
fn hit(region: &Polygon<f64>, inside: &MultiPolygon<f64>, bbox: Option<Rect<f64>>) -> (f64, f64) {
    if !overlap(region.bounding_rect(), bbox) {
        return (0.0, 0.0);
    }
    let h = MultiPolygon(vec![region.clone()]).intersection(inside);
    let a = h.unsigned_area();
    if a > 0.0 {
        (a, depth_into(&h, inside))
    } else {
        (0.0, 0.0)
    }
}

/// [`hit`] for `outline` moved from `from` to `to` (sweeping `region`), its depth the
/// larger of [`depth_into`] on the swept hit and [`move_depth`].
fn hit_moving(
    region: &Polygon<f64>,
    outline: &[Zr],
    from: Zr,
    to: Zr,
    inside: &MultiPolygon<f64>,
    bbox: Option<Rect<f64>>,
) -> (f64, f64) {
    if !overlap(region.bounding_rect(), bbox) {
        return (0.0, 0.0);
    }
    let h = MultiPolygon(vec![region.clone()]).intersection(inside);
    let a = h.unsigned_area();
    if a > 0.0 {
        let d = depth_into(&h, inside).max(move_depth(outline, from, to, inside, &h));
        (a, d)
    } else {
        (0.0, 0.0)
    }
}

/// How deep `region` (inside `part`) reaches: the largest distance of its corners from
/// the part's boundary. The region is a union of slivers cut by straight sweeps, whose
/// deepest points are corners.
pub fn depth_into(region: &MultiPolygon<f64>, part: &MultiPolygon<f64>) -> f64 {
    let rings: Vec<Vec<Zr>> = part
        .0
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .map(|r| r.0.iter().map(|c| Zr::new(c.x, c.y)).collect())
        .collect();
    let to_boundary = |q: Zr| {
        rings
            .iter()
            .flat_map(|r| r.windows(2).map(|w| point_segment_distance(q, w[0], w[1])))
            .fold(f64::INFINITY, f64::min)
    };
    region
        .0
        .iter()
        .flat_map(|p| p.exterior().0.iter())
        .map(|c| to_boundary(Zr::new(c.x, c.y)))
        .filter(|d| d.is_finite())
        .fold(0.0, f64::max)
}

/// How thick the material `left` standing on `keep` is: the largest distance of a point of its
/// outline from `keep`'s boundary. Its corners alone do not tell: on a rear chamfer they all
/// touch the part or the bar behind it, and the thickest place is between them (#610). Each
/// edge is measured every eighth of its length, so the result is short by at most a sixteenth
/// of the longest edge, never more than the thickness.
#[must_use]
pub fn leftover_depth(left: &MultiPolygon<f64>, keep: &MultiPolygon<f64>) -> f64 {
    const PARTS: i32 = 8;
    let mut dense = left.clone();
    for polygon in &mut dense.0 {
        polygon.exterior_mut(|ring| {
            let points = std::mem::take(&mut ring.0);
            ring.0 = points
                .windows(2)
                .flat_map(|w| {
                    (0..PARTS).map(move |k| {
                        let t = f64::from(k) / f64::from(PARTS);
                        geo::Coord {
                            x: w[0].x + t * (w[1].x - w[0].x),
                            y: w[0].y + t * (w[1].y - w[0].y),
                        }
                    })
                })
                .chain(points.last().copied())
                .collect();
        });
    }
    depth_into(&dense, keep)
}

/// Largest step (mm) between the tool positions [`move_depth`] measures along a move,
/// and between the points it takes on the tool's outline: the depth it reports is short
/// of the true one by at most this much.
const DEPTH_STEP: f64 = 0.05;

/// How deep `outline` (about the reference point), moved straight from `from` to `to`,
/// runs into `material`: the largest distance from the material's boundary of a point
/// of the outline standing inside the material, over every position along the move.
/// `hit` is the part of the swept region inside the material, which bounds the search.
///
/// [`depth_into`] measured on the swept region cannot tell this: a rapid along z that
/// runs 0.79 mm below a surface sweeps a band whose corners all lie on the material's
/// boundary, where the band enters and leaves it (#297). A point of the tool at one
/// position is never inside the material by more than its distance from the boundary,
/// and that distance changes by at most the step between positions, so sampling the
/// positions and the outline at [`DEPTH_STEP`] reports the depth to within that step,
/// never more than it is.
#[must_use]
pub fn move_depth(
    outline: &[Zr],
    from: Zr,
    to: Zr,
    material: &MultiPolygon<f64>,
    hit: &MultiPolygon<f64>,
) -> f64 {
    lifted_move_depth(outline, from, to, 0.0, material, hit)
}

/// [`move_depth`] for the edge of a bar `lift` above its plan `outline`: a point of the
/// plan at `r` stands `√(r² + lift²)` from the axis there. Points beyond the axis do not
/// count.
fn lifted_move_depth(
    outline: &[Zr],
    from: Zr,
    to: Zr,
    lift: f64,
    material: &MultiPolygon<f64>,
    hit: &MultiPolygon<f64>,
) -> f64 {
    let Some(hb) = hit.bounding_rect() else {
        return 0.0;
    };
    // the outline's boundary, densified
    let mut pts: Vec<Zr> = Vec::new();
    for (i, &p) in outline.iter().enumerate() {
        let q = outline[(i + 1) % outline.len()];
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (p.distance(q) / DEPTH_STEP).ceil().clamp(1.0, 2000.0) as usize;
        #[allow(clippy::cast_precision_loss)]
        pts.extend((0..n).map(|k| p + (q - p) * (k as f64 / n as f64)));
    }
    // boundary segments of the material near the hit: a point of the hit lies within
    // the hit's diagonal of the boundary unless the whole sweep is inside the material
    let diag = hb.width().hypot(hb.height());
    let (lo, hi) = (
        (hb.min().x - diag, hb.min().y - diag),
        (hb.max().x + diag, hb.max().y + diag),
    );
    let mut segs: Vec<(Zr, Zr)> = Vec::new();
    for poly in &material.0 {
        for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
            for w in ring.0.windows(2) {
                let (a, b) = (w[0], w[1]);
                if a.x.max(b.x) >= lo.0
                    && a.x.min(b.x) <= hi.0
                    && a.y.max(b.y) >= lo.1
                    && a.y.min(b.y) <= hi.1
                {
                    segs.push((Zr::new(a.x, a.y), Zr::new(b.x, b.y)));
                }
            }
        }
    }
    if segs.is_empty() {
        return 0.0;
    }
    let d = to - from;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (from.distance(to) / DEPTH_STEP).ceil().clamp(1.0, 4000.0) as usize;
    let mut deepest: f64 = 0.0;
    for i in 0..=n {
        #[allow(clippy::cast_precision_loss)]
        let at = from + d * (i as f64 / n as f64);
        for &k in &pts {
            let mut q = k + at;
            if lift > 0.0 {
                if q.r < 0.0 {
                    continue;
                }
                q.r = q.r.hypot(lift);
            }
            if q.z < hb.min().x || q.z > hb.max().x || q.r < hb.min().y || q.r > hb.max().y {
                continue;
            }
            let c = Point::new(q.z, q.r);
            if !hit.intersects(&c) {
                continue;
            }
            let b = segs
                .iter()
                .map(|&(a, b)| point_segment_distance(q, a, b))
                .fold(f64::INFINITY, f64::min);
            if b.is_finite() {
                deepest = deepest.max(b);
            }
        }
    }
    deepest
}

/// The rapid moves of `cuts` that graze material that is not `part`: they touch the
/// material standing at that moment, no deeper than `limit` (see [`move_depth`]), and
/// none of the part. Such a move can run at feed instead and cut what it touches, a
/// light cut. Each is `(cut, move)` indices, in order; the simulation of the moves
/// after one counts it as cutting.
#[must_use]
pub fn grazing_rapids(
    stock: &MultiPolygon<f64>,
    part: &MultiPolygon<f64>,
    cuts: &[Cut],
    limit: f64,
) -> Vec<(usize, usize)> {
    let mut wp = stock.clone();
    let mut out = Vec::new();
    let part_box = part.bounding_rect();
    for (ci, cut) in cuts.iter().enumerate() {
        let mut batch: Vec<Polygon<f64>> = Vec::new();
        for (mi, (a, m)) in cut.path.segments().enumerate() {
            let s = sweep(&cut.outline, a, m.to);
            if m.kind.cuts() {
                batch.push(s);
                continue;
            }
            if !batch.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut batch)));
            }
            if !overlap(s.bounding_rect(), wp.bounding_rect()) {
                continue;
            }
            let h = MultiPolygon(vec![s.clone()]).intersection(&wp);
            if h.unsigned_area() <= 0.0 {
                continue;
            }
            if move_depth(&cut.outline, a, m.to, &wp, &h) > limit || hit(&s, part, part_box).0 > 0.0
            {
                continue;
            }
            out.push((ci, mi));
            wp = wp.difference(&MultiPolygon(vec![s]));
        }
        if !batch.is_empty() {
            wp = wp.difference(&union_all(batch));
        }
    }
    out
}

/// The radial rapid plunges of the cuts `blade` marks (grooving and parting blades) that
/// run into material that is not `part`: material an earlier operation could not reach
/// stands above the groove's rim (#330). A blade plunging straight in cuts it, so such a
/// move can run at feed from just above that material instead. Each is `(cut, move,
/// r)`: the reference point's radius at which the move turns from rapid to feed, `gap`
/// above where the outline first meets the material standing at that moment (the
/// move's start where that is higher). The simulation of the moves after one counts it
/// as cutting.
#[must_use]
pub fn material_plunges(
    stock: &MultiPolygon<f64>,
    part: &MultiPolygon<f64>,
    cuts: &[Cut],
    blade: &[bool],
    gap: f64,
) -> Vec<(usize, usize, f64)> {
    let mut wp = stock.clone();
    let mut out = Vec::new();
    let part_box = part.bounding_rect();
    for (ci, cut) in cuts.iter().enumerate() {
        let selected = blade.get(ci).copied().unwrap_or(false);
        let low = cut
            .outline
            .iter()
            .map(|k| k.r)
            .fold(f64::INFINITY, f64::min);
        let mut batch: Vec<Polygon<f64>> = Vec::new();
        for (mi, (a, m)) in cut.path.segments().enumerate() {
            let s = sweep(&cut.outline, a, m.to);
            if m.kind.cuts() {
                batch.push(s);
                continue;
            }
            if !batch.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut batch)));
            }
            let radial = (a.z - m.to.z).abs() <= 1e-9 && m.to.r < a.r;
            if !selected || !radial || !overlap(s.bounding_rect(), wp.bounding_rect()) {
                continue;
            }
            let h = MultiPolygon(vec![s.clone()]).intersection(&wp);
            let Some(hb) = h.bounding_rect() else {
                continue;
            };
            if h.unsigned_area() <= 0.0 || hit(&s, part, part_box).0 > 0.0 {
                continue;
            }
            let entry = (hb.max().y - low + gap).clamp(m.to.r, a.r);
            out.push((ci, mi, entry));
            wp = wp.difference(&MultiPolygon(vec![s]));
        }
        if !batch.is_empty() {
            wp = wp.difference(&union_all(batch));
        }
    }
    out
}

/// The material left after `cuts` (outline, toolpath) have been applied to `stock`.
#[must_use]
pub fn remove(stock: &MultiPolygon<f64>, cuts: &[(Vec<Zr>, Toolpath)]) -> MultiPolygon<f64> {
    let mut wp = stock.clone();
    for (outline, path) in cuts {
        wp = wp.difference(&swept_feeds(outline, path));
    }
    wp
}

/// Runs the cuts in order on `stock`, checking each against `part`; `keep` is all
/// material meant to remain (the part, the bar in the chuck, ...).
///
/// Moves are simulated in order: each rapid is checked against the material standing
/// at that moment (consecutive feed moves are removed together just before it).
/// No holders and no chuck: see [`verify_with`].
#[must_use]
pub fn verify(
    stock: &MultiPolygon<f64>,
    part: &MultiPolygon<f64>,
    keep: &MultiPolygon<f64>,
    cuts: &[(Vec<Zr>, Toolpath)],
) -> (Verification, MultiPolygon<f64>) {
    let cuts: Vec<Cut> = cuts
        .iter()
        .map(|(outline, path)| Cut {
            outline: outline.clone(),
            holder: Vec::new(),
            bar: None,
            path: path.clone(),
            centre: Vec::new(),
        })
        .collect();
    verify_with(stock, part, keep, &MultiPolygon(vec![]), &cuts)
}

/// Area (mm²) by which a part may reach out of its stock before it is cut back to it: more
/// than the polygon arithmetic leaves along an outline both share.
const AIR_IN_PART: f64 = 1e-6;

/// [`verify`] with the tools' holders and the chuck (`fixture`): every holder part is
/// swept along the path like the cutting outline, a bar on both sides of the axis
/// ([`holder_sweeps`]), and checked against the material
/// standing at that moment, less what its own insert has removed up to that move; every
/// tool and holder sweep is checked against the fixture.
///
/// Only material can be gouged: where `part` reaches out of `stock` (a contour planned in
/// the air over a surface that stays as it is), the part is taken as what the stock has of
/// it (issue #496).
#[must_use]
pub fn verify_with(
    stock: &MultiPolygon<f64>,
    part: &MultiPolygon<f64>,
    keep: &MultiPolygon<f64>,
    fixture: &MultiPolygon<f64>,
    cuts: &[Cut],
) -> (Verification, MultiPolygon<f64>) {
    let _span = tracing::info_span!("simulate").entered();
    let mut wp = stock.clone();
    let in_stock;
    let part = if part.difference(stock).unsigned_area() > AIR_IN_PART {
        in_stock = part.intersection(stock);
        &in_stock
    } else {
        part
    };
    let mut gouge = 0.0;
    let mut depth: f64 = 0.0;
    let mut rapid_hit = 0.0;
    let mut rapid_depth: f64 = 0.0;
    let mut holder_hit = 0.0;
    let mut holder_depth: f64 = 0.0;
    let mut fixture_hit = 0.0;
    let mut fixture_depth: f64 = 0.0;
    let chuck = fixture;
    for cut in cuts {
        let held;
        let fixture = if cut.centre.is_empty() {
            chuck
        } else {
            let centre = cut.centre.iter().map(|p| polygon(p));
            held = MultiPolygon(chuck.0.iter().cloned().chain(centre).collect());
            &held
        };
        let fixture_box = fixture.bounding_rect();
        // cutting sweeps of the current run of feed moves; holder sweeps with the
        // number of cutting sweeps up to and including their move
        let mut batch: Vec<Polygon<f64>> = Vec::new();
        let mut holders: Vec<(usize, Polygon<f64>)> = Vec::new();
        let flush = |wp: &mut MultiPolygon<f64>,
                     batch: &mut Vec<Polygon<f64>>,
                     holders: &mut Vec<(usize, Polygon<f64>)>,
                     gouge: &mut f64,
                     depth: &mut f64,
                     holder_hit: &mut f64,
                     holder_depth: &mut f64| {
            let wp_box = wp.bounding_rect();
            for (n, h) in holders.drain(..) {
                if !overlap(h.bounding_rect(), wp_box) {
                    continue;
                }
                let mut met = MultiPolygon(vec![h]).intersection(wp);
                if met.unsigned_area() <= 0.0 {
                    continue;
                }
                // what the insert has cut by then is no longer there: measure the hit
                // and its depth against the material that stands at that moment
                let met_box = met.bounding_rect();
                let near: Vec<Polygon<f64>> = batch[..n]
                    .iter()
                    .filter(|s| overlap(s.bounding_rect(), met_box))
                    .cloned()
                    .collect();
                let standing = if near.is_empty() {
                    wp.clone()
                } else {
                    let cut = union_all(near);
                    met = met.difference(&cut);
                    wp.difference(&cut)
                };
                let a = met.unsigned_area();
                if a > 0.0 {
                    *holder_hit += a;
                    *holder_depth = holder_depth.max(depth_into(&met, &standing));
                }
            }
            if !batch.is_empty() {
                let cut = union_all(std::mem::take(batch));
                let hit = cut.intersection(part);
                let a = hit.unsigned_area();
                if a > 0.0 {
                    *gouge += a;
                    *depth = depth.max(depth_into(&hit, part));
                }
                *wp = wp.difference(&cut);
            }
        };
        for (a, to, cuts) in straight_moves(&cut.path) {
            let s = sweep(&cut.outline, a, to);
            let mut hs = holder_sweeps(&cut.holder, cut.bar, a, to);
            if cut.bar.is_some() {
                hs.extend(heel_sweep(&cut.outline, a, to));
            }
            for p in std::iter::once(&s).chain(hs.iter().map(|h| &h.region)) {
                let (ar, d) = hit(p, fixture, fixture_box);
                fixture_hit += ar;
                fixture_depth = fixture_depth.max(d);
            }
            if cuts {
                batch.push(s);
                let n = batch.len();
                holders.extend(hs.into_iter().map(|h| (n, h.region)));
            } else {
                flush(
                    &mut wp,
                    &mut batch,
                    &mut holders,
                    &mut gouge,
                    &mut depth,
                    &mut holder_hit,
                    &mut holder_depth,
                );
                let wp_box = wp.bounding_rect();
                let (ar, d) = hit_moving(&s, &cut.outline, a, to, &wp, wp_box);
                rapid_hit += ar;
                rapid_depth = rapid_depth.max(d);
                for h in &hs {
                    let (ar, d) = h.hit(&wp, wp_box);
                    holder_hit += ar;
                    holder_depth = holder_depth.max(d);
                }
            }
        }
        flush(
            &mut wp,
            &mut batch,
            &mut holders,
            &mut gouge,
            &mut depth,
            &mut holder_hit,
            &mut holder_depth,
        );
    }
    let left = wp.difference(keep);
    let leftover = left.unsigned_area();
    let leftover_depth = if leftover > 0.0 {
        leftover_depth(&left, keep)
    } else {
        0.0
    };
    (
        Verification {
            gouge_area: gouge,
            gouge_depth: depth,
            rapid_collision_area: rapid_hit,
            rapid_collision_depth: rapid_depth,
            leftover_area: leftover,
            leftover_depth,
            holder_collision_area: holder_hit,
            holder_collision_depth: holder_depth,
            fixture_collision_area: fixture_hit,
            fixture_collision_depth: fixture_depth,
        },
        wp,
    )
}
