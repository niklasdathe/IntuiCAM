//! Tolerances and surface roughness, after the ISO GPS standards.
//!
//! - ISO 2768-1:1989 (DIN ISO 2768-1:1991-06) general tolerances for linear and
//!   angular dimensions, classes f, m, c, v; values checked against the standard and
//!   unchanged in the draft ISO/DIS 2768:2025,
//! - ISO 286-1:2010 + Cor 1:2013 (DIN EN ISO 286-1:2019-09) standard tolerance grades,
//! - ISO 1302:1992 roughness grade numbers N1–N12 (Ra values of ISO 21920-2:2021).

use serde::{Deserialize, Serialize};

/// General tolerance class of ISO 2768-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GeneralTolerance {
    /// f – fine.
    Fine,
    /// m – medium (the usual drawing default, "ISO 2768-m").
    Medium,
    /// c – coarse.
    Coarse,
    /// v – very coarse.
    VeryCoarse,
}

/// Upper bounds of the length ranges of ISO 2768-1:1989 Table 3 (= ISO/DIS 2768:2025
/// Table 2) for angular tolerances (mm); the last range is open.
const ISO_2768_ANGLE_RANGES: [f64; 4] = [10.0, 50.0, 120.0, 400.0];

/// Upper bounds of the ISO 2768-1 Table 1 nominal size ranges (mm); the first range
/// starts at 0.5 mm.
const ISO_2768_RANGES: [f64; 8] = [3.0, 6.0, 30.0, 120.0, 400.0, 1000.0, 2000.0, 4000.0];

impl GeneralTolerance {
    /// The class letter.
    #[must_use]
    pub fn letter(self) -> char {
        match self {
            Self::Fine => 'f',
            Self::Medium => 'm',
            Self::Coarse => 'c',
            Self::VeryCoarse => 'v',
        }
    }

    /// Permissible deviation ± (mm) for a linear dimension, from ISO 2768-1 Table 1;
    /// `None` where the standard gives no value (below 0.5 mm, class f above 2000 mm,
    /// class v up to 3 mm).
    #[must_use]
    pub fn linear(self, nominal: f64) -> Option<f64> {
        const F: [f64; 8] = [0.05, 0.05, 0.1, 0.15, 0.2, 0.3, 0.5, f64::NAN];
        const M: [f64; 8] = [0.1, 0.1, 0.2, 0.3, 0.5, 0.8, 1.2, 2.0];
        const C: [f64; 8] = [0.2, 0.3, 0.5, 0.8, 1.2, 2.0, 3.0, 4.0];
        const V: [f64; 8] = [f64::NAN, 0.5, 1.0, 1.5, 2.5, 4.0, 6.0, 8.0];
        let n = nominal.abs();
        if n < 0.5 {
            return None;
        }
        let i = ISO_2768_RANGES
            .iter()
            .position(|hi| n <= *hi + SIZE_NOISE)?;
        let t = match self {
            Self::Fine => F[i],
            Self::Medium => M[i],
            Self::Coarse => C[i],
            Self::VeryCoarse => V[i],
        };
        t.is_finite().then_some(t)
    }

    /// Permissible angular deviation ± (degrees) for an angle whose shorter leg is
    /// `length` mm long; for a cone, the length of its generatrix (ISO/DIS 2768:2025,
    /// 5.2.2).
    ///
    /// Reference: ISO 2768-1:1989 Table 3; unchanged in ISO/DIS 2768:2025 Table 2.
    #[must_use]
    pub fn angular_deg(self, length: f64) -> f64 {
        const FM: [f64; 5] = [60.0, 30.0, 20.0, 10.0, 5.0];
        const C: [f64; 5] = [90.0, 60.0, 30.0, 15.0, 10.0];
        const V: [f64; 5] = [180.0, 120.0, 60.0, 30.0, 20.0];
        let i = ISO_2768_ANGLE_RANGES
            .iter()
            .position(|hi| length <= *hi)
            .unwrap_or(4);
        let minutes = match self {
            Self::Fine | Self::Medium => FM[i],
            Self::Coarse => C[i],
            Self::VeryCoarse => V[i],
        };
        minutes / 60.0
    }

