//! Single-point threading: the passes of a multi-pass threading cycle.
//!
//! The cycle is LinuxCNC's `G76` (LinuxCNC G-code reference, "G76 Threading Cycle"),
//! reproduced move for move so that a program can carry either the cycle or its passes:
//!
//! - pass `n` cuts `J·n^(1/R)` deep (radially, from the crest) while that is less than the
//!   full depth `K`, then one pass at `K`, then `H` spring passes at `K`. `R = 1` cuts at
//!   constant depth, `R = 2` at constant chip area (Sandvik Coromant's "decreasing infeed",
//!   `Δap ∝ √n`);
//! - with a compound angle `Q` (modified flank infeed) a pass at depth `d` starts `d·tan Q`
//!   further along the thread and ends `(K − d)·tan Q` short of its end, so every pass
//!   ends on a line parallel to the flank through the end of the full-depth pass;
//! - between passes the tool waits on a line `K − d` outside the drive line.
//!
//! `tests/threading.rs` compares the passes with LinuxCNC's own expansion of `G76`.

use intuicam_analysis::features::Side;
use intuicam_analysis::profile::TurnProfile;
use intuicam_analysis::{Feature, FeatureKind};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MetricThread, Tool};
use serde::{Deserialize, Serialize};

use crate::path::Toolpath;

/// A thread the user asks for. It is cut on the cylinder of the part whose diameter is
/// the thread's: the major diameter outside, the minor (or major) diameter of a bore
/// inside, so it stays on its cylinder when the part is turned end for end.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThreadRequest {
    /// The thread (ISO 965-1 designation, e.g. `M20x1.5-6g`).
    pub thread: MetricThread,
    /// Usable length from the front end of the cylinder (mm); `None`: the whole cylinder.
    #[serde(default)]
    pub length: Option<f64>,
}

/// Compound (infeed) angle for 60° threads: modified flank infeed, the trailing flank
/// clear of the thread by the infeed clearance of 3° to 5° that Sandvik Coromant gives in its
/// threading guide (C-2920:031): 27° is the 30° flank less 3°. LinuxCNC's G76 documentation
/// uses 29.5°, at which the trailing edge rubs. Which cuts the better flank is not tested.
pub const COMPOUND_DEG: f64 = 27.0;

/// Run-in in front of the thread, in pitches, for the Z axis to reach the synchronised
/// speed (rule of thumb, **unverified**).
pub const RUN_IN_PITCHES: f64 = 3.0;

/// Radial depth of the last pass the pass count aims at (mm): constant-area passes get
/// thinner, and a last pass of about 0.08 mm still cuts instead of rubbing (rule of thumb,
/// **unverified**; manufacturers tabulate the number of passes per pitch).
pub const LAST_PASS_DEPTH: f64 = 0.08;

/// Number of constant-area passes (R 2) for a thread `depth` deep (mm): the last pass is
/// `depth·(1 − √(1 − 1/n)) ≈ depth/(2n)`, so `n = ⌈depth / (2·LAST_PASS_DEPTH)⌉`, at
/// least 3.
#[must_use]
pub fn pass_count(depth: f64) -> u32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (depth / (2.0 * LAST_PASS_DEPTH)).ceil() as u32;
    n.max(3)
}

/// Where a requested thread goes on the part (setup coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Front end of the threaded length: the cylinder's, or that of a chamfer in front.
    pub front: f64,
    /// Back end of the threaded length: the cylinder's, or that of a chamfer or edge
    /// break (ISO 13715) behind it, through which the thread runs out.
    pub back: f64,
    /// Radius of the cylinder as modelled.
    pub model_radius: f64,
    /// A groove right behind the cylinder at least as deep as the thread (a thread
    /// undercut, DIN 76-1): `(z_front, z_back)`.
    pub undercut: Option<(f64, f64)>,
}

const NEAR: f64 = 1e-3;

