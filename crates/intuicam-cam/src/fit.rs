//! Toleranced diameters: ISO 286 classes and explicit limits on the part's cylinders.
//!
//! A drawing callout such as `Ø20 h6` or `Ø12 H7` gives a cylinder a tolerance zone
//! (ISO 286-1); one such as `Ø20 ±0.02` or `Ø20 +0.05/−0.10` gives it the zone directly
//! (limit deviations, ISO 14405-1:2016 §4 ± tolerancing). The model carries the nominal
//! diameter; the plan turns or bores the cylinder to the middle of the zone, the usual
//! aim on the machine since it leaves the most room for tool wear and measuring error
//! either way. An explicit zone is judged like a class through its equivalent IT grade
//! ([`FitRequest::it_grade`]).

use intuicam_analysis::features::Side;
use intuicam_analysis::{Feature, FeatureKind};
use intuicam_geom::exact::{ExactFace, ExactSurface, SectionShape, ToleranceCallout};
use intuicam_tooling::fits::ToleranceClass;
use intuicam_tooling::tolerance::it_tolerance;
use serde::{Deserialize, Serialize};

/// How close (mm) a modelled cylinder must be to the callout's nominal diameter.
pub const MATCH: f64 = 0.005;

/// Finest IT grade that finish turning and boring reach at all: IT6, and only "under the
/// best conditions" (Dietrich, Praxis der Zerspantechnik, 2016, p. 81); a zone of this grade
/// gets a finding that asks for a test cut. The usual grades are coarser: IT7 to IT8
/// (Dietrich; Fritz/Schulze, Fertigungstechnik, 2012, p. 316, for small diameters measured in
/// the process) or IT8 to IT9 (Böge, Handbuch Maschinenbau, 24th ed., p. 1226). IT5 and finer
/// call for grinding or honing.
pub const FINISH_TURNING_IT: u8 = 6;

/// A tolerance zone on the cylinders of one nominal diameter: an ISO 286 class, e.g.
/// `Ø20 h6`, or explicit limit deviations, e.g. `Ø20 ±0.02`. A class's case gives the
/// side: shafts (`h6`) are outer cylinders, holes (`H7`) bores. Explicit limits do not
/// say; they apply to the cylinders of that diameter on either side (the linked faces,
/// when the file names them, pick the one meant).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FitRequest {
    /// Nominal diameter (mm), in µm so that requests can be compared and hashed.
    pub diameter_um: u64,
    /// ISO 286 tolerance class; `None` for a zone given by explicit limits only.
    #[serde(default)]
    pub class: Option<ToleranceClass>,
    /// Explicit lower and upper limit deviations (nm) when there is no class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_nm: Option<[i64; 2]>,
    /// B-rep faces (`face_index`) of the exact faces the file's PMI attaches the class to;
    /// empty: every cylinder of that diameter and side.
    #[serde(default)]
    pub faces: Vec<usize>,
    /// The axial ranges `[z_back, z_front]` (µm, setup coordinates) of the section pieces
    /// of `faces`, once resolved ([`FitRequest::resolved`]); the class then applies to the
    /// cylinders inside them only.
    #[serde(default)]
    pub on_um: Vec<[i64; 2]>,
}

