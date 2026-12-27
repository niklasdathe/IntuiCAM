//! Back turning: cutting towards the tailstock with a left-hand tool what right-hand
//! tools cannot reach (the back face of a collar and the shaft behind it).
//!
//! Hand and feed direction. A right-hand holder (ISO 5608 position 5, `R`) feeds towards
//! the chuck, a left-hand one (`L`) towards the tailstock (ISO 5608:2012 / ISO 3002-1:
//! the feed direction fixes which flank of the insert leads). So a left-hand tool is the
//! mirror image of a right-hand one in `z`: planned in the frame `z' = −z`, it turns
//! towards `−z'` like every other tool here, and the configuration-space and pass
//! generators of [`crate::config`] and [`crate::ops`] apply unchanged. The path is
//! mirrored back to the real frame; the operation keeps the real (left-hand) outline and
//! holder, so the simulation sweeps what is on the machine.
//!
//! The obstacle is the finished part, the web and remnant bar behind it (which a
//! left-hand holder, trailing towards the chuck, can meet), the chuck, and any material
//! that a later operation (an outer groove) still has to cut.

use crate::grid::GridOps;
use geo::{Area, BoundingRect, Buffer, MapCoords, MultiPolygon, Polygon};
use intuicam_analysis::features::Side;
use intuicam_analysis::FeatureKind;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::iso::{Hand, HolderSpec};
use intuicam_tooling::{CuttingData, OperationClass, Tool, ToolKind};

use crate::config::{rect, ConfigSpace, FreeSpace, PieceSpace};
use crate::finding::Finding;
use crate::load::Load;
use crate::ops::{self, CLEARANCE, RETRACT};
use crate::path::Toolpath;
use crate::plan::{constant_speed, protected_part, Operation, OperationKind, PlanRequest};
use crate::shape::{cutting_outline, turning_outline};
use crate::simulate::{leftover_depth, verify_with, Cut, Verification};
use crate::workpiece::Workpiece;

/// Smallest leftover (mm²) worth a pass or a finding.
pub const MIN_AREA: f64 = 0.05;
/// Smallest leftover (mm²) that is named where it is too little for a pass. A planning
/// choice, no standard.
const SMALL_AREA: f64 = 0.001;
/// Smallest depth (mm) of a leftover into the part worth a pass or a finding.
pub const MIN_DEPTH: f64 = 0.01;
/// Radial allowance (mm) the roughing passes leave for the contour pass, at most.
const ROUGH_ALLOWANCE: f64 = 0.2;
/// Step (mm) along a pass at which an entry or lift-off position is searched.
const SEARCH_STEP: f64 = 0.25;
/// Tolerance (relative) on the area of an unavoidable corner fillet.
const CORNER_TOL: f64 = 1.5;
/// Half the thickness (mm) below which standing material is a rounding sliver, not a
/// residual (see `significant_residual`).
const SLIVER: f64 = 1e-3;

/// Everything [`apply`] needs from the planner.
pub struct Context<'a> {
    /// The plan's request.
    pub req: &'a PlanRequest<'a>,
    /// The workpiece the plan was made for.
    pub wp: &'a Workpiece,
    /// Outer profile of the part as planned (thread crests and fits applied).
    pub outer: &'a [Zr],
    /// Boxes `[z0, z1, r0, r1]` the simulation does not count as part: threads cut
    /// into, and groove walls a wider blade cuts back ([`crate::Plan::protected_zones`]).
    pub thread_zones: &'a [[f64; 4]],
    /// Where every tool starts and ends.
    pub tool_change: Zr,
    /// Nose radius (mm) of the right-hand finishing tool: the corner fillet it leaves in
    /// a square inside corner no tool of that radius can remove.
    pub finish_nose: f64,
    /// Cutting data for a class, tool and diameter.
    pub data: &'a dyn Fn(OperationClass, &Tool, f64) -> CuttingData,
    /// Whether the work stays in the chuck under a cut at a spindle speed (rpm).
    pub held: &'a dyn Fn(&crate::load::PeakCut, f64) -> bool,
    /// The `z` behind which the next setup turns the outside
    /// ([`crate::SetupPlanOptions::next_setup_from`]); `None` when no setup follows.
    pub next_setup_from: Option<f64>,
}

/// External material that stands where a right-hand tool cannot reach it.
#[derive(Debug, Clone)]
pub struct Residual {
    /// The region (real coordinates).
    pub region: Polygon<f64>,
    /// Area (mm²).
    pub area: f64,
    /// Largest and smallest z.
    pub z_front: f64,
    /// Smallest z.
    pub z_back: f64,
    /// Smallest radius.
    pub r_min: f64,
    /// Largest radius.
    pub r_max: f64,
    /// Deepest it reaches into the part (mm).
    pub depth: f64,
}

