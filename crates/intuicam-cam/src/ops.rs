//! Toolpath generators for the turning operations of ISO 14649-12: facing, contouring
//! (rough, by longitudinal or transverse passes, and finish), grooving, drilling and parting off.
//!
//! Every generator works in a [`ConfigSpace`]: positions are those of the tool's
//! reference point and every cutting move stays outside the obstacle.

use intuicam_geom::lathe::Zr;

use crate::grid::GridOps;
use geo::{MultiPolygon, Polygon};

use crate::config::ConfigSpace;
use crate::path::Toolpath;
use crate::standing::Standing;

/// Distance kept from stock and part during approach and retract moves (mm).
pub const CLEARANCE: f64 = 2.0;
/// Lift-off after each roughing pass (mm, at 45°), as G71 does.
pub const RETRACT: f64 = 0.5;
/// Gap (mm) kept where a tool face runs exactly along a wall, so that the tool's
/// position lies strictly inside free space instead of on its boundary. Two orders of
/// magnitude below the 1 µm resolution of a CNC axis.
pub const CONTACT_CLEARANCE: f64 = 1e-5;

/// Facing passes across the front face.
///
/// `levels` are the target face positions (z, descending, the last normally 0); the
/// reference point runs at `level + reach` from above the bar to just past the axis,
/// where `reach` is how far the tool extends towards −z from its reference point
/// ([`crate::shape::front_reach`]; the nose radius for a round nose).
#[must_use]
pub fn facing(levels: &[f64], reach: f64, stock_radius: f64, feed: f64, r_end: f64) -> Toolpath {
    let top = stock_radius + reach + CLEARANCE;
    let first = levels.first().copied().unwrap_or(0.0);
    let mut p = Toolpath::new(Zr::new(first + reach + CLEARANCE, top));
    for &z in levels {
        let zc = z + reach;
        p.rapid(Zr::new(zc + RETRACT, top));
        p.rapid(Zr::new(zc, top));
        p.feed(Zr::new(zc, r_end), feed);
        p.feed(Zr::new(zc + RETRACT, r_end + RETRACT), feed);
        p.rapid(Zr::new(zc + RETRACT, top));
    }
    p
}

/// Evenly spaced levels from `from` (exclusive) down to `to` (inclusive), no step
/// larger than `step`.
#[must_use]
pub fn levels(from: f64, to: f64, step: f64) -> Vec<f64> {
    let depth = from - to;
    if depth <= 1e-9 || step <= 0.0 {
        return Vec::new();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (depth / step - 1e-9).ceil().max(1.0) as usize;
    #[allow(clippy::cast_precision_loss)]
    (1..=n)
        .map(|k| from - depth * k as f64 / n as f64)
        .collect()
}

/// Longitudinal roughing (the pattern of a G71 type I cycle): passes along −z at
/// decreasing radius, each from in front of the bar to the obstacle, lifted off at 45°.
///
/// `cs` is the configuration space of the tool among the part grown by the finishing
/// allowance; `stock_radius` the radius of the material still standing; `z_front` the
/// z of the material's front face; `z_limit` the deepest z any pass may reach; `r_min`
/// the lowest reference-point r allowed (the axis plus the nose radius outside; the widest
/// section's radius, negative, for bores, which are planned mirrored, see
/// [`crate::workpiece`]). The
/// nose centre runs at `level + nose_radius`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_turn(
    cs: &ConfigSpace,
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
) -> Toolpath {
    rough_levels(
        cs,
        stock_radius,
        z_front,
        z_limit,
        nose_radius,
        r_min,
        ap,
        feed,
        false,
        true,
        None,
        None,
    )
}

/// [`rough_turn`] for a tool with a holder: `insert` and `holder` are its convex
/// outlines about the reference point, `standing` the material standing before the
/// operation. A pocket behind an obstacle higher than the front passes reach is then
/// roughed from above only where the holder and the rapids clear the stock the passes
/// before left at the obstacle's foot (#299).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_turn_with_holder(
    cs: &ConfigSpace,
    insert: &[Zr],
    holder: &[Vec<Zr>],
    standing: &MultiPolygon<f64>,
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
) -> Toolpath {
    rough_levels(
        cs,
        stock_radius,
        z_front,
        z_limit,
        nose_radius,
        r_min,
        ap,
        feed,
        false,
        true,
        None,
        Some((insert, holder, standing)),
    )
}

/// [`rough_pockets`] for a tool with a holder, as [`rough_turn_with_holder`]: the front
/// levels are taken as cut, the stock checked against is `standing` as the operations
/// before left it.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_pockets_with_holder(
    cs: &ConfigSpace,
    insert: &[Zr],
    holder: &[Vec<Zr>],
    standing: &MultiPolygon<f64>,
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
) -> Toolpath {
    rough_levels(
        cs,
        stock_radius,
        z_front,
        z_limit,
        nose_radius,
        r_min,
        ap,
        feed,
        true,
        true,
        None,
        Some((insert, holder, standing)),
    )
}

/// Transverse roughing (the pattern of a G72 cycle): passes along −x (towards the axis)
/// at decreasing z, each from above the bar down to the obstacle, lifted off at 45°.
///
/// The same generator as [`rough_turn`], run in the transposed configuration space
/// ([`ConfigSpace::transposed`]): a G72 cycle is a G71 cycle with the roles of the axes
/// exchanged (LinuxCNC documentation, "G72 Facing Roughing Cycle": "the same as G71
/// but cuts along the X axis"). `ap` is the axial depth per pass; `z_front`,
/// `stock_radius`, `z_limit` and `r_min` mean what they mean for [`rough_turn`].
/// No holder is modelled beyond what `cs` holds: see [`rough_face_with_holder`].
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_face(
    cs: &ConfigSpace,
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
) -> Toolpath {
    rough_levels(
        &cs.transposed(),
        z_front,
        stock_radius,
        r_min,
        nose_radius,
        z_limit,
        ap,
        feed,
        false,
        false,
        None,
        None,
    )
    .transposed()
}

