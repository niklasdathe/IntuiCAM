//! Placing the part on the lathe.
//!
//! The setup frame's `z` axis is the spindle axis pointing from the chuck towards the
//! tailstock; its origin is the work zero on the part's front face, so the finished part
//! occupies `z ∈ [-length, 0]`.

use crate::axis::AxisFit;
use intuicam_geom::{DVec3, Frame, TriMesh};
use serde::{Deserialize, Serialize};

/// Which end of the part was put at the front (tailstock side).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    /// The end in the axis direction faces the tailstock.
    AlongAxis,
    /// The opposite end faces the tailstock.
    AgainstAxis,
}

/// The part's placement on the lathe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatheSetup {
    /// Setup frame in world coordinates: `z` = spindle axis towards the tailstock, origin
    /// = work zero on the front face.
    pub frame: Frame,
    /// Which end faces the tailstock.
    pub orientation: Orientation,
    /// Part length along the axis (mm).
    pub length: f64,
    /// Why this orientation was chosen.
    pub reason: String,
}

/// Radius profile summary of the two ends, used to decide the orientation.
struct Ends {
    lo: f64,
    hi: f64,
    /// Radius of material at each end, averaged near the end face.
    r_lo: f64,
    r_hi: f64,
    /// Whether the axis near each end is outside material (a bore opens there).
    bore_lo: bool,
    bore_hi: bool,
}

fn ends(mesh: &TriMesh, origin: DVec3, d: DVec3) -> Ends {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for p in &mesh.positions {
        let t = (*p - origin).dot(d);
        lo = lo.min(t);
        hi = hi.max(t);
    }
    let band = ((hi - lo) * 0.05).max(1e-6);
    let mut r_lo: f64 = 0.0;
    let mut r_hi: f64 = 0.0;
    let mut min_lo = f64::INFINITY;
    let mut min_hi = f64::INFINITY;
    for p in &mesh.positions {
        let rel = *p - origin;
        let t = rel.dot(d);
        let r = (rel - d * t).length();
        if t <= lo + band {
            r_lo = r_lo.max(r);
            min_lo = min_lo.min(r);
        }
        if t >= hi - band {
            r_hi = r_hi.max(r);
            min_hi = min_hi.min(r);
        }
    }
    let tol = (r_lo.max(r_hi) * 1e-3).max(1e-6);
    Ends {
        lo,
        hi,
        r_lo,
        r_hi,
        bore_lo: min_lo > tol,
        bore_hi: min_hi > tol,
    }
}

/// Orients the part: a bore that opens at only one end goes to the front (it must be
/// reachable from the tailstock side); otherwise the smaller end goes to the chuck, so
/// the parting cut is as short as possible. `flip` reverses the choice.
#[must_use]
pub fn orient(mesh: &TriMesh, axis: &AxisFit, flip: bool) -> LatheSetup {
    let d = axis.direction;
    let e = ends(mesh, axis.origin, d);
    let (mut along, mut reason) = if e.bore_hi != e.bore_lo {
        (
            e.bore_hi,
            "the bore opens at this end, so it faces the tailstock".to_string(),
        )
    } else if (e.r_hi - e.r_lo).abs() > 1e-6 * e.r_hi.max(e.r_lo).max(1.0) {
        (
            e.r_hi > e.r_lo,
            "the smaller end is held towards the chuck, keeping the parting cut short".to_string(),
        )
    } else {
        (
            true,
            "both ends are alike; kept the model's axis direction".to_string(),
        )
    };
    if flip {
        along = !along;
        reason = "flipped by the user".to_string();
    }
    let (z, front) = if along { (d, e.hi) } else { (-d, -e.lo) };
    let origin = axis.origin + z * front;
    // Keep the frame's x axis stable: prefer world X (or Y) projected onto the face.
    let hint = if z.dot(DVec3::X).abs() < 0.9 {
        DVec3::X
    } else {
        DVec3::Y
    };
    LatheSetup {
        frame: Frame::from_z(origin, z, hint),
        orientation: if along {
            Orientation::AlongAxis
        } else {
            Orientation::AgainstAxis
        },
        length: e.hi - e.lo,
        reason,
    }
}
