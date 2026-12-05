//! Bar-stock sizing.
//!
//! The stock is a round bar from a list of standard diameters, long enough for the
//! part, a facing allowance at the front, the parting tool's width and clearance at the
//! back, and the length the chuck jaws hold.

use intuicam_tooling::machine::Chuck;
use serde::{Deserialize, Serialize};

use crate::profile::TurnProfile;

/// Preferred diameters of hot-rolled round steel bars (mm).
///
/// Reference: EN 10060:2003 Table 1 (preferred dimensions). The values 10–19 and
/// 110–165 were checked against an excerpt of the table; the others still need checking
/// against an official copy (see `docs/references.md`).
pub const EN_10060_DIAMETERS: [f64; 58] = [
    10.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 19.0, 20.0, 22.0, 24.0, 25.0, 26.0, 27.0, 28.0, 30.0,
    32.0, 35.0, 36.0, 38.0, 40.0, 42.0, 44.0, 45.0, 48.0, 50.0, 52.0, 55.0, 60.0, 63.0, 65.0, 70.0,
    73.0, 75.0, 80.0, 85.0, 90.0, 95.0, 100.0, 105.0, 110.0, 115.0, 120.0, 125.0, 130.0, 135.0,
    140.0, 145.0, 150.0, 155.0, 160.0, 165.0, 170.0, 175.0, 180.0, 190.0, 200.0, 220.0,
];

/// User choices for the stock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StockOptions {
    /// Use exactly this diameter (mm) instead of picking a standard bar.
    pub diameter: Option<f64>,
    /// Use exactly this length (mm) instead of computing one.
    pub length: Option<f64>,
    /// Smallest radial allowance over the largest part radius (mm).
    pub min_radial_allowance: f64,
    /// Material faced off the front (mm).
    pub face_allowance: f64,
    /// Width of the parting tool (mm).
    pub parting_width: f64,
    /// Axial gap between the part and the jaws, for the parting tool (mm).
    pub parting_clearance: f64,
    /// Bar diameters to choose from; empty means [`EN_10060_DIAMETERS`].
    pub available_diameters: Vec<f64>,
}

impl Default for StockOptions {
    fn default() -> Self {
        Self {
            diameter: None,
            length: None,
            min_radial_allowance: 0.5,
            face_allowance: 1.0,
            parting_width: 3.0,
            parting_clearance: 2.0,
            available_diameters: Vec::new(),
        }
    }
}

/// The chosen stock, in setup coordinates (front of the bar at `z = front_allowance`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockSpec {
    /// Bar diameter (mm).
    pub diameter: f64,
    /// Total length to cut from the bar, including the part held in the chuck (mm).
    pub length: f64,
    /// Material in front of the finished front face (mm).
    pub front_allowance: f64,
    /// z of the chuck jaws' face (negative, mm).
    pub chuck_face_z: f64,
    /// z where the part is parted off: the back face of the part (mm).
    pub parting_z: f64,
    /// `true` when the bar fits the chuck's gripping range.
    pub fits_chuck: bool,
    /// Explanation of the choice, for the UI.
    pub reason: String,
}

impl StockSpec {
    /// Bar radius (mm).
    #[must_use]
    pub fn radius(&self) -> f64 {
        self.diameter * 0.5
    }

    /// z of the bar's front end.
    #[must_use]
    pub fn z_front(&self) -> f64 {
        self.front_allowance
    }
}

/// Chooses bar stock for the part.
#[must_use]
pub fn size_stock(profile: &TurnProfile, chuck: &Chuck, opts: &StockOptions) -> StockSpec {
    let need = 2.0 * (profile.max_radius + opts.min_radial_allowance);
    let list: &[f64] = if opts.available_diameters.is_empty() {
        &EN_10060_DIAMETERS
    } else {
        &opts.available_diameters
    };
    let (diameter, mut reason) = match opts.diameter {
        Some(d) => (d, format!("Ø{d:.1} bar as chosen")),
        None => {
            let mut sorted = list.to_vec();
            sorted.sort_by(f64::total_cmp);
            match sorted.iter().copied().find(|d| *d >= need - 1e-9) {
                Some(d) => (
                    d,
                    format!(
                        "Ø{d:.0} is the smallest standard bar covering the part's Ø{:.2} plus {:.1} mm per side",
                        profile.max_radius * 2.0,
                        opts.min_radial_allowance
                    ),
                ),
                None => {
                    let d = need.ceil();
                    (d, format!("no standard bar is large enough: Ø{d:.0} needed"))
                }
            }
        }
    };
    let parting_z = -profile.length;
    let chuck_face_z =
        parting_z - opts.parting_width - opts.parting_clearance - chuck.jaw_clearance;
    let computed = opts.face_allowance - chuck_face_z + chuck.grip_length;
    let length = opts.length.unwrap_or(computed);
    let fits_chuck = diameter >= chuck.min_grip_diameter && diameter <= chuck.max_grip_diameter;
    if !fits_chuck {
        reason.push_str(&format!(
            "; outside the chuck's gripping range Ø{:.0}–Ø{:.0}",
            chuck.min_grip_diameter, chuck.max_grip_diameter
        ));
    }
    if length < computed - 1e-9 {
        reason.push_str("; the chosen length is shorter than the part needs");
    }
    StockSpec {
        diameter,
        length,
        front_allowance: opts.face_allowance,
        chuck_face_z,
        parting_z,
        fits_chuck,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chuck() -> Chuck {
        Chuck {
            min_grip_diameter: 3.0,
            max_grip_diameter: 160.0,
            grip_length: 30.0,
            jaw_clearance: 5.0,
            body: Vec::new(),
            jaw: Vec::new(),
        }
    }

    // Reference: EN 10060 Table 1 lists 30 and 32 mm bars but none in between, so a
    // Ø30 part with 0.5 mm allowance per side needs the 32 mm bar.
    #[test]
    fn picks_next_standard_bar() {
        let p = TurnProfile {
            max_radius: 15.0,
            length: 60.0,
            ..Default::default()
        };
        let s = size_stock(&p, &chuck(), &StockOptions::default());
        assert!((s.diameter - 32.0).abs() < 1e-12);
        // 1 face + 60 part + 3 parting + 2 clearance + 5 jaw clearance + 30 grip
        assert!((s.length - 101.0).abs() < 1e-9);
        assert!((s.chuck_face_z + 70.0).abs() < 1e-9);
        assert!(s.fits_chuck);
    }
}