/// [`rough_face`] for a tool with a holder: each pass also stops where the holder,
/// trailing over the columns the passes before it cut, would meet the stock they left
/// standing ([`Standing`], issue #251), and lifts off at 45° only where the holder
/// clears that stock on the way, else straight up. `cs` holds the part as the insert
/// and the holder must clear it (the holder's swept envelope against the part alone,
/// [`ConfigSpace::with_holder_obstacle`]), `insert` and `holder` the tool's convex
/// outlines about its reference point. Pockets under an overhang (where a vertical
/// line meets the obstacle twice) are left for the contour pass: entering them would
/// sweep the holder sideways over the stock. Returns the passes and the stock they
/// leave standing.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_face_with_holder(
    cs: &ConfigSpace,
    insert: &[Zr],
    holder: &[Vec<Zr>],
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
) -> (Toolpath, Standing) {
    let mut standing = Standing::bar(stock_radius, z_limit - 1.0, z_front, insert, holder);
    let path = rough_levels(
        &cs.transposed(),
        z_front,
        stock_radius,
        r_min,
        nose_radius,
        z_limit,
        ap,
        feed,
        false,
        false,
        Some(&mut standing),
        None,
    )
    .transposed();
    (path, standing)
}

/// Rest roughing: only the pocket passes of [`rough_turn`] (behind an obstacle, entered
/// from above), for a second tool that reaches where the first one's holder did not.
/// The levels the front passes would cut are taken as cut already.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_pockets(
    cs: &ConfigSpace,
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
) -> Toolpath {
    rough_levels(
        cs,
        stock_radius,
        z_front,
        z_limit,
        nose_radius,
        r_min,
        ap,
        feed,
        true,
        true,
        None,
        None,
    )
}

/// A tool's insert and holder outlines and the material standing before its passes.
type ToolStock<'a> = (&'a [Zr], &'a [Vec<Zr>], &'a MultiPolygon<f64>);

