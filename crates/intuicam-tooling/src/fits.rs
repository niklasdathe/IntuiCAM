//! ISO 286 limits and fits: the limit deviations of a tolerance class such as `20 h6`
//! or `12 H7`.
//!
//! A class is a fundamental deviation (letters: upper case for holes, lower case for
//! shafts) and a standard tolerance grade (`IT1` … `IT18`, [`it_tolerance`]). The
//! fundamental deviations are those of DIN EN ISO 286-1:2019-09 (= ISO 286-1:2010 +
//! Cor 1:2013), Tables 4 and 5 (shafts), transcribed for nominal sizes up to 500 mm,
//! with the holes derived by its rules (4.3.2.5 and Tables 2 and 3):
//!
//! * shafts `a` … `g`: upper deviation `es` from Table 4, `ei = es − IT`; `h`: `es = 0`;
//! * shafts `k` … `u`: lower deviation `ei` from Table 5, `es = ei + IT` (`k` takes
//!   its Table 5 value from IT4 to IT7 and 0 otherwise);
//! * `js`/`JS`: `±IT/2`;
//! * holes `A` … `G`: `EI = −es` of the same letter; `H`: `EI = 0`;
//! * holes `K`, `M`, `N` up to IT8 and `P` … `U` up to IT7: `ES = −ei + Δ`, with `Δ`
//!   from the right-hand columns of Table 3; above those grades `ES = −ei` (`N`:
//!   `ES = 0` above 3 mm; `K` above IT8 is tabulated only up to 3 mm, `ES = 0`);
//! * special case (Table 2, footnote b): `M6` over 250 up to 315 mm has `ES = −9 µm`.
//!
//! Every class these rules give is compared with the limit deviations printed in
//! DIN EN ISO 286-2:2019-09, Tables 2 to 29 (`tests/iso_286_2.rs`, with the standard's
//! text). Not covered: `cd`, `ef`, `fg`, `j`, `v` … `zc` (and the holes alike), and
//! sizes over 500 mm other than `h`, `H`, `js`, `JS`.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::tolerance::it_tolerance;

/// Upper limits (mm) of the size ranges of Tables 2 to 5 up to 500 mm, with the
/// subdivisions the letters `a` … `c` and `r` … `u` use.
const BANDS: [f64; 25] = [
    3.0, 6.0, 10.0, 14.0, 18.0, 24.0, 30.0, 40.0, 50.0, 65.0, 80.0, 100.0, 120.0, 140.0, 160.0,
    180.0, 200.0, 225.0, 250.0, 280.0, 315.0, 355.0, 400.0, 450.0, 500.0,
];

/// Upper deviations `es` (µm) of shafts `a` … `g`, ISO 286-1 Table 4.
const ES: [(&str, [f64; 25]); 7] = [
    (
        "a",
        [
            -270.0, -270.0, -280.0, -290.0, -290.0, -300.0, -300.0, -310.0, -320.0, -340.0, -360.0,
            -380.0, -410.0, -460.0, -520.0, -580.0, -660.0, -740.0, -820.0, -920.0, -1050.0,
            -1200.0, -1350.0, -1500.0, -1650.0,
        ],
    ),
    (
        "b",
        [
            -140.0, -140.0, -150.0, -150.0, -150.0, -160.0, -160.0, -170.0, -180.0, -190.0, -200.0,
            -220.0, -240.0, -260.0, -280.0, -310.0, -340.0, -380.0, -420.0, -480.0, -540.0, -600.0,
            -680.0, -760.0, -840.0,
        ],
    ),
    (
        "c",
        [
            -60.0, -70.0, -80.0, -95.0, -95.0, -110.0, -110.0, -120.0, -130.0, -140.0, -150.0,
            -170.0, -180.0, -200.0, -210.0, -230.0, -240.0, -260.0, -280.0, -300.0, -330.0, -360.0,
            -400.0, -440.0, -480.0,
        ],
    ),
    (
        "d",
        [
            -20.0, -30.0, -40.0, -50.0, -50.0, -65.0, -65.0, -80.0, -80.0, -100.0, -100.0, -120.0,
            -120.0, -145.0, -145.0, -145.0, -170.0, -170.0, -170.0, -190.0, -190.0, -210.0, -210.0,
            -230.0, -230.0,
        ],
    ),
    (
        "e",
        [
            -14.0, -20.0, -25.0, -32.0, -32.0, -40.0, -40.0, -50.0, -50.0, -60.0, -60.0, -72.0,
            -72.0, -85.0, -85.0, -85.0, -100.0, -100.0, -100.0, -110.0, -110.0, -125.0, -125.0,
            -135.0, -135.0,
        ],
    ),
    (
        "f",
        [
            -6.0, -10.0, -13.0, -16.0, -16.0, -20.0, -20.0, -25.0, -25.0, -30.0, -30.0, -36.0,
            -36.0, -43.0, -43.0, -43.0, -50.0, -50.0, -50.0, -56.0, -56.0, -62.0, -62.0, -68.0,
            -68.0,
        ],
    ),
    (
        "g",
        [
            -2.0, -4.0, -5.0, -6.0, -6.0, -7.0, -7.0, -9.0, -9.0, -10.0, -10.0, -12.0, -12.0,
            -14.0, -14.0, -14.0, -15.0, -15.0, -15.0, -17.0, -17.0, -18.0, -18.0, -20.0, -20.0,
        ],
    ),
];

