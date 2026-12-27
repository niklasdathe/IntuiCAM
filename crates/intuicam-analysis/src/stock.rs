//! Bar-stock sizing.
//!
//! The stock is a round bar from a list of standard diameters, long enough for the
//! part, a facing allowance at the front, the parting tool's width and clearance at the
//! back, and the length the chuck jaws hold.

use intuicam_tooling::machine::Chuck;
pub use intuicam_tooling::workholding::StockForm;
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

/// How much smaller than needed a bar may be and still count as large enough (mm).
///
/// STL stores single-precision numbers (IEEE 754 binary32), good to about 1e-5 mm on the
/// largest bar here, so a Ø24 cylinder can come out a hair above 24. Bars are
/// rolled to some tenths of a millimetre (EN 10060, **unverified**), far coarser than this.
const SIZE_TOL: f64 = 1e-4;

/// User choices for the stock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StockOptions {
    /// Cross-sectional form of the raw bar (solid round bar, hollow tube, or hex bar).
    pub form: StockForm,
    /// Use exactly this diameter (mm) instead of picking a standard bar.
    pub diameter: Option<f64>,
    /// The bar already has the part's largest diameter, as cold drawn or ground bar is sold
    /// (EN 10278, tolerance classes h of ISO 286): that surface is not turned (#556).
    /// [`Self::diameter`] is ignored. Round bar and tube only.
    pub finished_outside: bool,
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

impl StockOptions {
    /// Whether every size is a usable length: finite, positive where a size must be
    /// (diameters, lengths, the parting blade), not negative where it may be zero
    /// (allowances, clearances), and no larger than `max` (mm). Sizes from a project
    /// file or the command line reach the planner's polygon arithmetic, which panics on
    /// NaN, infinite or out-of-range coordinates (#305).
    ///
    /// # Errors
    ///
    /// A sentence naming the first bad setting and its value.
    pub fn check(&self, max: f64) -> Result<(), String> {
        let size = |name: &str, v: f64| {
            if v.is_finite() && v > 0.0 && v <= max {
                Ok(())
            } else {
                Err(format!(
                    "the stock's {name} is {v}: it must be a length above 0 and at most {max} mm"
                ))
            }
        };
        let gap = |name: &str, v: f64| {
            if v.is_finite() && v >= 0.0 && v <= max {
                Ok(())
            } else {
                Err(format!(
                    "the stock's {name} is {v}: it must be a length of 0 or more, at most {max} mm"
                ))
            }
        };
        if let Some(d) = self.diameter {
            size("diameter", d)?;
        }
        if let Some(l) = self.length {
            size("length", l)?;
        }
        match self.form {
            StockForm::Tube { inner_diameter } => size("inner diameter", inner_diameter)?,
            StockForm::HexBar { across_flats } => size("width across flats", across_flats)?,
            StockForm::RoundBar => {}
        }
        gap("radial allowance", self.min_radial_allowance)?;
        gap("face allowance", self.face_allowance)?;
        size("parting width", self.parting_width)?;
        gap("parting clearance", self.parting_clearance)?;
        for &d in &self.available_diameters {
            size("bar diameter in the list of bars", d)?;
        }
        Ok(())
    }
}

