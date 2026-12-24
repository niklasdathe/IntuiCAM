//! Boolean operations on one grid fixed in space.
//!
//! geo's `BooleanOps` (through `i_overlay`) snap each operation's coordinates to an
//! integer grid scaled and centred to that operation's operands. The same vertex then
//! lands on a different grid point whenever anything else in the operation changes,
//! however far away: opening the chuck's through bore behind the jaws moved vertices
//! of the finishing obstacle at the part by about a nanometre, and the arc fit turned
//! that into micrometres in the posted program (issue #322). A planner and a simulation
//! that each snap to their own grid also disagree by a grid step along a line both
//! follow (a blade retracting along its own plunge).
//!
//! Here every operation runs on the same `i64` grid: origin at the lathe origin, step
//! 2⁻³² mm (a quarter of a picometre, finer than geo's own `i32` grid for any part).
//! A vertex's snapped place depends only on itself and on the edges it meets, and the
//! output of one operation is already on the grid of the next. Geometry that is not
//! finite or lies beyond [`GRID_RADIUS`] falls back to geo's adaptive grid.
//!
//! Reference: `i_overlay` 9.2 (`FloatPointAdapter::with_radius_and_scale`, the
//! documented fixed-scale adapter), the engine geo 0.34 itself calls.

use geo::orient::{Direction, Orient};
use geo::{BooleanOps, Coord, LineString, MultiPolygon, Polygon};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::ShapeType;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use i_overlay::i_float::adapter::FloatPointAdapter;

/// Grid steps per millimetre: 2³².
pub const GRID_SCALE: f64 = 4_294_967_296.0;
/// Half-width of the grid in mm, about the origin: 2²⁰ mm (about a kilometre), far
/// beyond any lathe. Coordinates then stay within 2⁵² grid steps, inside the 2⁶¹ that
/// `i_overlay` allows an `i64` grid, and convert back to `f64` exactly.
pub const GRID_RADIUS: f64 = 1_048_576.0;

type Path = Vec<[f64; 2]>;

/// Regions that take part in grid Boolean operations.
pub trait GridOps {
    /// The region's rings (exteriors and holes), each closed as in geo.
    fn grid_rings(&self) -> Vec<&LineString<f64>>;
    /// The region as geo's multi-polygon, for the fallback.
    fn to_multi(&self) -> MultiPolygon<f64>;

    /// The union with `other`.
    fn union(&self, other: &impl GridOps) -> MultiPolygon<f64> {
        binary(self, other, OverlayRule::Union)
    }
    /// The intersection with `other`.
    fn intersection(&self, other: &impl GridOps) -> MultiPolygon<f64> {
        binary(self, other, OverlayRule::Intersect)
    }
    /// The region minus `other`.
    fn difference(&self, other: &impl GridOps) -> MultiPolygon<f64> {
        binary(self, other, OverlayRule::Difference)
    }
}

impl GridOps for Polygon<f64> {
    fn grid_rings(&self) -> Vec<&LineString<f64>> {
        std::iter::once(self.exterior())
            .chain(self.interiors())
            .collect()
    }
    fn to_multi(&self) -> MultiPolygon<f64> {
        MultiPolygon(vec![self.clone()])
    }
}

impl GridOps for MultiPolygon<f64> {
    fn grid_rings(&self) -> Vec<&LineString<f64>> {
        self.0.iter().flat_map(GridOps::grid_rings).collect()
    }
    fn to_multi(&self) -> MultiPolygon<f64> {
        self.clone()
    }
}

fn on_grid(rings: &[&LineString<f64>]) -> bool {
    rings.iter().flat_map(|r| r.0.iter()).all(|c| {
        // (NaN fails both comparisons)
        c.x.abs() < GRID_RADIUS && c.y.abs() < GRID_RADIUS
    })
}

fn path(r: &LineString<f64>) -> Path {
    let n = r.0.len();
    let n = if n > 1 && r.0[0] == r.0[n - 1] {
        n - 1
    } else {
        n
    };
    r.0[..n].iter().map(|c| [c.x, c.y]).collect()
}

