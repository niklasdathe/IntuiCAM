//! A check's outcome, and the measures checks are made with.

use intuicam_analysis::Feature;
use intuicam_geom::lathe::{point_segment_distance, Zr};
use serde::{Deserialize, Serialize};

use crate::generate::TrueFeature;

/// Whether a check passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Within the limit.
    Pass,
    /// Outside the limit.
    Fail,
    /// Not run (a stage before it failed, or a tool it needs is missing).
    Skip,
}

/// The outcome of one check on one part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckResult {
    /// Short name, e.g. `volume`.
    pub name: String,
    /// The outside reference the check is measured against.
    pub reference: String,
    /// Outcome.
    pub status: Status,
    /// What was measured.
    pub value: Option<f64>,
    /// The limit it is held to.
    pub limit: Option<f64>,
    /// What went wrong, or notes.
    pub detail: String,
}

impl CheckResult {
    /// A measured check: passes when `value ≤ limit`.
    #[must_use]
    pub fn measured(name: &str, reference: &str, value: f64, limit: f64, detail: String) -> Self {
        Self {
            name: name.into(),
            reference: reference.into(),
            status: if value <= limit {
                Status::Pass
            } else {
                Status::Fail
            },
            value: Some(value),
            limit: Some(limit),
            detail,
        }
    }

    /// A check that passed or failed outright.
    #[must_use]
    pub fn outcome(name: &str, reference: &str, ok: bool, detail: String) -> Self {
        Self {
            name: name.into(),
            reference: reference.into(),
            status: if ok { Status::Pass } else { Status::Fail },
            value: None,
            limit: None,
            detail,
        }
    }

    /// A check that could not run.
    #[must_use]
    pub fn skipped(name: &str, reference: &str, why: String) -> Self {
        Self {
            name: name.into(),
            reference: reference.into(),
            status: Status::Skip,
            value: None,
            limit: None,
            detail: why,
        }
    }
}

/// Points along a closed polygon no further apart than `step`.
fn densify(poly: &[Zr], step: f64) -> Vec<Zr> {
    let n = poly.len();
    let mut out = Vec::new();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let k = ((a.distance(b) / step).ceil() as usize).max(1);
        #[allow(clippy::cast_precision_loss)]
        out.extend((0..k).map(|j| a.lerp(b, j as f64 / k as f64)));
    }
    out
}

/// Distance from `p` to the closed polygon `poly`.
fn to_polygon(p: Zr, poly: &[Zr]) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| point_segment_distance(p, poly[i], poly[(i + 1) % n]))
        .fold(f64::INFINITY, f64::min)
}

/// The Hausdorff distance between two closed polygons, measured from points `step`
/// apart on each to the other (exact to within `step / 2`).
#[must_use]
pub fn hausdorff(a: &[Zr], b: &[Zr], step: f64) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    let one = |x: &[Zr], y: &[Zr]| {
        densify(x, step)
            .into_iter()
            .map(|p| to_polygon(p, y))
            .fold(0.0, f64::max)
    };
    one(a, b).max(one(b, a))
}

/// How closely a recognised feature must agree with the constructed one: positions and
/// diameters (mm), and groove depths or fillet radii (relative).
#[derive(Debug, Clone, Copy)]
pub struct MatchTolerance {
    /// On z and on diameters (mm).
    pub position: f64,
    /// On sizes, relative.
    pub size: f64,
}

/// `true` when `found` is the constructed feature `truth`.
#[must_use]
pub fn same_feature(truth: &TrueFeature, found: &Feature, tol: MatchTolerance) -> bool {
    let (d_min, d_max) = (
        found.d_front.min(found.d_back),
        found.d_front.max(found.d_back),
    );
    truth.kind == found.kind
        && truth.side == found.side
        && (truth.z_front - found.z_front).abs() <= tol.position
        && (truth.z_back - found.z_back).abs() <= tol.position
        && (truth.d_min - d_min).abs() <= tol.position
        && (truth.d_max - d_max).abs() <= tol.position
        && (truth.size == 0.0 || (truth.size - found.depth).abs() <= tol.size * truth.size)
}

/// Matches recognised features to constructed ones, one to one: returns the indices of
/// the constructed features that were missed and of the found ones that match none.
#[must_use]
pub fn match_features(
    truth: &[TrueFeature],
    found: &[Feature],
    tol: MatchTolerance,
) -> (Vec<usize>, Vec<usize>) {
    let mut used = vec![false; found.len()];
    let mut missed = Vec::new();
    for (i, t) in truth.iter().enumerate() {
        match (0..found.len()).find(|&j| !used[j] && same_feature(t, &found[j], tol)) {
            Some(j) => used[j] = true,
            None => missed.push(i),
        }
    }
    let extra = (0..found.len()).filter(|&j| !used[j]).collect();
    (missed, extra)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(z0: f64, z1: f64, r0: f64, r1: f64) -> Vec<Zr> {
        vec![
            Zr::new(z0, r0),
            Zr::new(z1, r0),
            Zr::new(z1, r1),
            Zr::new(z0, r1),
        ]
    }

    // Reference: closed form — two rectangles, one longer by d at one end, are d apart
    // in the Hausdorff metric; identical polygons are 0 apart.
    #[test]
    fn hausdorff_of_rectangles() {
        let a = rect(-10.0, 0.0, 0.0, 5.0);
        let b = rect(-10.3, 0.0, 0.0, 5.0);
        assert!((hausdorff(&a, &b, 0.01) - 0.3).abs() < 1e-9);
        assert!(hausdorff(&a, &a, 0.01) < 1e-12);
    }
}
