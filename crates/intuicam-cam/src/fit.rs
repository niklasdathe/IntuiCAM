//! Toleranced diameters: ISO 286 classes on the part's cylinders.
//!
//! A drawing callout such as `Ø20 h6` or `Ø12 H7` gives a cylinder a tolerance zone
//! (ISO 286-1). The model carries the nominal diameter; the plan turns or bores the
//! cylinder to the middle of the zone, the usual aim on the machine since it leaves the
//! most room for tool wear and measuring error either way.

use intuicam_analysis::features::Side;
use intuicam_analysis::{Feature, FeatureKind};
use intuicam_tooling::fits::ToleranceClass;
use serde::{Deserialize, Serialize};

/// How close (mm) a modelled cylinder must be to the callout's nominal diameter.
pub const MATCH: f64 = 0.005;

/// Finest IT grade that fine turning and boring hold on a CNC lathe: IT6 is the grade
/// usually given for it; IT5 and finer call for grinding or honing (shop practice;
/// **unverified**, no table with a cited edition and page is at hand).
pub const FINISH_TURNING_IT: u8 = 6;

/// A tolerance class on the cylinders of one nominal diameter, e.g. `Ø20 h6`. The
/// class's case gives the side: shafts (`h6`) are outer cylinders, holes (`H7`) bores.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FitRequest {
    /// Nominal diameter (mm), in µm so that requests can be compared and hashed.
    pub diameter_um: u64,
    /// ISO 286 tolerance class.
    pub class: ToleranceClass,
}

impl FitRequest {
    /// The class `class` on the `diameter` mm cylinders, if ISO 286 gives it there.
    #[must_use]
    pub fn new(diameter: f64, class: ToleranceClass) -> Option<Self> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let r = Self {
            diameter_um: (diameter * 1000.0).round().max(0.0) as u64,
            class,
        };
        r.limits().map(|_| r)
    }

    /// Reads a callout such as `20h6`, `Ø20 h6` or `12 H7`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim().trim_start_matches(['Ø', 'ø', '⌀']).trim();
        let split = t.find(|c: char| c.is_alphabetic())?;
        let (d, class) = t.split_at(split);
        Self::new(
            d.trim().replace(',', ".").parse().ok()?,
            ToleranceClass::parse(class)?,
        )
    }

    /// The fit a model's callout stands for: a size named `diameter` (as STEP semantic PMI
    /// names it), its nominal value (mm), fundamental deviation letter and IT grade.
    ///
    /// # Errors
    ///
    /// Why it is no fit this crate machines to: not a diameter, or a class ISO 286 does
    /// not give (or this crate does not cover) at that size.
    pub fn from_callout(size: &str, nominal: f64, letter: &str, grade: u8) -> Result<Self, String> {
        let name = format!("Ø{} {letter}{grade}", trim(nominal));
        if !size.eq_ignore_ascii_case("diameter") {
            return Err(format!("{name}: a {size}, not a diameter"));
        }
        ToleranceClass::parse(&format!("{letter}{grade}"))
            .and_then(|c| Self::new(nominal, c))
            .ok_or_else(|| format!("{name}: no ISO 286 limits for this class and size here"))
    }

    /// Fits for a model's callouts, `(size, nominal, letter, grade)`, each nominal diameter
    /// and side once, with why any was left out.
    #[must_use]
    pub fn from_callouts<'a>(
        callouts: impl IntoIterator<Item = (&'a str, f64, &'a str, u8)>,
    ) -> (Vec<Self>, Vec<String>) {
        let mut fits: Vec<Self> = Vec::new();
        let mut left_out = Vec::new();
        for (size, nominal, letter, grade) in callouts {
            match Self::from_callout(size, nominal, letter, grade) {
                Ok(f) if fits.contains(&f) => {}
                Ok(f) => fits.push(f),
                Err(e) => left_out.push(e),
            }
        }
        (fits, left_out)
    }

    /// Nominal diameter (mm).
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn diameter(&self) -> f64 {
        self.diameter_um as f64 / 1000.0
    }

    /// The side its cylinders are on.
    #[must_use]
    pub fn side(&self) -> Side {
        if self.class.is_hole() {
            Side::Inner
        } else {
            Side::Outer
        }
    }

    /// Lower and upper limit deviations (mm), ISO 286-1.
    #[must_use]
    pub fn limits(&self) -> Option<(f64, f64)> {
        self.class.limit_deviations(self.diameter())
    }

    /// The diameter to machine: the middle of the tolerance zone.
    #[must_use]
    pub fn target(&self) -> Option<f64> {
        self.limits()
            .map(|(lo, hi)| self.diameter() + (lo + hi) / 2.0)
    }

    /// The part's cylinders it applies to.
    #[must_use]
    pub fn cylinders<'a>(&self, features: &'a [Feature]) -> Vec<&'a Feature> {
        features
            .iter()
            .filter(|f| {
                f.kind == FeatureKind::Diameter
                    && f.side == self.side()
                    && (f.d_front - self.diameter()).abs() <= MATCH
            })
            .collect()
    }
}

impl std::fmt::Display for FitRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let d = self.diameter();
        write!(f, "Ø{} {}", trim(d), self.class)
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: DIN EN ISO 286-2:2019-09 Table 22 (h6 at Ø20: 0/−13 µm) and Table 6
    // (H7 at Ø12: 0/+18 µm)
    #[test]
    fn callouts_aim_at_the_middle_of_the_zone() {
        let h6 = FitRequest::parse("Ø20 h6").unwrap();
        assert_eq!((h6.side(), h6.to_string()), (Side::Outer, "Ø20 h6".into()));
        assert!((h6.target().unwrap() - 19.9935).abs() < 1e-12);
        let h7 = FitRequest::parse("12H7").unwrap();
        assert_eq!(h7.side(), Side::Inner);
        assert!((h7.target().unwrap() - 12.009).abs() < 1e-12);
        assert!(FitRequest::parse("20").is_none());
        assert!(FitRequest::parse("Ø20 x6").is_none());
        assert!(
            FitRequest::parse("Ø600 k6").is_none(),
            "k is transcribed up to 500 mm"
        );
    }

    // Reference: ISO 286-1 Table 5 gives t only above 24 mm; CAx-IF PMI practice names a
    // diameter's dimensional_size 'diameter'
    #[test]
    fn callouts_become_fits_once() {
        let (fits, left_out) = FitRequest::from_callouts([
            ("diameter", 20.0, "h", 6),
            ("diameter", 20.0, "h", 6),
            ("diameter", 12.0, "H", 7),
            ("radius", 6.0, "H", 7),
            ("diameter", 10.0, "t", 6),
        ]);
        let names: Vec<String> = fits.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["Ø20 h6", "Ø12 H7"]);
        assert_eq!(left_out.len(), 2, "{left_out:?}");
        assert!(left_out[0].contains("a radius"));
        assert!(left_out[1].starts_with("Ø10 t6"));
    }
}
