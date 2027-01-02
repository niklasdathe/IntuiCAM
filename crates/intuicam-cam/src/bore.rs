//! Bore intervals and the drill envelope inside them.
//!
//! A stepped bore is a list of cylindrical wall intervals ([`BoreSection`]) joined by
//! shoulders, chamfers and grooves. Drilling and boring are planned and reported per
//! interval instead of for one collapsed diameter.
//!
//! The drill point is the 118° (or other) cone of ISO 5419 / DIN 1412 twist drills; its
//! height follows from the closed form `h = (D/2) / tan(σ/2)`, σ the point angle.

use crate::grid::GridOps;
use geo::{Area, BoundingRect, MultiPolygon};
use intuicam_analysis::TurnProfile;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{Tool, ToolKind};

use crate::config::ConfigSpace;
use crate::ops::CLEARANCE;
use crate::path::Toolpath;

/// How closely sizes read from a model agree with what they stand for (mm).
const MODEL_TOL: f64 = 1e-3;

/// A cylindrical wall interval of the bore: constant radius `radius` between `z_back` and
/// `z_front` (`z_back < z_front`, front face at `z = 0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoreSection {
    /// Front end of the wall (mm).
    pub z_front: f64,
    /// Back end of the wall (mm).
    pub z_back: f64,
    /// Wall radius (mm).
    pub radius: f64,
}

impl BoreSection {
    /// Diameter (mm).
    #[must_use]
    pub fn diameter(&self) -> f64 {
        2.0 * self.radius
    }
}

/// The cylindrical wall intervals of `profile.inner`, front to back: consecutive points
/// of equal radius `r > 0` (within 1 µm) at distinct `z`.
#[must_use]
pub fn bore_sections(profile: &TurnProfile) -> Vec<BoreSection> {
    profile
        .inner
        .windows(2)
        .filter(|w| {
            w[0].r > MODEL_TOL
                && (w[0].r - w[1].r).abs() < MODEL_TOL
                && (w[0].z - w[1].z).abs() > MODEL_TOL
        })
        .map(|w| BoreSection {
            z_front: w[0].z.max(w[1].z),
            z_back: w[0].z.min(w[1].z),
            radius: 0.5 * (w[0].r + w[1].r),
        })
        .collect()
}

/// Height of a drill's point cone, `h = (D/2) / tan(σ/2)` (mm).
#[must_use]
pub fn drill_point_height(diameter: f64, point_angle_deg: f64) -> f64 {
    diameter / 2.0 / (point_angle_deg.to_radians() / 2.0).tan()
}

/// Wall radius of the bore at `z`: the smallest radius of the inner profile's segments
/// covering `z` (at a shoulder the narrower side governs). `None` outside the profile.
#[must_use]
pub fn wall_radius_at(inner: &[Zr], z: f64) -> Option<f64> {
    inner
        .windows(2)
        .filter(|w| z <= w[0].z.max(w[1].z) + 1e-12 && z >= w[0].z.min(w[1].z) - 1e-12)
        .map(|w| {
            let dz = w[1].z - w[0].z;
            if dz.abs() < 1e-12 {
                w[0].r.min(w[1].r)
            } else {
                w[0].r + (w[1].r - w[0].r) * (z - w[0].z) / dz
            }
        })
        .reduce(f64::min)
}

/// Where a boring bar's envelope meets the bore wall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarConflict {
    /// Tip (nose centre) position `z` at which it happens (mm).
    pub z_tip: f64,
    /// Position `z` of the contact along the bar (mm).
    pub z_at: f64,
    /// Radius of the bar's envelope there (mm).
    pub bar_radius: f64,
    /// Wall radius there (mm).
    pub wall_radius: f64,
}

/// Largest radius of a bar part (`(z, r − r_tip)` polygon, as
/// `intuicam_tooling::Tool::boring_bar_parts` returns it) at offset `dz` from the tip, as
/// an absolute radius; `None` when `dz` is outside the part.
fn part_radius_at(part: &[Zr], r_tip: f64, dz: f64) -> Option<f64> {
    let mut best: Option<f64> = None;
    for i in 0..part.len() {
        let (a, b) = (part[i], part[(i + 1) % part.len()]);
        let (lo, hi) = (a.z.min(b.z), a.z.max(b.z));
        if dz < lo - 1e-9 || dz > hi + 1e-9 {
            continue;
        }
        let r = if (b.z - a.z).abs() < 1e-12 {
            a.r.max(b.r)
        } else {
            a.r + (b.r - a.r) * (dz - a.z) / (b.z - a.z)
        };
        best = Some(best.map_or(r, |m| m.max(r)));
    }
    best.map(|r| r + r_tip)
}