impl FitRequest {
    /// The class `class` on the `diameter` mm cylinders, if ISO 286 gives it there.
    #[must_use]
    pub fn new(diameter: f64, class: ToleranceClass) -> Option<Self> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let r = Self {
            diameter_um: (diameter * 1000.0).round().max(0.0) as u64,
            class: Some(class),
            limits_nm: None,
            faces: Vec::new(),
            on_um: Vec::new(),
        };
        r.limits().map(|_| r)
    }

    /// The zone `lower` … `upper` (limit deviations, mm) on the `diameter` mm cylinders,
    /// if it is a zone: finite, lower below upper, and the size above 0.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn explicit(diameter: f64, lower: f64, upper: f64) -> Option<Self> {
        let ok = diameter > 0.0 && lower.is_finite() && upper.is_finite() && lower < upper;
        let nm = |v: f64| (v * 1e6).round() as i64;
        ok.then(|| Self {
            diameter_um: (diameter * 1000.0).round() as u64,
            class: None,
            limits_nm: Some([nm(lower), nm(upper)]),
            faces: Vec::new(),
            on_um: Vec::new(),
        })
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

    /// The zone of a model's callout: its class if it has one, else its explicit limits.
    ///
    /// # Errors
    ///
    /// As [`FitRequest::from_callout`]; for explicit limits, also when they are no zone.
    pub fn from_tolerance_callout(c: &ToleranceCallout) -> Result<Self, String> {
        if c.has_class() {
            return Self::from_callout(&c.size, c.nominal, &c.letter, c.grade);
        }
        let Some((lo, hi)) = c.limits else {
            return Err(format!("Ø{}: no tolerance", trim(c.nominal)));
        };
        let name = format!("Ø{} {}", trim(c.nominal), deviations(lo, hi));
        if !c.size.eq_ignore_ascii_case("diameter") {
            return Err(format!("{name}: a {}, not a diameter", c.size));
        }
        Self::explicit(c.nominal, lo, hi).ok_or_else(|| format!("{name}: not a tolerance zone"))
    }

    /// Fits for a model's callouts as [`FitRequest::from_callouts`], but a callout the file
    /// attaches to faces (`ToleranceCallout::face_indices`, CAx-IF PMI linkage) is tied to
    /// those faces of `faces` that are cylinders. A callout whose link is missing, not
    /// resolved, or points only at non-cylinders is matched by diameter instead, and the
    /// third result says so.
    #[must_use]
    pub fn from_linked_callouts(
        callouts: &[ToleranceCallout],
        faces: &[ExactFace],
    ) -> (Vec<Self>, Vec<String>, Vec<String>) {
        let mut fits: Vec<Self> = Vec::new();
        let (mut left_out, mut notes) = (Vec::new(), Vec::new());
        for c in callouts {
            let fit = match Self::from_tolerance_callout(c) {
                Ok(f) => f,
                Err(e) => {
                    left_out.push(e);
                    continue;
                }
            };
            let linked: Vec<usize> = c
                .face_indices
                .iter()
                .copied()
                .filter(|i| {
                    faces.iter().any(|f| {
                        f.face_index == *i && matches!(f.surface, ExactSurface::Cylinder { .. })
                    })
                })
                .collect();
            if linked.is_empty() && !c.faces.is_empty() {
                notes.push(format!(
                    "{fit}: the face it is attached to (#{}) is no cylinder of the part \
                     or not found; matched by diameter",
                    c.faces[0]
                ));
            }
            if linked.is_empty() {
                if !fits.contains(&fit) {
                    fits.push(fit);
                }
                continue;
            }
            let same = |f: &&mut Self| {
                f.diameter_um == fit.diameter_um
                    && f.class == fit.class
                    && f.limits_nm == fit.limits_nm
                    && !f.faces.is_empty()
            };
            if let Some(f) = fits.iter_mut().find(same) {
                for i in linked {
                    if !f.faces.contains(&i) {
                        f.faces.push(i);
                    }
                }
            } else {
                fits.push(Self {
                    faces: linked,
                    ..fit
                });
            }
        }
        (fits, left_out, notes)
    }

    /// The request with the axial ranges of its faces' section pieces in `on_um` (setup
    /// coordinates). Faces with no straight piece in the section are dropped from the
    /// ranges; with none left the request goes back to matching by diameter.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn resolved(&self, section: Option<&intuicam_geom::exact::ExactSection>) -> Self {
        let mut r = self.clone();
        r.on_um = Vec::new();
        if let Some(sec) = section {
            for p in sec
                .pieces
                .iter()
                .filter(|p| self.faces.contains(&p.face_index))
            {
                if let SectionShape::Line { a, b } = p.shape {
                    let (lo, hi) = (a.z.min(b.z), a.z.max(b.z));
                    r.on_um
                        .push([(lo * 1000.0).round() as i64, (hi * 1000.0).round() as i64]);
                }
            }
        }
        r
    }

    /// The same request for the part turned end for end (a second setup's frame,
    /// `z₂ = −L − z₁`): the linked faces' axial ranges move with the part.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn flipped(&self, length: f64) -> Self {
        let l = (length * 1000.0).round() as i64;
        let mut r = self.clone();
        r.on_um = self
            .on_um
            .iter()
            .map(|[lo, hi]| [-l - hi, -l - lo])
            .collect();
        r
    }

    /// Whether the class applies to `f`: a cylinder of its diameter and side and, for a
    /// resolved link, inside one of the linked faces' axial ranges.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn applies_to(&self, f: &Feature) -> bool {
        f.kind == FeatureKind::Diameter
            && self.side().is_none_or(|s| s == f.side)
            && (f.d_front - self.diameter()).abs() <= MATCH
            && (self.on_um.is_empty()
                || self.on_um.iter().any(|r| {
                    f.z_back >= r[0] as f64 / 1000.0 - MATCH
                        && f.z_front <= r[1] as f64 / 1000.0 + MATCH
                }))
    }

    /// Nominal diameter (mm).
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn diameter(&self) -> f64 {
        self.diameter_um as f64 / 1000.0
    }

    /// The side its cylinders are on: the class's; `None` (either) for explicit limits.
    #[must_use]
    pub fn side(&self) -> Option<Side> {
        self.class.as_ref().map(|c| {
            if c.is_hole() {
                Side::Inner
            } else {
                Side::Outer
            }
        })
    }

    /// Lower and upper limit deviations (mm): the class's (ISO 286-1) or the explicit ones.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn limits(&self) -> Option<(f64, f64)> {
        match (&self.class, self.limits_nm) {
            (Some(c), _) => c.limit_deviations(self.diameter()),
            (None, Some([lo, hi])) => Some((lo as f64 / 1e6, hi as f64 / 1e6)),
            (None, None) => None,
        }
    }

    /// The IT grade to judge the zone by: a class's own grade; for explicit limits the
    /// coarsest standard tolerance grade (ISO 286-1 Table 1, at this nominal size) whose
    /// tolerance fits inside the zone, so a process that holds that grade holds the zone.
    /// 0 when the zone is narrower than IT1; `None` beyond the table (over 3150 mm).
    #[must_use]
    pub fn it_grade(&self) -> Option<u8> {
        if let Some(c) = &self.class {
            return Some(c.grade);
        }
        let (lo, hi) = self.limits()?;
        equivalent_it(self.diameter(), hi - lo)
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
        features.iter().filter(|f| self.applies_to(f)).collect()
    }
}

