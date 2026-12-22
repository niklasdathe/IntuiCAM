//! A part that exists, read from its IntuiSCAN profile as turning features (#411).
//!
//! [`ScannedPart::from_profile`] turns the samples of a [`MeasuredProfile`] into what a
//! machinist would name: diameters, tapers, grooves and chamfers, each with its size and,
//! where the scanner vouches for its samples, the expanded uncertainty and run-out.
//!
//! * **Measured** surfaces are fitted to samples without any flag. A run of them is split
//!   where it leaves a straight line by more than the scan's own uncertainty, so noise
//!   the uncertainty explains never becomes a feature.
//! * The scanner flags every sample on a steep slope as a *transition*. A chamfer or a
//!   shoulder is seen in nothing else, so it is **estimated** from samples that carry this
//!   flag and no other, and has no uncertainty ([`ScannedFeature::measured`] is `None`).
//! * A stretch of more than 1 mm without usable samples is **unknown**
//!   ([`ScannedPart::unknown`]): it is never filled in, and nothing is cut there.
//!
//! * A stretch that is **not round** ([`ScannedPart::not_round`]): over one turn the radius
//!   swings by more than run-out and slope explain, as a flat, a hexagon or a keyway makes
//!   it. Nothing is cut there. The silhouette of a keyway is that of a flat as wide as the
//!   key, so the two cannot be told apart, and its depth is not seen at all.
//!
//! The scanner sees the outside only: bores, the faces and what the jaws hide are not in
//! the result. The profile's `z` is taken as it is, 0 on the front face.

use intuicam_analysis::{recognize_features, FeatureKind, TurnProfile};
use intuicam_geom::Zr;
use serde::{Deserialize, Serialize};

use crate::scan::{MeasuredProfile, Sample, STEP_MM};

/// The flag IntuiSCAN sets on a shoulder or a steep slope (`flags::TRANSITION` of its
/// `profile.rs`; `edges-v1.md`, "shoulder transition"). Samples with this flag and no
/// other give the shape of chamfers and shoulders, never a measured size.
const TRANSITION: u32 = 1;
/// Longest stretch (mm) without usable samples that still counts as an edge or a
/// shoulder. Regression value.
const MAX_BLIND: f64 = 1.0;
/// Fewest samples a surface is fitted to.
const MIN_SAMPLES: usize = 3;
/// Furthest (as a share of the sample spacing) a transition sample may lie off the line of
/// a chamfer. Regression value.
const CHAMFER_FIT: f64 = 0.03;

/// Deviation (mm) from a round section, beyond run-out and slope, from which a sample is not
/// round: the threshold above which the scanner itself flags a section (`shoulder_um`).
const OUT_OF_ROUND: f64 = STEP_MM;

/// Why a profile gives no part.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScanPartError {
    /// No surface with enough reliable samples.
    #[error("the scan shows no surface: it has no {MIN_SAMPLES} reliable samples in a row")]
    NothingSeen,
}

/// What the scanner measured on one surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// Mean diameter (mm).
    pub diameter_mm: f64,
    /// Expanded uncertainty (k = 2) of the diameter (mm): the largest of its samples.
    pub uncertainty_mm: f64,
    /// Largest circular run-out about the spindle axis (mm).
    pub runout_mm: f64,
    /// Largest diameter (mm) a cut true to the spindle leaves without a spot of the old
    /// surface: twice the smallest radius seen, less the uncertainty.
    pub cleans_up_at_mm: f64,
    /// Reliable samples on it.
    pub samples: usize,
}

/// One feature of the scanned part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScannedFeature {
    /// What it is.
    pub kind: FeatureKind,
    /// Front end (mm, ISO 841).
    pub z_front: f64,
    /// Back end (mm).
    pub z_back: f64,
    /// Diameter at the front end (mm); a groove's floor.
    pub d_front: f64,
    /// Diameter at the back end (mm); a groove's floor.
    pub d_back: f64,
    /// Depth of a groove under its lower rim (mm), else 0.
    pub depth: f64,
    /// The measurement; `None` for a shape estimated from transition samples.
    pub measured: Option<Measured>,
}