fn overlay(
    subject: &[Path],
    clip: &[Path],
    rule: OverlayRule,
    fill: FillRule,
) -> MultiPolygon<f64> {
    let capacity = subject.iter().chain(clip).map(Vec::len).sum();
    let adapter =
        FloatPointAdapter::<[f64; 2], i64>::with_radius_and_scale(GRID_RADIUS, GRID_SCALE);
    let shapes =
        FloatOverlay::new_custom(adapter, OverlayOptions::ogc(), Default::default(), capacity)
            .unsafe_add_source(subject, ShapeType::Subject)
            .unsafe_add_source(clip, ShapeType::Clip)
            .overlay(rule, fill);
    MultiPolygon(
        shapes
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(|s| {
                let mut rings = s.into_iter().map(|r| {
                    let mut ls = LineString::from(
                        r.into_iter()
                            .map(|[x, y]| Coord { x, y })
                            .collect::<Vec<_>>(),
                    );
                    ls.close();
                    ls
                });
                let exterior = rings.next().unwrap_or_else(|| LineString::new(vec![]));
                Polygon::new(exterior, rings.collect())
            })
            .collect(),
    )
}

fn binary<A: GridOps + ?Sized, B: GridOps>(a: &A, b: &B, rule: OverlayRule) -> MultiPolygon<f64> {
    let (ra, rb) = (a.grid_rings(), b.grid_rings());
    if !on_grid(&ra) || !on_grid(&rb) {
        let (ma, mb) = (a.to_multi(), b.to_multi());
        return match rule {
            OverlayRule::Union => BooleanOps::union(&ma, &mb),
            OverlayRule::Intersect => BooleanOps::intersection(&ma, &mb),
            _ => BooleanOps::difference(&ma, &mb),
        };
    }
    let pa: Vec<Path> = ra.into_iter().map(path).filter(|p| p.len() >= 3).collect();
    let pb: Vec<Path> = rb.into_iter().map(path).filter(|p| p.len() >= 3).collect();
    // even-odd within each operand, as geo's BooleanOps
    overlay(&pa, &pb, rule, FillRule::EvenOdd)
}

/// Pieces merged at once in [`union_all`].
const GROUP: usize = 4;

/// Union of many polygons on the grid: where any of them covers.
///
/// Neighbours in the list are merged first, [`GROUP`] at a time, then the groups, and so
/// on: the hulls along a part's outline overlap many of the next ones, and one pass over
/// all of them splits every edge at every crossing inside the union (#472). A merge moves
/// a crossing by at most the grid's step, a quarter of a picometre, so the order of the
/// pieces shows only there.
#[must_use]
pub fn union_all(parts: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    if parts.is_empty() {
        return MultiPolygon(vec![]);
    }
    if !parts.iter().all(|p| on_grid(&p.grid_rings())) {
        return union_pairwise(parts);
    }
    if parts.len() > GROUP {
        let n = parts.len();
        let mut parts = parts.into_iter();
        let mut merged = Vec::with_capacity(n / GROUP + 1);
        loop {
            let group: Vec<_> = parts.by_ref().take(GROUP).collect();
            if group.is_empty() {
                break;
            }
            merged.extend(one_pass(group).0);
        }
        // pieces that lie apart stay as many as they were
        return if merged.len() <= n / 2 {
            union_all(merged)
        } else {
            one_pass(merged)
        };
    }
    one_pass(parts)
}

/// [`union_all`] of pieces on the grid, all at once.
fn one_pass(parts: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    // exteriors counter-clockwise, holes clockwise: the non-zero rule then fills where
    // any piece covers
    let mut paths: Vec<Path> = Vec::new();
    for p in parts {
        let p = p.orient(Direction::Default);
        paths.push(path(p.exterior()));
        paths.extend(p.interiors().iter().map(path));
    }
    paths.retain(|r| r.len() >= 3);
    overlay(&paths, &[], OverlayRule::Subject, FillRule::NonZero)
}

/// geo's pairwise union, for pieces off the grid.
fn union_pairwise(mut parts: Vec<Polygon<f64>>) -> MultiPolygon<f64> {
    let mut layer: Vec<MultiPolygon<f64>> =
        parts.drain(..).map(|p| MultiPolygon(vec![p])).collect();
    while layer.len() > 1 {
        let mut next = Vec::with_capacity(layer.len() / 2 + 1);
        let mut it = layer.into_iter();
        while let Some(a) = it.next() {
            match it.next() {
                Some(b) => next.push(BooleanOps::union(&a, &b)),
                None => next.push(a),
            }
        }
        layer = next;
    }
    layer.pop().unwrap_or(MultiPolygon(vec![]))
}
