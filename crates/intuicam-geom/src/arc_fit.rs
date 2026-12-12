//! Circular arcs fitted to polylines of the lathe half-plane.
//!
//! A run of short segments that lies on a circle within a tolerance is replaced by one
//! arc, so that a post-processor can write it as one circular interpolation (ISO 6983-1
//! `G02`/`G03`). Directions are as seen with `z` to the right and `r` up, which is the
//! view from +Y in the right-handed ISO 841 frame of a lathe: the view in which `G02`
//! (clockwise) and `G03` (counter-clockwise) are defined for the ZX plane (`G18`).
//! LinuxCNC's interpreter agrees: it reports `G02` in that plane with rotation −1
//! (`intuicam-post/tests/post.rs`).

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use crate::lathe::{point_segment_distance, Zr};

/// A circular arc from `start` to `end` about `centre`, shorter than a full turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arc {
    /// First point.
    pub start: Zr,
    /// Last point.
    pub end: Zr,
    /// Centre of the circle.
    pub centre: Zr,
    /// Counter-clockwise with `z` to the right and `r` up (`G03`); clockwise is `G02`.
    pub ccw: bool,
}

impl Arc {
    /// Radius, measured to the start point.
    #[must_use]
    pub fn radius(&self) -> f64 {
        self.start.distance(self.centre)
    }

    /// Angle swept from start to end (radians, in `(0, 2π)`).
    #[must_use]
    pub fn sweep(&self) -> f64 {
        let a = |p: Zr| (p.r - self.centre.r).atan2(p.z - self.centre.z);
        let d = (a(self.end) - a(self.start)).rem_euclid(TAU);
        if self.ccw {
            d
        } else {
            (TAU - d).rem_euclid(TAU)
        }
    }

    /// The point at fraction `t` (0 to 1) of the sweep.
    #[must_use]
    pub fn point_at(&self, t: f64) -> Zr {
        let a0 = (self.start.r - self.centre.r).atan2(self.start.z - self.centre.z);
        let s = if self.ccw { 1.0 } else { -1.0 };
        let a = a0 + s * t * self.sweep();
        self.centre + Zr::new(a.cos(), a.sin()) * self.radius()
    }
}

/// A piece of a fitted polyline: a straight segment or an arc, each to its end point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece {
    /// A straight segment to this point.
    Line(Zr),
    /// An arc (its `end` is where the piece ends).
    Arc(Arc),
}

impl Piece {
    /// Where the piece ends.
    #[must_use]
    pub fn end(&self) -> Zr {
        match self {
            Self::Line(p) => *p,
            Self::Arc(a) => a.end,
        }
    }
}

/// Fewest segments an arc replaces: three points always lie on a circle, so an arc over
/// two segments would say nothing about the shape.
pub const MIN_SEGMENTS: usize = 3;

/// The circle through three points (centre, radius), or `None` if they are collinear.
///
/// Reference: the circumcentre in closed form, with `a` moved to the origin:
/// `U = ((c_r |b|² − b_r |c|²), (b_z |c|² − c_z |b|²)) / (2 b × c)`.
#[must_use]
pub fn circle_through(a: Zr, b: Zr, c: Zr) -> Option<(Zr, f64)> {
    let (b, c) = (b - a, c - a);
    let d = 2.0 * b.cross(c);
    let scale = b.length() * c.length();
    if d.abs() <= 1e-12 * scale.max(1e-300) {
        return None;
    }
    let (b2, c2) = (b.dot(b), c.dot(c));
    let u = Zr::new((c.r * b2 - b.r * c2) / d, (b.z * c2 - c.z * b2) / d);
    Some((a + u, u.length()))
}

/// The largest radial distance between a polyline and a circle: over each segment the
/// distance from the centre is convex, so its extremes are at the ends or at the point
/// nearest the centre.
#[must_use]
pub fn radial_deviation(points: &[Zr], centre: Zr, radius: f64) -> f64 {
    let mut dev = points
        .iter()
        .map(|p| (p.distance(centre) - radius).abs())
        .fold(0.0, f64::max);
    for w in points.windows(2) {
        let near = point_segment_distance(centre, w[0], w[1]);
        dev = dev.max((near - radius).abs());
    }
    dev
}

/// [`radial_deviation`] for many circles over the same polyline: the segments'
/// directions and squared lengths are worked out once, and distances use `sqrt` of the
/// squared length (the points are millimetres, far from overflow), which is what makes
/// the centre search below cheap.
struct Polyline<'a> {
    points: &'a [Zr],
    /// `(b − a, |b − a|²)` of every segment.
    segments: Vec<(Zr, f64)>,
}

impl<'a> Polyline<'a> {
    fn new(points: &'a [Zr]) -> Self {
        let segments = points
            .windows(2)
            .map(|w| {
                let ab = w[1] - w[0];
                (ab, ab.dot(ab))
            })
            .collect();
        Self { points, segments }
    }