    /// Permissible deviation ± (mm) of chamfer heights and outside radii, from
    /// ISO 2768-1:1989 Table 2. (ISO/DIS 2768:2025 drops this table; the 1989 edition
    /// remains in force until it is replaced.)
    #[must_use]
    pub fn chamfer(self, nominal: f64) -> Option<f64> {
        let n = nominal.abs();
        if n < 0.5 {
            return None;
        }
        let fine = matches!(self, Self::Fine | Self::Medium);
        Some(match (n <= 3.0, n <= 6.0, fine) {
            (true, _, true) => 0.2,
            (true, _, false) => 0.4,
            (false, true, true) => 0.5,
            (false, true, false) => 1.0,
            (false, false, true) => 1.0,
            (false, false, false) => 2.0,
        })
    }
}

// Generated from DIN EN ISO 286-1:2019-09 (ISO 286-1:2010 + Cor 1:2013), Table 1,
// by parsing the standard's text. Values in µm, columns IT01, IT0, IT1 … IT18;
// NaN where the standard gives no value (IT01 and IT0 above 500 mm).
const ISO_286_UPPER: [f64; 21] = [
    3.0, 6.0, 10.0, 18.0, 30.0, 50.0, 80.0, 120.0, 180.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0,
    1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0,
];
const ISO_286_TABLE_1: [[f64; 20]; 21] = [
    [
        0.3, 0.5, 0.8, 1.2, 2.0, 3.0, 4.0, 6.0, 10.0, 14.0, 25.0, 40.0, 60.0, 100.0, 140.0, 250.0,
        400.0, 600.0, 1000.0, 1400.0,
    ], // up to 3 mm
    [
        0.4, 0.6, 1.0, 1.5, 2.5, 4.0, 5.0, 8.0, 12.0, 18.0, 30.0, 48.0, 75.0, 120.0, 180.0, 300.0,
        480.0, 750.0, 1200.0, 1800.0,
    ], // up to 6 mm
    [
        0.4, 0.6, 1.0, 1.5, 2.5, 4.0, 6.0, 9.0, 15.0, 22.0, 36.0, 58.0, 90.0, 150.0, 220.0, 360.0,
        580.0, 900.0, 1500.0, 2200.0,
    ], // up to 10 mm
    [
        0.5, 0.8, 1.2, 2.0, 3.0, 5.0, 8.0, 11.0, 18.0, 27.0, 43.0, 70.0, 110.0, 180.0, 270.0,
        430.0, 700.0, 1100.0, 1800.0, 2700.0,
    ], // up to 18 mm
    [
        0.6, 1.0, 1.5, 2.5, 4.0, 6.0, 9.0, 13.0, 21.0, 33.0, 52.0, 84.0, 130.0, 210.0, 330.0,
        520.0, 840.0, 1300.0, 2100.0, 3300.0,
    ], // up to 30 mm
    [
        0.6, 1.0, 1.5, 2.5, 4.0, 7.0, 11.0, 16.0, 25.0, 39.0, 62.0, 100.0, 160.0, 250.0, 390.0,
        620.0, 1000.0, 1600.0, 2500.0, 3900.0,
    ], // up to 50 mm
    [
        0.8, 1.2, 2.0, 3.0, 5.0, 8.0, 13.0, 19.0, 30.0, 46.0, 74.0, 120.0, 190.0, 300.0, 460.0,
        740.0, 1200.0, 1900.0, 3000.0, 4600.0,
    ], // up to 80 mm
    [
        1.0, 1.5, 2.5, 4.0, 6.0, 10.0, 15.0, 22.0, 35.0, 54.0, 87.0, 140.0, 220.0, 350.0, 540.0,
        870.0, 1400.0, 2200.0, 3500.0, 5400.0,
    ], // up to 120 mm
    [
        1.2, 2.0, 3.5, 5.0, 8.0, 12.0, 18.0, 25.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0,
        1000.0, 1600.0, 2500.0, 4000.0, 6300.0,
    ], // up to 180 mm
    [
        2.0, 3.0, 4.5, 7.0, 10.0, 14.0, 20.0, 29.0, 46.0, 72.0, 115.0, 185.0, 290.0, 460.0, 720.0,
        1150.0, 1850.0, 2900.0, 4600.0, 7200.0,
    ], // up to 250 mm
    [
        2.5, 4.0, 6.0, 8.0, 12.0, 16.0, 23.0, 32.0, 52.0, 81.0, 130.0, 210.0, 320.0, 520.0, 810.0,
        1300.0, 2100.0, 3200.0, 5200.0, 8100.0,
    ], // up to 315 mm
    [
        3.0, 5.0, 7.0, 9.0, 13.0, 18.0, 25.0, 36.0, 57.0, 89.0, 140.0, 230.0, 360.0, 570.0, 890.0,
        1400.0, 2300.0, 3600.0, 5700.0, 8900.0,
    ], // up to 400 mm
    [
        4.0, 6.0, 8.0, 10.0, 15.0, 20.0, 27.0, 40.0, 63.0, 97.0, 155.0, 250.0, 400.0, 630.0, 970.0,
        1550.0, 2500.0, 4000.0, 6300.0, 9700.0,
    ], // up to 500 mm
    [
        f64::NAN,
        f64::NAN,
        9.0,
        11.0,
        16.0,
        22.0,
        32.0,
        44.0,
        70.0,
        110.0,
        175.0,
        280.0,
        440.0,
        700.0,
        1100.0,
        1750.0,
        2800.0,
        4400.0,
        7000.0,
        11000.0,
    ], // up to 630 mm
    [
        f64::NAN,
        f64::NAN,
        10.0,
        13.0,
        18.0,
        25.0,
        36.0,
        50.0,
        80.0,
        125.0,
        200.0,
        320.0,
        500.0,
        800.0,
        1250.0,
        2000.0,
        3200.0,
        5000.0,
        8000.0,
        12500.0,
    ], // up to 800 mm
    [
        f64::NAN,
        f64::NAN,
        11.0,
        15.0,
        21.0,
        28.0,
        40.0,
        56.0,
        90.0,
        140.0,
        230.0,
        360.0,
        560.0,
        900.0,
        1400.0,
        2300.0,
        3600.0,
        5600.0,
        9000.0,
        14000.0,
    ], // up to 1000 mm
    [
        f64::NAN,
        f64::NAN,
        13.0,
        18.0,
        24.0,
        33.0,
        47.0,
        66.0,
        105.0,
        165.0,
        260.0,
        420.0,
        660.0,
        1050.0,
        1650.0,
        2600.0,
        4200.0,
        6600.0,
        10500.0,
        16500.0,
    ], // up to 1250 mm
    [
        f64::NAN,
        f64::NAN,
        15.0,
        21.0,
        29.0,
        39.0,
        55.0,
        78.0,
        125.0,
        195.0,
        310.0,
        500.0,
        780.0,
        1250.0,
        1950.0,
        3100.0,
        5000.0,
        7800.0,
        12500.0,
        19500.0,
    ], // up to 1600 mm
    [
        f64::NAN,
        f64::NAN,
        18.0,
        25.0,
        35.0,
        46.0,
        65.0,
        92.0,
        150.0,
        230.0,
        370.0,
        600.0,
        920.0,
        1500.0,
        2300.0,
        3700.0,
        6000.0,
        9200.0,
        15000.0,
        23000.0,
    ], // up to 2000 mm
    [
        f64::NAN,
        f64::NAN,
        22.0,
        30.0,
        41.0,
        55.0,
        78.0,
        110.0,
        175.0,
        280.0,
        440.0,
        700.0,
        1100.0,
        1750.0,
        2800.0,
        4400.0,
        7000.0,
        11000.0,
        17500.0,
        28000.0,
    ], // up to 2500 mm
    [
        f64::NAN,
        f64::NAN,
        26.0,
        36.0,
        50.0,
        68.0,
        96.0,
        135.0,
        210.0,
        330.0,
        540.0,
        860.0,
        1350.0,
        2100.0,
        3300.0,
        5400.0,
        8600.0,
        13500.0,
        21000.0,
        33000.0,
    ], // up to 3150 mm
];

