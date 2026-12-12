//! Placing the part on the lathe.
//!
//! The setup frame's `z` axis is the spindle axis pointing from the chuck towards the
//! tailstock; its origin is the work zero on the part's front face, so the finished part
//! occupies `z ∈ [-length, 0]`.

use crate::axis::AxisFit;
use intuicam_geom::{DVec3, Frame, TriMesh, Zr};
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

/// What decided the orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// A bore opens at one end only.
    Bore,
    /// The ends differ in size: the profile may still decide.
    Shape,
    /// The ends are alike in size: the profile decides, and where its undercuts are
    /// alike too, [`front_first`] does, so the choice never depends on where the part
    /// sits in model space.
    Alike,
    /// The user flipped it.
    User,
}

/// Orients the part: a bore that opens at only one end goes to the front (it must be
/// reachable from the tailstock side); otherwise the smaller end goes to the chuck, so
/// the parting cut is as short as possible. `flip` reverses the choice.
///
/// [`crate::analyze`] then checks a [`Basis::Shape`] choice against the profile with
/// [`undercut_area`], and turns the part end for end when its shoulders face the chuck.
#[must_use]
pub fn orient(mesh: &TriMesh, axis: &AxisFit, flip: bool) -> LatheSetup {
    orient_with_basis(mesh, axis, flip).0
}

/// [`orient`], and what decided it.
#[must_use]
pub fn orient_with_basis(mesh: &TriMesh, axis: &AxisFit, flip: bool) -> (LatheSetup, Basis) {
    let d = axis.direction;
    let e = ends(mesh, axis.origin, d);
    let mut basis = if e.bore_hi != e.bore_lo {
        Basis::Bore
    } else {
        Basis::Shape
    };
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
        basis = Basis::Alike;
        (true, "both ends are alike either way round".to_string())
    };
    if flip {
        along = !along;
        reason = "flipped by the user".to_string();
        basis = Basis::User;
    }
    let (z, front) = if along { (d, e.hi) } else { (-d, -e.lo) };
    let origin = axis.origin + z * front;
    // Keep the frame's x axis stable: prefer world X (or Y) projected onto the face.
    let hint = x_hint(z);
    (
        LatheSetup {
            frame: Frame::from_z(origin, z, hint),
            orientation: if along {
                Orientation::AlongAxis
            } else {
                Orientation::AgainstAxis
            },
            length: e.hi - e.lo,
            reason,
        },
        basis,
    )
}

/// The x direction hint [`orient`] gives a frame with this z axis.
fn x_hint(z: DVec3) -> DVec3 {
    if z.dot(DVec3::X).abs() < 0.9 {
        DVec3::X
    } else {
        DVec3::Y
    }
}

impl LatheSetup {
    /// The same part turned end for end: the back becomes the front.
    #[must_use]
    pub fn reversed(&self, reason: String) -> Self {
        let z = -self.frame.z;
        // the old back end, `length` behind the old front along the old z axis
        let origin = self.frame.origin + z * self.length;
        Self {
            frame: Frame::from_z(origin, z, x_hint(z)),
            orientation: match self.orientation {
                Orientation::AlongAxis => Orientation::AgainstAxis,
                Orientation::AgainstAxis => Orientation::AlongAxis,
            },
            length: self.length,
            reason,
        }
    }
}

/// Area (mm²) of the section that an outer profile (front to back, `z ≤ 0`) hides from
/// a turning tool coming from the tailstock and cutting towards the chuck: at each z, how
/// far the profile lies below the largest radius in front of it.
///
/// Such a tool has a tool cutting edge angle κr of at most about 95° (ISO 3002-1), so it
/// cannot face a shoulder that looks towards the chuck. Grooves hide the same area either
/// way round; a shaft whose diameters fall towards the chuck hides its steps.
#[must_use]
pub fn undercut_area(outer: &[Zr], length: f64) -> f64 {
    const STEPS: usize = 4000;
    if length <= 0.0 || outer.len() < 2 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let dz = length / STEPS as f64;
    let mut front_max: f64 = 0.0;
    let mut area = 0.0;
    for i in 0..STEPS {
        #[allow(clippy::cast_precision_loss)]
        let z = -(i as f64 + 0.5) * dz;
        let r = radius_at(outer, z);
        front_max = front_max.max(r);
        area += (front_max - r) * dz;
    }
    area
}

/// The largest radius of `poly` at `z`, 0 where it does not reach.
fn radius_at(poly: &[Zr], z: f64) -> f64 {
    poly.windows(2)
        .filter_map(|w| {
            let (a, b) = (w[0], w[1]);
            let (lo, hi) = (a.z.min(b.z), a.z.max(b.z));
            if z < lo || z > hi || hi - lo < 1e-12 {
                return None;
            }
            Some(a.r + (b.r - a.r) * (z - a.z) / (b.z - a.z))
        })
        .fold(0.0, f64::max)
}

/// For a part whose ends are alike in size and undercut: whether it is the right way
/// round (`Some(true)`), should be turned end for end (`Some(false)`), or is alike
/// either way (`None`, its plan is the same mirrored).
///
/// The radius is compared walking in from both ends at the same distances; at the
/// first place they differ by more than the sampling tolerance, the end that is
/// smaller there goes to the front. That is the rule the undercut check follows at
/// large (diameters grow towards the chuck), applied to what is left: a chamfer or
/// edge break at one end only goes to the tailstock side, where the tools of this
/// setup reach it, instead of needing back turning. It reads only the profile in
/// setup coordinates, so a rigid motion of the model cannot change it (issue #257).
#[must_use]
pub fn front_first(outer: &[Zr], length: f64) -> Option<bool> {
    const STEPS: usize = 4000;
    if length <= 0.0 || outer.len() < 2 {
        return None;
    }
    let r_max = outer.iter().map(|p| p.r).fold(0.0, f64::max);
    // well above the mesh's slicing noise (about 1e-5 of the size), well below a chamfer
    let tol = 1e-3 * r_max.max(1.0);
    #[allow(clippy::cast_precision_loss)]
    let dz = length / STEPS as f64;
    for i in 0..STEPS / 2 {
        #[allow(clippy::cast_precision_loss)]
        let s = (i as f64 + 0.5) * dz;
        let front = radius_at(outer, -s);
        let back = radius_at(outer, -length + s);
        if (front - back).abs() > tol {
            return Some(front < back);
        }
    }
    None
}

/// The outer profile of the part turned end for end, front to back again.
#[must_use]
pub fn reversed_profile(outer: &[Zr], length: f64) -> Vec<Zr> {
    outer
        .iter()
        .rev()
        .map(|p| Zr::new(-length - p.z, p.r))
        .collect()
}
