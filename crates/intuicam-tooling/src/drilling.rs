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
//! - Drill diameter tolerance **h8** of HSS twist drills: DIN 338, DIN 1897 and
//!   DIN 1414-1, as quoted by Hoffmann Group (DIN 1897 stub drills "⌀ DC h8"), Cromwell
//!   (DIN 1897 / BS 328, h8) and Dormer Pramet (DIN 338, "h8 – Industry Standard Tool
//!   Tolerance Zone"). The h8 limits themselves are ISO 286-1/-2. **Unverified**
//!   against the DIN texts (paywalled).
//! - Solid carbide hole grade **IT9 or finer**: Mapal MicroDrills "IT9", Sandvik
//!   Coromant CoroDrill 860 "achievable hole tolerance H8–H9" (two manufacturers agree),
//!   Dormer Pramet "up to H8". **Unverified**: reported by search-result snippets
//!   because the manufacturers' sites are not reachable from the build session.
//! - HSS twist-drill hole grade **IT12** (reported band IT11–IT13, IT9–IT12 for
//!   conventional twist drilling) and the rule of thumb "oversize about 1 % of D" are
//!   from secondary sites and Machinery's Handbook (tests on over 2800 holes, table
//!   "Oversize Diameters in Drilling"), not from a manufacturer handbook or a
//!   standard. **Unverified**; the open item in `docs/references.md` asks for a
//!   Gühring / Sandvik / Dormer table.
//!
//! No ISO standard states an achievable IT grade for a process; the model is a
//! conservative engineering estimate and not a guarantee.

use crate::tolerance::{it_tolerance, limit_deviations};

/// Material of the drill, which decides the achievable hole grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrillMaterial {
    /// High-speed steel twist drill (DIN 338, DIN 1897, DIN 1414-1).
    Hss,
    /// Solid carbide drill.
    SolidCarbide,
}

impl DrillMaterial {
    /// ISO 286 IT grade whose width bounds the drilled hole's diameter above the nominal.
    ///
    /// HSS: IT12; solid carbide: IT9. Both **unverified** (see the module docs).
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
/// Reference: DIN 338 / DIN 1897 / DIN 1414-1 (h8, **unverified** against the texts);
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
    // ei = -27 µm, es = 0 (IT8 = 27 µm, ISO 286-1 Table 1). Drills are h8 per
    // DIN 338 / DIN 1897 / DIN 1414-1 (as quoted by Hoffmann, Cromwell, Dormer Pramet).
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
    // the HSS IT12 / carbide IT9 grades are unverified manufacturer-snippet values.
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