/// The passes of [`rough_turn`] (`pockets_only` false) or [`rough_pockets`]. With
/// `front_floor` the front passes stop at the floor the obstacle has just behind the
/// front face (a G71 type I profile, monotonic from its start); without it (the
/// transposed space of [`rough_face`], where the profile's start is the bar's surface
/// and its floor rises towards the axis) every level is tried from the front. With
/// `keep` (transposed space only) each front pass also stops where the holder meets the
/// stock left standing, which the pass then updates ([`rough_face_with_holder`]).
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn rough_levels(
    cs: &ConfigSpace,
    stock_radius: f64,
    z_front: f64,
    z_limit: f64,
    nose_radius: f64,
    r_min: f64,
    ap: f64,
    feed: f64,
    pockets_only: bool,
    front_floor: bool,
    mut keep: Option<&mut Standing>,
    tool: Option<ToolStock<'_>>,
) -> Toolpath {
    let z_start = z_front + nose_radius + CLEARANCE;
    let top = stock_radius + nose_radius + CLEARANCE;
    let mut p = Toolpath::new(Zr::new(z_start, top));
    // the stock the passes leave standing, for the holder of a pocket entered from above
    let mut left = tool
        .filter(|_| keep.is_none())
        .map(|(insert, holder, standing)| Stock::new(standing, insert, holder));
    // The deepest level is where the obstacle stands just behind the front face: as in
    // a G71 cycle, passes step down to the profile's start, and each stops where the
    // profile rises. The stairs left behind (< ap) go with the cleanup contour.
    // The window covers the profile's first element (a chamfer or rounded corner) so
    // that its rounding does not pull the floor below the first diameter.
    let window = 2.0 * nose_radius + 1.0;
    let mut floor = f64::NEG_INFINITY;
    for k in 0..=20 {
        let z = z_front - 1e-6 - window * f64::from(k) / 20.0;
        if let Some(&(lo, _)) = cs.free_intervals_at_z(z, r_min, top).first() {
            floor = floor.max(lo);
        }
    }
    if !floor.is_finite() {
        return p;
    }
    let mut floor = floor.max(r_min) + 1e-6;
    // Pockets behind the front obstacle go deeper: the lowest the tool may stand anywhere
    // along the part, sampled every half millimetre.
    let mut deepest = floor;
    let mut z = z_front;
    while z > z_limit {
        if let Some(&(lo, _)) = cs.free_intervals_at_z(z, r_min, top).first() {
            deepest = deepest.min(lo.max(r_min) + 1e-6);
        }
        z -= 0.5;
    }
    if !front_floor {
        // every level may be open from the front: each pass finds its own end, and a
        // level blocked in front ends the front passes (below)
        // a hair above the deepest point: where that point is a corner of the obstacle
        // (the remnant's front edge), the polygonal nose stands up to ARC_TOLERANCE
        // proud of the flat beside it, and a level on the flat would stop at the corner
        floor = deepest + crate::shape::ARC_TOLERANCE;
    }
    // the lowest level whose pass ran in from the front, and how far: pockets behind
    // an obstacle are entered from above at this height
    let mut clear: Option<(f64, f64)> = None;
    let mut front_open = true;
    // the front's levels as a G71 cycle steps them, then the pockets' below its floor
    let mut all = levels(stock_radius, floor - nose_radius, ap);
    if deepest < floor - 1e-6 {
        let base = all.last().copied().unwrap_or(stock_radius);
        all.extend(levels(base, deepest - nose_radius, ap));
    }
    let mut rc_prev = top;
    // The z spans each level's passes cut (or, for rest roughing, took as cut), top
    // down: a pocket behind an obstacle that stands higher than the front passes
    // reached is entered from above only where every level over it has been cut (#299).
    let mut cut_levels: Vec<(f64, Vec<(f64, f64)>)> = Vec::new();
    for level in all {
        let rc = level + nose_radius;
        let above = std::mem::replace(&mut rc_prev, rc);
        let mut spans: Vec<(f64, f64)> = Vec::new();
        if rc < floor - 1e-9 {
            front_open = false; // below the front's floor only pockets remain
        }
        let intervals = cs.free_intervals_at_r(rc, z_limit, z_start);
        if let Some(s) = keep.as_deref_mut() {
            // transposed: `rc` is the pass's z, the end its r
            let open = |s: &Standing, rc: f64| {
                face_pass_end(cs, s, rc, z_limit, z_start, z_front + nose_radius)
            };
            let end = if front_open { open(s, rc) } else { None };
            if front_open {
                // A wall rises between the last pass and this one (the end jumps by more
                // than a step): first one more pass where the insert just clears the
                // wall, found by bisection, so that no sliver of stock stands against the
                // wall over the insert, where the contour pass would sweep its holder
                // through it.
                let high = end.unwrap_or(z_front + nose_radius);
                if let Some((rp, ep)) = clear.filter(|&(rp, ep)| rp - rc > 1e-3 && high - ep > ap) {
                    let mid = 0.5 * (ep + high);
                    let low = |s: &Standing, m: f64| open(s, m).is_some_and(|e| e < mid);
                    let (mut a, mut b) = (rc, rp); // high at a, low at b
                    for _ in 0..40 {
                        let m = 0.5 * (a + b);
                        if low(s, m) {
                            b = m;
                        } else {
                            a = m;
                        }
                    }
                    if rp - b > 1e-3 {
                        if let Some(z_end) = open(s, b) {
                            face_pass(cs, s, &mut p, b, z_end, z_start, feed);
                            clear = Some((b, z_end));
                        }
                    }
                }
                // the level itself, with the stock the extra pass took
                if let Some(z_end) = open(s, rc) {
                    face_pass(cs, s, &mut p, rc, z_end, z_start, feed);
                    clear = Some((rc, z_end));
                }
            }
            if cs
                .free_intervals_at_r(rc, z_limit, z_start)
                .first()
                .is_none_or(|&(_, hi)| hi < z_start - 1e-9)
            {
                front_open = false;
            }
            // pockets go with the contour pass (see rough_face_with_holder)
            continue;
        }
        for (k, &(lo, hi)) in intervals.iter().enumerate() {
            let z_end = lo.max(z_limit);
            let from_front = k == 0 && hi >= z_start - 1e-9;
            if from_front {
                if !front_open || z_end >= z_front + nose_radius - 1e-6 {
                    continue; // nothing to cut at this level
                }
                if !pockets_only {
                    p.rapid(Zr::new(z_start, rc));
                    p.feed(Zr::new(z_end, rc), feed);
                    retract(cs, &mut p, z_end, rc, feed);
                    p.rapid(Zr::new(z_start, p.end().r));
                }
                clear = Some((rc, z_end));
                spans.push((z_end, z_start));
                continue;
            }
            // A pocket behind an obstacle (G71 type II): from above its +z end, where
            // the tool (holder included) clears the obstacle, down to this level and
            // along it. The levels above have opened the pocket from the front.
            if hi - z_end < 1e-3 {
                continue;
            }
            // a hair inside the interval: its end lies on the obstacle's boundary
            let z_in = hi - 1e-4;
            let down = Zr::new(z_in, rc);
            let from_side = clear.and_then(|(rc_clear, z_clear)| {
                let high = Zr::new(z_in, rc_clear + RETRACT);
                (z_clear <= hi + 1e-9
                    && cs.segment_is_free(Zr::new(z_start, high.r), high)
                    && cs.segment_is_free(high, down))
                .then_some(high)
            });
            if let Some(high) = from_side {
                let enter_at = |shift: f64| {
                    let mut pass = Toolpath::new(p.end());
                    pocket_pass(
                        cs,
                        &mut pass,
                        z_start,
                        Zr::new(z_in - shift, high.r),
                        None,
                        shift,
                        z_end,
                        rc,
                        above,
                        feed,
                        &|_, _| true,
                    );
                    pass
                };
                let mut pass = enter_at(0.0);
                // The configuration space holds the part only. At the obstacle's edge the
                // levels above left a corner over it that the contour pass takes later:
                // where the holder's end would graze that corner (#476), come in a little
                // further on.
                if let Some(s) = left.as_mut() {
                    if !s.clears(&p, &pass) {
                        let further_on = ENTRY_SHIFTS
                            .iter()
                            .filter(|&dz| {
                                let z = z_in - dz;
                                z - z_end > 1e-3
                                    && cs.segment_is_free(Zr::new(z, high.r), Zr::new(z, rc))
                            })
                            .map(|&dz| enter_at(dz))
                            .find(|pass| s.clears(&p, pass));
                        pass = further_on.unwrap_or(pass);
                    }
                }
                p.moves.extend(pass.moves);
                spans.push((z_end, hi));
                continue;
            }
            // Behind an obstacle higher than the front passes reached (no level from
            // the front runs over the pocket): straight down from above the bar, over a
            // column every level above has cut, to just over the level above; out the
            // same way.
            let covered = |z: f64, extra: &[(f64, f64)]| {
                cut_levels
                    .iter()
                    .all(|(_, sp)| sp.iter().any(|&(a, b)| a - 1e-9 <= z && z <= b + 1e-9))
                    && extra.iter().all(|&(a, b)| a - 1e-9 <= z && z <= b + 1e-9)
            };
            let high = Zr::new(z_in, above.min(top - RETRACT) + RETRACT);
            if !covered(z_in, &[])
                || !cs.segment_is_free(Zr::new(z_in, top), high)
                || !cs.segment_is_free(high, down)
            {
                continue;
            }
            let mut pass = Toolpath::new(p.end());
            pocket_pass(
                cs,
                &mut pass,
                z_start,
                high,
                Some(top),
                0.0,
                z_end,
                rc,
                above,
                feed,
                &|ramp, _| covered(ramp.z, &[]),
            );
            // out: straight up where every level over the pass end has been cut, else
            // back along the pass to the way in
            let off = pass.end();
            let up = Zr::new(off.z, top);
            if !(covered(off.z, &[(z_end, hi)]) && cs.segment_is_free(off, up)) {
                pass.rapid(Zr::new(z_in, off.r));
            }
            pass.rapid(Zr::new(pass.end().z, top));
            pass.rapid(Zr::new(z_start, top));
            // the configuration space holds the part only: the holder, trailing towards
            // +z, must also clear the stock the passes before left at the obstacle's foot
            if left.as_mut().is_some_and(|s| !s.clears(&p, &pass)) {
                continue;
            }
            p.moves.extend(pass.moves);
            spans.push((z_end, hi));
        }
        if intervals.first().is_none_or(|&(_, hi)| hi < z_start - 1e-9) {
            front_open = false; // blocked in front: below here only pockets remain
        }
        cut_levels.push((rc, spans));
    }
    p.rapid(Zr::new(z_start, top));
    p
}