impl std::fmt::Display for FitRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let d = trim(self.diameter());
        match (&self.class, self.limits()) {
            (Some(c), _) => write!(f, "Ø{d} {c}"),
            (None, Some((lo, hi))) => write!(f, "Ø{d} {}", deviations(lo, hi)),
            (None, None) => write!(f, "Ø{d}"),
        }
    }
}

/// The coarsest IT grade (1–18) whose standard tolerance at `nominal` is at most `width`
/// (both mm); 0 if even IT1 is wider. Reference: DIN EN ISO 286-1:2019-09, Table 1.
fn equivalent_it(nominal: f64, width: f64) -> Option<u8> {
    it_tolerance(1, nominal)?;
    // 1 nm slack: limits read from a file in inches or with float noise
    Some(
        (1..=18)
            .rev()
            .find(|&g| it_tolerance(g, nominal).is_some_and(|t| t <= width + 1e-6))
            .unwrap_or(0),
    )
}

/// Limit deviations as a drawing writes them: `±0.02` when symmetric, else upper then
/// lower, `+0.05/-0.1` (ISO 14405-1:2016 §4; zero written without sign).
fn deviations(lo: f64, hi: f64) -> String {
    let dev = |v: f64| {
        if v.abs() < 5e-7 {
            "0".to_string()
        } else {
            format!("{}{}", if v < 0.0 { "-" } else { "+" }, trim4(v.abs()))
        }
    };
    if (lo + hi).abs() < 5e-7 {
        format!("±{}", trim4(hi))
    } else {
        format!("{}/{}", dev(hi), dev(lo))
    }
}