impl ScannedFeature {
    /// `Ø20.011`, `groove Ø16.969`, `chamfer Ø18.03 → Ø20.01`.
    #[must_use]
    pub fn label(&self) -> String {
        let (f, b) = (self.d_front, self.d_back);
        match self.kind {
            FeatureKind::Diameter => format!("Ø{f:.3}"),
            FeatureKind::Groove => format!("groove Ø{f:.3}"),
            FeatureKind::Chamfer => format!("chamfer Ø{f:.2} → Ø{b:.2}"),
            FeatureKind::Taper => format!("taper Ø{f:.3} → Ø{b:.3}"),
            _ => format!("contour Ø{f:.2} → Ø{b:.2}"),
        }
    }
}

/// A stretch of the part's envelope.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Level {
    /// Front end (mm).
    pub z_front: f64,
    /// Back end (mm).
    pub z_back: f64,
    /// Largest radius anything of the part can have there (mm).
    pub r: f64,
}

/// A stretch whose section is no circle: flats, a hexagon, a keyway.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NotRound {
    /// Front end (mm).
    pub z_front: f64,
    /// Back end (mm).
    pub z_back: f64,
    /// Smallest diameter seen (mm): twice the distance of a flat from the axis.
    pub d_min: f64,
    /// Largest diameter seen (mm).
    pub d_max: f64,
}

/// A part as IntuiSCAN saw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScannedPart {
    /// Its features, front to back.
    pub features: Vec<ScannedFeature>,
    /// The outside contour, front to back.
    pub contour: Vec<Zr>,
    /// The envelope, front to back without gaps: run-out and uncertainty included. This is
    /// the material tools have to expect.
    pub envelope: Vec<Level>,
    /// Stretches the scan says nothing about, `[z_front, z_back]`.
    pub unknown: Vec<[f64; 2]>,
    /// Stretches that are not round, front to back.
    #[serde(default)]
    pub not_round: Vec<NotRound>,
    /// Back end of the scan (mm).
    pub z_back: f64,
    /// [`MeasuredProfile::source`].
    pub source: Option<String>,
    /// Identifier of the scanner's calibration.
    pub calibration: String,
}

/// A straight piece of the meridian, `r = a + b·z`.
#[derive(Debug, Clone, Copy)]
struct Piece {
    a: f64,
    b: f64,
    /// First and last sample, front to back.
    first: usize,
    last: usize,
    measured: bool,
}

impl Piece {
    fn at(&self, z: f64) -> f64 {
        self.a + self.b * z
    }
}

/// A sample with every value there.
#[derive(Debug, Clone, Copy)]
struct Point {
    z: f64,
    r: f64,
    r_min: f64,
    r_max: f64,
    runout: f64,
    /// Expanded uncertainty of the diameter (mm).
    u: f64,
    flags: u32,
    /// How far the radius swings over a turn beyond the run-out (mm).
    swing: f64,
    /// Largest gap between the angles it was seen from (rad).
    gap: f64,
    /// On a stretch that is not round.
    odd: bool,
}

fn point(s: &Sample, offset: f64, u_offset: f64) -> Option<Point> {
    let runout = s.runout.unwrap_or(0.0);
    let (low, high) = (s.r_min?, s.r_max?);
    let p = Point {
        z: s.z?,
        r: s.r_mean? + offset / 2.0,
        r_min: low + offset / 2.0,
        r_max: high + offset / 2.0,
        runout,
        u: (s.u95_um? * 1e-3).hypot(2.0 * u_offset),
        flags: s.flags,
        swing: s
            .form
            .map_or(high - low - runout, |f| f.form_max - f.form_min),
        #[allow(clippy::cast_precision_loss)]
        gap: s
            .form
            .map_or(std::f64::consts::TAU / s.n.max(1) as f64, |f| f.theta_gap),
        odd: false,
    };
    [p.z, p.r, p.r_min, p.r_max, p.runout, p.u, p.swing, p.gap]
        .iter()
        .all(|v| v.is_finite())
        .then_some(p)
}

/// Least-squares line through `pts` and its largest residual.
fn line(pts: &[Point]) -> (f64, f64, f64) {
    #[allow(clippy::cast_precision_loss)]
    let n = pts.len() as f64;
    let (mz, mr) = (
        pts.iter().map(|p| p.z).sum::<f64>() / n,
        pts.iter().map(|p| p.r).sum::<f64>() / n,
    );
    let szz: f64 = pts.iter().map(|p| (p.z - mz).powi(2)).sum();
    let szr: f64 = pts.iter().map(|p| (p.z - mz) * (p.r - mr)).sum();
    let b = if szz > 0.0 { szr / szz } else { 0.0 };
    let a = mr - b * mz;
    let worst = pts
        .iter()
        .map(|p| (p.r - a - b * p.z).abs())
        .fold(0.0, f64::max);
    (a, b, worst)
}