/// Finds the cylinder a thread is cut on: outside, the one whose diameter is the major
/// diameter (modelled at `d` down to `d − P/4`, as CAD models draw it); inside, the bore
/// at the minor diameter (modelled at `D1` up to `D1 + P/4`, which holds the tap drill
/// `D − P`) or drawn at the major diameter `D` as a cosmetic thread. The closest match
/// wins, the frontmost of equals.
///
/// # Errors
///
/// A message when the part has no such cylinder.
pub fn place(req: &ThreadRequest, features: &[Feature]) -> Result<Placement, String> {
    place_on(req, features).map(|(p, _)| p)
}

/// Whether the part stands in a thread's way from the front, so that the threading tool,
/// which runs in from the front (ISO 841: towards −Z), cannot reach it in this setup:
/// outside, any point in front of the thread above its root; inside, any point in front
/// of it below its crest (the minor diameter). `false` when the thread has no cylinder
/// on the part ([`place`] reports that).
#[must_use]
pub fn run_in_blocked(req: &ThreadRequest, profile: &TurnProfile, features: &[Feature]) -> bool {
    let Ok(p) = place(req, features) else {
        return false;
    };
    let (crest_d, root_d) = req.thread.cut_diameters();
    if req.thread.internal {
        profile
            .inner
            .iter()
            .any(|q| q.z > p.front + NEAR && q.r < crest_d / 2.0 - NEAR)
    } else {
        profile
            .outer
            .iter()
            .any(|q| q.z > p.front + NEAR && q.r > root_d / 2.0 + NEAR)
    }
}

/// [`place`], and the cylinder the thread goes on.
fn place_on<'f>(
    req: &ThreadRequest,
    features: &'f [Feature],
) -> Result<(Placement, &'f Feature), String> {
    let t = &req.thread;
    let side = if t.internal { Side::Inner } else { Side::Outer };
    let p4 = t.pitch / 4.0;
    // (diameter modelled, how far it is from what the thread asks)
    let off = |d: f64| -> Option<f64> {
        if t.internal {
            let d1 = t.minor_diameter();
            let minor = (d1 - NEAR..=d1 + p4 + NEAR)
                .contains(&d)
                .then(|| (d - d1).abs());
            let major = ((d - t.diameter).abs() <= NEAR).then(|| (d - t.diameter).abs());
            minor.into_iter().chain(major).reduce(f64::min)
        } else {
            (t.diameter - p4 - NEAR..=t.diameter + NEAR)
                .contains(&d)
                .then(|| (d - t.diameter).abs())
        }
    };
    let matching: Vec<(&Feature, f64)> = features
        .iter()
        .filter(|f| f.kind == FeatureKind::Diameter && f.side == side)
        .filter_map(|f| off(f.d_front).map(|o| (f, o)))
        .collect();
    // diameters within NEAR of the closest are equal: rounding must not pick among them
    let best = matching
        .iter()
        .map(|(_, o)| *o)
        .fold(f64::INFINITY, f64::min);
    let cyl = matching
        .into_iter()
        .filter(|(_, o)| *o <= best + NEAR)
        .map(|(f, _)| f)
        .max_by(|a, b| a.z_front.total_cmp(&b.z_front))
        .ok_or_else(|| {
            if t.internal {
                format!(
                    "{t}: the part has no Ø{:.3} bore (minor diameter) to thread",
                    t.minor_diameter()
                )
            } else {
                format!("{t}: the part has no Ø{:.3} cylinder to thread", t.diameter)
            }
        })?;
    let same_side = || features.iter().filter(|f| f.side == side);
    let front = same_side()
        .find(|f| f.kind == FeatureKind::Chamfer && (f.z_back - cyl.z_front).abs() < NEAR)
        .map_or(cyl.z_front, |c| c.z_front);
    let root_r = t.cut_diameters().1 / 2.0;
    // the thread ends at the cylinder's end, or behind the chamfer or edge break
    // (ISO 13715) there; an undercut starts at that rim
    let rim = same_side()
        .find(|f| f.kind == FeatureKind::Chamfer && (f.z_front - cyl.z_back).abs() < NEAR)
        .map_or(cyl.z_back, |c| c.z_back);
    let undercut = same_side()
        .find(|f| {
            f.kind == FeatureKind::Groove && (f.z_front - rim).abs() < NEAR && {
                // a groove's depth is measured from its shallower rim (the analysis'
                // `groove_at`): inwards from the smaller outside, outwards from the larger
                // inside
                if t.internal {
                    f.d_front.max(f.d_back) / 2.0 + f.depth >= root_r - NEAR
                } else {
                    f.d_front.min(f.d_back) / 2.0 - f.depth <= root_r + NEAR
                }
            }
        })
        .map(|g| (g.z_front, g.z_back));
    Ok((
        Placement {
            front,
            back: rim,
            model_radius: cyl.d_front / 2.0,
            undercut,
        },
        cyl,
    ))
}