/// A deviation (mm) to 0.1 µm, trailing zeros dropped.
fn trim4(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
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
        assert_eq!(
            (h6.side(), h6.to_string()),
            (Some(Side::Outer), "Ø20 h6".into())
        );
        assert!((h6.target().unwrap() - 19.9935).abs() < 1e-12);
        let h7 = FitRequest::parse("12H7").unwrap();
        assert_eq!(h7.side(), Some(Side::Inner));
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

    // Reference: DIN EN ISO 286-1:2019-09, Table 1 (standard tolerances, µm): over 18 up
    // to 30 mm IT7 21, IT8 33, IT9 52, IT11 130, IT12 210, IT13 330; over 3 up to 6 mm
    // IT1 1, IT2 1.5. An explicit zone is judged by the coarsest grade that fits in it, and
    // a class by its own grade (DIN EN ISO 286-2:2019-09 Table 22: Ø20 h6 = 0/−0.013).
    #[test]
    fn explicit_limits_are_judged_by_their_it_grade() {
        let z = |d: f64, lo: f64, hi: f64| FitRequest::explicit(d, lo, hi).unwrap();
        assert_eq!(z(20.0, -0.02, 0.02).it_grade(), Some(8)); // 40 µm: IT8 33 ≤ 40 < IT9 52
        assert_eq!(z(25.0, -0.15, 0.15).it_grade(), Some(12)); // 300: IT12 210 ≤ 300 < 330
        assert_eq!(z(20.0, 0.0, 0.021).it_grade(), Some(7)); // exactly IT7
        assert_eq!(z(20.0, -0.013, 0.0).it_grade(), Some(6)); // the width of h6
        assert_eq!(z(5.0, 0.0, 0.0012).it_grade(), Some(1)); // IT1 1 ≤ 1.2 < IT2 1.5
        assert_eq!(z(5.0, 0.0, 0.0005).it_grade(), Some(0)); // narrower than IT1
        assert_eq!(FitRequest::parse("Ø20 h6").unwrap().it_grade(), Some(6));
        // the zone is the drawing's, on either side, and aimed at its middle
        let f = z(20.0, -0.1, 0.05);
        assert_eq!(f.side(), None);
        assert_eq!(f.limits(), Some((-0.1, 0.05)));
        assert!((f.target().unwrap() - 19.975).abs() < 1e-12);
        assert!(FitRequest::explicit(20.0, 0.02, -0.02).is_none());
        assert!(FitRequest::explicit(20.0, 0.0, 0.0).is_none());
    }

    // Reference: ISO 14405-1:2016 §4 (± tolerancing of a size): symmetric deviations
    // written ±, others upper then lower; the NIST CTC 1 drawing (rev D) writes the same
    // sizes as Ø25 ±0.15, Ø20 +0.05/−0.10 and Ø35 0/−0.2.
    #[test]
    fn explicit_limits_read_as_on_the_drawing() {
        let name = |d: f64, lo: f64, hi: f64| FitRequest::explicit(d, lo, hi).unwrap().to_string();
        assert_eq!(name(25.0, -0.15, 0.15), "Ø25 ±0.15");
        assert_eq!(name(20.0, -0.1, 0.05), "Ø20 +0.05/-0.1");
        assert_eq!(name(35.0, -0.2, 0.0), "Ø35 0/-0.2");
        assert_eq!(name(7.1374, -0.2032, 0.2032), "Ø7.137 ±0.2032");
    }

    // Reference: CAx-IF Recommended Practices for PMI (AP242): a size with a
    // `tolerance_value` only is a size with explicit limits; a 'radius' size is no diameter.
    #[test]
    fn callouts_with_limits_only_become_explicit_fits() {
        let c = |size: &str, limits: Option<(f64, f64)>| ToleranceCallout {
            size: size.into(),
            nominal: 20.0,
            limits,
            ..ToleranceCallout::default()
        };
        let (fits, left_out, _) = FitRequest::from_linked_callouts(
            &[
                c("diameter", Some((-0.02, 0.02))),
                c("diameter", Some((-0.02, 0.02))),
                c("radius", Some((-0.1, 0.1))),
                c("diameter", None),
            ],
            &[],
        );
        let names: Vec<String> = fits.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["Ø20 ±0.02"]);
        assert_eq!(left_out.len(), 2, "{left_out:?}");
        assert!(left_out[0].contains("a radius, not a diameter"));
        assert!(left_out[1].contains("no tolerance"));
    }
}