/// First place where a bar's radial envelope `parts` (nose centre at radius `r_tip`,
/// tip at `z_tip`; the polygons' `z` is measured from the tip) reaches beyond the bore
/// wall `inner`: the envelope's radius, a piecewise linear function of `z`, is compared
/// with the wall radius ([`wall_radius_at`], the narrower side at a shoulder) at every
/// vertex of either, where the difference of the two has its extremes. `None` when the
/// bar clears the wall, or lies outside the profile.
#[must_use]
pub fn bar_wall_conflict(
    inner: &[Zr],
    parts: &[Vec<Zr>],
    r_tip: f64,
    z_tip: f64,
) -> Option<BarConflict> {
    let mut worst: Option<(f64, BarConflict)> = None;
    for part in parts.iter().filter(|p| p.len() >= 3) {
        let (zmin, zmax) = part
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| {
                (m.0.min(p.z), m.1.max(p.z))
            });
        let mut at: Vec<f64> = part.iter().map(|p| z_tip + p.z).collect();
        at.extend(
            inner
                .iter()
                .map(|q| q.z)
                .filter(|&z| z > z_tip + zmin && z < z_tip + zmax),
        );
        for z in at {
            let (Some(w), Some(bar)) = (
                wall_radius_at(inner, z),
                part_radius_at(part, r_tip, z - z_tip),
            ) else {
                continue;
            };
            let excess = bar - w;
            if excess > 1e-9 && worst.is_none_or(|(e, _)| excess > e) {
                worst = Some((
                    excess,
                    BarConflict {
                        z_tip,
                        z_at: z,
                        bar_radius: bar,
                        wall_radius: w,
                    },
                ));
            }
        }
    }
    worst.map(|(_, c)| c)
}

/// The first of `sections` (front to back) in which `bar`, finishing the wall with its
/// nose centre a nose radius `nose_radius` inside it, would meet the wall of `inner`,
/// with the conflict. The tip is tried along the section (0.5 mm steps, both ends
/// 1 µm inside) down to `z_floor`; the bar's envelope is
/// `intuicam_tooling::Tool::boring_bar_parts`, so a bar or head that stands out beyond
/// the tip (the head's far corner is `hypot(x, h/2)`, not `x`) is caught where a
/// narrower section or neck cannot take it. A tool without a known body has no
/// envelope and is not rejected here: its limit is the library's minimum bore.
#[must_use]
pub fn bar_section_conflict(
    bar: &Tool,
    nose_radius: f64,
    inner: &[Zr],
    sections: &[BoreSection],
    z_floor: f64,
) -> Option<(BoreSection, BarConflict)> {
    for s in sections {
        let r_tip = s.radius - nose_radius;
        let parts = bar.boring_bar_parts(r_tip);
        if parts.is_empty() {
            continue;
        }
        let z_back = s.z_back.max(z_floor) + 1e-6;
        let z_front = s.z_front - 1e-6;
        if z_back > z_front {
            continue;
        }
        let mut z = z_front;
        loop {
            if let Some(c) = bar_wall_conflict(inner, &parts, r_tip, z) {
                return Some((*s, c));
            }
            if z <= z_back {
                break;
            }
            z = (z - 0.5).max(z_back);
        }
    }
    None
}

/// `true` when the internal grooving bar `tool` (corner radius `rc`) reaches a groove's
/// floor radius `r_floor` at every plunge position `at` (its reference point's `z`): the
/// bore in front of the groove is at least the bar's smallest one, and its body
/// (`intuicam_tooling::Tool::boring_bar_parts`), standing at the floor, clears the finished
/// wall `inner`, so it is no wider than the bore and reaches no deeper than its neck. A bar
/// without a known body is held to its smallest bore alone.
#[must_use]
pub fn groove_bar_fits(tool: &Tool, rc: f64, inner: &[Zr], at: &[f64], r_floor: f64) -> bool {
    let ToolKind::Grooving {
        internal: true,
        min_bore_diameter,
        ..
    } = tool.kind
    else {
        return false;
    };
    let deepest = at.iter().copied().fold(f64::INFINITY, f64::min);
    let narrowest = inner
        .iter()
        .filter(|q| q.z >= deepest - 1e-6)
        .map(|q| q.r)
        .fold(f64::INFINITY, f64::min);
    let r_tip = r_floor - rc;
    let parts = tool.boring_bar_parts(r_tip);
    2.0 * narrowest >= min_bore_diameter - 1e-9
        && at
            .iter()
            .all(|&z| bar_wall_conflict(inner, &parts, r_tip, z).is_none())
}