const NA: f64 = f64::NAN;

/// Lower deviations `ei` (µm) of shafts `k` (column IT4 to IT7) … `u`, ISO 286-1
/// Table 5; `t` starts above 24 mm.
const EI: [(&str, [f64; 25]); 8] = [
    (
        "k",
        [
            0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0, 3.0, 4.0,
            4.0, 4.0, 4.0, 4.0, 4.0, 4.0, 5.0, 5.0,
        ],
    ),
    (
        "m",
        [
            2.0, 4.0, 6.0, 7.0, 7.0, 8.0, 8.0, 9.0, 9.0, 11.0, 11.0, 13.0, 13.0, 15.0, 15.0, 15.0,
            17.0, 17.0, 17.0, 20.0, 20.0, 21.0, 21.0, 23.0, 23.0,
        ],
    ),
    (
        "n",
        [
            4.0, 8.0, 10.0, 12.0, 12.0, 15.0, 15.0, 17.0, 17.0, 20.0, 20.0, 23.0, 23.0, 27.0, 27.0,
            27.0, 31.0, 31.0, 31.0, 34.0, 34.0, 37.0, 37.0, 40.0, 40.0,
        ],
    ),
    (
        "p",
        [
            6.0, 12.0, 15.0, 18.0, 18.0, 22.0, 22.0, 26.0, 26.0, 32.0, 32.0, 37.0, 37.0, 43.0,
            43.0, 43.0, 50.0, 50.0, 50.0, 56.0, 56.0, 62.0, 62.0, 68.0, 68.0,
        ],
    ),
    (
        "r",
        [
            10.0, 15.0, 19.0, 23.0, 23.0, 28.0, 28.0, 34.0, 34.0, 41.0, 43.0, 51.0, 54.0, 63.0,
            65.0, 68.0, 77.0, 80.0, 84.0, 94.0, 98.0, 108.0, 114.0, 126.0, 132.0,
        ],
    ),
    (
        "s",
        [
            14.0, 19.0, 23.0, 28.0, 28.0, 35.0, 35.0, 43.0, 43.0, 53.0, 59.0, 71.0, 79.0, 92.0,
            100.0, 108.0, 122.0, 130.0, 140.0, 158.0, 170.0, 190.0, 208.0, 232.0, 252.0,
        ],
    ),
    (
        "t",
        [
            NA, NA, NA, NA, NA, NA, 41.0, 48.0, 54.0, 66.0, 75.0, 91.0, 104.0, 122.0, 134.0, 146.0,
            166.0, 180.0, 196.0, 218.0, 240.0, 268.0, 294.0, 330.0, 360.0,
        ],
    ),
    (
        "u",
        [
            18.0, 23.0, 28.0, 33.0, 33.0, 41.0, 48.0, 60.0, 70.0, 87.0, 102.0, 124.0, 144.0, 170.0,
            190.0, 210.0, 236.0, 258.0, 284.0, 315.0, 350.0, 390.0, 435.0, 490.0, 540.0,
        ],
    ),
];

