//! Reworking a part that is already there: cutting only where its contour changes (#411).
//!
//! Planned from a bar, a contour pass follows the whole part. On a scanned part that is
//! mostly finished it would run along surfaces that stay as they are. Here a contour pass
//! keeps only the stretches that cut material standing outside the wanted contour, each
//! with a lead-in and a lead-out along the contour.

use geo::{BoundingRect, MultiPolygon};
use intuicam_geom::lathe::Zr;

use crate::config::ConfigSpace;
use crate::grid::GridOps;
use crate::ops::{contour_pass, CLEARANCE};
use crate::path::Toolpath;
use crate::simulate::{sweep, swept};
use geo::Area;

/// Longest piece (mm) a contour is cut into to decide what of it cuts. Regression value.
const PIECE: f64 = 0.25;
/// Lead (mm) kept before and after a stretch that cuts. Regression value.
const LEAD: f64 = 0.5;
/// Smallest area (mm²) one piece has to cut to count: under it is polygon arithmetic.
const MIN_CUT: f64 = 1e-5;
/// Turn of the contour (rad) at which one face ends and the next begins; an arc turns less
/// from chord to chord. Regression value.
const FACE_ENDS: f64 = 0.3;

/// Whether any feed move of `path` cuts into `material`.
pub(crate) fn cuts_any(outline: &[Zr], path: &Toolpath, material: &MultiPolygon<f64>) -> bool {
    swept(outline, path)
        .0
        .intersection(material)
        .unsigned_area()
        > MIN_CUT
}

/// The stretches of `chain` (as [`crate::ops::contour_chain`] gives it, front to back)
/// along which the insert `outline` cuts into `excess`, each a [`contour_pass`] of its own.
/// A stretch begins further in front where the tool cannot come straight to its start
/// past the part or `excess`. With `whole_faces` it runs from corner to corner of the
/// contour, so that a face finished before is not joined to in its middle, where the part's
/// second clamping would show as a step (#707). `None` when nothing is cut.
#[allow(clippy::too_many_arguments)]
pub(crate) fn contour_where_it_cuts(
    cs: &ConfigSpace,
    chain: &[Zr],
    outline: &[Zr],
    excess: &MultiPolygon<f64>,
    feed: f64,
    home: Zr,
    whole_faces: bool,
) -> Option<Toolpath> {
    let (dense, corner) = divided(chain);
    let ends_a_face = |i: usize| {
        let (Some(a), Some(b)) = (i.checked_sub(1).map(|j| dense[j]), dense.get(i + 1)) else {
            return true;
        };
        let (p, q) = (dense[i] - a, *b - dense[i]);
        let turn = (p.z * q.r - p.r * q.z).atan2(p.z * q.z + p.r * q.r);
        corner[i] && turn.abs() > FACE_ENDS
    };
    let excess_box = excess.bounding_rect()?;
    let cuts: Vec<bool> = dense
        .windows(2)
        .map(|w| {
            let s = sweep(outline, w[0], w[1]);
            s.bounding_rect().is_some_and(|b| {
                b.min().x <= excess_box.max().x
                    && b.max().x >= excess_box.min().x
                    && b.min().y <= excess_box.max().y
            }) && MultiPolygon(vec![s]).intersection(excess).unsigned_area() > MIN_CUT
        })
        .collect();
    let mut out: Option<Toolpath> = None;
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for i in (0..cuts.len()).filter(|&i| cuts[i]) {
        let (mut s, mut e) = (i, i + 1);
        if whole_faces {
            while !ends_a_face(s) {
                s -= 1;
            }
            while !ends_a_face(e) {
                e += 1;
            }
        } else {
            while s > 0 && dense[s].distance(dense[i]) < LEAD {
                s -= 1;
            }
            while e + 1 < dense.len() && dense[e].distance(dense[i + 1]) < LEAD {
                e += 1;
            }
        }
        while s > 0 && !reachable(cs, dense[s], outline, excess, home) {
            s -= 1;
        }
        match ranges.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => ranges.push((s, e)),
        }
    }
    for (s, e) in ranges {
        // only the contour's own corners between the ends: a row of short moves along one
        // line leaves near-parallel edges the polygon arithmetic chokes on (#422)
        let stretch: Vec<Zr> = (s..=e)
            .filter(|&i| i == s || i == e || corner[i])
            .map(|i| dense[i])
            .collect();
        let pass = contour_pass(cs, &stretch, feed, home);
        match &mut out {
            Some(p) => p.append(&pass),
            None => out = Some(pass),
        }
    }
    out
}

/// `chain` with its long segments divided, so that a stretch ends near where it stops
/// cutting, and which of the points are its own.
fn divided(chain: &[Zr]) -> (Vec<Zr>, Vec<bool>) {
    let mut dense: Vec<Zr> = chain.first().copied().into_iter().collect();
    let mut corner = vec![true; dense.len()];
    for w in chain.windows(2) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (w[0].distance(w[1]) / PIECE).ceil().max(1.0) as u32;
        dense.extend((1..=n).map(|i| w[0].lerp(w[1], f64::from(i) / f64::from(n))));
        corner.extend((1..=n).map(|i| i == n));
    }
    (dense, corner)
}

/// Whether the way [`contour_pass`] comes in to `first` (down in front of it, then along
/// −z) is clear of the part and of the material still to be cut.
fn reachable(
    cs: &ConfigSpace,
    first: Zr,
    outline: &[Zr],
    excess: &MultiPolygon<f64>,
    home: Zr,
) -> bool {
    let approach = Zr::new(first.z + CLEARANCE, first.r);
    let above = Zr::new(approach.z, home.r);
    [(above, approach), (approach, first)]
        .iter()
        .all(|&(a, b)| {
            cs.segment_is_free(a, b)
                && MultiPolygon(vec![sweep(outline, a, b)])
                    .intersection(excess)
                    .unsigned_area()
                    <= MIN_CUT
        })
}
