//! Keeps a contour pass within the spindle's power (#447) and finds the cuts that load the
//! chuck and bend the work more than its depth of cut tells (#465, #484).
//!
//! The cutting data of a finishing pass is chosen for its depth of cut. Running along the
//! spindle axis into a shoulder, an insert whose edge stands almost parallel to that
//! shoulder (κr 93°) meets the allowance on it over nearly its whole height within the
//! last turns: millimetres of edge instead of tenths. The feed is lowered there, and only
//! there, so that Kienzle's cutting force needs no more than the spindle gives and
//! the chuck holds.
//!
//! References: O. Kienzle, VDI-Z 94 (1952), `Fc = kc1.1 · b · h^(1−mc)` with the chip
//! thickness `h = f · sin κ` of each part of the edge; `P = 2π·n·M`.

use std::f64::consts::TAU;

use geo::MultiPolygon;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MachineProfile, Material};
use serde::{Deserialize, Serialize};

use crate::config::union_all;
use crate::grid::GridOps;
use crate::path::{Move, MoveKind, Spindle, Toolpath};
use crate::shape::EDGE_CLEARANCE_DEG;
use crate::simulate::sweep;

/// Share of the spindle's net power a contour pass may use: the feed is chosen at
/// positions [`STEP`] apart. A planning choice, no standard.
const POWER_SHARE: f64 = 0.9;
/// Distance (mm) between the positions looked at.
pub const STEP: f64 = 0.1;
/// Steps whose lowest feed is at least this share of their highest are fed at the lowest,
/// so that a slowly changing load does not make a block of every step. No standard.
const SAME_FEED: f64 = 0.8;
/// Lowest feed (mm/rev) it goes to, the finishing feed's own floor
/// ([`intuicam_tooling::cutting::recommend`]): a thinner chip rubs.
pub const MIN_FEED: f64 = 0.03;

/// Shortest overload (s) that counts: over a shorter one the spindle's own inertia carries
/// the cut. An assumption, no standard.
pub const INERTIA_S: f64 = 0.2;

/// Cuts this much alike count as one in [`Load::peaks`].
const SAME: f64 = 1.01;

/// A cut of a contour pass whose force is above that of its depth of cut.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PeakCut {
    /// Middle of the edge in the cut, weighted by force (`r ≥ 0`).
    pub at: Zr,
    /// Cutting force `F_c` (N).
    pub force_n: f64,
    /// Force (N) with which the edge pushes the work in the `(z, r)` plane, each part of
    /// the edge along its own normal ([`in_plane_ratio`]): towards the chuck `z < 0`, away
    /// from the tool `r < 0`.
    #[serde(default)]
    pub push_n: Zr,
}

/// Feed and passive force together over the cutting force for chips `h` (mm) thick:
/// `√(F_f² + F_p²) / F_c`.
///
/// Reference: Dubbel, *Taschenbuch für den Maschinenbau 2* (2020), Tab. 41.3, p. 924,
/// turning Ck 45 N at κ 70°: `kc1.1` 1659, `1−mc` 0.79; `kf1.1` 521, `1−mf` 0.51; `kp1.1`
/// 309, `1−mp` 0.60 (N/mm²). Both forces lie in the plane of the tool and, the chip flowing
/// square to the edge, their sum stands on the edge whatever its angle. The rule of thumb
/// of the same book (p. 885) is 0.65 to 0.75, and its upper end is the most taken: the
/// coefficients are not known for chips as thin as go beyond it. Taken for every material (**unverified** for
/// others than steel).
#[must_use]
pub fn in_plane_ratio(h: f64) -> f64 {
    let h = h.max(1e-3);
    ((521.0 * h.powf(0.51)).hypot(309.0 * h.powf(0.60)) / (1659.0 * h.powf(0.79))).min(0.75)
}

impl PeakCut {
    /// Whether this cut loads the chuck at least as much as `other` in every respect:
    /// force, lever about the axis (torque) and distance from the jaws.
    fn covers(&self, other: &Self) -> bool {
        self.force_n * SAME >= other.force_n
            && self.force_n * self.at.r * SAME >= other.force_n * other.at.r
            && self.at.z + STEP >= other.at.z
    }
}

/// The pass of one tool and what it runs on.
pub struct Load<'a> {
    /// Outline of the insert at its real edge angles
    /// ([`crate::shape::cutting_outline`]), counter-clockwise.
    pub edges: &'a [Zr],
    /// Workpiece material.
    pub material: &'a Material,
    /// Machine.
    pub machine: &'a MachineProfile,
    /// Spindle law.
    pub spindle: Spindle,
    /// Whether the work stays in the chuck under a cut at a spindle speed (rpm).
    pub held: &'a dyn Fn(&PeakCut, f64) -> bool,
    /// Edges that share the feed: 2 for a twist drill, whose outline shows one lip on each
    /// side of the axis; 1 for every other tool.
    pub lips: f64,
}