impl Residual {
    fn describe(&self) -> String {
        format!(
            "{} mm² of material stands at z {:.2}…{:.2}, Ø{:.2}…Ø{:.2}, up to {:.2} mm \
             deep",
            if self.area < 0.01 {
                format!("{:.3}", self.area)
            } else {
                format!("{:.2}", self.area)
            },
            self.z_front,
            self.z_back,
            2.0 * self.r_min,
            2.0 * self.r_max,
            self.depth
        )
    }
}

/// Area (mm²) of the fillet a square inside corner keeps when cut with a tool of nose
/// radius `rn`: `rn² (1 − π/4)`.
///
/// Reference: closed form, a quarter square less the inscribed quarter circle.
#[must_use]
pub fn corner_fillet_area(rn: f64) -> f64 {
    rn * rn * (1.0 - std::f64::consts::FRAC_PI_4)
}

/// Mirrors a region in `z` (`z' = −z`).
fn mirror_z(mp: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    mp.map_coords(|c| geo::Coord { x: -c.x, y: c.y })
}

/// Mirrors a toolpath in `z`: `z' = −z` and back.
#[must_use]
pub fn mirror_z_path(p: &Toolpath) -> Toolpath {
    let f = |q: Zr| Zr::new(-q.z, q.r);
    Toolpath {
        start: f(p.start),
        moves: p
            .moves
            .iter()
            .map(|m| crate::path::Move {
                kind: m.kind,
                to: f(m.to),
            })
            .collect(),
    }
}

/// Mirrors a convex outline in `z`, keeping it counter-clockwise.
fn mirror_z_outline(k: &[Zr]) -> Vec<Zr> {
    k.iter().rev().map(|q| Zr::new(-q.z, q.r)).collect()
}

/// The external material still standing in `standing` that is neither part, nor in a
/// groove (± 1 mm, the blade cuts it later), a thread zone or behind the part, and that
/// is more than the fillet a tool of nose radius `finish_nose` leaves in a square inside
/// corner (which no tool of that radius removes).
#[must_use]
pub fn significant_residual(ctx: &Context<'_>, standing: &MultiPolygon<f64>) -> Vec<Residual> {
    let corner = CORNER_TOL * corner_fillet_area(ctx.finish_nose);
    residuals(ctx, standing, |r| r.area > MIN_AREA && r.area > corner)
}

/// External material too little for a pass, but more than a nose leaves in the corner it
/// lies in, if it lies in one: the part is not complete with it.
fn small_residual(ctx: &Context<'_>, standing: &MultiPolygon<f64>) -> Vec<Residual> {
    let corner = CORNER_TOL * corner_fillet_area(ctx.finish_nose);
    let significant = |r: &Residual| r.area > MIN_AREA && r.area > corner;
    // the outline runs from the front to the back: the part lies to its left
    let concave: Vec<Zr> = ctx
        .outer
        .windows(3)
        .filter(|w| (w[1] - w[0]).cross(w[2] - w[1]) < -1e-9)
        .map(|w| w[1])
        .collect();
    residuals(ctx, standing, |r| {
        let in_corner = concave.iter().any(|c| {
            (r.z_back - 1e-2..=r.z_front + 1e-2).contains(&c.z)
                && (r.r_min - 1e-2..=r.r_max + 1e-2).contains(&c.r)
        });
        !significant(r) && !in_corner && r.area > SMALL_AREA
    })
}

/// The external material `standing` that `counts` and reaches deeper than [`MIN_DEPTH`].
fn residuals(
    ctx: &Context<'_>,
    standing: &MultiPolygon<f64>,
    counts: impl Fn(&Residual) -> bool,
) -> Vec<Residual> {
    let wp = ctx.wp;
    let (Some(first), Some(last)) = (ctx.outer.first(), ctx.outer.last()) else {
        return Vec::new();
    };
    let top = wp.stock_radius + 1.0;
    let mut pts: Vec<Zr> = ctx.outer.to_vec();
    pts.push(Zr::new(last.z, top));
    pts.push(Zr::new(first.z, top));
    let above = MultiPolygon(vec![crate::config::polygon(&pts)]);
    let mut excluded: Vec<Polygon<f64>> = ctx
        .req
        .features
        .iter()
        .filter(|f| f.kind == FeatureKind::Groove && f.side == Side::Outer)
        .map(|f| rect(f.z_back - 1.0, f.z_front + 1.0, 0.0, top))
        .collect();
    excluded.extend(
        ctx.thread_zones
            .iter()
            .map(|b| rect(b[0].min(b[1]), b[0].max(b[1]), 0.0, b[2].max(b[3]) + 0.5)),
    );
    let left = standing
        .intersection(&above)
        .difference(&wp.keep_after_turning())
        .difference(&MultiPolygon(excluded));
    // A morphological opening drops slivers thinner than 2 µm (below the 1 µm resolution
    // of a CNC axis, see `ops`): rounding along a finished face leaves them, and joined to
    // a real residual they would stretch its span over faces that are already finished.
    let left = left.buffer(-SLIVER).buffer(SLIVER).intersection(&left);
    let part = wp.part();
    let mut out: Vec<Residual> = left
        .0
        .iter()
        .filter_map(|poly| {
            let b = poly.bounding_rect()?;
            let mut r = Residual {
                region: poly.clone(),
                area: poly.unsigned_area(),
                z_front: b.max().x,
                z_back: b.min().x,
                r_min: b.min().y,
                r_max: b.max().y,
                depth: 0.0,
            };
            if !counts(&r) {
                return None;
            }
            // its corners alone may all touch the part (#694)
            r.depth = leftover_depth(&MultiPolygon(vec![poly.clone()]), &part);
            (r.depth > MIN_DEPTH).then_some(r)
        })
        .collect();
    out.sort_by(|a, b| b.z_front.total_cmp(&a.z_front));
    out
}