/// The ISO 261 threads (coarse first, then fine by falling pitch) that [`place`] puts on
/// the part's cylinders, outside then in bores, frontmost cylinder first, each with
/// where it goes: what a front end offers the user to pick from. Outside threads are 6g,
/// inside 6H (ISO 965-1's classes for general use).
#[must_use]
pub fn suggest(features: &[Feature]) -> Vec<(MetricThread, Placement)> {
    use intuicam_tooling::thread::{COARSE, FINE};
    let sizes: Vec<(f64, f64)> = {
        let mut fine: Vec<(f64, f64)> = FINE
            .iter()
            .flat_map(|&(d, ps)| ps.iter().map(move |&p| (d, p)))
            .collect();
        fine.sort_by(|a, b| b.1.total_cmp(&a.1));
        COARSE.iter().copied().chain(fine).collect()
    };
    let mut out: Vec<(MetricThread, Placement)> = Vec::new();
    for internal in [false, true] {
        let side = if internal { Side::Inner } else { Side::Outer };
        let mut cylinders: Vec<&Feature> = features
            .iter()
            .filter(|f| f.kind == FeatureKind::Diameter && f.side == side)
            .collect();
        cylinders.sort_by(|a, b| b.z_front.total_cmp(&a.z_front));
        for cyl in cylinders {
            for &(d, p) in &sizes {
                let thread = MetricThread::new(d, p, internal);
                if out.iter().any(|(t, _)| *t == thread) {
                    continue;
                }
                let req = ThreadRequest {
                    thread,
                    length: None,
                };
                // only threads this cylinder carries (place picks among all of them)
                if let Ok((placement, on)) = place_on(&req, features) {
                    if std::ptr::eq(on, cyl) {
                        out.push((thread, placement));
                    }
                }
            }
        }
    }
    out
}

/// Whether a drill of diameter `d` is the one for a core hole of `D − P`: that size, or a
/// tenth of a millimetre next to it.
fn is_tap_drill(d: f64, core: f64) -> bool {
    let off = (d - core).abs();
    let tenth = (10.0 * d - (10.0 * d).round()).abs() < 10.0 * NEAR;
    off <= NEAR || (tenth && off <= 0.05 + NEAR)
}

/// Why a cylinder looks like it is to be threaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    /// A groove behind it that is as deep and as wide as a thread needs to run out.
    RunOutGroove,
    /// The bore has the size of a tap drill, or the thread's own minor diameter.
    TapDrill,
}

