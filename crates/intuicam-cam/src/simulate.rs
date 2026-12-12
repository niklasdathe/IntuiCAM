//! Material-removal simulation in the lathe half-plane.
//!
//! A tool of convex outline `K` translated from `a` to `b` sweeps exactly the convex hull
//! of `K + a` and `K + b`. Removing every swept region from the stock gives the
//! in-process workpiece; intersecting them with the finished part reveals gouges.
//! This is an independent check of the toolpath generators, which never look at it.

use geo::{
    Area, BooleanOps, BoundingRect, ConvexHull, MultiPoint, MultiPolygon, Point, Polygon, Rect,
};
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
    /// Path of the reference point.
    pub path: Toolpath,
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
            path: path.clone(),
        })
        .collect();
    verify_with(stock, part, keep, &MultiPolygon(vec![]), &cuts)
}

/// [`verify`] with the tools' holders and the chuck (`fixture`): every holder part is
/// swept along the path like the cutting outline and checked against the material
/// standing at that moment, less what its own insert has removed up to that move; every
/// tool and holder sweep is checked against the fixture.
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
    let mut gouge = 0.0;
    let mut depth: f64 = 0.0;
    let mut rapid_hit = 0.0;
    let mut rapid_depth: f64 = 0.0;
    let mut holder_hit = 0.0;
    let mut holder_depth: f64 = 0.0;
    let mut fixture_hit = 0.0;
    let mut fixture_depth: f64 = 0.0;
    let fixture_box = fixture.bounding_rect();
    for cut in cuts {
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
        for (a, m) in cut.path.segments() {
            let s = sweep(&cut.outline, a, m.to);
            let hs: Vec<Polygon<f64>> = cut.holder.iter().map(|k| sweep(k, a, m.to)).collect();
            for p in std::iter::once(&s).chain(&hs) {
                let (ar, d) = hit(p, fixture, fixture_box);
                fixture_hit += ar;
                fixture_depth = fixture_depth.max(d);
            }
            if m.kind.cuts() {
                batch.push(s);
                let n = batch.len();
                holders.extend(hs.into_iter().map(|h| (n, h)));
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
                let (ar, d) = hit(&s, &wp, wp_box);
                rapid_hit += ar;
                rapid_depth = rapid_depth.max(d);
                for h in &hs {
                    let (ar, d) = hit(h, &wp, wp_box);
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
            holder_collision_area: holder_hit,
            holder_collision_depth: holder_depth,
            fixture_collision_area: fixture_hit,
            fixture_collision_depth: fixture_depth,
        },
        wp,
    )
}