/// The library's external turning tools of left hand (ISO 5608 position 5, `L`), with
/// their geometry.
fn left_hand_tools<'a>(ctx: &Context<'a>) -> Vec<(&'a Tool, intuicam_tooling::CuttingGeometry)> {
    ctx.req
        .tools
        .tools
        .iter()
        .filter(|t| {
            matches!(&t.kind, ToolKind::Turning { internal: false, holder, .. }
                if HolderSpec::parse(holder).is_ok_and(|h| h.hand == Hand::Left))
        })
        .filter_map(|t| Some((t, t.geometry().ok()?)))
        .collect()
}

/// The planned pass: the path of the nose centre in the real frame, without the approach
/// from the tool change.
struct Pass {
    path: Toolpath,
    cut_levels: usize,
}

/// What the configuration space of the tool lets it do about the residuals, planned in
/// the mirrored frame `z' = −z`.
///
/// The configuration space is rebuilt from the material standing at each pass: the
/// holder trails behind the nose over what the earlier passes have not yet cut, so that
/// material is an obstacle to it (but not to the insert, which cuts it).
struct Planner<'a> {
    /// Obstacles to the insert and (for the part's shadow) the holder, grown by the
    /// roughing allowance and not grown, without the standing material.
    base_rough: ConfigSpace,
    base_finish: MultiPolygon<f64>,
    holder: &'a [Vec<Zr>],
    rn: f64,
    ap: f64,
    feed: f64,
    top: f64,
    allowance: f64,
    outline: &'a [Zr],
}

