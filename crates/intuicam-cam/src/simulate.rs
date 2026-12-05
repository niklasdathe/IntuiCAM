//! Material-removal simulation in the lathe half-plane.
//!
//! A tool of convex outline `K` translated from `a` to `b` sweeps exactly the convex hull
//! of `K + a` and `K + b`. Removing every swept region from the stock gives the
//! in-process workpiece; intersecting them with the finished part reveals gouges.
//! This is an independent check of the toolpath generators, which never look at it.

use geo::{Area, BooleanOps, ConvexHull, MultiPoint, MultiPolygon, Point, Polygon};
use intuicam_geom::lathe::{point_segment_distance, Zr};
use serde::{Deserialize, Serialize};

use crate::config::{coord, union_all};
use crate::path::Toolpath;

/// The region swept by `outline` (about the reference point) along `from → to`.
#[must_use]
pub fn sweep(outline: &[Zr], from: Zr, to: Zr) -> Polygon<f64> {
    let pts: Vec<Point<f64>> = outline
        .iter()
        .flat_map(|k| [Point::from(coord(*k + from)), Point::from(coord(*k + to))])
        .collect();
    MultiPoint::from(pts).convex_hull()
}

/// Regions swept by the feed moves and by the rapid moves of a toolpath.
#[must_use]
pub fn swept(outline: &[Zr], path: &Toolpath) -> (MultiPolygon<f64>, MultiPolygon<f64>) {
    let mut feeds = Vec::new();
    let mut rapids = Vec::new();
    for (a, m) in path.segments() {
        let s = sweep(outline, a, m.to);
        if m.kind.cuts() {
            feeds.push(s);
        } else {
            rapids.push(s);
        }
    }
    (union_all(feeds), union_all(rapids))
}

/// Outcome of simulating toolpaths against a workpiece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// The material left after `cuts` (outline, toolpath) have been applied to `stock`.
#[must_use]
pub fn remove(stock: &MultiPolygon<f64>, cuts: &[(Vec<Zr>, Toolpath)]) -> MultiPolygon<f64> {
    let mut wp = stock.clone();
    for (outline, path) in cuts {
        let (feeds, _) = swept(outline, path);
        wp = wp.difference(&feeds);
    }
    wp
}

/// Runs the cuts in order on `stock`, checking each against `part`; `keep` is all
/// material meant to remain (the part, the bar in the chuck, ...).
///
/// Moves are simulated in order: each rapid is checked against the material standing
/// at that moment (consecutive feed moves are removed together just before it).
#[must_use]
pub fn verify(
    stock: &MultiPolygon<f64>,
    part: &MultiPolygon<f64>,
    keep: &MultiPolygon<f64>,
    cuts: &[(Vec<Zr>, Toolpath)],
) -> (Verification, MultiPolygon<f64>) {
    let mut wp = stock.clone();
    let mut gouge = 0.0;
    let mut depth: f64 = 0.0;
    let mut rapid_hit = 0.0;
    let mut rapid_depth: f64 = 0.0;
    for (outline, path) in cuts {
        let mut batch: Vec<Polygon<f64>> = Vec::new();
        let flush = |wp: &mut MultiPolygon<f64>,
                     batch: &mut Vec<Polygon<f64>>,
                     gouge: &mut f64,
                     depth: &mut f64| {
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
        for (a, m) in path.segments() {
            let s = sweep(outline, a, m.to);
            if m.kind.cuts() {
                batch.push(s);
            } else {
                flush(&mut wp, &mut batch, &mut gouge, &mut depth);
                let hit = MultiPolygon(vec![s]).intersection(&wp);
                let a = hit.unsigned_area();
                if a > 0.0 {
                    rapid_hit += a;
                    rapid_depth = rapid_depth.max(depth_into(&hit, &wp));
                }
            }
        }
        flush(&mut wp, &mut batch, &mut gouge, &mut depth);
    }
    let left = wp.difference(keep);
    let leftover = left.unsigned_area();
    let leftover_depth = if leftover > 0.0 {
        depth_into(&left, keep)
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
        },
        wp,
    )
}