/// The threads a part probably has, one for each cylinder that shows a [`Sign`] of one, best
/// guess only (#675). STEP files seldom carry threads, so a front end asks about these.
///
/// - Outside a cylinder of a nominal diameter with a thread undercut behind it. The pitch is
///   the largest of ISO 261 whose root (`d3`, ISO 68-1) the undercut's floor clears, provided
///   the floor is no more than `2·P` smaller than the thread and the groove is `P` to `5·P`
///   wide. DIN 76-1 makes undercuts about `1.45·P` to `1.6·P` deep in diameter and `2·P` to
///   `3.5·P` wide (from memory, **unverified**), a recess for a retaining ring is narrower or
///   shallower than that for every pitch of its diameter.
/// - Inside a bore of the tap drill size of a coarse thread, `D − P` or the next tenth of a
///   millimetre (ISO 2306: 6.8 for M8, 10.2 for M12), or of its minor diameter `D1`. A bore of whole
///   millimetres is more often a plain one, and needs a thread undercut as well.
#[must_use]
pub fn likely(features: &[Feature]) -> Vec<(MetricThread, Placement, Sign)> {
    use intuicam_tooling::thread::coarse_pitch;
    let has_groove = |t: &MetricThread, p: &Placement| {
        let Some((front, back)) = p.undercut else {
            return false;
        };
        let side = if t.internal { Side::Inner } else { Side::Outer };
        let depth = features
            .iter()
            .find(|f| {
                f.kind == FeatureKind::Groove && f.side == side && (f.z_front - front).abs() < NEAR
            })
            .map_or(f64::INFINITY, |g| g.depth);
        2.0 * depth <= 2.0 * t.pitch + NEAR
            && (t.pitch - NEAR..=5.0 * t.pitch + NEAR).contains(&(front - back))
    };
    let mut out: Vec<(MetricThread, Placement, Sign)> = Vec::new();
    // coarse first and then by falling pitch: the first that fits a cylinder is the largest
    for (t, p) in suggest(features) {
        let taken = |(o, q, _): &(MetricThread, Placement, Sign)| {
            o.internal == t.internal
                && (q.model_radius - p.model_radius).abs() < NEAR
                && (q.back - p.back).abs() < NEAR
        };
        if out.iter().any(taken) {
            continue;
        }
        let d = 2.0 * p.model_radius;
        // a bore drawn at the thread's major diameter looks like any other
        // and nobody chooses the sizes ISO 261 advises against or keeps for one use
        if (t.internal && d > t.diameter - NEAR) || t.restriction().is_some() {
            continue;
        }
        // a wall of a pitch has to stay around the thread (no outside reference): a Ø7.8
        // bore through a Ø9 sleeve is no M9
        let thin = t.internal
            && features.iter().any(|f| {
                f.side == Side::Outer
                    && f.kind == FeatureKind::Diameter
                    && f.z_front > p.back + NEAR
                    && f.z_back < p.front - NEAR
                    && f.d_front < t.diameter + 2.0 * t.pitch
            });
        // nor does a thread hold on less than three turns (rule of thumb, no outside reference)
        if thin || p.front - p.back < 3.0 * t.pitch {
            continue;
        }
        let drilled = t.internal
            && coarse_pitch(t.diameter).is_some_and(|c| (c - t.pitch).abs() < NEAR)
            && (d - d.round()).abs() > NEAR
            && (is_tap_drill(d, t.diameter - t.pitch) || (d - t.minor_diameter()).abs() <= 0.02);
        if has_groove(&t, &p) {
            out.push((t, p, Sign::RunOutGroove));
        } else if drilled {
            out.push((t, p, Sign::TapDrill));
        }
    }
    out
}

/// Where the full-depth pass of a 60° insert with nose `nose_radius` ends (reference
/// point), so that no flank touches the part behind the thread, and a note when the thread
/// has no undercut to run into.
#[must_use]
pub fn end_z(p: &Placement, depth: f64, nose_radius: f64) -> (f64, Option<String>) {
    // half-width of the insert at the crest, about its nose centre
    let flank = (depth + nose_radius) * 30f64.to_radians().tan() + nose_radius;
    match p.undercut {
        Some((zf, zb)) => (((zf + zb) / 2.0).max(zb + flank + 0.1), None),
        None => {
            let z = p.back + flank + 0.5;
            (
                z,
                Some(format!(
                    "no thread undercut: the full thread ends {:.2} mm before the end of \
                     its cylinder (DIN 76-1 run-out)",
                    z - p.back
                )),
            )
        }
    }
}

/// Drive-line clearance (mm) where there is room for it. Regression value, no outside
/// reference.
pub const CLEARANCE: f64 = 1.0;

/// Gap (mm) behind a thread bar that leaves [`CLEARANCE`] as it is. No outside reference.
const BACK_GAP: f64 = 0.25;

/// Smallest gap (mm) a thread bar keeps to the wall behind it when it pulls out. No
/// outside reference.
const MIN_BACK_GAP: f64 = 0.05;