/// The room (mm) a bar has in a bore of radius `r` with its tip on the wall: from its back,
/// as deep as it goes in (`reach` mm behind the tip), to the far wall. Closed form: the bar
/// is as wide as its plan from the tip to the back; a bar `2h` high that is not round meets
/// the far wall with its top edge, where the bore is `√(r² − h²)` from the axis. `None` for
/// a tool without a known bar.
#[must_use]
pub fn bar_room(tool: &Tool, r: f64, reach: f64) -> Option<f64> {
    let half_height = tool.bar_half_height()?;
    let mut back = 0.0_f64;
    for part in tool.holder_parts() {
        for (i, a) in part.iter().enumerate() {
            let b = part[(i + 1) % part.len()];
            if a.z < reach {
                back = back.max(a.r);
            }
            if (a.z < reach) != (b.z < reach) {
                back = back.max(a.r + (b.r - a.r) * (reach - a.z) / (b.z - a.z));
            }
        }
    }
    let far = (r * r - half_height * half_height).max(0.0).sqrt();
    Some(r + far - tool.nose_radius() - back)
}

/// How far (mm) the tip of a bar pulls back from the wall of a bore of radius `r` it goes
/// `reach` mm into: [`CLEARANCE`], or half its room ([`bar_room`]) in a narrow one, so that
/// its back stays as far from the far wall. What of the bar is too wide for the bore (the
/// sleeve it is held in) stays in front of it and does not count.
#[must_use]
pub fn bar_lift(tool: &Tool, r: f64, reach: f64) -> f64 {
    if tool.bar_half_height().is_none() {
        return CLEARANCE;
    }
    let parts = tool.holder_parts();
    let steps = parts.iter().flatten().map(|p| p.z).filter(|z| *z < reach);
    let mut depths: Vec<f64> = steps.chain([reach]).collect();
    depths.sort_by(|a, b| b.total_cmp(a));
    depths
        .into_iter()
        .filter_map(|s| bar_room(tool, r, s))
        .find(|room| *room > 0.0)
        .map_or(0.0, |room| (room / 2.0).min(CLEARANCE))
}

/// Smallest leftover (mm²) in a bore interval that is worth a rest operation: below it
/// the standing material is boolean noise at the wall, not a corner.
const CORNER_AREA_MIN: f64 = 5e-3;

/// Smallest area (mm²) of a 0.25 mm slab of a leftover that counts as material.
const SLAB_AREA_MIN: f64 = 1e-3;

/// A piece of material left standing in a bore interval, as its box `(z_min, z_max,
/// r_min, r_max)` in `(z, r)` with `r` the radius.
pub type ResidualBox = [f64; 4];

/// The thin leftovers in the bore `sections` (not those in `skip`, `(z_back, z_front)`
/// pairs, such as grooves): connected pieces of `standing` inside an interval's cylinder
/// that are larger than a boolean sliver and reach no deeper than `max_depth` into the
/// part to `keep` (the finishing allowance). That is what a nose radius leaves in a
/// concave corner, `r²(1 − π/4)` at a square shoulder (closed form: the square of side
/// `r` minus the quarter circle tangent to both walls).
#[must_use]
pub fn corner_residuals(
    standing: &MultiPolygon<f64>,
    sections: &[BoreSection],
    skip: &[(f64, f64)],
    keep: &MultiPolygon<f64>,
    max_depth: f64,
) -> Vec<ResidualBox> {
    let mut out = Vec::new();
    for s in sections {
        if skip
            .iter()
            .any(|&(b, f)| (s.z_back - b).abs() < MODEL_TOL && (s.z_front - f).abs() < MODEL_TOL)
        {
            continue;
        }
        let interval = MultiPolygon(vec![crate::config::rect(
            s.z_back, s.z_front, 0.0, s.radius,
        )]);
        for poly in standing.intersection(&interval).0 {
            if poly.unsigned_area() <= CORNER_AREA_MIN {
                continue;
            }
            let piece = MultiPolygon(vec![poly]);
            if crate::simulate::leftover_depth(&piece, keep) > max_depth {
                continue;
            }
            // a piece can be joined by hair-thin filaments along the wall (boolean
            // noise) that would stretch its box over the whole bore: keep only the slabs
            // of 0.25 mm in z that hold material
            let Some(b) = piece.bounding_rect() else {
                continue;
            };
            let step = 0.25_f64.max((b.max().x - b.min().x) / 400.0);
            let mut z = b.min().x;
            while z < b.max().x {
                let slab = MultiPolygon(vec![crate::config::rect(
                    z,
                    z + step,
                    b.min().y - 1.0,
                    b.max().y + 1.0,
                )]);
                let part = piece.intersection(&slab);
                if part.unsigned_area() > SLAB_AREA_MIN {
                    if let Some(c) = part.bounding_rect() {
                        out.push([c.min().x, c.max().x, c.min().y, c.max().y]);
                    }
                }
                z += step;
            }
        }
    }
    out
}

