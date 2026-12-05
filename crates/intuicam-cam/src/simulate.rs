//! Material-removal simulation in the lathe half-plane.
//!
//! A tool of convex outline `K` translated from `a` to `b` sweeps exactly the convex hull
//! of `K + a` and `K + b`. Removing every swept region from the stock gives the
//! in-process workpiece; intersecting them with the finished part reveals gouges.
//! This is an independent check of the toolpath generators, which never look at it.

use geo::{Area, BooleanOps, ConvexHull, MultiPoint, MultiPolygon, Point, Polygon};
use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::config::{coord, union_all};
use crate::path::{MoveKind, Toolpath};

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
        match m.kind {
            MoveKind::Feed { .. } => feeds.push(s),
            MoveKind::Rapid => rapids.push(s),
        }
    }
    (union_all(feeds), union_all(rapids))
}

/// Outcome of simulating toolpaths against a workpiece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verification {
    /// Area (mm²) of the finished part removed by cutting moves: must be ~0.
    pub gouge_area: f64,
    /// Area (mm²) of material hit by rapid moves: must be 0.
    pub rapid_collision_area: f64,
    /// Area (mm²) of material left after all operations that is neither part nor
    /// material meant to stay (bar in the chuck, parting web).
    pub leftover_area: f64,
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
    let mut rapid_hit = 0.0;
    for (outline, path) in cuts {
        let mut batch: Vec<Polygon<f64>> = Vec::new();
        let flush = |wp: &mut MultiPolygon<f64>, batch: &mut Vec<Polygon<f64>>, gouge: &mut f64| {
            if !batch.is_empty() {
                let cut = union_all(std::mem::take(batch));
                *gouge += cut.intersection(part).unsigned_area();
                *wp = wp.difference(&cut);
            }
        };
        for (a, m) in path.segments() {
            let s = sweep(outline, a, m.to);
            match m.kind {
                MoveKind::Feed { .. } => batch.push(s),
                MoveKind::Rapid => {
                    flush(&mut wp, &mut batch, &mut gouge);
                    rapid_hit += MultiPolygon(vec![s]).intersection(&wp).unsigned_area();
                }
            }
        }
        flush(&mut wp, &mut batch, &mut gouge);
    }
    let leftover = wp.difference(keep).unsigned_area();
    (
        Verification {
            gouge_area: gouge,
            rapid_collision_area: rapid_hit,
            leftover_area: leftover,
        },
        wp,
    )
}