/// How far (mm) an inside thread bar may stand off the crest between passes without its
/// back touching the opposite wall: [`CLEARANCE`], or less in a small bore, where the room
/// left is shared evenly between the crest and the back. `None` when the bar does not go
/// `reach` mm deep into the bore of this thread at all.
///
/// Closed form: the bar's section lies on the bore's diameter through the tip and spans `w`
/// of it (widest section within `reach` of the tip, tip included); pulled out by
/// `clearance` plus the `K − d` of the first pass, its back keeps
/// `D1 − w − clearance − (K − d)` to the wall. External tools and bars without a known
/// plan keep [`CLEARANCE`].
#[must_use]
pub fn bar_clearance(tool: &Tool, thread: &MetricThread, reach: f64) -> Option<f64> {
    let Some(plan) = tool
        .body()
        .map(|b| &b.plan)
        .filter(|p| thread.internal && p.len() >= 2)
    else {
        return Some(CLEARANCE);
    };
    let nose = tool.nose_radius();
    let mut width = 0.0_f64;
    for w in plan.windows(2) {
        let ([s0, _, c0], [s1, _, c1]) = (w[0], w[1]);
        if s0 >= reach - 1e-9 {
            break;
        }
        let end = s1.min(reach);
        let at_end = if s1 - s0 < 1e-9 {
            c1
        } else {
            c0 + (c1 - c0) * (end - s0) / (s1 - s0)
        };
        width = width.max(c0.max(at_end) + nose);
    }
    let cycle = cycle_for(thread, 0.0, -reach, nose, CLEARANCE);
    let room = thread.cut_diameters().0 - width - (cycle.depth - cycle.depths()[0]);
    if room >= CLEARANCE + BACK_GAP {
        Some(CLEARANCE)
    } else {
        (room >= 2.0 * MIN_BACK_GAP).then_some(room / 2.0)
    }
}

/// The cycle that cuts `thread` from `z_start` (run-in included) to `z_end`, for a tool
/// whose reference point is the centre of a nose of radius `nose_radius`, with the drive
/// line `clearance` mm outside the crest.
#[must_use]
pub fn cycle_for(
    thread: &MetricThread,
    z_start: f64,
    z_end: f64,
    nose_radius: f64,
    clearance: f64,
) -> ThreadCycle {
    let (crest_d, _) = thread.cut_diameters();
    let depth = thread.depth();
    // the nose's lowest point (highest inside) touches the cut radius
    let s = if thread.internal { 1.0 } else { -1.0 };
    let crest_r = crest_d / 2.0 - s * nose_radius;
    let n = pass_count(depth);
    ThreadCycle {
        pitch: thread.pitch,
        z_start,
        z_end,
        drive_r: crest_r - s * clearance,
        crest_r,
        depth,
        first_depth: depth / f64::from(n).sqrt(),
        degression: 2.0,
        compound_deg: COMPOUND_DEG,
        spring_passes: 1,
    }
}

/// A threading cycle, in radial terms (mm) in the lathe half-plane.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThreadCycle {
    /// Lead per spindle revolution (mm): the pitch of a single-start thread.
    pub pitch: f64,
    /// Where each pass starts (the run-in end, in front of the thread).
    pub z_start: f64,
    /// Where the full-depth pass ends.
    pub z_end: f64,
    /// Radius of the drive line the tool starts and ends on (outside the crest: above it
    /// for external threads, below it for internal ones).
    pub drive_r: f64,
    /// Radius where cutting starts: the turned major radius outside, the bore inside.
    pub crest_r: f64,
    /// Full thread depth `K`, radial (mm).
    pub depth: f64,
    /// Depth of the first pass `J`, radial (mm).
    pub first_depth: f64,
    /// Depth degression `R` (1: constant depth; 2: constant area).
    pub degression: f64,
    /// Compound (infeed) angle `Q` (degrees, 0 for radial infeed).
    pub compound_deg: f64,
    /// Passes repeated at full depth.
    pub spring_passes: u32,
}

impl ThreadCycle {
    /// `+1` for an internal thread (cuts away from the axis), `−1` for an external one.
    #[must_use]
    pub fn side(&self) -> f64 {
        if self.crest_r > self.drive_r {
            1.0
        } else {
            -1.0
        }
    }