/// Splits the reliable samples `first..=last` into straight pieces no sample leaves by
/// more than `tol`: at the sample furthest from the chord, as Douglas and Peucker do.
fn split(pts: &[Point], first: usize, last: usize, tol: f64, out: &mut Vec<Piece>) {
    if last + 1 < first + MIN_SAMPLES {
        return;
    }
    let run = &pts[first..=last];
    let (mut a, mut b, worst) = line(run);
    if worst > tol {
        let (p, q) = (pts[first], pts[last]);
        let slope = (q.r - p.r) / (q.z - p.z);
        let off = |i: usize| (pts[i].r - p.r - slope * (pts[i].z - p.z)).abs();
        let at = (first + 1..last)
            .max_by(|&i, &j| off(i).total_cmp(&off(j)))
            .unwrap_or(first);
        split(pts, first, at, tol, out);
        split(pts, at + 1, last, tol, out);
        return;
    }
    if (b * (pts[first].z - pts[last].z)).abs() <= tol {
        #[allow(clippy::cast_precision_loss)]
        let mean = run.iter().map(|p| p.r).sum::<f64>() / run.len() as f64;
        (a, b) = (mean, 0.0);
    }
    out.push(Piece {
        a,
        b,
        first,
        last,
        measured: true,
    });
}

/// Marks the samples on stretches that are not round and gives those stretches as first and
/// last sample. On a slope or a step the radius swings too, because one sample is seen over
/// a turn's length of z: at most by what the mean radius changes from the sample before to
/// the one behind. Fewer than [`MIN_SAMPLES`] together are an edge.
///
/// Stretches closer than [`MAX_BLIND`] are one: seen from twelve angles, a hexagon reads the
/// same radius from all of them wherever they stand evenly beside its corners.
fn mark_odd(pts: &mut [Point], dz: f64) -> Vec<(usize, usize)> {
    let n = pts.len();
    let odd: Vec<bool> = (0..n)
        .map(|i| {
            let near = &pts[i.saturating_sub(1)..(i + 2).min(n)];
            let most = near.iter().map(|p| p.r).fold(f64::NEG_INFINITY, f64::max);
            let least = near.iter().map(|p| p.r).fold(f64::INFINITY, f64::min);
            pts[i].flags & !TRANSITION == 0 && pts[i].swing - (most - least) > OUT_OF_ROUND
        })
        .collect();
    // first and last sample, and how many of them are odd
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    for i in (0..n).filter(|&i| odd[i]) {
        match runs.last_mut() {
            Some((_, last, count)) if pts[*last].z - pts[i].z <= MAX_BLIND + dz => {
                (*last, *count) = (i, *count + 1);
            }
            _ => runs.push((i, i, 1)),
        }
    }
    runs.retain(|&(_, _, count)| count >= MIN_SAMPLES);
    for &(first, last, _) in &runs {
        pts[first..=last].iter_mut().for_each(|p| p.odd = true);
    }
    runs.into_iter()
        .map(|(first, last, _)| (first, last))
        .collect()
}

/// The longest straight slope among the transition samples of `range`.
fn slope(pts: &[Point], range: std::ops::Range<usize>, dz: f64) -> Option<Piece> {
    let mut best: Option<Piece> = None;
    for first in range.clone() {
        let mut last = first;
        while last < range.end
            && pts[last].flags == TRANSITION
            && !pts[last].odd
            && (last == first || pts[last - 1].z - pts[last].z <= 1.5 * dz)
        {
            last += 1;
            let n = last - first;
            if n < MIN_SAMPLES {
                continue;
            }
            let (a, b, worst) = line(&pts[first..last]);
            if worst > CHAMFER_FIT * dz {
                break;
            }
            if best.is_none_or(|p| n > p.last + 1 - p.first) {
                best = Some(Piece {
                    a,
                    b,
                    first,
                    last: last - 1,
                    measured: false,
                });
            }
        }
    }
    best
}