impl Planner<'_> {
    /// The configuration space for the standing material `standing`, less `removed`
    /// (what the insert cuts before the holder gets there): the holder trails behind the
    /// nose over the rest.
    fn space(
        &self,
        base: &MultiPolygon<f64>,
        standing: &MultiPolygon<f64>,
        removed: &MultiPolygon<f64>,
    ) -> ConfigSpace {
        let mut obstacle = base.clone();
        let holder_material = standing.difference(removed);
        for h in self.holder.iter().filter(|h| h.len() >= 3) {
            obstacle = obstacle.union(&crate::config::minkowski(&holder_material, h));
        }
        ConfigSpace::from_obstacle(obstacle)
    }

    /// [`Self::space`] over the roughing obstacle, unmerged: for testing a few lines.
    fn pieces(&self, standing: &MultiPolygon<f64>, removed: &MultiPolygon<f64>) -> PieceSpace<'_> {
        PieceSpace::new(&self.base_rough, &standing.difference(removed), self.holder)
    }

    /// What the insert sweeps along level `rc` from `z_from` to `z_to`.
    fn swept(&self, rc: f64, z_from: f64, z_to: f64) -> MultiPolygon<f64> {
        MultiPolygon(vec![crate::simulate::sweep(
            self.outline,
            Zr::new(z_from, rc),
            Zr::new(z_to, rc),
        )])
    }

    /// Removes what the feed moves of `p` after index `from` sweep from `standing`.
    fn cut(&self, standing: &mut MultiPolygon<f64>, p: &Toolpath, from: usize) {
        let start = if from == 0 {
            p.start
        } else {
            p.moves[from - 1].to
        };
        let done = Toolpath {
            start,
            moves: p.moves[from..].to_vec(),
        };
        *standing = crate::simulate::remove(standing, &[(self.outline.to_vec(), done)]);
    }

    /// Moves to `to` at the safe radius, only where that stays free.
    fn traverse(&self, cs: &impl FreeSpace, p: &mut Toolpath, to: Zr) -> bool {
        let from = p.end();
        let (a, b) = (Zr::new(from.z, self.top), Zr::new(to.z, self.top));
        if from.r < self.top - 1e-9 && !cs.segment_is_free(from, a) {
            return false;
        }
        if !cs.segment_is_free(a, b) {
            return false;
        }
        p.rapid(a);
        p.rapid(b);
        true
    }

    /// Goes down from the safe radius at `p`'s end to `(z, r)`, where `p` already stands
    /// over it: at rapid only as far as the insert meets none of the `standing`
    /// material (the configuration space keeps the holder off it, not the insert, which
    /// cuts it at feed), at feed below that (#299).
    fn descend(&self, standing: &MultiPolygon<f64>, p: &mut Toolpath, z: f64, r: f64) {
        let from = p.end();
        let hits = |to: f64| {
            let s = crate::simulate::sweep(self.outline, Zr::new(z, from.r), Zr::new(z, to));
            MultiPolygon(vec![s]).intersection(standing).unsigned_area() > 1e-9
        };
        if !hits(r) {
            p.rapid(Zr::new(z, r));
            return;
        }
        // the lowest r the insert reaches without touching the material, by bisection
        let (mut lo, mut hi) = (r, from.r);
        for _ in 0..40 {
            let m = 0.5 * (lo + hi);
            if hits(m) {
                lo = m;
            } else {
                hi = m;
            }
        }
        let stop = (hi + RETRACT).min(from.r);
        if stop < from.r - 1e-9 {
            p.rapid(Zr::new(z, stop));
        }
        p.feed(Zr::new(z, r), self.feed);
    }

    /// Goes up from `p`'s end to the safe radius: at feed as long as the insert would
    /// still meet `standing` material that the feed moves of `p` from index `from` on
    /// have not cut (the configuration space keeps only the holder off it), at rapid
    /// from there (#299).
    fn rise(&self, standing: &MultiPolygon<f64>, p: &mut Toolpath, from: usize) {
        let at = p.end();
        let start = if from == 0 {
            p.start
        } else {
            p.moves[from - 1].to
        };
        let done = Toolpath {
            start,
            moves: p.moves[from..].to_vec(),
        };
        let left = crate::simulate::remove(standing, &[(self.outline.to_vec(), done)]);
        let hits = |r: f64| {
            let s = crate::simulate::sweep(self.outline, Zr::new(at.z, r), Zr::new(at.z, self.top));
            MultiPolygon(vec![s]).intersection(&left).unsigned_area() > 1e-9
        };
        if hits(at.r) {
            // the lowest r from which the way up is clear, by bisection
            let (mut lo, mut hi) = (at.r, self.top);
            for _ in 0..40 {
                let m = 0.5 * (lo + hi);
                if hits(m) {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            p.feed(Zr::new(at.z, hi), self.feed);
        }
        p.rapid(Zr::new(at.z, self.top));
    }

    /// Lifts off at the end of a feed pass: straight up where that is free, else back
    /// along the pass (which is free, the tool has just cut it) to where it is.
    fn leave(
        &self,
        cs: &impl FreeSpace,
        standing: &MultiPolygon<f64>,
        p: &mut Toolpath,
        from: usize,
        rc: f64,
        z_back_to: f64,
    ) -> bool {
        let mut z = p.end().z;
        while !cs.segment_is_free(Zr::new(z, rc), Zr::new(z, self.top)) {
            z += SEARCH_STEP;
            if z > z_back_to {
                return false;
            }
            p.feed(Zr::new(z, rc), self.feed);
        }
        p.feed(Zr::new(z, rc + RETRACT), self.feed);
        self.rise(standing, p, from);
        true
    }

    /// Roughing passes over one residual (mirrored), level by level, each only over the
    /// z-span the residual has in that level.
    fn rough(
        &self,
        comp: &MultiPolygon<f64>,
        standing: &mut MultiPolygon<f64>,
        p: &mut Toolpath,
    ) -> usize {
        let Some(b) = comp.bounding_rect() else {
            return 0;
        };
        let (r_lo, r_hi) = (b.min().y, b.max().y);
        let floor = r_lo + self.allowance;
        let mut n = 0;
        for level in ops::levels(r_hi, floor, self.ap) {
            let rc = level + self.rn;
            let band = rect(b.min().x - 1.0, b.max().x + 1.0, level, level + self.ap);
            let cut = standing.intersection(&MultiPolygon(vec![band.clone()]));
            let Some(bb) = cut.bounding_rect() else {
                continue;
            };
            let from = p.moves.len();
            let start = bb.max().x + self.rn + 0.3;
            let end_nominal = bb.min().x - self.rn - 0.3;
            // where the tool may stand, the insert having cut its way (nominal)
            let nominal = self.pieces(standing, &self.swept(rc, start, end_nominal));
            for (lo, hi) in nominal.free_intervals_at_r(rc, end_nominal - 5.0, start + 5.0) {
                if hi <= end_nominal + 1e-3 || lo >= start - 1e-3 {
                    continue;
                }
                let end = end_nominal.max(lo);
                // the furthest start from which the pass, entered from above, is free
                let mut z_in = start.min(hi - 1e-4);
                let mut found = None;
                while z_in > end + 1e-3 {
                    let cs = self.pieces(standing, &self.swept(rc, z_in, end));
                    if cs.segment_is_free(Zr::new(z_in, self.top), Zr::new(z_in, rc))
                        && cs.segment_is_free(Zr::new(z_in, rc), Zr::new(end, rc))
                    {
                        found = Some(cs);
                        break;
                    }
                    z_in -= SEARCH_STEP;
                }
                let Some(cs) = found else {
                    continue;
                };
                if !self.traverse(&cs, p, Zr::new(z_in, rc)) {
                    continue;
                }
                self.descend(standing, p, z_in, rc + RETRACT);
                p.feed(Zr::new(z_in, rc), self.feed);
                p.feed(Zr::new(end, rc), self.feed);
                if self.leave(&cs, standing, p, from, rc, z_in) {
                    n += 1;
                }
            }
            self.cut(standing, p, from);
        }
        n
    }

    /// The part of the free boundary of `cs` (the contour from the far end, over the top)
    /// between `z_hi` and `z_lo`.
    fn slice(&self, cs: &ConfigSpace, stock_radius: f64, z_hi: f64, z_lo: f64) -> Vec<Zr> {
        let Some(chain) = ops::contour_chain(cs, stock_radius, z_lo) else {
            return Vec::new();
        };
        let mut slice: Vec<Zr> = Vec::new();
        for w in chain.windows(2) {
            let (a, c) = (w[0], w[1]);
            if a.z > z_hi && c.z <= z_hi && c.z < a.z {
                slice.push(a.lerp(c, (a.z - z_hi) / (a.z - c.z)));
            }
            if a.z <= z_hi && a.z >= z_lo {
                slice.push(a);
            }
            if a.z > z_lo && c.z <= z_lo && c.z < a.z && !slice.is_empty() {
                slice.push(a.lerp(c, (a.z - z_lo) / (a.z - c.z)));
                break;
            }
        }
        slice.dedup_by(|a, b| a.distance(*b) < 1e-9);
        slice
    }

    /// The part of `slice` from its first point that the tool reaches straight down from
    /// the safe radius, by way of a traverse from where `p` ends: the slice's points, and
    /// points every [`SEARCH_STEP`] along its segments, in order. `None` when no such
    /// point leaves at least one segment to cut.
    fn reachable(&self, cs: &ConfigSpace, p: &Toolpath, slice: &[Zr]) -> Option<Vec<Zr>> {
        let enters = |q: Zr| {
            q.r < self.top - 1e-9
                && cs.segment_is_free(Zr::new(q.z, self.top), q)
                && self.traverse(cs, &mut p.clone(), q)
        };
        for (i, w) in slice.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let n = (a.distance(b) / SEARCH_STEP).ceil().max(1.0) as usize;
            for k in 0..n {
                let q = a.lerp(b, k as f64 / n as f64);
                if enters(q) {
                    let mut out = vec![q];
                    out.extend_from_slice(&slice[i + 1..]);
                    out.dedup_by(|a, b| a.distance(*b) < 1e-9);
                    return (out.len() >= 2).then_some(out);
                }
            }
        }
        None
    }

    /// The contour pass at allowance 0 over one residual: the free boundary of the tool's
    /// configuration space between the residual's ends, entered and left from above.
    fn contour(
        &self,
        comp: &MultiPolygon<f64>,
        stock_radius: f64,
        standing: &mut MultiPolygon<f64>,
        p: &mut Toolpath,
    ) -> bool {
        let Some(b) = comp.bounding_rect() else {
            return false;
        };
        let margin = self.rn + 1.0;
        let (z_hi, z_lo) = (b.max().x + margin, b.min().x - margin);
        // The contour cuts what is left of the allowance and whatever the insert sweeps on
        // its way, so that is no obstacle to the holder: start from no obstacle at all and
        // refine twice with what the contour found sweeps.
        let below = rect(-1e3, 1e3, -1e3, b.min().y + self.rn);
        let mut removed = MultiPolygon(vec![rect(-1e3, 1e3, -1e3, 1e3)]);
        let mut cs = self.space(&self.base_finish, standing, &removed);
        let mut slice = self.slice(&cs, stock_radius, z_hi, z_lo);
        for _ in 0..2 {
            if slice.len() < 2 {
                return false;
            }
            let swept: Vec<_> = slice
                .windows(2)
                .map(|w| crate::simulate::sweep(self.outline, w[0], w[1]))
                .collect();
            removed = crate::config::union_all(swept).union(&MultiPolygon(vec![below.clone()]));
            cs = self.space(&self.base_finish, standing, &removed);
            slice = self.slice(&cs, stock_radius, z_hi, z_lo);
        }
        // Enter where the tool first can, from above: where the holder meets the bar
        // behind the part, the contour's far end runs over that obstacle (out of reach)
        // and the reachable rest is still finished (#199).
        let Some(slice) = self.reachable(&cs, p, &slice) else {
            return false;
        };
        let first = slice[0];
        let from = p.moves.len();
        // over the first point at the safe radius (as `reachable` found it free), then
        // down
        if !self.traverse(&cs, p, first) {
            return false;
        }
        self.descend(standing, p, first.z, first.r + CLEARANCE);
        p.feed(first, self.feed);
        for q in &slice[1..] {
            p.feed(*q, self.feed);
        }
        // up from the end, or back along the contour just cut to where that is free
        let mut at = slice.len() - 1;
        while at > 0
            && !cs.segment_is_free(
                Zr::new(slice[at].z, slice[at].r),
                Zr::new(slice[at].z, self.top),
            )
        {
            at -= 1;
            p.feed(slice[at], self.feed);
        }
        let q = slice[at];
        p.feed(Zr::new(q.z, q.r + RETRACT), self.feed);
        self.rise(standing, p, from);
        self.cut(standing, p, from);
        true
    }
}