impl Default for StockOptions {
    fn default() -> Self {
        Self {
            form: StockForm::RoundBar,
            diameter: None,
            finished_outside: false,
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
    /// Cross-sectional form of the stock.
    #[serde(default)]
    pub form: StockForm,
    /// Outer (or hex circumscribed) bar diameter (mm).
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
    /// Outer / swept bar radius (mm).
    #[must_use]
    pub fn radius(&self) -> f64 {
        self.diameter * 0.5
    }

    /// Inner bore radius of hollow tube stock (`0.0` for solid round / hex bar, mm).
    #[must_use]
    pub fn inner_radius(&self) -> f64 {
        self.form.inner_diameter() * 0.5
    }

    /// z of the bar's front end.
    #[must_use]
    pub fn z_front(&self) -> f64 {
        self.front_allowance
    }

    /// z of the bar's back end inside the chuck jaws (`z_front - length`).
    #[must_use]
    pub fn z_back(&self) -> f64 {
        self.front_allowance - self.length
    }

    /// Axial length of material clamped inside the chuck jaws (mm).
    #[must_use]
    pub fn grip_length(&self) -> f64 {
        (self.chuck_face_z - self.z_back()).max(0.0)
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
    let finished = 2.0 * profile.max_radius;
    let (diameter, mut reason) = match opts.form {
        StockForm::RoundBar if opts.finished_outside => (
            finished,
            format!("Ø{finished:.2} bar, which already has the part's largest diameter"),
        ),
        StockForm::Tube { inner_diameter } if opts.finished_outside => (
            finished,
            format!(
                "Ø{finished:.2} × Ø{inner_diameter:.1} ID tube, which already has the part's \
                 largest diameter"
            ),
        ),
        StockForm::HexBar { across_flats } if across_flats.is_finite() && across_flats > 0.0 => {
            let circ = opts
                .diameter
                .unwrap_or_else(|| opts.form.swept_diameter(need));
            let mut msg = format!(
                "SW{across_flats:.1} hex bar (circumscribed Ø{circ:.2}, inscribed Ø{across_flats:.1})"
            );
            if across_flats < need - SIZE_TOL {
                msg.push_str(&format!(
                    "; inscribed flat Ø{across_flats:.1} is smaller than needed Ø{need:.1}"
                ));
            }
            (circ, msg)
        }
        StockForm::Tube { inner_diameter } => {
            let od = match opts.diameter {
                Some(d) => d,
                None => {
                    let mut sorted = list.to_vec();
                    sorted.sort_by(f64::total_cmp);
                    sorted
                        .iter()
                        .copied()
                        .find(|d| *d >= need - SIZE_TOL && *d > inner_diameter + 1.0)
                        .unwrap_or_else(|| (need.max(inner_diameter + 2.0) - SIZE_TOL).ceil())
                }
            };
            let mut msg = format!("Ø{od:.1} × Ø{inner_diameter:.1} ID tube stock");
            if inner_diameter >= od - 1e-9 {
                msg.push_str("; tube inner diameter must be smaller than outer diameter");
            }
            (od, msg)
        }
        StockForm::RoundBar | StockForm::HexBar { .. } => match opts.diameter {
            Some(d) => (d, format!("Ø{d:.1} bar as chosen")),
            None => {
                let mut sorted = list.to_vec();
                sorted.sort_by(f64::total_cmp);
                match sorted.iter().copied().find(|d| *d >= need - SIZE_TOL) {
                    Some(d) => (
                        d,
                        format!(
                            "Ø{d:.0} is the smallest standard bar covering the part's Ø{:.2} plus {:.1} mm per side",
                            profile.max_radius * 2.0,
                            opts.min_radial_allowance
                        ),
                    ),
                    None => {
                        let d = (need - SIZE_TOL).ceil();
                        (d, format!("no standard bar is large enough: Ø{d:.0} needed"))
                    }
                }
            }
        },
    };
    let parting_z = -profile.length;
    let chuck_face_z =
        parting_z - opts.parting_width - opts.parting_clearance - chuck.jaw_clearance;
    let computed = opts.face_allowance - chuck_face_z + chuck.grip_length;
    let length = opts.length.unwrap_or(computed);
    let grip_dia = match opts.form {
        StockForm::HexBar { across_flats } if across_flats > 0.0 => across_flats,
        StockForm::RoundBar | StockForm::Tube { .. } | StockForm::HexBar { .. } => diameter,
    };
    let fits_chuck = grip_dia >= chuck.min_grip_diameter && grip_dia <= chuck.max_grip_diameter;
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
        form: opts.form,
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
            bore_radius: None,
            jaw: Vec::new(),
            jaw_width: None,
            workholding: None,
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
        assert!((s.z_back() + 100.0).abs() < 1e-9);
        assert!((s.grip_length() - 30.0).abs() < 1e-9);
        assert!(s.fits_chuck);
    }

    // Reference: EN 10060 Table 1 lists 25 and 26 mm bars. A Ø24 part with 0.5 mm per side
    // needs 25 mm; the rounding of binary32 numbers (IEEE 754) must not push it to 26 (#519),
    // while a part really larger, by 0.01 mm, must get the 26 mm bar. Beyond the table's
    // last size, 220 mm, the whole millimetre needed is asked for in the same way.
    #[test]
    fn rounding_of_a_mesh_does_not_cost_a_bar_size() {
        let bar = |diameter: f64, form| {
            let p = TurnProfile {
                max_radius: diameter / 2.0,
                length: 60.0,
                ..Default::default()
            };
            let opts = StockOptions {
                form,
                ..StockOptions::default()
            };
            size_stock(&p, &chuck(), &opts).diameter
        };
        let tube = StockForm::Tube {
            inner_diameter: 10.0,
        };
        for form in [StockForm::RoundBar, tube] {
            assert_eq!(bar(24.0, form), 25.0);
            assert_eq!(bar(24.000_001, form), 25.0);
            assert_eq!(bar(24.01, form), 26.0);
            assert_eq!(bar(229.000_01, form), 230.0);
        }
    }

    // Reference: EN 10278 bright hexagon SW30 has circumscribed OD 34.641 mm and DIN EN 10305
    // tube Ø40 × Ø16 carries 8 mm inner radius.
    #[test]
    fn sizes_hex_and_tube_stock() {
        let p = TurnProfile {
            max_radius: 12.0,
            length: 40.0,
            ..Default::default()
        };
        let hex = size_stock(
            &p,
            &chuck(),
            &StockOptions {
                form: StockForm::HexBar { across_flats: 30.0 },
                ..StockOptions::default()
            },
        );
        assert!((hex.diameter - 20.0 * 3.0_f64.sqrt()).abs() < 1e-9);
        assert!(hex.fits_chuck);

        let tube = size_stock(
            &p,
            &chuck(),
            &StockOptions {
                form: StockForm::Tube {
                    inner_diameter: 16.0,
                },
                diameter: Some(40.0),
                ..StockOptions::default()
            },
        );
        assert!((tube.diameter - 40.0).abs() < 1e-12);
        assert!((tube.inner_radius() - 8.0).abs() < 1e-12);
        assert!((tube.grip_length() - 30.0).abs() < 1e-9);
    }
}