impl ScannedPart {
    /// Reads the part out of a measured profile. A [`Surface`](crate::scan::Surface) offset
    /// in the file is added to every diameter and its uncertainty combined with theirs, as
    /// [`compare`](crate::scan::compare) does.
    ///
    /// # Errors
    ///
    /// [`ScanPartError::NothingSeen`] when no surface has enough reliable samples.
    pub fn from_profile(profile: &MeasuredProfile) -> Result<Self, ScanPartError> {
        let dz = profile.spacing();
        let (offset, u_offset) = profile.surface.map_or((0.0, 0.0), |s| {
            (s.contact_minus_optical_um * 1e-3, s.u_um * 1e-3)
        });
        let mut pts: Vec<Point> = profile
            .samples
            .iter()
            .filter_map(|s| point(s, offset, u_offset))
            .filter(|p| p.z <= dz / 2.0)
            .collect();
        pts.sort_by(|p, q| q.z.total_cmp(&p.z));

        let odd = mark_odd(&mut pts, dz);
        let round = |p: &Point| p.flags == 0 && !p.odd;
        // as high as anything seen there
        let mut pieces: Vec<Piece> = odd
            .iter()
            .map(|&(first, last)| Piece {
                a: pts[first..=last]
                    .iter()
                    .map(|p| p.r_max)
                    .fold(0.0, f64::max),
                b: 0.0,
                first,
                last,
                measured: false,
            })
            .collect();
        let mut i = 0;
        while i < pts.len() {
            if !round(&pts[i]) {
                i += 1;
                continue;
            }
            let first = i;
            while i + 1 < pts.len() && round(&pts[i + 1]) && pts[i].z - pts[i + 1].z <= 1.5 * dz {
                i += 1;
            }
            // the uncertainty of the radius: what a deviation has to exceed to be a shape
            let mut u: Vec<f64> = pts[first..=i].iter().map(|p| p.u / 2.0).collect();
            u.sort_by(f64::total_cmp);
            split(&pts, first, i, u[u.len() / 2].max(1e-3), &mut pieces);
            i += 1;
        }
        if pieces.is_empty() {
            return Err(ScanPartError::NothingSeen);
        }
        pieces.sort_by_key(|p| p.first);
        let behind = pieces[pieces.len() - 1].last + 1..pts.len();
        let slopes: Vec<Piece> = std::iter::once(0..pieces[0].first)
            .chain(pieces.windows(2).map(|w| w[0].last + 1..w[1].first))
            .chain(std::iter::once(behind))
            .filter_map(|gap| slope(&pts, gap, dz))
            .collect();
        pieces.extend(slopes);
        pieces.sort_by_key(|p| p.first);

        let z_back = pts[pts.len() - 1].z - dz / 2.0;
        let mut unknown = Vec::new();
        let contour = contour(&pts, &pieces, dz, z_back, &mut unknown);
        let envelope = envelope(&pts, &pieces, dz, z_back);
        let not_round: Vec<NotRound> = odd
            .iter()
            .map(|&(first, last)| {
                let on = &pts[first..=last];
                NotRound {
                    z_front: (on[0].z + dz / 2.0).min(0.0),
                    z_back: on[on.len() - 1].z - dz / 2.0,
                    d_min: 2.0 * on.iter().map(|p| p.r_min).fold(f64::INFINITY, f64::min),
                    d_max: 2.0 * on.iter().map(|p| p.r_max).fold(0.0, f64::max),
                }
            })
            .collect();
        let features = features(&pts, &pieces, &contour, z_back, &not_round, dz);
        Ok(Self {
            features,
            contour,
            envelope,
            unknown,
            not_round,
            z_back,
            source: profile.source.clone(),
            calibration: profile.calibration.clone(),
        })
    }

    /// Whether the scan was simulated, and so says nothing about a real part.
    #[must_use]
    pub fn simulated(&self) -> bool {
        self.source.as_deref() == Some("sim")
    }

    /// Radius of the contour at `z`; the larger one at a shoulder.
    #[must_use]
    pub fn radius_at(&self, z: f64) -> f64 {
        radius_at(&self.contour, z)
    }
}

/// Radius of a front-to-back contour at `z`, the larger one at a step; its ends go on.
fn radius_at(contour: &[Zr], z: f64) -> f64 {
    let (first, last) = (contour[0], contour[contour.len() - 1]);
    if z > first.z {
        return first.r;
    }
    if z < last.z {
        return last.r;
    }
    contour
        .windows(2)
        .filter(|w| z <= w[0].z && z >= w[1].z)
        .map(|w| {
            let l = w[0].z - w[1].z;
            if l < 1e-9 {
                w[0].r.max(w[1].r)
            } else {
                w[0].r + (w[1].r - w[0].r) * (w[0].z - z) / l
            }
        })
        .fold(0.0, f64::max)
}