    /// The largest radial distance between the polyline and the circle, as
    /// [`radial_deviation`]: at the vertices, and at each segment's point nearest the
    /// centre (the distance from the centre is convex along a segment).
    fn deviation(&self, centre: Zr, radius: f64) -> f64 {
        let dist = |p: Zr| {
            let d = p - centre;
            d.dot(d).sqrt()
        };
        let mut dev = self
            .points
            .iter()
            .map(|&p| (dist(p) - radius).abs())
            .fold(0.0, f64::max);
        for (k, &(ab, l2)) in self.segments.iter().enumerate() {
            if l2 <= 0.0 {
                continue;
            }
            let a = self.points[k];
            let t = (centre - a).dot(ab) / l2;
            // the nearest point is an end unless it falls inside the segment, and the
            // ends are counted above
            if t > 0.0 && t < 1.0 {
                dev = dev.max((dist(a + ab * t) - radius).abs());
            }
        }
        dev
    }
}

/// The circle through the first and last of `points` that keeps closest to all of
/// them: its centre lies on the two ends' perpendicular bisector (an arc must start and
/// end exactly there), at the place with the least [`radial_deviation`], found by
/// golden-section search (Kiefer 1953) between the circles through the ends and each
/// inner point. The golden section reuses one of its two probes on every step, so it
/// needs about 0.42 times the evaluations of a ternary search to the same width.
fn best_centre(points: &[Zr]) -> Option<(Zr, f64)> {
    let (a, b) = (points[0], points[points.len() - 1]);
    let ab = b - a;
    let len = ab.length();
    if len <= 1e-12 {
        return None;
    }
    let mid = (a + b) * 0.5;
    let n = Zr::new(-ab.r, ab.z) * (1.0 / len);
    let ts: Vec<f64> = points[1..points.len() - 1]
        .iter()
        .filter_map(|&p| circle_through(a, p, b))
        .map(|(c, _)| (c - mid).dot(n).clamp(-1e6, 1e6))
        .collect();
    let lo = ts.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = ts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !lo.is_finite() {
        return None;
    }
    let circle = |t: f64| {
        let c = mid + n * t;
        (c, c.distance(a))
    };
    let line = Polyline::new(points);
    let dev = |t: f64| {
        let (c, r) = circle(t);
        line.deviation(c, r)
    };
    // 1/φ, φ the golden ratio
    let inv_phi = (5f64.sqrt() - 1.0) / 2.0;
    let (mut lo, mut hi) = (lo, hi);
    let mut t1 = hi - inv_phi * (hi - lo);
    let mut t2 = lo + inv_phi * (hi - lo);
    let (mut d1, mut d2) = (dev(t1), dev(t2));
    for _ in 0..300 {
        if hi - lo <= 1e-12 * (1.0 + hi.abs()) {
            break;
        }
        if d1 <= d2 {
            hi = t2;
            t2 = t1;
            d2 = d1;
            t1 = hi - inv_phi * (hi - lo);
            d1 = dev(t1);
        } else {
            lo = t1;
            t1 = t2;
            d1 = d2;
            t2 = lo + inv_phi * (hi - lo);
            d2 = dev(t2);
        }
    }
    Some(circle(0.5 * (lo + hi)))
}

enum Fit {
    Arc(Arc),
    /// Within the tolerance of the chord: a line does as well.
    Straight,
    /// Turns steadily round a centre but strays beyond the tolerance: a longer run,
    /// ending elsewhere, may still fit.
    Off,
    /// Not an arc's shape.
    No,
}

/// An arc through all `points` (at least `MIN_SEGMENTS + 1`), within `tol` of them,
/// whose chord is at least `min_chord` long.
fn arc_of(points: &[Zr], tol: f64, min_chord: f64) -> Fit {
    let n = points.len();
    let (a, m, b) = (points[0], points[n / 2], points[n - 1]);
    if a.distance(b) < min_chord {
        return Fit::Off;
    }
    if points
        .iter()
        .all(|p| point_segment_distance(*p, a, b) <= tol)
    {
        return Fit::Straight;
    }
    let Some((centre, radius)) = best_centre(points) else {
        return Fit::No;
    };
    if radius <= tol {
        return Fit::No;
    }
    let ccw = (m - a).cross(b - m) > 0.0;
    let s = if ccw { 1.0 } else { -1.0 };
    let angle = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
    let mut sweep = 0.0;
    for w in points.windows(2) {
        let mut d = angle(w[1]) - angle(w[0]);
        if d <= -PI {
            d += TAU;
        } else if d > PI {
            d -= TAU;
        }
        let d = s * d;
        // every step goes forward round the circle, by less than a quarter turn
        if d <= 0.0 || d >= FRAC_PI_2 {
            return Fit::No;
        }
        sweep += d;
    }
    if sweep >= TAU - 1e-9 {
        return Fit::No;
    }
    if radial_deviation(points, centre, radius) > tol {
        return Fit::Off;
    }
    Fit::Arc(Arc {
        start: a,
        end: b,
        centre,
        ccw,
    })
}