/// A nominal size read off a model carries rounding noise (Ø30 as 30.000000000000025). A
/// size this close (mm) above the end of a range still belongs to it; otherwise it would
/// get the next range's wider tolerance.
const SIZE_NOISE: f64 = 1e-6;

/// Width (mm) of the ISO 286-1 standard tolerance `IT<grade>` (grade 1–18) for a nominal
/// size up to 3150 mm, e.g. 0.025 for IT7 at Ø40. `None` outside the table.
///
/// Reference: DIN EN ISO 286-1:2019-09, Table 1.
#[must_use]
pub fn it_tolerance(grade: u8, nominal: f64) -> Option<f64> {
    if !(1..=18).contains(&grade) || nominal <= 0.0 {
        return None;
    }
    let i = ISO_286_UPPER
        .iter()
        .position(|hi| nominal <= *hi + SIZE_NOISE)?;
    let v = ISO_286_TABLE_1[i][usize::from(grade) + 1];
    v.is_finite().then_some(v / 1000.0)
}

pub use crate::fits::limit_deviations;

/// Ra (µm) of the ISO 1302 roughness grade number `N<grade>` (1–12): N7 = 1.6 µm.
#[must_use]
pub fn roughness_grade_ra(grade: u8) -> Option<f64> {
    const RA: [f64; 12] = [
        0.025, 0.05, 0.1, 0.2, 0.4, 0.8, 1.6, 3.2, 6.3, 12.5, 25.0, 50.0,
    ];
    RA.get(usize::from(grade.checked_sub(1)?)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: DIN ISO 2768-1:1991-06 Tables 1–3 (= ISO 2768-1:1989), checked
    // against the standard; ISO/DIS 2768:2025 Tables 1–2 give the same values.
    #[test]
    fn iso_2768_linear() {
        let m = GeneralTolerance::Medium;
        assert_eq!(m.linear(5.0), Some(0.1));
        assert_eq!(m.linear(20.0), Some(0.2));
        // "over 6 up to 30": a modelled 30 with rounding noise is still 30
        assert_eq!(m.linear(30.0), Some(0.2));
        assert_eq!(m.linear(30.000_000_000_000_025), Some(0.2));
        assert_eq!(m.linear(30.001), Some(0.3));
        assert_eq!(m.linear(60.0), Some(0.3));
        assert_eq!(m.linear(150.0), Some(0.5));
        assert_eq!(GeneralTolerance::Fine.linear(3000.0), None);
        assert_eq!(GeneralTolerance::VeryCoarse.linear(2.0), None);
        assert_eq!(GeneralTolerance::Coarse.linear(30.0), Some(0.5));
        assert_eq!(GeneralTolerance::Medium.chamfer(1.0), Some(0.2));
        assert_eq!(GeneralTolerance::Coarse.chamfer(10.0), Some(2.0));
        assert!((GeneralTolerance::Medium.angular_deg(30.0) - 0.5).abs() < 1e-12);
        assert!((GeneralTolerance::VeryCoarse.angular_deg(5.0) - 3.0).abs() < 1e-12);
        assert!((GeneralTolerance::Coarse.angular_deg(1000.0) - 10.0 / 60.0).abs() < 1e-12);
    }

    // Reference: DIN EN ISO 286-1:2019-09 Table 1 (spot values) and its Note 2: from IT6
    // to IT18 every fifth grade is ten times larger. That rule holds for every cell of
    // the table but one: IT6 = 8 µm for 3–6 mm while IT11 = 75 µm (both as printed;
    // 7.5 µm rounded up). Checking it guards the whole table against transcription errors.
    #[test]
    fn iso_286_table() {
        assert_eq!(it_tolerance(7, 40.0), Some(0.025));
        assert_eq!(it_tolerance(7, 25.0), Some(0.021)); // the standard's own example
        assert_eq!(it_tolerance(6, 20.0), Some(0.013));
        assert_eq!(it_tolerance(7, 30.000_000_000_000_025), Some(0.021));
        assert_eq!(it_tolerance(7, 30.001), Some(0.025));
        assert_eq!(it_tolerance(11, 3.0), Some(0.060));
        assert_eq!(it_tolerance(14, 3000.0), Some(5.4));
        assert_eq!(it_tolerance(1, 600.0), Some(0.009));
        assert_eq!(it_tolerance(7, 4000.0), None);
        for (i, row) in ISO_286_TABLE_1.iter().enumerate() {
            for g in 6..=13 {
                let (a, b) = (row[g + 1], row[g + 6]);
                if i == 1 && g == 6 {
                    assert_eq!((a, b), (8.0, 75.0), "the one printed exception");
                    continue;
                }
                assert!((b - 10.0 * a).abs() < 1e-9, "IT{g} {a} vs IT{} {b}", g + 5);
            }
        }
        assert_eq!(limit_deviations("h", 6, 20.0), Some((-0.013, 0.0)));
        assert_eq!(limit_deviations("H", 7, 20.0), Some((0.0, 0.021)));
    }

    // Reference: ISO 1302:1992 Table 3 roughness grade numbers.
    #[test]
    fn roughness_grades() {
        assert_eq!(roughness_grade_ra(7), Some(1.6));
        assert_eq!(roughness_grade_ra(1), Some(0.025));
        assert_eq!(roughness_grade_ra(12), Some(50.0));
        assert_eq!(roughness_grade_ra(13), None);
    }
}