/// The parts of the segment `a → b` inside the polygons of `boundary` (their edges), by
/// the even-odd rule: `(middle, length)` each.
fn inside(a: Zr, b: Zr, boundary: &[(Zr, Zr)]) -> Vec<(Zr, f64)> {
    let d = b - a;
    let mut cuts = vec![0.0, 1.0];
    for &(p, q) in boundary {
        let e = q - p;
        let den = d.cross(e);
        if den.abs() < 1e-15 {
            continue;
        }
        let t = (p - a).cross(e) / den;
        let u = (p - a).cross(d) / den;
        if t > 0.0 && t < 1.0 && (0.0..=1.0).contains(&u) {
            cuts.push(t);
        }
    }
    cuts.sort_by(f64::total_cmp);
    let within = |p: Zr| {
        boundary
            .iter()
            .filter(|(u, v)| {
                (u.z > p.z) != (v.z > p.z) && u.r + (v.r - u.r) * (p.z - u.z) / (v.z - u.z) > p.r
            })
            .count()
            % 2
            == 1
    };
    let len = a.distance(b);
    cuts.windows(2)
        .filter(|w| w[1] - w[0] > 1e-12)
        .map(|w| (a.lerp(b, 0.5 * (w[0] + w[1])), (w[1] - w[0]) * len))
        .filter(|&(m, _)| within(m))
        .collect()
}

/// `path` with its move `i`, a plunge, and what follows it replaced by a ramp that falls
/// by `slope` towards the chuck, up to where it meets the path's floor; `None` where it
/// meets a wall first.
fn ramp(path: &Toolpath, i: usize, slope: f64) -> Option<Toolpath> {
    let top = path.segments().nth(i)?.0;
    let feed = path.moves[i].kind;
    let above = |p: Zr| p.r - (top.r - slope * (top.z - p.z)); // of the ramp
    for (k, (a, m)) in path.segments().enumerate().skip(i + 1) {
        if !matches!(m.kind, MoveKind::Feed { .. }) || m.to.z > a.z + 1e-9 {
            return None;
        }
        let (from, to) = (above(a), above(m.to));
        if to < 0.0 {
            continue;
        }
        if (m.to.r - a.r).abs() > (m.to.z - a.z).abs() {
            return None; // a wall
        }
        let mut out = Toolpath {
            start: path.start,
            moves: path.moves[..i].to_vec(),
        };
        out.moves.push(Move {
            kind: feed,
            to: a.lerp(m.to, from / (from - to)),
        });
        out.moves.extend_from_slice(&path.moves[k..]);
        return Some(out);
    }
    None
}