    /// The radial depth of every pass, spring passes included.
    #[must_use]
    pub fn depths(&self) -> Vec<f64> {
        let mut out = Vec::new();
        if self.first_depth > 0.0 && self.degression > 0.0 {
            for n in 1u32.. {
                let d = self.first_depth * f64::from(n).powf(1.0 / self.degression);
                // a hair above it when the last pass of the degression is the full depth:
                // rounding must not add a pass (#666)
                if d >= self.depth - 1e-9 || n > 10_000 {
                    break;
                }
                out.push(d);
            }
        }
        out.extend(std::iter::repeat_n(
            self.depth,
            1 + self.spring_passes as usize,
        ));
        out
    }

    /// The cycle's moves from the drive line at the start, back to the drive line at the
    /// end: rapid out and along, rapid in, cut (synchronised feed), rapid out, per pass.
    #[must_use]
    pub fn path(&self) -> Toolpath {
        let s = self.side();
        let t = (self.z_end - self.z_start).signum();
        let tan_q = self.compound_deg.to_radians().tan();
        let mut p = Toolpath::new(Zr::new(self.z_start, self.drive_r));
        for d in self.depths() {
            let away = self.drive_r - s * (self.depth - d);
            let r = self.crest_r + s * d;
            let zs = self.z_start + t * d * tan_q;
            let ze = self.z_end - t * (self.depth - d) * tan_q;
            p.rapid(Zr::new(zs, away));
            p.rapid(Zr::new(zs, r));
            p.thread(Zr::new(ze, r), self.pitch);
            p.rapid(Zr::new(ze, away));
        }
        p
    }

    /// The radius of the thread's root.
    #[must_use]
    pub fn root_r(&self) -> f64 {
        self.crest_r + self.side() * self.depth
    }

