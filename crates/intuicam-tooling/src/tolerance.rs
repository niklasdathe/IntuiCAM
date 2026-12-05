//! Tolerances and surface roughness, after the ISO GPS standards.
//!
//! - ISO 2768-1:1989 general tolerances for linear dimensions (classes f, m, c, v),
//! - ISO 286-1:2010 standard tolerance grades IT5–IT11,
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
        let i = ISO_2768_RANGES.iter().position(|hi| n <= *hi)?;
        let t = match self {
            Self::Fine => F[i],
            Self::Medium => M[i],
            Self::Coarse => C[i],
            Self::VeryCoarse => V[i],
        };
        t.is_finite().then_some(t)
    }

    /// Permissible deviation ± (mm) of chamfer heights and outside radii, from
    /// ISO 2768-1 Table 2.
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

/// Upper bounds of the ISO 286-1 Table 1 nominal size ranges up to 500 mm.
const ISO_286_RANGES: [f64; 13] = [
    3.0, 6.0, 10.0, 18.0, 30.0, 50.0, 80.0, 120.0, 180.0, 250.0, 315.0, 400.0, 500.0,
];

/// Standard tolerance values (µm) of ISO 286-1 Table 1, grades IT5 to IT11.
const ISO_286_IT: [[f64; 13]; 7] = [
    [
        4.0, 5.0, 6.0, 8.0, 9.0, 11.0, 13.0, 15.0, 18.0, 20.0, 23.0, 25.0, 27.0,
    ],
    [
        6.0, 8.0, 9.0, 11.0, 13.0, 16.0, 19.0, 22.0, 25.0, 29.0, 32.0, 36.0, 40.0,
    ],
    [
        10.0, 12.0, 15.0, 18.0, 21.0, 25.0, 30.0, 35.0, 40.0, 46.0, 52.0, 57.0, 63.0,
    ],
    [
        14.0, 18.0, 22.0, 27.0, 33.0, 39.0, 46.0, 54.0, 63.0, 72.0, 81.0, 89.0, 97.0,
    ],
    [
        25.0, 30.0, 36.0, 43.0, 52.0, 62.0, 74.0, 87.0, 100.0, 115.0, 130.0, 140.0, 155.0,
    ],
    [
        40.0, 48.0, 58.0, 70.0, 84.0, 100.0, 120.0, 140.0, 160.0, 185.0, 210.0, 230.0, 250.0,
    ],
    [
        60.0, 75.0, 90.0, 110.0, 130.0, 160.0, 190.0, 220.0, 250.0, 290.0, 320.0, 360.0, 400.0,
    ],
];

/// Width (mm) of the ISO 286-1 tolerance zone of grade `IT<grade>` (5–11) for a nominal
/// size up to 500 mm, e.g. 0.025 for IT7 at Ø40.
#[must_use]
pub fn it_tolerance(grade: u8, nominal: f64) -> Option<f64> {
    let row = ISO_286_IT.get(usize::from(grade.checked_sub(5)?))?;
    let i = ISO_286_RANGES.iter().position(|hi| nominal.abs() <= *hi)?;
    Some(row[i] / 1000.0)
}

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

    // Reference: ISO 2768-1:1989 Table 1, e.g. class m: ±0.1 up to 6, ±0.2 to 30,
    // ±0.3 to 120, ±0.5 to 400.
    #[test]
    fn iso_2768_linear() {
        let m = GeneralTolerance::Medium;
        assert_eq!(m.linear(5.0), Some(0.1));
        assert_eq!(m.linear(20.0), Some(0.2));
        assert_eq!(m.linear(60.0), Some(0.3));
        assert_eq!(m.linear(150.0), Some(0.5));
        assert_eq!(GeneralTolerance::Fine.linear(3000.0), None);
        assert_eq!(GeneralTolerance::VeryCoarse.linear(2.0), None);
        assert_eq!(GeneralTolerance::Coarse.linear(30.0), Some(0.5));
        assert_eq!(GeneralTolerance::Medium.chamfer(1.0), Some(0.2));
    }

    // Reference: ISO 286-1:2010 — the tabulated grades derive from the standard
    // tolerance factor i = 0.45·∛D + 0.001·D (µm, D the geometric mean of the size
    // range) times 7, 10, 16, 25, 40, 64, 100 for IT5–IT11, then rounded. Check each
    // table value above 3 mm against that formula (within the rounding, < 10 %). The
    // range up to 3 mm deviates further from the formula (up to 15 %), so it is only
    // checked against the tabulated values directly.
    #[test]
    fn iso_286_table_matches_its_formula() {
        let factors = [7.0, 10.0, 16.0, 25.0, 40.0, 64.0, 100.0];
        let mut lo = 3.0_f64;
        for (i, hi) in ISO_286_RANGES.iter().enumerate().skip(1) {
            let d = (lo * hi).sqrt();
            let unit = 0.45 * d.cbrt() + 0.001 * d;
            for (g, f) in factors.iter().enumerate() {
                let table = ISO_286_IT[g][i];
                let formula = unit * f;
                assert!(
                    (table - formula).abs() / formula < 0.10,
                    "IT{} up to {hi} mm: table {table} vs formula {formula:.2}",
                    g + 5
                );
            }
            lo = *hi;
        }
        assert_eq!(it_tolerance(7, 40.0), Some(0.025));
        assert_eq!(it_tolerance(7, 2.0), Some(0.010));
        assert_eq!(it_tolerance(11, 3.0), Some(0.060));
        assert_eq!(it_tolerance(6, 20.0), Some(0.013));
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