/// Whether the stretch between two pieces is one the scan says nothing about.
fn blind(pts: &[Point], from: f64, to: f64, gap: std::ops::Range<usize>, dz: f64) -> bool {
    let mut last = from;
    let mut widest: f64 = 0.0;
    for p in pts[gap].iter().filter(|p| p.flags & !TRANSITION == 0) {
        widest = widest.max(last - p.z - dz);
        last = p.z;
    }
    widest.max(last - to - dz) > MAX_BLIND
}

fn contour(
    pts: &[Point],
    pieces: &[Piece],
    dz: f64,
    z_back: f64,
    unknown: &mut Vec<[f64; 2]>,
) -> Vec<Zr> {
    let (first, last) = (pieces[0], pieces[pieces.len() - 1]);
    let mut out = vec![Zr::new(0.0, first.at(0.0))];
    if blind(pts, dz / 2.0, pts[first.first].z, 0..first.first, dz) {
        unknown.push([0.0, pts[first.first].z + dz / 2.0]);
    }
    for w in pieces.windows(2) {
        let (p, q) = (w[0], w[1]);
        let (zp, zq) = (pts[p.last].z, pts[q.first].z);
        let gap = p.last + 1..q.first;
        if blind(pts, zp, zq, gap.clone(), dz) {
            // the higher of both ends: nothing is known, so nothing lower is claimed
            let r = p.at(zp).max(q.at(zq));
            let (f, b) = (zp - dz / 2.0, zq + dz / 2.0);
            out.extend([
                Zr::new(f, p.at(f)),
                Zr::new(f, r),
                Zr::new(b, r),
                Zr::new(b, q.at(b)),
            ]);
            unknown.push([f, b]);
            continue;
        }
        // two slopes that meet between their samples
        if (p.b - q.b).abs() > 1e-6 {
            let z = (q.a - p.a) / (p.b - q.b);
            if z <= zp + dz && z >= zq - dz {
                out.push(Zr::new(z, p.at(z)));
                continue;
            }
        }
        // a shoulder: where a step leaves the same area under the samples between
        let (rp, rq) = (p.at(zp), q.at(zq));
        let edge = zp - dz / 2.0;
        let share: f64 = pts[gap]
            .iter()
            .map(|s| ((s.r - rq) / (rp - rq)).clamp(0.0, 1.0))
            .sum();
        let z = (edge - share * dz).clamp(zq.min(edge), edge);
        out.extend([Zr::new(z, p.at(z)), Zr::new(z, q.at(z))]);
    }
    if blind(pts, pts[last.last].z, z_back, last.last + 1..pts.len(), dz) {
        unknown.push([pts[last.last].z - dz / 2.0, z_back]);
    }
    out.push(Zr::new(z_back, last.at(z_back)));
    out
}

/// Half the gap (rad) between two viewing angles over which a corner's height is still
/// worked out: at 60° it is twice what was seen.
const MAX_HALF_GAP: f64 = std::f64::consts::FRAC_PI_3;

fn envelope(pts: &[Point], pieces: &[Piece], dz: f64, z_back: f64) -> Vec<Level> {
    let mut u: Vec<f64> = pts.iter().filter(|p| p.flags == 0).map(|p| p.u).collect();
    u.sort_by(f64::total_cmp);
    let typical = u.get(u.len() / 2).copied().unwrap_or(0.0);
    // the stated uncertainty of a sample on a step is the step itself; its largest radius
    // was seen, and is as uncertain as any other
    // between two of the angles it was seen from, a corner may stand higher: the silhouette
    // of a corner at radius R, seen φ beside it, is R·cos φ
    let corner = |p: &Point| {
        if p.odd {
            1.0 / (p.gap / 2.0).min(MAX_HALF_GAP).cos()
        } else {
            1.0
        }
    };
    let mut r: Vec<f64> = pts
        .iter()
        .map(|p| p.r_max * corner(p) + typical / 2.0)
        .collect();
    for p in pieces.iter().filter(|p| p.measured && p.b == 0.0) {
        let on = p.first..=p.last;
        let top = pts[on.clone()]
            .iter()
            .map(|s| s.r_max + s.u / 2.0)
            .fold(0.0, f64::max);
        r[on].fill(top);
    }
    let mut out: Vec<Level> = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        let front = out.last().map_or(0.0, |l| l.z_back);
        let back = pts.get(i + 1).map_or(z_back, |q| (p.z + q.z) / 2.0);
        // across a hole in the samples the part may be as high as on either side of it
        let hole = pts.get(i + 1).filter(|q| p.z - q.z > 1.5 * dz);
        let ends: &[(f64, f64)] = &match hole {
            Some(q) => [(p.z - dz / 2.0, r[i]), (q.z + dz / 2.0, r[i].max(r[i + 1]))],
            None => [(back, r[i]), (back, r[i])],
        };
        let mut z_front = front;
        for &(z_back, r) in ends {
            if z_front - z_back < 1e-9 {
                continue;
            }
            match out.last_mut() {
                Some(l) if (l.r - r).abs() < 1e-9 => l.z_back = z_back,
                _ => out.push(Level { z_front, z_back, r }),
            }
            z_front = z_back;
        }
    }
    out
}