/// Upper limits (mm) of the main size ranges, for Δ.
const MAIN: [f64; 13] = [
    3.0, 6.0, 10.0, 18.0, 30.0, 50.0, 80.0, 120.0, 180.0, 250.0, 315.0, 400.0, 500.0,
];

/// Δ (µm) for IT3 … IT8 per main size range, ISO 286-1 Table 3 (right-hand columns).
const DELTA: [[f64; 6]; 13] = [
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 1.5, 1.0, 3.0, 4.0, 6.0],
    [1.0, 1.5, 2.0, 3.0, 6.0, 7.0],
    [1.0, 2.0, 3.0, 3.0, 7.0, 9.0],
    [1.5, 2.0, 3.0, 4.0, 8.0, 12.0],
    [1.5, 3.0, 4.0, 5.0, 9.0, 14.0],
    [2.0, 3.0, 5.0, 6.0, 11.0, 16.0],
    [2.0, 4.0, 5.0, 7.0, 13.0, 19.0],
    [3.0, 4.0, 6.0, 7.0, 15.0, 23.0],
    [3.0, 4.0, 6.0, 9.0, 17.0, 26.0],
    [4.0, 4.0, 7.0, 9.0, 20.0, 29.0],
    [4.0, 5.0, 7.0, 11.0, 21.0, 32.0],
    [5.0, 5.0, 7.0, 13.0, 23.0, 34.0],
];

fn index(upper: &[f64], nominal: f64) -> Option<usize> {
    upper.iter().position(|hi| nominal <= *hi)
}

fn table(t: &[(&str, [f64; 25])], letter: &str, nominal: f64) -> Option<f64> {
    let row = t.iter().find(|(l, _)| *l == letter)?;
    let v = row.1[index(&BANDS, nominal)?];
    v.is_finite().then_some(v)
}

fn delta(grade: u8, nominal: f64) -> Option<f64> {
    let i = index(&MAIN, nominal)?;
    Some(if (3..=8).contains(&grade) {
        DELTA[i][usize::from(grade - 3)]
    } else {
        0.0
    })
}

/// Limit deviations (mm) of class `letter` + `grade` at `nominal` mm, as
/// `(lower, upper)`: e.g. `("H", 7, 20.0)` → `(0, 0.021)`, `("K", 7, 20.0)` →
/// `(−0.015, +0.006)`. `None` for letters, grades or sizes the module does not cover.
///
/// Reference: DIN EN ISO 286-1:2019-09, 4.3.2 and Tables 1 to 5.
#[must_use]
pub fn limit_deviations(letter: &str, grade: u8, nominal: f64) -> Option<(f64, f64)> {
    let it = it_tolerance(grade, nominal)? * 1000.0;
    let um = |lo: f64, hi: f64| Some((lo / 1000.0, hi / 1000.0));
    match letter {
        "h" => return um(-it, 0.0),
        "H" => return um(0.0, it),
        "js" | "JS" => return um(-it / 2.0, it / 2.0),
        _ => {}
    }
    if nominal > 500.0 {
        return None;
    }
    let lower = letter.to_ascii_lowercase();
    let hole = letter != lower;
    match lower.as_str() {
        "a" | "b" if nominal <= 1.0 => None, // Table 4, footnote a
        "a" | "b" | "c" | "d" | "e" | "f" | "g" => {
            let es = table(&ES, &lower, nominal)?;
            if hole {
                um(-es, -es + it)
            } else {
                um(es - it, es)
            }
        }
        "k" | "m" | "n" | "p" | "r" | "s" | "t" | "u" => {
            let ei = table(&EI, &lower, nominal)?;
            if !hole {
                let ei = if lower == "k" && !(4..=7).contains(&grade) {
                    0.0
                } else {
                    ei
                };
                return um(ei, ei + it);
            }
            let up_to = if matches!(letter, "K" | "M" | "N") {
                8
            } else {
                7
            };
            let es = match letter {
                "M" if grade == 6 && nominal > 250.0 && nominal <= 315.0 => -9.0,
                "K" if grade > 8 && nominal > 3.0 => return None,
                "K" if grade > 8 => 0.0,
                "N" if grade > 8 && nominal <= 1.0 => return None, // N9–N11, ISO 286-2
                "N" if grade > 8 && nominal > 3.0 => 0.0,
                _ if grade <= up_to => -ei + delta(grade, nominal)?,
                _ => -ei,
            };
            um(es - it, es)
        }
        _ => None,
    }
}