/// How much further on (mm) a pocket pass is tried to come in where its holder would graze
/// the corner that the levels above left at the obstacle.
const ENTRY_SHIFTS: [f64; 5] = [0.05, 0.1, 0.2, 0.4, 0.8];

/// The stock longitudinal passes leave standing (no part), to check a candidate pass
/// against as the release gate does ([`crate::simulate::verify_with`]): its holder and
/// its rapids must clear what the moves before it left.
struct Stock {
    material: MultiPolygon<f64>,
    /// moves of the path already taken off `material`
    done: usize,
    insert: Vec<Zr>,
    holder: Vec<Vec<Zr>>,
}

impl Stock {
    fn new(material: &MultiPolygon<f64>, insert: &[Zr], holder: &[Vec<Zr>]) -> Self {
        Self {
            material: material.clone(),
            done: 0,
            insert: insert.to_vec(),
            holder: holder.to_vec(),
        }
    }

    /// `true` when `pass`, run after `p`, keeps its holder and its rapids out of the
    /// stock `p` leaves (within [`crate::plan::COLLISION_DEPTH`]).
    fn clears(&mut self, p: &Toolpath, pass: &Toolpath) -> bool {
        let segs: Vec<_> = p.segments().collect();
        let cut: Vec<Polygon<f64>> = segs[self.done..]
            .iter()
            .filter(|(_, m)| m.kind.cuts())
            .map(|&(a, m)| crate::simulate::sweep(&self.insert, a, m.to))
            .collect();
        if !cut.is_empty() {
            self.material = self.material.difference(&crate::config::union_all(cut));
        }
        self.done = segs.len();
        let none = MultiPolygon(vec![]);
        let (v, _) = crate::simulate::verify_with(
            &self.material,
            &none,
            &none,
            &none,
            &[crate::simulate::Cut {
                outline: self.insert.clone(),
                holder: self.holder.clone(),
                bar: None,
                path: pass.clone(),
                centre: Vec::new(),
            }],
        );
        let tol = crate::plan::COLLISION_DEPTH;
        (v.holder_collision_area <= 1e-6 || v.holder_collision_depth <= tol)
            && (v.rapid_collision_area <= 1e-6 || v.rapid_collision_depth <= tol)
    }
}