/// A rest pass along `chain` (the contour of a tool in `cs`, planned mirrored so that the
/// wall radius is `−r`): feeds only where the tool is within `margin` of one of the
/// `boxes`, and goes in and out of each such stretch from the home radius over a free
/// way, instead of following the whole contour through air. Falls back to the whole
/// contour pass where a stretch has no free way out.
#[must_use]
pub fn rest_pass(
    cs: &ConfigSpace,
    chain: &[Zr],
    boxes: &[ResidualBox],
    margin: f64,
    feed: f64,
    home: Zr,
) -> Toolpath {
    let near = |q: Zr| {
        let r = -q.r;
        boxes.iter().any(|b| {
            q.z >= b[0] - margin && q.z <= b[1] + margin && r >= b[2] - margin && r <= b[3] + margin
        })
    };
    // no further off the wall than home, as in `contour_pass`
    let off = |q: Zr| Zr::new(q.z, (q.r + CLEARANCE).min(home.r).max(q.r));
    let rise = |q: Zr| {
        let off = off(q);
        cs.segment_is_free(q, off) && cs.segment_is_free(off, Zr::new(q.z, home.r))
    };
    let whole = || crate::ops::contour_pass(cs, chain, feed, home);
    // the contour's straight edges can be long: split them (on the same line) so that
    // where the tool comes near the corners is resolved to 0.5 mm
    let mut dense: Vec<Zr> = Vec::new();
    for (k, &q) in chain.iter().enumerate() {
        if let Some(&prev) = k.checked_sub(1).and_then(|k| chain.get(k)) {
            let len = ((q.z - prev.z).powi(2) + (q.r - prev.r).powi(2)).sqrt();
            let m = (len / 0.5).ceil().max(1.0) as usize;
            dense.extend((1..m).map(|i| prev.lerp(q, i as f64 / m as f64)));
        }
        dense.push(q);
    }
    let chain = &dense[..];
    let n = chain.len();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < n {
        if !near(chain[i]) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j + 1 < n && near(chain[j + 1]) {
            j += 1;
        }
        let (mut a, mut b) = (i, j);
        while a > 0 && !rise(chain[a]) {
            a -= 1;
        }
        while b + 1 < n && !rise(chain[b]) {
            b += 1;
        }
        if !rise(chain[a]) || !rise(chain[b]) {
            return whole();
        }
        match runs.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => runs.push((a, b)),
        }
        i = j + 1;
    }
    let mut p = Toolpath::new(home);
    for (a, b) in runs {
        p.rapid(Zr::new(chain[a].z, home.r));
        p.rapid(off(chain[a]));
        for q in &chain[a..=b] {
            p.feed(*q, feed);
        }
        p.feed(off(chain[b]), feed);
        p.rapid(Zr::new(chain[b].z, home.r));
    }
    if !p.moves.is_empty() {
        p.rapid(home);
    }
    p
}