impl Load<'_> {
    /// The cut with the reference point at `p`, feeding along the unit vector `dir` at
    /// `f` mm/rev into the material bounded by `boundary`; `None` where nothing is cut.
    fn cut(&self, p: Zr, dir: Zr, f: f64, boundary: &[(Zr, Zr)]) -> Option<PeakCut> {
        let n = self.edges.len();
        let at = p + dir * (0.5 * f); // the middle of the chip
        let (mut total, mut torque, mut along) = (0.0, 0.0, 0.0); // N, N·mm, N·mm
        let mut push = Zr::new(0.0, 0.0);
        for i in 0..n {
            let (a, b) = (self.edges[i], self.edges[(i + 1) % n]);
            let u = (b - a).normalized();
            let normal = Zr::new(u.r, -u.z);
            let h = f * normal.dot(dir) / self.lips;
            if h <= 1e-9 {
                continue;
            }
            for (m, width) in inside(a + at, b + at, boundary) {
                let force = self.lips * self.material.kc11 * width * h.powf(1.0 - self.material.mc);
                total += force;
                torque += force * m.r.abs();
                along += force * m.z;
                push = push + normal * (force * in_plane_ratio(h));
            }
        }
        (total > 0.0).then(|| PeakCut {
            at: Zr::new(along / total, torque / total),
            force_n: total,
            push_n: push,
        })
    }

    /// The highest feed (mm/rev) from [`MIN_FEED`] to `f` at which the chuck holds the
    /// cut of [`Self::cut`]; [`MIN_FEED`] where it holds none.
    fn held_feed(&self, p: Zr, dir: Zr, f: f64, boundary: &[(Zr, Zr)]) -> f64 {
        let rpm = self.rpm(p);
        let held = |f: f64| {
            self.cut(p, dir, f, boundary)
                .is_none_or(|c| (self.held)(&c, rpm))
        };
        if f <= MIN_FEED || held(f) {
            return f;
        }
        let (mut lo, mut hi) = (MIN_FEED, f);
        for _ in 0..12 {
            let m = 0.5 * (lo + hi);
            if held(m) {
                lo = m;
            } else {
                hi = m;
            }
        }
        lo
    }

    /// Net cutting power (kW) of `cut`, the [`Self::cut`] at `p`.
    fn power_kw(&self, p: Zr, cut: Option<&PeakCut>) -> f64 {
        let torque = cut.map_or(0.0, |c| c.force_n * c.at.r);
        TAU * self.rpm(p) / 60.0 * torque / 1e6
    }

    /// Net cutting power (kW) at `n + 1` even positions on `from → to`, fed at `f` mm/rev
    /// into `standing`.
    #[must_use]
    pub fn powers_kw(
        &self,
        from: Zr,
        to: Zr,
        f: f64,
        n: usize,
        standing: &MultiPolygon<f64>,
    ) -> Vec<f64> {
        let boundary = self.boundary(from, to, f, standing);
        let dir = (to - from).normalized();
        #[allow(clippy::cast_precision_loss)]
        (0..=n)
            .map(|k| {
                let p = from.lerp(to, k as f64 / n.max(1) as f64);
                self.power_kw(p, self.cut(p, dir, f, &boundary).as_ref())
            })
            .collect()
    }

    fn rpm(&self, p: Zr) -> f64 {
        self.spindle
            .rpm_at(p.r)
            .min(self.machine.effective_max_rpm())
    }

    /// The edges of `wp` within reach of the tool on `from → to` at `f` mm/rev.
    fn boundary(&self, from: Zr, to: Zr, f: f64, wp: &MultiPolygon<f64>) -> Vec<(Zr, Zr)> {
        let reach = |pick: fn(f64, f64) -> f64, of: fn(&Zr) -> f64, none: f64| {
            self.edges.iter().map(of).fold(none, pick)
        };
        let (lo, hi) = (
            from.z.min(to.z) - f + reach(f64::min, |q| q.z, f64::INFINITY),
            from.z.max(to.z) + f + reach(f64::max, |q| q.z, f64::NEG_INFINITY),
        );
        wp.0.iter()
            .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
            .flat_map(|r| r.0.windows(2))
            .filter(|w| w[0].x.max(w[1].x) >= lo && w[0].x.min(w[1].x) <= hi)
            .map(|w| (Zr::new(w[0].x, w[0].y), Zr::new(w[1].x, w[1].y)))
            .collect()
    }

    /// The cuts of `path` into `standing` (the material before the
    /// path) with a force above `above` (N), without those another one covers.
    #[must_use]
    pub fn peaks(&self, path: &Toolpath, standing: &MultiPolygon<f64>, above: f64) -> Vec<PeakCut> {
        let mut wp = standing.clone();
        let mut done = Vec::new(); // sweeps not yet taken off `wp`
        let mut out: Vec<PeakCut> = Vec::new();
        for (from, m) in path.segments() {
            let MoveKind::Feed { feed } = m.kind else {
                continue;
            };
            let find = |wp: &MultiPolygon<f64>, out: &[PeakCut]| {
                let boundary = self.boundary(from, m.to, feed, wp);
                let dir = (m.to - from).normalized();
                let mut new: Vec<PeakCut> = Vec::new();
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let n = (from.distance(m.to) / STEP).ceil().max(1.0) as usize;
                for k in 0..=n {
                    #[allow(clippy::cast_precision_loss)]
                    let p = from.lerp(m.to, k as f64 / n as f64);
                    if let Some(c) = self.cut(p, dir, feed, &boundary) {
                        if c.force_n > above && !out.iter().chain(&new).any(|o| o.covers(&c)) {
                            new.retain(|o| !c.covers(o));
                            new.push(c);
                        }
                    }
                }
                new
            };
            // material already cut only adds load: it is taken off where that matters
            let mut new = find(&wp, &out);
            if !new.is_empty() && !done.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut done)));
                new = find(&wp, &out);
            }
            out.retain(|o| !new.iter().any(|c| c.covers(o)));
            out.extend(new);
            done.push(sweep(self.edges, from, m.to));
        }
        out
    }

    /// Where the cut of `path` into `standing` (the material before the path) needs more
    /// power than the spindle gives even at [`MIN_FEED`]: no feed helps there, only a
    /// cut taken off before (#536).
    #[must_use]
    pub fn overloads(&self, path: &Toolpath, standing: &MultiPolygon<f64>) -> Vec<Zr> {
        let mut wp = standing.clone();
        let mut done = Vec::new(); // sweeps not yet taken off `wp`
        let mut out = Vec::new();
        for (from, m) in path.segments() {
            let MoveKind::Feed { feed } = m.kind else {
                continue;
            };
            let f = feed.min(MIN_FEED);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = (from.distance(m.to) / STEP).ceil().max(1.0) as usize;
            let find = |wp: &MultiPolygon<f64>| -> Vec<Zr> {
                self.powers_kw(from, m.to, f, n, wp)
                    .iter()
                    .enumerate()
                    .filter_map(|(k, power)| {
                        #[allow(clippy::cast_precision_loss)]
                        let p = from.lerp(m.to, k as f64 / n as f64);
                        let limit = POWER_SHARE * self.machine.available_power_kw(self.rpm(p));
                        (limit > 0.0 && *power > limit).then_some(p)
                    })
                    .collect()
            };
            // material already cut only adds load: it is taken off where that matters
            let mut new = find(&wp);
            if !new.is_empty() && !done.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut done)));
                new = find(&wp);
            }
            out.append(&mut new);
            done.push(sweep(self.edges, from, m.to));
        }
        out
    }

    /// The longest time (s) without a break that `path` needs more power than the spindle
    /// gives, cutting into `standing` (the material before the path).
    #[must_use]
    pub fn overloaded_s(&self, path: &Toolpath, standing: &MultiPolygon<f64>) -> f64 {
        let runs = self.overload_runs(path, standing);
        runs.iter().map(|r| r.1).fold(0.0, f64::max)
    }

    /// The stretches of `path` that need more power than the spindle gives, cutting into
    /// `standing`: a point of the cut in each move they touch, and how long (s) they last.
    fn overload_runs(&self, path: &Toolpath, standing: &MultiPolygon<f64>) -> Vec<(Zr, f64)> {
        let mut wp = standing.clone();
        let mut done = Vec::new(); // sweeps not yet taken off `wp`
        let mut runs: Vec<(Zr, f64)> = Vec::new();
        let (mut run, mut first) = (0.0_f64, 0); // its time so far and its first entry of `runs`
        for (from, m) in path.segments() {
            let MoveKind::Feed { feed } = m.kind else {
                run = 0.0;
                continue;
            };
            let length = from.distance(m.to);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = (length / STEP).ceil().max(1.0) as usize;
            // per step: whether it is over at both ends, and how long it takes
            #[allow(clippy::cast_precision_loss)]
            let steps = |wp: &MultiPolygon<f64>| -> Vec<(bool, f64)> {
                self.powers_kw(from, m.to, feed, n, wp)
                    .windows(2)
                    .enumerate()
                    .map(|(k, w)| {
                        let rpm = self.rpm(from.lerp(m.to, (k as f64 + 0.5) / n as f64));
                        let net = self.machine.available_power_kw(rpm);
                        let time = length / n as f64 / (feed * rpm / 60.0);
                        (net > 0.0 && w[0].min(w[1]) > net, time)
                    })
                    .collect()
            };
            // material already cut only adds load: it is taken off where that matters
            let mut on = steps(&wp);
            if on.iter().any(|s| s.0) && !done.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut done)));
                on = steps(&wp);
            }
            let mut noted = false;
            for (k, (over, time)) in on.into_iter().enumerate() {
                if !over {
                    (run, noted) = (0.0, false);
                    continue;
                }
                if run <= 0.0 {
                    first = runs.len();
                }
                run += time;
                if !noted {
                    #[allow(clippy::cast_precision_loss)]
                    runs.push((from.lerp(m.to, (k as f64 + 0.5) / n as f64), run));
                    noted = true;
                }
                for r in &mut runs[first..] {
                    r.1 = run;
                }
            }
            done.push(sweep(self.edges, from, m.to));
        }
        runs
    }

    /// `path` with every plunge that overloads the spindle in `limited` (the same path at
    /// its limited feeds) for longer than [`INERTIA_S`] turned into a ramp along the
    /// trailing edge. Below a shoulder that faces the chuck the contour runs down along the
    /// insert's trailing edge, and where that edge ends it would go straight in, with the
    /// whole edge in the cut (#524). The ramp goes on at the edge's own angle, less the
    /// clearance of the planner's outline, down to the floor. It only leaves material: at
    /// every z it is at least as far out as the path it replaces. `flatter` (degrees) lowers
    /// the ramp further, to make room for a holder that trails close behind the edge (#572).
    #[must_use]
    pub fn ramped(
        &self,
        path: &Toolpath,
        limited: &Toolpath,
        wp: &MultiPolygon<f64>,
        flatter: f64,
    ) -> Toolpath {
        let mut out = path.clone();
        let Some(slope) = self.trailing_slope(flatter) else {
            return out;
        };
        for (p, _) in self
            .overload_runs(limited, wp)
            .into_iter()
            .filter(|r| r.1 > INERTIA_S)
        {
            let plunge = out.segments().position(|(a, m)| {
                let d = m.to - a;
                matches!(m.kind, MoveKind::Feed { .. })
                    && d.z < 1e-6
                    && d.r < -slope * d.z.abs() - 1e-6 // steeper than the edge
                    && (m.to.r..=a.r).contains(&p.r)
                    && (d.cross(p - a) / d.length()).abs() < 1e-6
            });
            if let Some(ramped) = plunge.and_then(|i| ramp(&out, i, slope)) {
                out = ramped;
            }
        }
        out
    }

    /// Rise per length (r over z) of the trailing edge, less the clearance the planner
    /// opens it by and `flatter` (degrees); `None` for a tool without one.
    fn trailing_slope(&self, flatter: f64) -> Option<f64> {
        let n = self.edges.len();
        let back = (0..n).max_by(|&i, &j| self.edges[i].z.total_cmp(&self.edges[j].z))?;
        let edge = self.edges[back] - self.edges[(back + n - 1) % n];
        let deg = edge.r.atan2(edge.z).to_degrees() - EDGE_CLEARANCE_DEG - flatter;
        (deg > 1.0 && deg < 80.0).then(|| deg.to_radians().tan())
    }

    /// The feeds (mm/rev) that keep the power within bounds and the work in the chuck at `n + 1` even positions on
    /// `from → to`, or `None` where the planned feed `f` does everywhere.
    fn feeds(
        &self,
        from: Zr,
        to: Zr,
        f: f64,
        n: usize,
        wp: &MultiPolygon<f64>,
    ) -> Option<Vec<f64>> {
        let boundary = self.boundary(from, to, f, wp);
        let dir = (to - from).normalized();
        let mut over = false;
        #[allow(clippy::cast_precision_loss)]
        let feeds = (0..=n)
            .map(|k| {
                let p = from.lerp(to, k as f64 / n as f64);
                let cut = self.cut(p, dir, f, &boundary);
                let power = self.power_kw(p, cut.as_ref());
                let limit = POWER_SHARE * self.machine.available_power_kw(self.rpm(p));
                let mut feed = f;
                if power > limit && limit > 0.0 {
                    feed = (f * (limit / power).powf(1.0 / (1.0 - self.material.mc)))
                        .clamp(MIN_FEED.min(f), f);
                }
                if feed < f || cut.is_some_and(|c| !(self.held)(&c, self.rpm(p))) {
                    feed = self.held_feed(p, dir, feed, &boundary);
                }
                over |= feed < f;
                feed
            })
            .collect();
        over.then_some(feeds)
    }

    /// `path` with its feed lowered where the cut into `standing` (the material before
    /// the pass) needs more power than the spindle gives or more grip than the chuck has.
    /// The positions stay: a move is divided where its feed changes.
    #[must_use]
    pub fn limit(&self, path: &Toolpath, standing: &MultiPolygon<f64>) -> Toolpath {
        let mut wp = standing.clone();
        let mut done = Vec::new(); // sweeps not yet taken off `wp`
        let mut out = Toolpath::new(path.start);
        for (from, m) in path.segments() {
            let MoveKind::Feed { feed } = m.kind else {
                out.moves.push(*m);
                continue;
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = (from.distance(m.to) / STEP).ceil().max(1.0) as usize;
            // material already cut only adds load: it is taken off where that matters
            let mut feeds = self.feeds(from, m.to, feed, n, &wp);
            if feeds.is_some() && !done.is_empty() {
                wp = wp.difference(&union_all(std::mem::take(&mut done)));
                feeds = self.feeds(from, m.to, feed, n, &wp);
            }
            done.push(sweep(self.edges, from, m.to));
            let Some(feeds) = feeds else {
                out.moves.push(*m);
                continue;
            };
            // one feed over each run of steps that need about the same
            let low: Vec<f64> = feeds.windows(2).map(|w| w[0].min(w[1])).collect();
            let mut k = 0;
            while k < n {
                let (mut least, mut most) = (low[k], low[k]);
                let mut e = k + 1;
                while e < n {
                    (least, most) = (least.min(low[e]), most.max(low[e]));
                    if least < SAME_FEED * most {
                        break;
                    }
                    e += 1;
                }
                #[allow(clippy::cast_precision_loss)]
                let to = if e == n {
                    m.to
                } else {
                    from.lerp(m.to, e as f64 / n as f64)
                };
                out.moves.push(Move {
                    kind: MoveKind::Feed {
                        feed: low[k..e].iter().copied().fold(feed, f64::min),
                    },
                    to,
                });
                k = e;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A spindle that gives 0.8 of its motor's power at every speed.
    const CONSTANT_POWER: intuicam_tooling::SpindleEnvelope = intuicam_tooling::SpindleEnvelope {
        base_rpm: 1.0,
        max_torque_nm: 1e9,
        efficiency: 0.8,
    };
    use crate::config::rect;
    use intuicam_tooling::material::builtin_material;

    // Reference: closed form of the geometry and Kienzle's law. An edge standing exactly
    // parallel to a shoulder (κr 90°) 6 mm high meets the 0.4 mm allowance on it all at
    // once: b = 6 mm, h = f, so Fc = kc1.1·6·f^(1−mc) at the mean radius 13 mm. Along
    // the shaft before it only the 0.4 mm of radial allowance is cut.
    #[test]
    fn the_feed_drops_only_in_front_of_a_shoulder_and_to_the_closed_form() {
        let material = builtin_material("c45").unwrap();
        let mut machine = MachineProfile::generic_fanuc();
        machine.spindle_envelope = CONSTANT_POWER;
        machine.spindle_power_kw = 5.0; // 80 % net: 4 kW
        let rpm = 3000.0;
        let edges = [Zr::new(0.0, 0.0), Zr::new(20.0, 1.0), Zr::new(0.0, 20.0)];
        let load = Load {
            edges: &edges,
            material: &material,
            machine: &machine,
            spindle: Spindle::Fixed { rpm },
            held: &|_, _| true,
            lips: 1.0,
        };
        // a shaft r 10 with 0.4 mm on it, a shoulder at z −20 up to r 16 with 0.4 mm on it
        let stock = MultiPolygon(vec![
            rect(-20.0, 0.0, 0.0, 10.4),
            rect(-40.0, -19.6, 0.0, 16.0),
        ]);
        let stock = union_all(stock.0);
        let mut path = Toolpath::new(Zr::new(2.0, 10.0));
        path.feed(Zr::new(-20.0, 10.0), 0.15);
        path.feed(Zr::new(-20.0, 18.0), 0.15);
        let got = load.limit(&path, &stock);
        let feeds: Vec<(Zr, f64)> = got
            .moves
            .iter()
            .map(|m| (m.to, m.kind.per_rev().unwrap()))
            .collect();
        assert_eq!(feeds.len(), 3, "{feeds:?}");
        assert_eq!((feeds[0].1, feeds[2].1), (0.15, 0.15));
        assert!((feeds[0].0.z + 19.6).abs() < 0.2, "{feeds:?}");
        assert_eq!(feeds[1].0, Zr::new(-20.0, 10.0));
        let torque = 0.9 * 4.0e6 / (TAU * rpm / 60.0); // N·mm
        let force = torque / 13.0;
        let f = (force / (material.kc11 * 6.0)).powf(1.0 / (1.0 - material.mc));
        assert!((feeds[1].1 - f).abs() < 0.01 * f, "{} for {f}", feeds[1].1);
    }

    // Reference: closed form. An insert whose trailing edge rises by 32° has passed a
    // shoulder 8·cos 32° in front of it; from there a ramp at 32° less the 2° of clearance
    // meets the floor 6 mm further in after 6/tan 30°. A wall in its way leaves the plunge.
    #[test]
    fn a_plunge_with_the_whole_trailing_edge_becomes_a_ramp_down_to_the_floor() {
        let material = builtin_material("c45").unwrap();
        let mut machine = MachineProfile::generic_fanuc();
        machine.spindle_envelope = CONSTANT_POWER;
        machine.spindle_power_kw = 1.0;
        let (s, c) = 32.0_f64.to_radians().sin_cos();
        let edges = [
            Zr::new(0.0, 0.0),
            Zr::new(8.0 * c, 8.0 * s),
            Zr::new(-0.3, 8.0),
        ];
        let load = Load {
            edges: &edges,
            material: &material,
            machine: &machine,
            spindle: Spindle::Fixed { rpm: 1000.0 },
            held: &|_, _| true,
            lips: 1.0,
        };
        let bar = MultiPolygon(vec![rect(-60.0, 0.0, 0.0, 20.0)]);
        let z = -10.0 - 8.0 * c;
        let r = 20.0 - 8.0 * c * 30.0_f64.to_radians().tan();
        let contour = |floor: f64| {
            let mut path = Toolpath::new(Zr::new(-10.0, 20.0));
            path.feed(Zr::new(z, r), 0.1);
            path.feed(Zr::new(z, r - 6.0), 0.1);
            path.feed(Zr::new(floor, r - 6.0), 0.1);
            path.feed(Zr::new(floor, 21.0), 0.1);
            path
        };
        let path = contour(-40.0);
        let got = load.ramped(&path, &path, &bar, 0.0);
        let foot = Zr::new(z - 6.0 / 30.0_f64.to_radians().tan(), r - 6.0);
        assert_eq!(got.moves.len(), 4);
        assert!(got.moves[1].to.distance(foot) < 1e-9, "{got:?}");
        assert_eq!(got.moves[2..], path.moves[2..]);
        let short = contour(foot.z + 1.0);
        assert_eq!(load.ramped(&short, &short, &bar, 0.0), short);
    }

    // Reference: closed form as above, and the time of a feed, t = L/(f·n). The spindle
    // gives half the power of the cut along the shaft: overloaded for all of its 19.6 mm.
    #[test]
    fn an_overload_lasts_as_long_as_the_cut_that_makes_it() {
        let material = builtin_material("c45").unwrap();
        let (rpm, feed) = (3000.0, 0.15);
        let power = material.kc11 * 0.4 * f64::powf(feed, 1.0 - material.mc) * 10.2 * TAU * rpm
            / 60.0
            / 1e6;
        let mut machine = MachineProfile::generic_fanuc();
        machine.spindle_envelope = CONSTANT_POWER; // net power is 0.8 of the motor's
        let edges = [Zr::new(0.0, 0.0), Zr::new(20.0, 1.0), Zr::new(0.0, 20.0)];
        let stock = MultiPolygon(vec![rect(-19.6, 0.0, 0.0, 10.4)]);
        let mut path = Toolpath::new(Zr::new(2.0, 10.0));
        path.feed(Zr::new(-24.0, 10.0), feed);
        let mut seconds = |share: f64| {
            machine.spindle_power_kw = power * share / 0.8;
            Load {
                edges: &edges,
                material: &material,
                machine: &machine,
                spindle: Spindle::Fixed { rpm },
                held: &|_, _| true,
                lips: 1.0,
            }
            .overloaded_s(&path, &stock)
        };
        let t = 19.6 / (feed * rpm / 60.0);
        assert!(
            (seconds(0.5) - t).abs() < 0.02 * t,
            "{} for {t}",
            seconds(0.5)
        );
        assert_eq!(seconds(1.1), 0.0);
    }

    // Reference: closed form as above. The spindle gives 0.95 of the feed along the shaft,
    // where 0.4 mm of edge cuts at the mean radius 10.2 mm: the shoulder's far lower feed
    // must not spread over the 20 mm before it.
    #[test]
    fn a_slightly_slower_cut_does_not_take_the_shoulders_feed() {
        let material = builtin_material("c45").unwrap();
        let rpm = 3000.0;
        let along = 0.95 * 0.15;
        let force = material.kc11 * 0.4 * f64::powf(along, 1.0 - material.mc);
        let mut machine = MachineProfile::generic_fanuc();
        machine.spindle_envelope = CONSTANT_POWER; // net power is 0.8 of the motor's
        machine.spindle_power_kw = force * 10.2 * TAU * rpm / 60.0 / 1e6 / 0.9 / 0.8;
        let edges = [Zr::new(0.0, 0.0), Zr::new(20.0, 1.0), Zr::new(0.0, 20.0)];
        let load = Load {
            edges: &edges,
            material: &material,
            machine: &machine,
            spindle: Spindle::Fixed { rpm },
            held: &|_, _| true,
            lips: 1.0,
        };
        let stock = union_all(vec![
            rect(-20.0, 0.0, 0.0, 10.4),
            rect(-40.0, -19.6, 0.0, 16.0),
        ]);
        let mut path = Toolpath::new(Zr::new(2.0, 10.0));
        path.feed(Zr::new(-20.0, 10.0), 0.15);
        let got = load.limit(&path, &stock);
        let feeds: Vec<f64> = got.moves.iter().filter_map(|m| m.kind.per_rev()).collect();
        assert_eq!(feeds.len(), 2, "{feeds:?}");
        assert!((feeds[0] / along - 1.0).abs() < 1e-3, "{feeds:?}");
        assert!((got.moves[0].to.z + 19.6).abs() < 0.2, "{got:?}");
        assert_eq!(feeds[1], MIN_FEED);
    }

    // Reference: closed form as above. A chuck that holds 1000 N: in front of the shoulder
    // Fc = kc1.1·6·f^(1−mc) = 1000 N sets the feed, along the shaft 0.4 mm of edge is held.
    #[test]
    fn the_feed_drops_to_what_the_chuck_holds() {
        let material = builtin_material("c45").unwrap();
        let machine = MachineProfile::generic_fanuc();
        let edges = [Zr::new(0.0, 0.0), Zr::new(20.0, 1.0), Zr::new(0.0, 20.0)];
        let load = Load {
            edges: &edges,
            material: &material,
            machine: &machine,
            spindle: Spindle::Fixed { rpm: 500.0 },
            held: &|c, _| c.force_n <= 1000.0,
            lips: 1.0,
        };
        let stock = union_all(vec![
            rect(-20.0, 0.0, 0.0, 10.4),
            rect(-40.0, -19.6, 0.0, 16.0),
        ]);
        let mut path = Toolpath::new(Zr::new(2.0, 10.0));
        path.feed(Zr::new(-20.0, 10.0), 0.15);
        let got = load.limit(&path, &stock);
        let feeds: Vec<f64> = got.moves.iter().filter_map(|m| m.kind.per_rev()).collect();
        assert_eq!(feeds.len(), 2, "{feeds:?}");
        assert_eq!(feeds[0], 0.15);
        let f = (1000.0 / (material.kc11 * 6.0)).powf(1.0 / (1.0 - material.mc));
        assert!((feeds[1] - f).abs() < 0.01 * f, "{} for {f}", feeds[1]);
    }

    // Reference: closed form of the geometry and Kienzle's law, as above. Along the shaft
    // b = 0.4 mm; in the shoulder's 0.4 mm allowance the edge from r 10 to r 16 cuts at
    // once, so Fc = kc1.1·6·f^(1−mc) with its middle at r 13. The feed up the shoulder
    // afterwards meets nothing: the edge has cut it over its whole height.
    #[test]
    fn the_peak_cut_is_the_shoulder_with_its_closed_form_force() {
        let material = builtin_material("c45").unwrap();
        let machine = MachineProfile::generic_fanuc();
        let edges = [Zr::new(0.0, 0.0), Zr::new(20.0, 1.0), Zr::new(0.0, 20.0)];
        let load = Load {
            edges: &edges,
            material: &material,
            machine: &machine,
            spindle: Spindle::Fixed { rpm: 1000.0 },
            held: &|_, _| true,
            lips: 1.0,
        };
        let stock = union_all(vec![
            rect(-20.0, 0.0, 0.0, 10.4),
            rect(-40.0, -19.6, 0.0, 16.0),
        ]);
        let mut path = Toolpath::new(Zr::new(2.0, 10.0));
        path.feed(Zr::new(-20.0, 10.0), 0.15);
        path.feed(Zr::new(-20.0, 18.0), 0.15);
        let per_mm = material.kc11 * 0.15_f64.powf(1.0 - material.mc);
        let got = load.peaks(&path, &stock, 0.4 * per_mm * 1.001);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!((got[0].force_n - 6.0 * per_mm).abs() < 1e-3 * got[0].force_n);
        assert!((got[0].at.r - 13.0).abs() < 1e-6, "{got:?}");
        assert!((-20.1..=-19.5).contains(&got[0].at.z), "{got:?}");
        // the edge stands parallel to the shoulder: it pushes straight at the chuck
        assert!((got[0].push_n.z + in_plane_ratio(0.15) * got[0].force_n).abs() < 1e-6);
        assert!(got[0].push_n.r.abs() < 1e-6, "{got:?}");
        // the moves before `first` only take material off: none left to cut from there
        // a limit above the shoulder's force leaves nothing
        assert!(load.peaks(&path, &stock, 6.1 * per_mm).is_empty());
    }

    // Reference: Dubbel 2 (2020), p. 885: feed and passive force together are 0.65 to
    // 0.75 of the cutting force, a rule of thumb the coefficients of Tab. 41.3 meet at the
    // chips of finishing (0.07 to 0.1 mm); at h 1 mm the ratio is that of the constants.
    #[test]
    fn feed_and_passive_force_follow_the_published_coefficients() {
        for h in [0.03, 0.07, 0.085, 0.1] {
            assert!((0.65..=0.75).contains(&in_plane_ratio(h)), "{h}");
        }
        assert!((in_plane_ratio(1.0) - 521.0_f64.hypot(309.0) / 1659.0).abs() < 1e-12);
    }
}