/// One pocket pass of [`rough_levels`] (G71 type II): to `high` over the pocket's +z
/// end `high.z` (along `high.r` from the front, or, with `via_top`, along that height
/// above the bar and straight down), ramped in along the obstacle's +z side from the
/// level `above` where that is free, down to the level `rc` and along it to `z_end`,
/// lifted off. Without `via_top` the tool goes back out along `high.r` to the front;
/// with it, the caller takes it out, and the ramp is taken only where `ramp_ok` (from its
/// start to its end) allows it. The ramp starts `shift` further towards −z than the
/// obstacle would let it.
#[allow(clippy::too_many_arguments)]
fn pocket_pass(
    cs: &ConfigSpace,
    p: &mut Toolpath,
    z_start: f64,
    high: Zr,
    via_top: Option<f64>,
    shift: f64,
    z_end: f64,
    rc: f64,
    above: f64,
    feed: f64,
    ramp_ok: &dyn Fn(Zr, Zr) -> bool,
) {
    let z_in = high.z;
    let down = Zr::new(z_in, rc);
    // Ramp in along the obstacle's +z side from the level above, so that the stair the
    // level above left behind its own entry (where the holder, not the insert, kept it
    // off) goes too: a plunge would sweep the holder over it. From above the bar the
    // ramp starts no further out than the way in: the level above was cut over `z_in`
    // only.
    let mut ramp = ramp_start(cs, z_in, rc, above);
    ramp.z -= shift;
    if via_top.is_some() {
        // not from in front of the bar: the way down there is the front's, not over the
        // pocket
        ramp.z = ramp.z.min(z_start);
    }
    let top_of = Zr::new(ramp.z, high.r);
    let (entry, via) = if ramp.z > z_in
        && cs.segment_is_free(top_of, ramp)
        && via_top
            .is_none_or(|t| ramp_ok(ramp, down) && cs.segment_is_free(Zr::new(ramp.z, t), top_of))
    {
        (top_of, Some(ramp))
    } else {
        (high, None)
    };
    if let Some(t) = via_top {
        p.rapid(Zr::new(z_start, t));
        p.rapid(Zr::new(entry.z, t));
    } else {
        p.rapid(Zr::new(z_start, high.r));
    }
    p.rapid(entry);
    if let Some(q) = via {
        p.feed(q, feed);
    }
    p.feed(down, feed);
    p.feed(Zr::new(z_end, rc), feed);
    retract(cs, p, z_end, rc, feed);
    if via_top.is_none() {
        p.rapid(Zr::new(p.end().z, high.r));
        p.rapid(Zr::new(z_start, high.r));
    }
}

/// Where a transverse pass at `rc` (transposed space: the pass's z) ends, coming in
/// from the top: the end of the free stretch from `z_start` down, raised to where the
/// holder clears the standing stock; `None` where that leaves nothing below `z_top`.
fn face_pass_end(
    cs: &ConfigSpace,
    s: &Standing,
    rc: f64,
    z_limit: f64,
    z_start: f64,
    z_top: f64,
) -> Option<f64> {
    let &(lo, hi) = cs.free_intervals_at_r(rc, z_limit, z_start).first()?;
    if hi < z_start - 1e-9 {
        return None;
    }
    let z_end = lo.max(z_limit).max(s.lowest(rc) + CONTACT_CLEARANCE);
    (z_end < z_top - 1e-6).then_some(z_end)
}

/// A transverse pass at `rc` down to `z_end` (transposed space), taken off the
/// standing stock, lifted off at 45° (+z, +r) where the holder clears the stock on the
/// way, else straight up (+r: back along the pass, which is free).
fn face_pass(
    cs: &ConfigSpace,
    s: &mut Standing,
    p: &mut Toolpath,
    rc: f64,
    z_end: f64,
    z_start: f64,
    feed: f64,
) {
    p.rapid(Zr::new(z_start, rc));
    p.feed(Zr::new(z_end, rc), feed);
    s.cut_down_to(rc, z_end);
    let off = Zr::new(z_end + RETRACT, rc + RETRACT);
    if s.clear_moving(rc, z_end, RETRACT) && cs.segment_is_free(Zr::new(z_end, rc), off) {
        p.feed(off, feed);
    } else {
        p.feed(Zr::new(z_end + RETRACT, rc), feed);
    }
    p.rapid(Zr::new(z_start, p.end().r));
}

/// The start of a ramp down to `(z_in, rc)` on the level `above`: the furthest towards
/// +z, within the free stretch of that level over `z_in`, from which the straight way
/// down is free (found by bisection), or right over `z_in`.
fn ramp_start(cs: &ConfigSpace, z_in: f64, rc: f64, above: f64) -> Zr {
    let to = Zr::new(z_in, rc);
    let up = cs
        .free_intervals_at_r(above, z_in - 1e-9, z_in + 1e3)
        .into_iter()
        .find(|&(lo, hi)| lo <= z_in + 1e-9 && hi >= z_in)
        .map_or(z_in, |(_, hi)| hi);
    let (mut a, mut b) = (z_in, up);
    if cs.segment_is_free(Zr::new(b, above), to) {
        return Zr::new(b, above);
    }
    for _ in 0..30 {
        let m = 0.5 * (a + b);
        if cs.segment_is_free(Zr::new(m, above), to) {
            a = m;
        } else {
            b = m;
        }
    }
    Zr::new(a, above)
}

/// Lifts off the end of a pass at 45° where that is free, else straight up.
fn retract(cs: &ConfigSpace, p: &mut Toolpath, z_end: f64, rc: f64, feed: f64) {
    let off = Zr::new(z_end + RETRACT, rc + RETRACT);
    if cs.segment_is_free(Zr::new(z_end, rc), off) {
        p.feed(off, feed);
    } else {
        p.feed(Zr::new(z_end, rc + RETRACT), feed);
    }
}

/// The contour a tool follows along the obstacle boundary, from where it crosses the
/// horizontal line `r_start` on its front side, over the top towards −z, to where it
/// reaches `z_end`.
#[must_use]
pub fn contour_chain(cs: &ConfigSpace, r_start: f64, z_end: f64) -> Option<Vec<Zr>> {
    contour_chain_until(cs, r_start, z_end, f64::INFINITY)
}