/// Plans the back-turning pass over `comps` with the left-hand tool `tool`; `standing`
/// is the material standing when it runs (real coordinates).
fn plan_pass(
    ctx: &Context<'_>,
    tool: &Tool,
    g: &intuicam_tooling::CuttingGeometry,
    cutting: &CuttingData,
    standing: &MultiPolygon<f64>,
    comps: &[Residual],
) -> Option<Pass> {
    let wp = ctx.wp;
    let rn = g.nose_radius;
    let k_mirror = turning_outline(g);
    let parts_mirror: Vec<Vec<Zr>> = tool
        .holder_parts()
        .iter()
        .map(|p| mirror_z_outline(p))
        .collect();
    let allowance = ROUGH_ALLOWANCE.min(cutting.depth_of_cut / 2.0);
    // The shadow of a holder trailing behind the nose (`config::shadow`) is cast by the
    // material the tool has passed, the part: the web, remnant and chuck stand behind the
    // tool in this frame and only keep the insert and holder off, as plain obstacles.
    let base = |a: f64| {
        let part = mirror_z(&if a > 0.0 {
            wp.part().buffer(a)
        } else {
            wp.part()
        });
        let behind = mirror_z(&wp.protected(a));
        let mut obstacle = ConfigSpace::with_holder(&part, &k_mirror, &parts_mirror, rn).obstacle;
        obstacle = obstacle.union(&crate::config::minkowski(&behind, &k_mirror));
        for h in parts_mirror.iter().filter(|h| h.len() >= 3) {
            obstacle = obstacle.union(&crate::config::minkowski(&behind, h));
        }
        obstacle
    };
    let top = wp.stock_radius + rn + CLEARANCE;
    let planner = Planner {
        base_rough: ConfigSpace::from_obstacle(base(allowance)),
        base_finish: base(0.0),
        holder: &parts_mirror,
        rn,
        ap: cutting.depth_of_cut.max(0.05),
        feed: cutting.feed_per_rev,
        top,
        allowance,
        outline: &k_mirror,
    };
    let mut p = Toolpath::new(Zr::new(-(wp.stock_front + rn + CLEARANCE), top));
    let mut cut_levels = 0;
    let mut contoured = 0;
    // the mirrored frame, from the chuck side (large z') towards the free end
    let mut mirrored: Vec<MultiPolygon<f64>> = comps
        .iter()
        .map(|c| mirror_z(&MultiPolygon(vec![c.region.clone()])))
        .collect();
    mirrored.sort_by(|a, b| {
        let key = |m: &MultiPolygon<f64>| m.bounding_rect().map_or(0.0, |r| r.max().x);
        key(b).total_cmp(&key(a))
    });
    let mut standing = mirror_z(standing);
    for m in &mirrored {
        cut_levels += planner.rough(m, &mut standing, &mut p);
    }
    for m in &mirrored {
        if planner.contour(m, wp.stock_radius, &mut standing, &mut p) {
            contoured += 1;
        }
    }
    if cut_levels == 0 && contoured == 0 {
        return None;
    }
    p.rapid(Zr::new(p.end().z, top));
    Some(Pass {
        path: mirror_z_path(&p),
        cut_levels,
    })
}

