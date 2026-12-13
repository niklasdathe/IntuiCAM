//! Achievable hole size of a drilling operation.
//!
//! A drill of nominal diameter `D` does not cut a hole of exactly `D`: the drill's own
//! diameter has a tolerance, and point accuracy, run-out and chip loads make the hole
//! larger (or, in light metals and plastics, occasionally smaller). The nominal diameter
//! is therefore no proof that a hole meets an ISO 286 bore tolerance.
//!
//! Model: the hole diameter lies in `[D + ei(h8), D + IT_n(D)]`, with
//!
//! - the lower edge the drill ground to the bottom of its own tolerance and cutting
//!   no oversize,
//! - the upper edge `D` plus the standard tolerance `IT_n` of ISO 286-1 Table 1, with
//!   `n` = [`DrillMaterial::achievable_it_grade`] (12 for HSS, 9 for solid carbide).
//!
//! # Sources (accessed 2026-12-11; each is recorded in `docs/references.md`)
//!
//! - Drill diameter tolerance **h8**: DIN 338:2006-11 and DIN 1897:2006-11 Table 1 (the
//!   `d` column is headed h8); DIN 1414-1:2006-11 §6.1.1 refers the cutting diameter to
//!   those dimension standards. All three checked against the owner's copies. The h8
//!   limits themselves are ISO 286-1/-2. The standards set the drill's diameter, not
//!   the drilled hole's.
//! - Hole grades: Gühring, *Technical Section: Machining tools and applications*
//!   (2024), "Drill hole qualities", p. 15, checked against the owner's copy. In
//!   42CrMo4V at Ø14.5 and in GGG40 at Ø10 the HSS type N drill (Gühring no. 651) made
//!   **IT12** holes (actual D 14.566 and 10.077); the solid carbide Ratio drills made
//!   IT9 (RT 80) and IT8 (RT 100, RT 150 GG). The largest of the measured deviations
//!   (run-out, axis shift) decides the class. Hence IT12 for HSS and the coarser
//!   carbide result, **IT9**, for solid carbide. These are two measured examples, not a
//!   guarantee for every material and machine.
//!
//! No ISO standard states an achievable IT grade for a process; the model is a
//! conservative engineering estimate and not a guarantee.

use crate::tolerance::{it_tolerance, limit_deviations};

/// Material of the drill, which decides the achievable hole grade.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DrillMaterial {
    /// High-speed steel twist drill (DIN 338, DIN 1897, DIN 1414-1:2006-11).
    #[default]
    Hss,
    /// Solid carbide drill.
    SolidCarbide,
}

impl DrillMaterial {
    /// ISO 286 IT grade whose width bounds the drilled hole's diameter above the nominal.
    ///
    /// HSS: IT12; solid carbide: IT9 (Gühring technical section, "Drill hole
    /// qualities", p. 15; see the module docs).
    #[must_use]
    pub fn achievable_it_grade(self) -> u8 {
        match self {
            Self::Hss => 12,
            Self::SolidCarbide => 9,
        }
    }
}

/// Expected diameter range (mm) of a hole drilled with a given drill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrilledHoleRange {
    /// Nominal drill diameter (mm).
    pub nominal_mm: f64,
    /// Smallest expected hole diameter (mm).
    pub min_mm: f64,
    /// Largest expected hole diameter (mm).
    pub max_mm: f64,
    /// IT grade bounding the oversize.
    pub it_grade: u8,
}

/// `(lower, upper)` deviation (mm) of the drill's own cutting diameter: class h8.
///
/// Reference: DIN 1897:2006-11 Table 1 (h8; DIN 338 / DIN 1414-1 **unverified**);
/// limits from DIN EN ISO 286-1:2019-09 Table 1 (IT8) and 4.3.2 (`h`: upper deviation 0).
#[must_use]
pub fn drill_diameter_tolerance(diameter: f64) -> Option<(f64, f64)> {
    limit_deviations("h", 8, diameter)
}

/// Expected range of the hole a drill of `diameter` mm cuts (see the module docs for
/// the model and its sources); `None` where ISO 286 has no tolerance for the size.
#[must_use]
pub fn drilled_hole_range(material: DrillMaterial, diameter: f64) -> Option<DrilledHoleRange> {
    let (ei, _) = drill_diameter_tolerance(diameter)?;
    let grade = material.achievable_it_grade();
    let oversize = it_tolerance(grade, diameter)?;
    Some(DrilledHoleRange {
        nominal_mm: diameter,
        min_mm: diameter + ei,
        max_mm: diameter + oversize,
        it_grade: grade,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: DIN EN ISO 286-2:2019-09, h8 for nominal sizes over 10 up to 18 mm:
    // ei = -27 µm, es = 0 (IT8 = 27 µm, ISO 286-1 Table 1). Stub drills are h8 per
    // DIN 1897:2006-11 Table 1.
    #[test]
    fn drill_diameter_tolerance_is_h8_for_12_16_and_18() {
        for d in [12.0, 16.0, 18.0] {
            let (ei, es) = drill_diameter_tolerance(d).unwrap();
            assert!((ei + 0.027).abs() < 1e-12, "Ø{d}: ei = {ei}");
            assert!(es.abs() < 1e-12);
        }
        // Size range edge: Ø18 is still in 10..18, Ø18.5 is in 18..30 (IT8 = 33 µm).
        let (ei, _) = drill_diameter_tolerance(18.5).unwrap();
        assert!((ei + 0.033).abs() < 1e-12);
    }

    // Reference: ISO 286-1:2019 Table 1, IT12 = 180 µm and IT9 = 43 µm for 10..18 mm;
    // HSS IT12 and carbide IT9 from Gühring's technical section, "Drill hole qualities",
    // p. 15 (HSS type N no. 651: IT12; Ratio RT 80: IT9).
    #[test]
    fn hole_range_spans_drill_tolerance_to_it_grade() {
        let hss = drilled_hole_range(DrillMaterial::Hss, 16.0).unwrap();
        assert!((hss.min_mm - 15.973).abs() < 1e-9);
        assert!((hss.max_mm - 16.180).abs() < 1e-9);
        assert_eq!(hss.it_grade, 12);
        let hm = drilled_hole_range(DrillMaterial::SolidCarbide, 16.0).unwrap();
        assert!((hm.max_mm - 16.043).abs() < 1e-9);
        assert!(hm.max_mm < hss.max_mm);
    }

    // Reference: none exists for the model as a whole (no standard gives a process IT
    // grade); the oversize of HSS drills of about 1 % of D (secondary source, unverified)
    // must stay inside the band up to Ø18 (above about Ø20 the 1 % rule exceeds IT12,
    // e.g. Ø25: 250 µm vs 210 µm; the band is then optimistic). Regression test.
    #[test]
    fn hss_band_contains_one_percent_oversize() {
        for d in [3.0, 6.0, 12.0, 16.0, 18.0] {
            let r = drilled_hole_range(DrillMaterial::Hss, d).unwrap();
            assert!(d * 1.01 <= r.max_mm, "Ø{d}");
        }
    }
}