/// Replaces runs of segments of the polyline `points` that lie within `tol` of a circle
/// by arcs, greedily from the start: each arc is as long as it can be. Points closer
/// than 1 nm to the one before are dropped. Every arc stays within `tol` (radially) of
/// the segments it replaces, covers at least [`MIN_SEGMENTS`] of them and has a chord of
/// at least `min_chord` (so that rounding its words cannot close it to a full circle).
#[must_use]
pub fn fit_arcs(points: &[Zr], tol: f64, min_chord: f64) -> Vec<Piece> {
    let mut pts: Vec<Zr> = Vec::with_capacity(points.len());
    for &p in points {
        if pts.last().is_none_or(|q: &Zr| q.distance(p) > 1e-9) {
            pts.push(p);
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < pts.len() {
        let mut best = None;
        let mut j = i + MIN_SEGMENTS;
        while j < pts.len() {
            match arc_of(&pts[i..=j], tol, min_chord) {
                Fit::Arc(a) => best = Some((j, a)),
                Fit::Straight | Fit::Off => {}
                Fit::No => break,
            }
            j += 1;
        }
        if let Some((j, a)) = best {
            out.push(Piece::Arc(a));
            i = j;
        } else {
            out.push(Piece::Line(pts[i + 1]));
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_circle(c: Zr, r: f64, from: f64, to: f64, n: usize) -> Vec<Zr> {
        (0..=n)
            .map(|i| {
                let a = from + (to - from) * i as f64 / n as f64;
                c + Zr::new(a.cos(), a.sin()) * r
            })
            .collect()
    }

    // Reference: `radial_deviation`, the plain evaluation the faster one replaces (the
    // previous version is the known working implementation, CLAUDE.md rule 1).
    #[test]
    fn the_cached_deviation_equals_the_plain_one() {
        let pts: Vec<Zr> = (0..40)
            .map(|i| {
                let a = 0.1 * f64::from(i);
                Zr::new(3.0 * a.cos() + 0.01 * (7.0 * a).sin(), 3.0 * a.sin() - 5.0)
            })
            .collect();
        let line = Polyline::new(&pts);
        for (c, r) in [
            (Zr::new(0.0, -5.0), 3.0),
            (Zr::new(0.4, -4.0), 2.0),
            (Zr::new(10.0, 10.0), 1.0),
            (Zr::new(-2.0, -5.5), 4.5),
        ] {
            let (fast, plain) = (line.deviation(c, r), radial_deviation(&pts, c, r));
            assert!(
                (fast - plain).abs() <= 1e-12 * plain.max(1.0),
                "{fast} vs {plain}"
            );
        }
    }

    // Reference: closed form. Points on a circle through both ends: the best centre is
    // that circle's centre, whichever side the search starts from.
    #[test]
    fn best_centre_finds_the_circle() {
        for (c, r) in [(Zr::new(1.0, 2.0), 5.0), (Zr::new(-40.0, 3.0), 120.0)] {
            let pts = on_circle(c, r, 0.2, 1.1, 25);
            let (centre, radius) = best_centre(&pts).expect("a circle");
            assert!(centre.distance(c) < 1e-6 * r && (radius - r).abs() < 1e-6 * r);
        }
    }

    #[test]
    fn circumcentre_of_a_right_triangle_is_the_hypotenuse_midpoint() {
        // Reference: Thales's theorem
        let (c, r) =
            circle_through(Zr::new(0.0, 0.0), Zr::new(4.0, 0.0), Zr::new(4.0, 3.0)).unwrap();
        assert!(c.distance(Zr::new(2.0, 1.5)) < 1e-12 && (r - 2.5).abs() < 1e-12);
        assert!(circle_through(Zr::new(0.0, 0.0), Zr::new(1.0, 1.0), Zr::new(2.0, 2.0)).is_none());
    }

    #[test]
    fn points_on_a_circle_become_one_arc() {
        // Reference: the circle the points were sampled from (closed form)
        let c = Zr::new(-12.0, 7.5);
        for (from, to, ccw) in [(-1.0, 0.6, true), (2.5, 0.3, false), (0.0, 3.0, true)] {
            let p = on_circle(c, 2.0, from, to, 17);
            // inscribed chords stand the sagitta r (1 − cos(θ/2)) inside the circle
            let step = f64::abs(to - from) / 17.0;
            let pieces = fit_arcs(&p, 2.0 * (1.0 - (step / 2.0).cos()) + 1e-9, 0.0);
            assert_eq!(pieces.len(), 1, "{pieces:?}");
            let Piece::Arc(a) = pieces[0] else { panic!() };
            assert!(a.centre.distance(c) < 1e-6 && (a.radius() - 2.0).abs() < 1e-9);
            assert_eq!(a.ccw, ccw);
            assert!((a.sweep() - f64::abs(to - from)).abs() < 1e-9);
            assert!(
                a.point_at(0.5).distance(
                    c + Zr::new(((from + to) / 2.0).cos(), ((from + to) / 2.0).sin()) * 2.0
                ) < 1e-9
            );
        }
    }

    #[test]
    fn a_rounded_corner_is_line_arc_line() {
        // a shoulder turned with rε 0.4: along z, a quarter circle about the corner
        // (-10, 10) of radius 0.4, then up the face; the corner points are those of a
        // polygon circumscribed about the arc (as the planner's offsets are)
        let corner = Zr::new(-10.0, 10.0);
        let n = 8;
        let half = std::f64::consts::FRAC_PI_4 / n as f64;
        let mut p = vec![Zr::new(0.0, 9.6), Zr::new(-5.0, 9.6), Zr::new(-10.0, 9.6)];
        for i in 1..n {
            let a = -FRAC_PI_2 - std::f64::consts::FRAC_PI_2 * i as f64 / n as f64;
            p.push(corner + Zr::new(a.cos(), a.sin()) * (0.4 / half.cos()));
        }
        p.extend([Zr::new(-10.4, 10.0), Zr::new(-10.4, 15.0)]);
        // the vertices stand ρ − rε = rε (1/cos(θ/2) − 1) outside the arc
        let tol = 0.4 * (1.0 / half.cos() - 1.0) * 1.001;
        let pieces = fit_arcs(&p, tol, 0.0);
        let kinds: Vec<bool> = pieces.iter().map(|q| matches!(q, Piece::Arc(_))).collect();
        assert_eq!(kinds, [false, false, true, false], "{pieces:?}");
        let Piece::Arc(a) = pieces[2] else { panic!() };
        assert_eq!(
            (a.start, a.end),
            (Zr::new(-10.0, 9.6), Zr::new(-10.4, 10.0))
        );
        assert!(!a.ccw, "turning from -z to +r is clockwise");
        // the centre is on the tangent points' bisector, which runs through the corner,
        // and the arc keeps at least as close to the path as the true circle (ρ − rε)
        let along = (a.centre - corner).cross(Zr::new(1.0, 1.0).normalized());
        assert!(along.abs() < 1e-9, "{a:?}");
        let covered = &p[2..p.len() - 1];
        let dev = radial_deviation(covered, a.centre, a.radius());
        assert!(dev <= 0.4 * (1.0 / half.cos() - 1.0) + 1e-12, "{dev}");
        assert_eq!(pieces.last().unwrap().end(), Zr::new(-10.4, 15.0));
    }

    #[test]
    fn sharp_corners_and_zigzags_stay_lines() {
        let p = [
            Zr::new(0.0, 0.0),
            Zr::new(1.0, 0.0),
            Zr::new(1.0, 1.0),
            Zr::new(2.0, 1.0),
            Zr::new(2.0, 2.0),
        ];
        assert!(fit_arcs(&p, 0.01, 0.0)
            .iter()
            .all(|q| matches!(q, Piece::Line(_))));
    }

    #[test]
    fn fitted_arcs_stay_within_the_tolerance() {
        // noisy samples of a circle: whatever is fitted must stay within tol of the
        // polyline, measured independently by dense sampling of the arc
        let c = Zr::new(3.0, 20.0);
        let mut p = on_circle(c, 5.0, -2.0, -0.5, 40);
        for (i, q) in p.iter_mut().enumerate() {
            let k = (i as f64 * 1.7).sin() * 0.004;
            *q = c + (*q - c) * ((5.0 + k) / 5.0);
        }
        let tol = 0.005;
        let pieces = fit_arcs(&p, tol, 0.0);
        assert!(pieces.iter().any(|q| matches!(q, Piece::Arc(_))));
        let mut i = 0;
        for piece in &pieces {
            let j = i + p[i..].iter().position(|q| *q == piece.end()).unwrap();
            if let Piece::Arc(a) = piece {
                for k in 0..=200 {
                    let q = a.point_at(k as f64 / 200.0);
                    let d = p[i..=j]
                        .windows(2)
                        .map(|w| point_segment_distance(q, w[0], w[1]))
                        .fold(f64::INFINITY, f64::min);
                    assert!(d <= tol + 1e-9, "{d}");
                }
            }
            i = j;
        }
        assert_eq!(i, p.len() - 1);
    }
}