/// The hole classes for general use, DIN EN ISO 286-1:2019-09, 4.4 and Figure 10 (row
/// by row; `X7` left out, as `x`/`X` is not covered here). The first choice, framed
/// in the figure, is [`FIRST_CHOICE_HOLES`].
pub const GENERAL_HOLES: [&str; 44] = [
    "G6", "H6", "JS6", "K6", "M6", "N6", "P6", "R6", "S6", "T6", //
    "F7", "G7", "H7", "JS7", "K7", "M7", "N7", "P7", "R7", "S7", "T7", "U7", //
    "E8", "F8", "H8", "JS8", "K8", "M8", "N8", "P8", "R8", //
    "D9", "E9", "F9", "H9", //
    "C10", "D10", "E10", "H10", //
    "A11", "B11", "C11", "D11", "H11",
];

/// The framed hole classes of Figure 10, ISO 286-1 4.4: the first choice.
pub const FIRST_CHOICE_HOLES: [&str; 17] = [
    "G7", "H7", "JS7", "K7", "N7", "P7", "R7", "S7", "F8", "H8", "E9", "H9", "D10", "A11", "B11",
    "C11", "H11",
];

/// The shaft classes for general use, DIN EN ISO 286-1:2019-09, 4.4 and Figure 11
/// (row by row; `x6` left out). The first choice is [`FIRST_CHOICE_SHAFTS`].
pub const GENERAL_SHAFTS: [&str; 49] = [
    "g5", "h5", "js5", "k5", "m5", "n5", "p5", "r5", "s5", "t5", //
    "f6", "g6", "h6", "js6", "k6", "m6", "n6", "p6", "r6", "s6", "t6", "u6", //
    "e7", "f7", "h7", "js7", "k7", "m7", "n7", "p7", "r7", "s7", "t7", "u7", //
    "d8", "e8", "f8", "h8", //
    "b9", "c9", "d9", "e9", "h9", //
    "d10", "h10", //
    "a11", "b11", "c11", "h11",
];

/// The framed shaft classes of Figure 11, ISO 286-1 4.4: the first choice.
pub const FIRST_CHOICE_SHAFTS: [&str; 17] = [
    "g6", "h6", "js6", "k6", "n6", "p6", "r6", "s6", "f7", "h7", "e8", "d9", "h9", "a11", "b11",
    "c11", "h11",
];

/// An ISO 286 tolerance class: fundamental deviation and grade, e.g. `h6` or `H7`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToleranceClass {
    /// Fundamental deviation: upper case for holes (`H`), lower case for shafts (`h`).
    pub letter: String,
    /// Standard tolerance grade (`IT<grade>`, 1–18).
    pub grade: u8,
}

impl ToleranceClass {
    /// Reads a class such as `h6`, `H7`, `js9` or `K7`; `None` if it is not one this
    /// module can give limit deviations for (at 10 mm, or at 30 mm for `t` and `T`,
    /// which start above 24 mm).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        let split = t.find(|c: char| c.is_ascii_digit())?;
        let (letter, grade) = t.split_at(split);
        let class = Self {
            letter: letter.to_string(),
            grade: grade.parse().ok()?,
        };
        let same_case =
            letter.chars().all(char::is_uppercase) || letter.chars().all(char::is_lowercase);
        let known = [10.0, 30.0]
            .iter()
            .any(|&d| class.limit_deviations(d).is_some());
        (same_case && known).then_some(class)
    }

    /// A hole class (upper-case letter).
    #[must_use]
    pub fn is_hole(&self) -> bool {
        self.letter.chars().all(char::is_uppercase)
    }

    /// `(lower, upper)` limit deviations (mm) at `nominal` mm.
    #[must_use]
    pub fn limit_deviations(&self, nominal: f64) -> Option<(f64, f64)> {
        limit_deviations(&self.letter, self.grade, nominal)
    }
}