fn simulate(ctx: &Context<'_>, operations: &[Operation]) -> (Verification, MultiPolygon<f64>) {
    let cuts: Vec<Cut> = operations.iter().map(Operation::cut).collect();
    verify_with(
        &ctx.wp.stock(),
        &protected_part(ctx.wp, ctx.thread_zones),
        &ctx.wp.keep_after_turning(),
        &ctx.wp.fixture(),
        &cuts,
    )
}

fn handed_over_finding(r: &Residual) -> Finding {
    Finding::info(format!(
        "material behind a shoulder left for setup 2, which turns this end from the other \
         side: {}",
        r.describe()
    ))
}

fn leftover_finding(r: &Residual, has_tool: bool) -> Finding {
    if has_tool {
        Finding::incomplete(format!(
            "back turning leaves material behind a shoulder: {}; the left-hand tool's holder \
             meets the bar behind the part or its insert does not reach it. A second setup \
             would turn it from the other end",
            r.describe()
        ))
    } else {
        Finding::incomplete(format!(
            "material stays behind a shoulder: {}; right-hand tools cannot reach it. A \
             left-hand tool (back turning) or a second setup would reach it",
            r.describe()
        ))
    }
}

/// Plans back turning after the finish-turning operation, where external material stands
/// that right-hand tools could not reach: inserts a [`OperationKind::BackTurning`]
/// operation after finish turning if the library has a left-hand external turning tool
/// and re-simulates; reports what is still left, as an incomplete-class finding.
///
/// `standing` and `verification` are the simulation of `operations` as they come in; they
/// are replaced by that of the operations including the back turning.
///
/// Returns the extra [`Workpiece::back_relief`] (mm) with which the left-hand tool's
/// holder would clear the bar left for the chuck over what is still left
/// ([`relief_needed`]), when that bar is what stops it.
pub fn apply(
    ctx: &Context<'_>,
    operations: &mut Vec<Operation>,
    verification: &mut Verification,
    standing: &mut MultiPolygon<f64>,
    warnings: &mut Vec<Finding>,
) -> Option<f64> {
    let fin_at = operations
        .iter()
        .rposition(|o| o.kind == OperationKind::FinishTurning)?;
    let mut comps = significant_residual(ctx, standing);
    if let Some(z) = ctx.next_setup_from {
        let (later, now): (Vec<Residual>, Vec<Residual>) =
            comps.into_iter().partition(|r| r.z_front <= z + 1e-9);
        warnings.extend(later.iter().map(handed_over_finding));
        comps = now;
    }
    let mut small = small_residual(ctx, standing);
    small.retain(|r| ctx.next_setup_from.is_none_or(|z| r.z_front > z + 1e-9));
    // a neck that carries the part until it is cut off is no work for a tool
    if operations[fin_at].section.is_some() {
        if let Some((n, finding)) = crate::sections::neck_finding(ctx.wp) {
            if ctx.next_setup_from.is_none_or(|z| n.z > z + 1e-9) {
                warnings.push(finding);
            }
            // (the nose stops its own radius in front of it)
            let in_front = |r: &Residual| r.z_front > n.z + ctx.finish_nose + 0.1;
            comps.retain(in_front);
            small.retain(in_front);
        }
    }
    warnings.extend(small.iter().map(|r| {
        Finding::incomplete(format!(
            "a little material stays where the turning tools do not reach: {}; take it off by \
             hand or in a second setup",
            r.describe()
        ))
    }));
    if comps.is_empty() {
        return None;
    }
    let tools = left_hand_tools(ctx);
    // the left-hand tool of best access: a square shoulder, then the smallest εr, then
    // the largest nose, as the finishing tool is picked
    let best = tools.iter().min_by(|a, b| {
        let key = |g: &intuicam_tooling::CuttingGeometry| {
            (
                g.entering_angle_deg < 90.0 - 1e-9,
                g.included_angle_deg,
                -g.nose_radius,
            )
        };
        key(&a.1)
            .partial_cmp(&key(&b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let Some((tool, g)) = best else {
        warnings.extend(comps.iter().map(|r| leftover_finding(r, false)));
        return None;
    };
    let cutting = (ctx.data)(OperationClass::Finishing, tool, 2.0 * ctx.wp.stock_radius);
    // what stands when back turning runs, grooves still to be cut included: the holder
    // trails over it
    let before = simulate(ctx, &operations[..=fin_at]).1;
    let Some(pass) = plan_pass(ctx, tool, g, &cutting, &before, &comps) else {
        warnings.extend(comps.iter().map(|r| leftover_finding(r, true)));
        return relief_needed(ctx.wp, tool, g, &comps);
    };
    // approach and retract by way of the tool change, as every operation
    let mut path = Toolpath::new(ctx.tool_change);
    path.rapid(Zr::new(pass.path.start.z, ctx.tool_change.r));
    path.rapid(pass.path.start);
    path.moves.extend(pass.path.moves.iter().copied());
    path.rapid(Zr::new(path.end().z, ctx.tool_change.r));
    path.rapid(ctx.tool_change);
    let spindle = constant_speed(&cutting);
    // within the spindle's power, as finish turning (#485)
    let edges = mirror_z_outline(&cutting_outline(g));
    let load = Load {
        edges: &edges,
        material: ctx.req.material,
        machine: ctx.req.machine,
        spindle,
        held: ctx.held,
        lips: 1.0,
    };
    let path = load.limit(&path, &before);
    let peak_cuts = load.peaks(
        &path,
        &before,
        crate::plan::kienzle_force(ctx.req.material, &cutting),
    );
    let time_s = path.time_s(&spindle, ctx.req.machine.rapid_rate);
    let outline = mirror_z_outline(&turning_outline(g));
    let op = Operation {
        kind: OperationKind::BackTurning,
        tool_id: tool.id.clone(),
        tool_name: tool.name.clone(),
        tool_number: tool.number,
        internal: false,
        cutting,
        spindle,
        path,
        outline,
        holder: tool.holder_parts(),
        bar: None,
        edited: false,
        nose_radius: g.nose_radius,
        reason: format!(
            "left-hand tool (feed towards the tailstock, ISO 5608 hand L) for {} mm² of \
             material right-hand tools could not reach behind a shoulder; {} passes of ≤ \
             {:.2} mm, then a contour pass",
            comps
                .iter()
                .map(|r| format!("{:.1}", r.area))
                .collect::<Vec<_>>()
                .join(" + "),
            pass.cut_levels,
            cutting.depth_of_cut
        ),
        time_s,
        thread: None,
        roughing: None,
        centre: Vec::new(),
        peak_cuts,
        section: None,
    };
    operations.insert(fin_at + 1, op);
    (*verification, *standing) = simulate(ctx, operations);
    let left = significant_residual(ctx, standing);
    warnings.extend(left.iter().map(|r| leftover_finding(r, true)));
    relief_needed(ctx.wp, tool, g, &left)
}

/// Clearance (mm) kept between the holder and the bar left for the chuck when sizing
/// [`Workpiece::back_relief`]: the same 0.5 mm the planner keeps behind the parting
/// groove ([`Workpiece::remnant_start`]); a planning choice, no standard.
const RELIEF_CLEARANCE: f64 = 0.5;

/// The extra [`Workpiece::back_relief`] (mm) with which the left-hand tool `tool`, its
/// nose centre at the far (chuck-side) end of each residual in `left` on the residual's
/// floor (`z_back`, `r_min + rε`), keeps its holder and insert [`RELIEF_CLEARANCE`] in
/// front of the bar left for the chuck. Only the parts of the holder below the bar's
/// radius can meet the bar. `None` when nothing is left or the bar is not in the way.
///
/// Reference: closed form (the extent in `z` of a convex polygon clipped to the
/// half-plane `r ≤ R`).
#[must_use]
pub fn relief_needed(
    wp: &Workpiece,
    tool: &Tool,
    g: &intuicam_tooling::CuttingGeometry,
    left: &[Residual],
) -> Option<f64> {
    if wp.initial_stock.is_some() {
        return None;
    }
    let rn = g.nose_radius;
    let mut parts = tool.holder_parts();
    parts.push(mirror_z_outline(&turning_outline(g)));
    let rr = wp.stock_radius;
    let need = left
        .iter()
        .filter_map(|res| {
            let nose = Zr::new(res.z_back, res.r_min + rn);
            parts
                .iter()
                .filter_map(|k| lowest_z_below(k, nose, rr))
                .reduce(f64::min)
        })
        .map(|z_min| wp.remnant_start() - (z_min - RELIEF_CLEARANCE))
        .reduce(f64::max)?;
    (need > 1e-6).then_some(need)
}

/// The smallest `z` of the polygon `k` (about the nose centre) placed at `at`, clipped to
/// `r ≤ rr`; `None` when no part of it lies there.
fn lowest_z_below(k: &[Zr], at: Zr, rr: f64) -> Option<f64> {
    let n = k.len();
    let mut out: Option<f64> = None;
    let mut take = |z: f64| out = Some(out.map_or(z, |o: f64| o.min(z)));
    for i in 0..n {
        let a = Zr::new(k[i].z + at.z, k[i].r + at.r);
        let b = Zr::new(k[(i + 1) % n].z + at.z, k[(i + 1) % n].r + at.r);
        if a.r <= rr {
            take(a.z);
        }
        if (a.r - rr) * (b.r - rr) < 0.0 {
            take(a.z + (b.z - a.z) * (rr - a.r) / (b.r - a.r));
        }
    }
    out
}