/// Like [`contour_chain`], but also ends where the contour rises to `r_stop` (for blind
/// bores, planned mirrored: the contour climbs the hole bottom towards the axis).
#[must_use]
pub fn contour_chain_until(
    cs: &ConfigSpace,
    r_start: f64,
    z_end: f64,
    r_stop: f64,
) -> Option<Vec<Zr>> {
    // the ring and edge where an upward edge crosses r_start furthest towards +z
    let rings = cs.rings();
    let mut best: Option<(usize, usize, f64)> = None;
    for (ri, ring) in rings.iter().enumerate() {
        let n = ring.len();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if a.r < r_start && b.r >= r_start {
                let z = a.z + (b.z - a.z) * (r_start - a.r) / (b.r - a.r);
                if best.is_none_or(|(_, _, bz)| z > bz) {
                    best = Some((ri, i, z));
                }
            }
        }
    }
    let (ri, i0, z0) = best?;
    let ring = &rings[ri];
    let n = ring.len();
    let mut chain = vec![Zr::new(z0, r_start)];
    for k in 1..=n {
        let a = ring[(i0 + k) % n];
        let b = ring[(i0 + k + 1) % n];
        chain.push(a);
        if a.z > z_end && b.z <= z_end {
            let t = (a.z - z_end) / (a.z - b.z);
            chain.push(a.lerp(b, t));
            return Some(chain);
        }
        if a.r < r_stop && b.r >= r_stop {
            let t = (r_stop - a.r) / (b.r - a.r);
            chain.push(a.lerp(b, t));
            return Some(chain);
        }
    }
    None
}

/// Ends a bore's contour (planned mirrored, the bore at `r < 0`) where only the far side of
/// the bore still holds the tool: an insert wider than the tip of a drilled cone reaches past
/// the axis, and from where its heel meets the far wall the contour would turn back out
/// along it. The work comes at the heel from behind there, so nothing may be cut (#463).
/// `near` is the configuration space of the near side (`r ≤ 0`) alone.
#[must_use]
pub fn stop_at_far_wall(near: &ConfigSpace, mut chain: Vec<Zr>) -> Vec<Zr> {
    const DEEPER: f64 = 0.01;
    let far = chain.windows(2).position(|w| {
        let mid = w[0].lerp(w[1], 0.5);
        w[1].z > w[0].z + 1e-9 && !near.contains(Zr::new(mid.z - DEEPER, mid.r))
    });
    if let Some(i) = far {
        chain.truncate(i + 1);
    }
    chain
}

/// Follows `chain` at `feed`: approach from in front at `chain[0].r`, retract upwards at
/// the end, then back to `home`.
#[must_use]
pub fn contour_pass(cs: &ConfigSpace, chain: &[Zr], feed: f64, home: Zr) -> Toolpath {
    let mut p = Toolpath::new(home);
    let Some(&first) = chain.first() else {
        return p;
    };
    let approach = Zr::new(first.z + CLEARANCE, first.r);
    p.rapid(Zr::new(approach.z, home.r));
    p.rapid(approach);
    p.feed(first, feed);
    for q in &chain[1..] {
        p.feed(*q, feed);
    }
    // Leave upwards where the way to the home radius is free. Where it is not (the
    // contour ends under an overhang: the back of a ball, an undercut), back out along
    // the contour just cut, which is free by construction, to the first point from
    // which it is; the start, reached from in front, always is.
    // A bore's flat bottom (planned mirrored) ends past the home radius, at the axis:
    // rising further would cross it, so leave straight out along the axis (#440).
    let end = chain[chain.len() - 1];
    let out = Zr::new(home.z, end.r);
    if end.r > home.r + 1e-9 && out.z > end.z && cs.segment_is_free(end, out) {
        p.feed(Zr::new((end.z + CLEARANCE).min(out.z), end.r), feed);
        p.rapid(out);
        p.rapid(home);
        return p;
    }
    // off the wall, but no further than home: a bar in a narrow bore has the far wall behind
    // it there
    let off = |q: Zr| Zr::new(q.z, (q.r + CLEARANCE).min(home.r).max(q.r));
    let rise = |q: Zr| {
        let off = off(q);
        cs.segment_is_free(q, off) && cs.segment_is_free(off, Zr::new(q.z, home.r))
    };
    let mut at = chain.len() - 1;
    while at > 0 && !rise(chain[at]) {
        at -= 1;
        p.feed(chain[at], feed);
    }
    let last = p.end();
    if at == 0 && !rise(last) {
        // back out the way the tool came in
        p.feed(approach, feed);
        p.rapid(Zr::new(approach.z, home.r));
    } else {
        p.feed(off(last), feed);
        p.rapid(Zr::new(last.z, home.r));
    }
    p.rapid(home);
    p
}

/// Stock (mm) [`face_walls`] leaves on a wall for the contour pass after it: enough that
/// the contour makes the surface, little enough that an edge at κr 93° meets it over
/// about 1 mm. A planning choice, no standard.
const WALL_LEFT: f64 = 0.05;
/// Steepest part of a contour taken as a wall: its advance along the axis per mm of rise.
const WALL_SLOPE: f64 = 0.05;