/// Deepest tip `z` (≤ 0) a drill of `diameter` and `point_angle_deg` reaches along the
/// axis with its envelope (cylinder of radius `D/2` above `tip + h`, cone below) inside
/// the bore wall `inner` at every `z`; `f64::NEG_INFINITY` when no part of the wall
/// narrows below the drill.
///
/// At depth `z` the cone's radius is `R (z − t)/h` for tip `t`; it stays inside the wall
/// `w(z) < R` when `t ≥ z − h·w(z)/R`. The bound is linear between profile vertices, so
/// its maximum is at a vertex or where the wall crosses `R`.
#[must_use]
pub fn drill_reach_z(inner: &[Zr], diameter: f64, point_angle_deg: f64) -> f64 {
    let big_r = diameter / 2.0;
    let h = drill_point_height(diameter, point_angle_deg);
    let bound = |z: f64, w: f64| z - h * w / big_r;
    let mut deepest = f64::NEG_INFINITY;
    for q in inner.iter().filter(|q| q.z <= 1e-12) {
        let Some(w) = wall_radius_at(inner, q.z) else {
            continue;
        };
        if w < big_r - 1e-12 {
            deepest = deepest.max(bound(q.z, w));
        }
    }
    // where the wall crosses R: the limit of the bound from the narrower side
    for s in inner.windows(2) {
        let (a, b) = (s[0], s[1]);
        if (a.r < big_r) != (b.r < big_r) && (a.z - b.z).abs() > 1e-12 {
            let z = a.z + (b.z - a.z) * (big_r - a.r) / (b.r - a.r);
            if z <= 1e-12 {
                deepest = deepest.max(bound(z, big_r));
            }
        }
    }
    deepest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner(pts: &[(f64, f64)]) -> Vec<Zr> {
        pts.iter().map(|&(z, r)| Zr::new(z, r)).collect()
    }

    // Reference: closed form h = (D/2)/tan(σ/2) for a cone of half-angle σ/2 = 59°
    // (DIN 1412 / ISO 5419 point angle 118°): Ø12 → 6/tan 59° = 3.6051 mm.
    #[test]
    fn point_height_is_closed_form() {
        let h = drill_point_height(12.0, 118.0);
        assert!((h - 6.0 / 59f64.to_radians().tan()).abs() < 1e-12);
        assert!((h - 3.6051).abs() < 1e-4);
    }

    // Reference: analytic geometry. A Ø18 drill (R = 9) in a bore of r = 11.188 that
    // narrows to r = 8 at z = −19: the cone touches the shoulder corner (−19, 8) when
    // its radius there is 8, i.e. tip at −19 − 8/tan(59°) = −23.807.
    #[test]
    fn drill_stops_at_the_analytic_shoulder_depth() {
        let w = inner(&[
            (0.0, 12.0),
            (-0.81, 11.188),
            (-16.0, 11.188),
            (-16.0, 12.25),
            (-19.0, 12.25),
            (-19.0, 8.0),
            (-30.0, 8.0),
        ]);
        let t = drill_reach_z(&w, 18.0, 118.0);
        let expected = -19.0 - 8.0 / 59f64.to_radians().tan();
        assert!((t - expected).abs() < 1e-9, "{t} vs {expected}");
        assert!((expected + 23.807).abs() < 1e-3);
        // full diameter ends h above the tip: at −18.4, short of the shoulder
        let full = t + drill_point_height(18.0, 118.0);
        assert!(full > -19.0);
        // the matching Ø16 drill goes through the Ø16 passage
        assert_eq!(drill_reach_z(&w, 16.0, 118.0), f64::NEG_INFINITY);
    }

    // Reference: analytic. A Ø12 drill in a Ø12 blind bore ending in a 118° cone reaches
    // the cone's apex: the envelope coincides with the wall (collar shaft drawing).
    #[test]
    fn matching_drill_reaches_the_apex_of_a_drilled_bottom() {
        let h = drill_point_height(12.0, 118.0);
        let w = inner(&[(0.0, 6.0), (-10.0, 6.0), (-10.0 - h, 0.0)]);
        let t = drill_reach_z(&w, 12.0, 118.0);
        assert!((t - (-10.0 - h)).abs() < 1e-9, "{t}");
    }

    // Reference: definition of a cylindrical wall interval (ISO 14649-12 `round_hole`
    // style features are not defined for stepped bores; unverified): equal radius at
    // distinct z.
    #[test]
    fn sections_are_the_cylindrical_walls() {
        let p = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![],
            inner: inner(&[
                (0.0, 12.0),
                (-0.8, 11.0),
                (-16.0, 11.0),
                (-16.0, 12.25),
                (-19.0, 12.25),
                (-19.0, 8.0),
                (-30.0, 8.0),
            ]),
            length: 30.0,
            max_radius: 18.0,
            through_bore: true,
            back_inner: Vec::new(),
            warnings: vec![],
        };
        let s = bore_sections(&p);
        assert_eq!(s.len(), 3);
        assert!((s[0].radius - 11.0).abs() < 1e-12 && (s[0].z_back + 16.0).abs() < 1e-12);
        assert!((s[1].radius - 12.25).abs() < 1e-12);
        assert!((s[2].radius - 8.0).abs() < 1e-12 && (s[2].z_front + 19.0).abs() < 1e-12);
    }
}