    /// The `G76` words that make this cycle, in diameter mode (`G7`):
    /// `P Z I J K R Q H`, with `I`, `J`, `K` on the diameter. `J` is rounded up to the four
    /// decimals it is written with: rounded down, the last pass of the degression would stop
    /// a hair above `K` and the cycle would add a pass that takes nothing.
    #[must_use]
    pub fn g76_words(&self) -> [(char, f64); 8] {
        const WRITTEN: f64 = 1e4;
        // the depth as written, for as many passes as planned
        let depth = (2.0 * self.depth * WRITTEN).round() / WRITTEN;
        let passes = (self.depth / self.first_depth)
            .powf(self.degression)
            .round();
        let whole = self.first_depth * passes.powf(1.0 / self.degression);
        let first = if (whole - self.depth).abs() < 1e-9 {
            // the planned first pass reaches the depth in a whole number of passes
            (depth / passes.powf(1.0 / self.degression) * WRITTEN + 1e-3).ceil() / WRITTEN
        } else {
            2.0 * self.first_depth
        };
        [
            ('P', self.pitch),
            ('Z', self.z_end),
            ('I', 2.0 * (self.crest_r - self.drive_r)),
            ('J', first),
            ('K', 2.0 * self.depth),
            ('R', self.degression),
            ('Q', self.compound_deg),
            ('H', f64::from(self.spring_passes)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cylinder(d: f64, z_front: f64, z_back: f64) -> Feature {
        Feature {
            kind: FeatureKind::Diameter,
            side: Side::Outer,
            z_front,
            z_back,
            d_front: d,
            d_back: d,
            depth: 0.0,
            profile: vec![Zr::new(z_front, d / 2.0), Zr::new(z_back, d / 2.0)],
        }
    }

    #[test]
    fn equal_cylinders_give_the_frontmost_whatever_the_rounding() {
        // Regression (no outside reference): two Ø20 cylinders a groove apart, whose
        // diameters differ in the last bits as tessellation leaves them; the thread goes
        // on the front one, the one a tool can run onto, either way round.
        let req = ThreadRequest {
            thread: MetricThread::new(20.0, 1.5, false),
            length: None,
        };
        for e in [1e-12, -1e-12] {
            let f = [
                cylinder(20.0 + 2.0 * e, -1.0, -21.0),
                cylinder(20.0 - e, -24.0, -30.0),
            ];
            assert_eq!(place(&req, &f).unwrap().back, -21.0, "{e}");
        }
        // a cylinder clearly closer to the nominal diameter still wins
        let f = [cylinder(19.8, -1.0, -21.0), cylinder(20.0, -24.0, -30.0)];
        assert_eq!(place(&req, &f).unwrap().back, -30.0);
    }

    // Reference: ISO 2306 tap drills of the coarse threads, as printed on drill boxes. The
    // whole-millimetre ones (M6 5.0, M14 12.0, M16 14.0) are plain bores until a groove says
    // otherwise, and 9.0 and 24.05 are no tap drills at all.
    #[test]
    fn tap_drill_bores_are_probably_threads() {
        let thread_in = |d: f64| {
            let bore = Feature {
                side: Side::Inner,
                ..cylinder(d, 0.0, -20.0)
            };
            let found = likely(&[bore]);
            found.first().map(|(t, _, _)| t.designation())
        };
        for (drill, thread) in [
            (2.5, "M3-6H"),
            (3.3, "M4-6H"),
            (4.2, "M5-6H"),
            (6.8, "M8-6H"),
            (8.5, "M10-6H"),
            (10.2, "M12-6H"),
            (17.5, "M20-6H"),
        ] {
            assert_eq!(thread_in(drill).as_deref(), Some(thread), "{drill}");
        }
        let sleeve = Feature {
            side: Side::Inner,
            ..cylinder(6.8, 0.0, -20.0)
        };
        assert!(likely(&[cylinder(9.0, 0.0, -20.0), sleeve]).is_empty());
        let short = Feature {
            side: Side::Inner,
            ..cylinder(6.8, 0.0, -3.0)
        };
        assert!(likely(&[short]).is_empty());
        for plain in [5.0, 9.0, 12.0, 14.0, 24.05] {
            assert_eq!(thread_in(plain), None, "{plain}");
        }
    }

    // Reference: construction (DIN 76-1 thread undercut behind the cylinder, its rim
    // broken 0.2 × 45° as an ISO 13715 edge note asks). The thread runs out through the
    // break into the undercut, as it does without the break.
    #[test]
    fn a_broken_undercut_rim_keeps_the_undercut() {
        use intuicam_analysis::{recognize_features, TurnProfile};
        let p = |z, r| Zr::new(z, r);
        let profile = |rim: &[Zr]| {
            let mut outer = vec![p(0.0, 0.0), p(0.0, 9.0), p(-1.0, 10.0)];
            outer.extend_from_slice(rim);
            outer.extend([p(-24.0, 8.5), p(-24.0, 12.0), p(-30.0, 12.0), p(-30.0, 0.0)]);
            TurnProfile {
                outer,
                length: 30.0,
                max_radius: 12.0,
                ..TurnProfile::default()
            }
        };
        let req = ThreadRequest {
            thread: MetricThread::new(20.0, 1.5, false),
            length: None,
        };
        let sharp = recognize_features(&profile(&[p(-21.0, 10.0), p(-21.0, 8.5)]));
        let broken = recognize_features(&profile(&[p(-20.8, 10.0), p(-21.0, 9.8), p(-21.0, 8.5)]));
        let a = place(&req, &sharp).unwrap();
        let b = place(&req, &broken).unwrap();
        assert_eq!(a.undercut, Some((-21.0, -24.0)));
        assert_eq!(b.undercut, a.undercut);
        assert_eq!((a.back, b.back), (-21.0, -21.0));
        assert_eq!(b.front, 0.0);
        // and it is offered on that cylinder
        assert!(suggest(&broken)
            .iter()
            .any(|(t, q)| *t == req.thread && *q == b));
    }

    // Reference: the constant-area law (R 2) makes pass n end at J·√n; with J = K/√n the
    // n-th constant-area pass reaches the full depth, so the cycle has n passes then the
    // spring pass, and the last increment is K·(1 − √(1 − 1/n)).
    #[test]
    fn a_thread_gets_constant_area_passes_to_its_depth() {
        let t = MetricThread::parse("M20x2.5-6g", false).unwrap();
        let c = cycle_for(&t, 7.5, -26.0, 0.05, 1.0);
        let n = pass_count(t.depth());
        assert_eq!(n, 10); // h3 = 1.5336 mm, less (Td - Td2)/4 = 0.041
        let d = c.depths();
        assert_eq!(d.len() as u32, n + 1, "{d:?}");
        let last_step = d[d.len() - 2] - d[d.len() - 3];
        assert!(
            last_step <= LAST_PASS_DEPTH && last_step > 0.05,
            "{last_step}"
        );
        // the nose touches the middle of the crest's zone, 19.623 to 19.958 (DIN 13, 6g), and
        // the root d3 + es, less half of Td2 = 0.170
        assert!((c.crest_r - 0.05 - 19.7905 / 2.0).abs() < 1e-9);
        assert!((c.root_r() - 0.05 - (t.root_diameter() - 0.042 - 0.085) / 2.0).abs() < 1e-9);
        assert!((c.drive_r - c.crest_r - 1.0).abs() < 1e-12);
        // inside: the nose's top touches the bore, the cut goes outwards
        let nut = MetricThread::parse("M24x1.5-6H", true).unwrap();
        let ci = cycle_for(&nut, 4.5, -20.0, 0.05, 1.0);
        assert_eq!(ci.side(), 1.0);
        // Sandvik Coromant's threading guide (C-2920:031): an infeed clearance of 3° to 5° to the
        // 30° flank
        assert!((3.0..=5.0).contains(&(30.0 - c.compound_deg)));
        // half of TD2 = 0.200 beyond D (ISO 965-1)
        assert!((ci.root_r() + 0.05 - 12.05).abs() < 1e-9);
    }

    // Reference: LinuxCNC's G-code reference, G76: pass n is J·n^(1/R) deep and the cycle ends
    // with the first pass that reaches K. With the words as they are written (four decimals)
    // it makes as many passes as planned, never one more (`post.rs` runs two on `rs274`).
    #[test]
    fn the_written_g76_words_keep_the_number_of_passes() {
        for um in 100..2000 {
            for n in 3..25 {
                let depth = f64::from(um) * 1e-3 + 0.000_037;
                let c = ThreadCycle {
                    pitch: 1.5,
                    z_start: 5.0,
                    z_end: -30.0,
                    drive_r: 11.0,
                    crest_r: 10.5,
                    depth,
                    first_depth: depth / f64::from(n).sqrt(),
                    degression: 2.0,
                    compound_deg: 29.5,
                    spring_passes: 1,
                };
                let words = c.g76_words();
                let written = |k| {
                    let v = words.iter().find(|w| w.0 == k).unwrap().1;
                    format!("{v:.4}").parse::<f64>().unwrap()
                };
                let (j, k) = (written('J'), written('K'));
                assert!(j * f64::from(n).sqrt() >= k, "{n} passes to {depth}");
                assert!(j * f64::from(n - 1).sqrt() < k, "{n} passes to {depth}");
                // and the plan draws and times the same passes, spring pass included (#666)
                assert_eq!(c.depths().len(), n as usize + 1, "{n} passes to {depth}");
            }
        }
    }

    // Reference: LinuxCNC G-code reference, G76: pass depth J·n^(1/R) while below K,
    // then K, then H spring passes. J 0.2, K 0.767, R 2: n = 1..14 (0.2·√14 = 0.748),
    // then K, then one spring pass: 16 passes.
    #[test]
    fn depths_follow_the_degression_law() {
        let c = ThreadCycle {
            pitch: 2.5,
            z_start: 5.0,
            z_end: -30.0,
            drive_r: 11.0,
            crest_r: 10.5,
            depth: 0.767,
            first_depth: 0.2,
            degression: 2.0,
            compound_deg: 0.0,
            spring_passes: 1,
        };
        let d = c.depths();
        assert_eq!(d.len(), 16);
        assert!((d[3] - 0.4).abs() < 1e-12);
        assert!((d[13] - 0.2 * 14f64.sqrt()).abs() < 1e-12);
        assert_eq!(&d[14..], &[0.767, 0.767]);
        assert!((c.root_r() - 9.733).abs() < 1e-12);
        // constant depth: R 1
        let c1 = ThreadCycle {
            degression: 1.0,
            first_depth: 0.15,
            depth: 0.9201,
            spring_passes: 0,
            ..c
        };
        assert_eq!(c1.depths().len(), 7);
    }
}