/// Faces the walls of `chain` whose foot is overloaded, from the home radius down to
/// `foot_left` above the foot, leaving [`WALL_LEFT`].
///
/// A contour pass that runs along the axis into a wall meets the allowance on it with
/// nearly the whole edge at once, an edge at κr 93° standing almost parallel to the wall.
/// Fed along the wall instead, the tool cuts the allowance at its nose (#536). `overloaded`
/// are the positions where the contour pass needs more than the spindle gives. The rapid
/// ends `in_front` of the wall. `None` where
/// no wall is there, or the way to it is not free.
#[must_use]
pub fn face_walls(
    cs: &ConfigSpace,
    chain: &[Zr],
    overloaded: &[Zr],
    foot_left: f64,
    feed: f64,
    home: Zr,
    in_front: f64,
) -> Option<Toolpath> {
    let mut p = Toolpath::new(home);
    let steep =
        |w: &[Zr]| w[1].r > w[0].r && (w[1].z - w[0].z).abs() <= WALL_SLOPE * (w[1].r - w[0].r);
    let mut i = 0;
    while i + 1 < chain.len() {
        let mut e = i;
        while e + 1 < chain.len() && steep(&chain[e..e + 2]) {
            e += 1;
        }
        if e == i {
            i += 1;
            continue;
        }
        let foot = chain[i];
        let wall = &chain[i..=e];
        i = e;
        // the edge meets the wall within the last millimetre before its foot
        let near = |q: &Zr| (q.z - foot.z).abs() <= 1.0 && q.r <= foot.r + foot_left;
        if !overloaded.iter().any(near) {
            continue;
        }
        let at = |r: f64| {
            let w = wall.windows(2).find(|w| r <= w[1].r)?;
            let t = ((r - w[0].r) / (w[1].r - w[0].r)).clamp(0.0, 1.0);
            let q = w[0].lerp(w[1], t);
            Some(Zr::new(q.z + WALL_LEFT, q.r))
        };
        let r_top = wall[wall.len() - 1].r.min(home.r);
        let r_low = foot.r + foot_left;
        if r_top <= r_low + foot_left {
            continue;
        }
        let (Some(top), Some(low)) = (at(r_top), at(r_low)) else {
            continue;
        };
        let mut way = vec![Zr::new(top.z, home.r), top];
        way.extend(
            wall.iter()
                .rev()
                .filter(|q| q.r < top.r - 1e-9 && q.r > low.r + 1e-9)
                .map(|q| Zr::new(q.z + WALL_LEFT, q.r)),
        );
        way.push(low);
        let front = Zr::new((top.z + in_front).min(home.z), home.r);
        let off = low + Zr::new(CLEARANCE, CLEARANCE);
        let out = Zr::new(off.z, home.r.max(off.r));
        let free = cs.segment_is_free(home, front)
            && cs.segment_is_free(front, way[0])
            && way.windows(2).all(|w| cs.segment_is_free(w[0], w[1]))
            && cs.segment_is_free(low, off)
            && cs.segment_is_free(off, out);
        if !free {
            continue;
        }
        p.rapid(front);
        for q in way {
            p.feed(q, feed);
        }
        p.feed(off, feed);
        p.rapid(out);
        p.rapid(Zr::new(out.z, home.r));
        p.rapid(home);
    }
    (!p.moves.is_empty()).then_some(p)
}

/// Roughs what a drill's point left at the bottom of a blind bore (planned mirrored): the
/// passes along the bore stop at the point's mouth, since the front of the bar, wider than
/// the insert, would run into that cone. It goes in steps no higher than the insert stands
/// out before the bar, each fed from the wall to the cone's edge.
///
/// `cone` is what stands inside the drilled hole of radius `r_hole`, on the bore's side
/// (`r < 0`), from `z_top` down; `r_min` the widest section's radius (negative) and `home`
/// where the tool comes from and goes back to.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn rough_floor(
    cs: &ConfigSpace,
    cone: &MultiPolygon<f64>,
    z_top: f64,
    r_hole: f64,
    r_min: f64,
    nose_radius: f64,
    step: f64,
    feed: f64,
    home: Zr,
) -> Toolpath {
    /// the height over the floor cut before at which the tool goes back to the wall
    const OVER: f64 = 0.2;
    let mut p = Toolpath::new(home);
    let c_top = z_top + nose_radius;
    let floor = cs
        .free_intervals_at_r(-r_hole + nose_radius, z_top - 1e4, c_top)
        .first()
        .map(|&(lo, _)| lo);
    let Some(floor) = floor.filter(|lo| *lo < c_top - 1e-6) else {
        return p;
    };
    let mut over = c_top + OVER;
    for zc in levels(c_top, floor + CONTACT_CLEARANCE, step) {
        // the cone's edge at the height of the nose's lowest point
        let slab = cone.intersection(&MultiPolygon(vec![crate::config::rect(
            zc - nose_radius,
            over,
            -1e4,
            0.0,
        )]));
        let edge = slab
            .iter()
            .flat_map(|q| q.exterior().coords())
            .map(|c| c.y)
            .fold(-r_hole, f64::max);
        let free = cs.free_intervals_at_z(zc, r_min - 1.0, 0.0);
        let Some(&(lo, hi)) = free
            .iter()
            .find(|(lo, hi)| *lo < -r_hole + nose_radius && *hi > -r_hole)
        else {
            continue;
        };
        let wall = Zr::new(zc, lo + CONTACT_CLEARANCE);
        let end = Zr::new(zc, edge.min(hi - CONTACT_CLEARANCE));
        let lift = Zr::new(over, wall.r + RETRACT);
        let above = Zr::new(over, wall.r);
        let back = Zr::new(zc + OVER, end.r);
        let from = p.end();
        let start = Zr::new(over, from.r);
        let way = [from, start, lift, above, wall, end, back];
        if end.r <= wall.r || way.windows(2).any(|w| !cs.segment_is_free(w[0], w[1])) {
            continue;
        }
        p.rapid(start);
        p.rapid(lift);
        for q in [above, wall, end, back] {
            p.feed(q, feed);
        }
        over = zc + OVER;
    }
    if p.moves.is_empty() {
        return p;
    }
    p.rapid(Zr::new(p.end().z, home.r));
    p.rapid(home);
    p
}