impl fmt::Display for ToleranceClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.letter, self.grade)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn um(letter: &str, grade: u8, nominal: f64) -> (f64, f64) {
        let (lo, hi) = limit_deviations(letter, grade, nominal).unwrap();
        (
            (lo * 1000.0 * 10.0).round() / 10.0,
            (hi * 1000.0 * 10.0).round() / 10.0,
        )
    }

    // Reference: DIN EN ISO 286-1:2019-09, 4.4, Figures 10 and 11: the first choice
    // is part of the general-use set, and every class there is one we give
    #[test]
    fn classes_for_general_use_are_covered() {
        for (all, first, hole) in [
            (&GENERAL_HOLES[..], &FIRST_CHOICE_HOLES[..], true),
            (&GENERAL_SHAFTS[..], &FIRST_CHOICE_SHAFTS[..], false),
        ] {
            assert!(first.iter().all(|c| all.contains(c)));
            for c in all {
                let class = ToleranceClass::parse(c).unwrap_or_else(|| panic!("{c}"));
                assert_eq!(class.is_hole(), hole);
                assert_eq!(&class.to_string(), c);
                // t and T start above 24 mm (ISO 286-1 Table 5)
                assert!(class.limit_deviations(30.0).is_some(), "{c}");
            }
        }
    }

    // Reference: the worked examples of DIN EN ISO 286-1:2019-09
    #[test]
    fn examples_of_iso_286_1() {
        // 4.3.2.4 Beispiele 1–3: 90 F7 = +0.036/+0.071, 90 f7 = −0.071/−0.036,
        // 28 P9 = −0.074/−0.022
        assert_eq!(um("F", 7, 90.0), (36.0, 71.0));
        assert_eq!(um("f", 7, 90.0), (-71.0, -36.0));
        assert_eq!(um("P", 9, 28.0), (-74.0, -22.0));
        // 4.3.2.5 Beispiel 1: 20 K7 = 20 +0.006/−0.015
        assert_eq!(um("K", 7, 20.0), (-15.0, 6.0));
        // 4.3.2.5 Beispiel 2: 40 U6 = 40 −0.055/−0.071
        assert_eq!(um("U", 6, 40.0), (-71.0, -55.0));
        // 4.3.3: 60 M6 = 60 −0.005/−0.024
        assert_eq!(um("M", 6, 60.0), (-24.0, -5.0));
    }

    // Reference: DIN EN ISO 286-2:2019-09, values read from its tables
    #[test]
    fn values_of_iso_286_2() {
        assert_eq!(um("h", 6, 20.0), (-13.0, 0.0)); // Table 22
        assert_eq!(um("H", 7, 20.0), (0.0, 21.0)); // Table 6
        assert_eq!(um("M", 5, 5.0), (-8.0, -3.0)); // Table 9
        assert_eq!(um("K", 4, 5.0), (-3.5, 0.5)); // Table 8
        assert_eq!(um("N", 9, 40.0), (-62.0, 0.0)); // Table 9
        assert_eq!(um("M", 6, 300.0), (-41.0, -9.0)); // Table 9, footnote b of 286-1 Table 2
        assert_eq!(um("JS", 9, 2.0), (-12.5, 12.5)); // Table 7
    }

    #[test]
    fn classes_parse_and_print() {
        let c = ToleranceClass::parse("h6").unwrap();
        assert!(!c.is_hole() && c.to_string() == "h6");
        assert!(ToleranceClass::parse("H7").unwrap().is_hole());
        assert!(ToleranceClass::parse("js9").is_some());
        for bad in ["", "h", "x6", "Js7", "H19", "zc7"] {
            assert!(ToleranceClass::parse(bad).is_none(), "{bad}");
        }
    }
}