/// What of `z_front` … `z_back` is round, front to back.
fn round_parts(z_front: f64, z_back: f64, not_round: &[NotRound]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut from = z_front;
    for n in not_round {
        if n.z_front <= z_back || n.z_back >= from {
            continue;
        }
        out.push((from, n.z_front));
        from = n.z_back;
    }
    out.push((from, z_back));
    out
}

fn features(
    pts: &[Point],
    pieces: &[Piece],
    contour: &[Zr],
    z_back: f64,
    not_round: &[NotRound],
    dz: f64,
) -> Vec<ScannedFeature> {
    let mut outer = vec![Zr::new(0.0, 0.0)];
    outer.extend_from_slice(contour);
    outer.push(Zr::new(z_back, 0.0));
    let profile = TurnProfile {
        max_radius: contour.iter().map(|p| p.r).fold(0.0, f64::max),
        outer,
        length: -z_back,
        ..TurnProfile::default()
    };
    recognize_features(&profile)
        .into_iter()
        .filter(|f| {
            !matches!(
                f.kind,
                FeatureKind::FrontFace | FeatureKind::BackFace | FeatureKind::Shoulder
            )
        })
        .flat_map(|f| {
            // a stretch that is not round is no feature; what is left of one beside it is
            let whole = [(f.z_front, f.z_back)];
            let parts = round_parts(f.z_front, f.z_back, not_round);
            let cut = parts.as_slice() != whole;
            parts
                .into_iter()
                .filter(move |(front, back)| !cut || front - back > 1.5 * dz)
                .map(move |(z_front, z_back)| {
                    let at = |z: f64, d: f64| if cut { 2.0 * radius_at(contour, z) } else { d };
                    let mut g = f.clone();
                    (g.d_front, g.d_back) =
                        (at(z_front - 1e-6, f.d_front), at(z_back + 1e-6, f.d_back));
                    (g.z_front, g.z_back) = (z_front, z_back);
                    g
                })
                .collect::<Vec<_>>()
        })
        .map(|f| {
            // the piece that is this surface; for a groove, its floor
            let inside = |p: &&Piece| {
                let z = (pts[p.first].z + pts[p.last].z) / 2.0;
                p.measured && z < f.z_front && z > f.z_back
            };
            let piece = pieces
                .iter()
                .filter(inside)
                .min_by(|p, q| p.at(pts[p.first].z).total_cmp(&q.at(pts[q.first].z)));
            let measured = piece.map(|p| {
                let on = &pts[p.first..=p.last];
                let most = |v: fn(&Point) -> f64| on.iter().map(v).fold(0.0, f64::max);
                #[allow(clippy::cast_precision_loss)]
                let mean = on.iter().map(|s| s.r).sum::<f64>() / on.len() as f64;
                Measured {
                    diameter_mm: 2.0 * mean,
                    uncertainty_mm: most(|s| s.u),
                    runout_mm: most(|s| s.runout),
                    cleans_up_at_mm: on
                        .iter()
                        .map(|s| 2.0 * s.r_min - s.u)
                        .fold(f64::INFINITY, f64::min),
                    samples: on.len(),
                }
            });
            let floor = (f.kind == FeatureKind::Groove).then(|| {
                f.profile
                    .iter()
                    .map(|p| 2.0 * p.r)
                    .fold(f64::INFINITY, f64::min)
            });
            ScannedFeature {
                kind: f.kind,
                z_front: f.z_front,
                z_back: f.z_back,
                d_front: floor.unwrap_or(f.d_front),
                d_back: floor.unwrap_or(f.d_back),
                depth: if f.kind == FeatureKind::Groove {
                    f.depth
                } else {
                    0.0
                },
                measured,
            }
        })
        .collect()
}