/// Spindle turns a grooving blade stands at full depth. One closes the floor (a plunge
/// ends on a spiral, one feed high); the second covers the rounding of the posted time
/// and a spindle still settling at its constant surface speed. A planning choice, no
/// standard.
pub const DWELL_REVS: f64 = 2.0;

/// Plunges a blade (grooving) at each z in `positions`, from `r_top` down to the
/// obstacle, retracting fully between plunges. The last plunge dwells at full depth and
/// then sweeps back along the floor over the others, which takes the step of up to one
/// feed each of them left; where no straight way over the floor is free, every plunge
/// dwells instead (#446).
#[must_use]
pub fn plunges(cs: &ConfigSpace, positions: &[f64], r_top: f64, feed: f64) -> Toolpath {
    let mut p = Toolpath::new(Zr::new(positions.first().copied().unwrap_or(0.0), r_top));
    let floor: Vec<Zr> = positions
        .iter()
        .filter_map(|&z| {
            let &(lo, hi) = cs.free_intervals_at_z(z, r_top - 1000.0, r_top).first()?;
            // (blocked above otherwise)
            (hi >= r_top - 1e-9).then(|| Zr::new(z, lo + CONTACT_CLEARANCE))
        })
        .collect();
    let sweep = floor.windows(2).all(|w| cs.segment_is_free(w[1], w[0]));
    for (i, &q) in floor.iter().enumerate() {
        p.rapid(Zr::new(q.z, r_top));
        p.feed(q, feed);
        let last = i + 1 == floor.len();
        if last || !sweep {
            p.dwell(DWELL_REVS);
        }
        if last && sweep {
            for &back in floor[..i].iter().rev() {
                p.feed(back, feed);
            }
        }
        p.rapid(Zr::new(p.end().z, r_top));
    }
    p
}

/// Plunge positions (blade reference z) covering a recess from `z_back` to `z_front`
/// with a blade of `width` and corner radius `rc`, overlapping by 20 %.
#[must_use]
pub fn groove_positions(z_back: f64, z_front: f64, width: f64, rc: f64) -> Vec<f64> {
    let first = z_front - width + rc - CONTACT_CLEARANCE; // +z face on the front wall
    let last = z_back + rc + CONTACT_CLEARANCE; // −z face on the back wall
    if first <= last + 1e-9 {
        return vec![(first + last) / 2.0];
    }
    let span = first - last;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (span / (0.8 * width)).ceil().max(1.0) as usize;
    #[allow(clippy::cast_precision_loss)]
    (0..=n)
        .map(|k| first - span * k as f64 / n as f64)
        .collect()
}

/// Parting off: the blade (reference at the centre of its −z corner, corner radius `rc`)
/// with its +z face on the part's back face `z_back`, plunging from `r_top` to `r_end`,
/// at half feed over the last `slow` mm.
#[must_use]
pub fn part_off(
    z_back: f64,
    width: f64,
    rc: f64,
    r_top: f64,
    r_end: f64,
    feed: f64,
    slow: f64,
) -> Toolpath {
    let z = z_back - width + rc - CONTACT_CLEARANCE;
    let mut p = Toolpath::new(Zr::new(z, r_top));
    p.feed(Zr::new(z, (r_end + slow).min(r_top)), feed);
    p.feed(Zr::new(z, r_end), feed * 0.5);
    p.rapid(Zr::new(z, r_top));
    p
}

/// Drilling along the axis from in front of the face to the deepest free point,
/// pecking every `peck` mm with full retracts (the pattern of a G83 cycle) when the
/// hole is deeper than `peck`. With `dwell` the drill stands [`DWELL_REVS`] turns at the
/// bottom (the pattern of a G82 cycle): its lips end on a spiral like any plunge, and a
/// blind hole keeps that as its floor (#450).
#[must_use]
pub fn drill(
    cs: &ConfigSpace,
    z_front: f64,
    z_limit: f64,
    target: f64,
    peck: f64,
    feed: f64,
    dwell: bool,
) -> Toolpath {
    let z_safe = z_front + CLEARANCE;
    let mut p = Toolpath::new(Zr::new(z_safe, 0.0));
    let deepest = cs
        .free_intervals_at_r(0.0, z_limit, z_safe)
        .first()
        .filter(|(_, hi)| *hi >= z_safe - 1e-9)
        .map_or(z_safe, |(lo, _)| *lo);
    let bottom = target.max(deepest);
    if bottom >= z_front {
        return p;
    }
    let mut z = z_front;
    while z > bottom + 1e-9 {
        let next = (z - peck).max(bottom);
        p.rapid(Zr::new(z + RETRACT.min(z_safe - z), 0.0));
        p.feed(Zr::new(next, 0.0), feed);
        if dwell && next <= bottom + 1e-9 {
            p.dwell(DWELL_REVS);
        }
        p.rapid(Zr::new(z_safe, 0.0));
        z = next;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: closed form n = ⌈Δ/ap⌉ passes of Δ/n each. This is a design choice,
    // not G71's: LinuxCNC's G71 steps by exactly I from the start and leaves the
    // remainder to its contour pass (tests/g71_linuxcnc.rs). Even steps avoid a thin
    // last pass.
    #[test]
    fn levels_are_even() {
        let l = levels(15.0, 10.2, 2.0);
        assert_eq!(l.len(), 3);
        assert!((l[2] - 10.2).abs() < 1e-12);
        assert!((l[0] - 13.4).abs() < 1e-12);
    }
}
