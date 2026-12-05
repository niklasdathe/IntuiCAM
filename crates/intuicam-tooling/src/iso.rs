//! ISO 1832 insert and ISO 5608 external toolholder designations.
//!
//! Insert symbols follow DIN ISO 1832:2017-06: shape and corner angle (Table 1), normal
//! clearance (Table 2), size (5.5 and Annex A, Table A.1), thickness (5.6 and Annex B,
//! Table B.1) and corner radius (5.7, Table 9 a) 1)), checked against the standard's text.
//!
//! `CNMG 120408-PM` and `PCLNR 2525M12` decode into the numbers planning needs: the
//! insert's included angle, inscribed circle, edge length and nose radius, and the
//! holder's approach angle and hand.

use serde::{Deserialize, Serialize};

/// Errors while decoding a designation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IsoError {
    /// The code is too short or a position holds an unknown letter.
    #[error("invalid ISO designation {code:?}: {reason}")]
    Invalid {
        /// The code as given.
        code: String,
        /// What is wrong.
        reason: String,
    },
}

fn invalid(code: &str, reason: impl Into<String>) -> IsoError {
    IsoError::Invalid {
        code: code.to_string(),
        reason: reason.into(),
    }
}

/// Insert shape (ISO 1832 position 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InsertShape {
    /// `C`: 80° rhombic.
    C,
    /// `D`: 55° rhombic.
    D,
    /// `E`: 75° rhombic.
    E,
    /// `M`: 86° rhombic.
    M,
    /// `V`: 35° rhombic.
    V,
    /// `S`: square.
    S,
    /// `T`: triangular.
    T,
    /// `W`: 80° trigon.
    W,
    /// `R`: round.
    R,
    /// `K`: 55° parallelogram.
    K,
    /// `H`: hexagonal.
    H,
    /// `O`: octagonal.
    O,
    /// `P`: pentagonal.
    P,
    /// `L`: rectangular.
    L,
    /// `A`: 85° parallelogram.
    A,
    /// `B`: 82° parallelogram.
    B,
}

impl InsertShape {
    fn from_char(c: char) -> Option<Self> {
        Some(match c {
            'C' => Self::C,
            'D' => Self::D,
            'E' => Self::E,
            'M' => Self::M,
            'V' => Self::V,
            'S' => Self::S,
            'T' => Self::T,
            'W' => Self::W,
            'R' => Self::R,
            'K' => Self::K,
            'H' => Self::H,
            'O' => Self::O,
            'P' => Self::P,
            'L' => Self::L,
            'A' => Self::A,
            'B' => Self::B,
            _ => return None,
        })
    }

    /// Corner angle εr in degrees, the smaller one where corners differ (ISO 1832 Table 1;
    /// 360 for round inserts).
    #[must_use]
    pub fn included_angle_deg(self) -> f64 {
        match self {
            Self::A => 85.0,
            Self::B => 82.0,
            Self::C | Self::W => 80.0,
            Self::D | Self::K => 55.0,
            Self::E => 75.0,
            Self::M => 86.0,
            Self::V => 35.0,
            Self::S | Self::L => 90.0,
            Self::T => 60.0,
            Self::R => 360.0,
            Self::H => 120.0,
            Self::O => 135.0,
            Self::P => 108.0,
        }
    }

    /// Cutting edge length per millimetre of inscribed circle (ISO 1832, note to Table
    /// A.1): `tan(180°/n)` for an n-sided equal-angled insert, `(cot(εr1/2) + cot(εr2/2))/2`
    /// for the rhombic shapes and the trigon W, with εr1 and εr2 its acute and obtuse
    /// corner angles; 1 for round inserts. Parallelograms and rectangles are sized by
    /// their longer edge and taken here as their rhombus.
    fn edge_per_ic(self) -> f64 {
        let cot_half = |e: f64| 1.0 / (e / 2.0).to_radians().tan();
        let regular = |n: f64| (180.0 / n).to_radians().tan();
        match self {
            Self::H => regular(6.0),
            Self::O => regular(8.0),
            Self::P => regular(5.0),
            Self::S | Self::L => regular(4.0),
            Self::T => regular(3.0),
            Self::W => (cot_half(80.0) + cot_half(160.0)) / 2.0,
            Self::R => 1.0,
            _ => {
                let e = self.included_angle_deg();
                (cot_half(e) + cot_half(180.0 - e)) / 2.0
            }
        }
    }

    /// Column of the shape in ISO 1832 Table A.1.
    fn size_column(self) -> Option<usize> {
        Some(match self {
            Self::H => 0,
            Self::O => 1,
            Self::P => 2,
            Self::S => 3,
            Self::T => 4,
            Self::C => 5,
            Self::D => 6,
            Self::E => 7,
            Self::M => 8,
            Self::V => 9,
            Self::W => 10,
            Self::R => 11,
            Self::L | Self::A | Self::B | Self::K => return None,
        })
    }
}

/// ISO 1832:2017 Annex A, Table A.1: the size symbol (reference 5) of equal-sided and round
/// inserts for each standard inscribed circle `d` (mm), in the columns H, O, P, S, T, C, D,
/// E, M, V, W, R; `""` where the table has none.
pub const SIZE_SYMBOLS: [(f64, [&str; 12]); 11] = [
    (
        3.97,
        ["", "", "", "03", "06", "", "04", "", "", "06", "02", ""],
    ),
    (
        4.76,
        [
            "", "", "", "04", "08", "04", "05", "04", "04", "08", "L3", "",
        ],
    ),
    (
        5.56,
        [
            "", "", "", "05", "09", "05", "06", "05", "05", "09", "03", "",
        ],
    ),
    (
        6.35,
        [
            "03", "02", "04", "06", "11", "06", "07", "06", "06", "11", "04", "06",
        ],
    ),
    (
        7.94,
        [
            "04", "03", "05", "07", "13", "08", "09", "08", "07", "13", "05", "07",
        ],
    ),
    (
        9.525,
        [
            "05", "04", "07", "09", "16", "09", "11", "09", "09", "16", "06", "09",
        ],
    ),
    (
        12.7,
        [
            "07", "05", "09", "12", "22", "12", "15", "13", "12", "22", "08", "12",
        ],
    ),
    (
        15.875,
        [
            "09", "06", "11", "15", "27", "16", "19", "16", "15", "27", "10", "15",
        ],
    ),
    (
        19.05,
        [
            "11", "07", "13", "19", "33", "19", "23", "19", "19", "33", "13", "19",
        ],
    ),
    (
        25.4,
        [
            "14", "10", "18", "25", "44", "25", "31", "26", "25", "44", "17", "25",
        ],
    ),
    (
        31.75,
        [
            "18", "13", "23", "31", "54", "32", "38", "32", "31", "54", "21", "31",
        ],
    ),
];

/// ISO 1832:2017 Annex B, Table B.1: metric thickness symbols and thicknesses (mm).
pub const THICKNESS_SYMBOLS: [(&str, f64); 11] = [
    ("01", 1.59),
    ("T1", 1.98),
    ("02", 2.38),
    ("03", 3.18),
    ("T3", 3.97),
    ("04", 4.76),
    ("05", 5.56),
    ("06", 6.35),
    ("07", 7.94),
    ("09", 9.52),
    ("12", 12.7),
];

/// A decoded ISO 1832 indexable insert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InsertSpec {
    /// The designation as given (normalised to upper case).
    pub code: String,
    /// Shape.
    pub shape: InsertShape,
    /// Normal clearance angle in degrees (position 2).
    pub clearance_deg: f64,
    /// Inscribed circle diameter (mm).
    pub ic: f64,
    /// Cutting edge length (mm).
    pub edge_length: f64,
    /// Thickness (mm).
    pub thickness: f64,
    /// Corner (nose) radius (mm).
    pub nose_radius: f64,
    /// Chip breaker / manufacturer suffix after the dash.
    pub chipbreaker: Option<String>,
}

impl InsertSpec {
    /// Decodes a metric ISO 1832 designation such as `CNMG 120408-PM` or `VBMT160404`.
    ///
    /// # Errors
    ///
    /// [`IsoError::Invalid`] for an unknown shape or clearance letter or missing digits.
    pub fn parse(code: &str) -> Result<Self, IsoError> {
        let norm: String = code.trim().to_ascii_uppercase();
        let (main, suffix) = match norm.split_once('-') {
            Some((m, s)) => (
                m.to_string(),
                Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            ),
            None => (norm.clone(), None),
        };
        let c: Vec<char> = main.chars().filter(|c| !c.is_whitespace()).collect();
        if c.len() < 10 {
            return Err(invalid(code, "expected at least 4 letters and 6 digits"));
        }
        let shape =
            InsertShape::from_char(c[0]).ok_or_else(|| invalid(code, "unknown shape letter"))?;
        let clearance_deg = match c[1] {
            'A' => 3.0,
            'B' => 5.0,
            'C' => 7.0,
            'D' => 15.0,
            'E' => 20.0,
            'F' => 25.0,
            'G' => 30.0,
            'N' => 0.0,
            'P' => 11.0,
            'O' => 0.0,
            _ => return Err(invalid(code, "unknown clearance letter")),
        };
        let digits = |a: usize| -> Result<String, IsoError> {
            let s: String = c[a..a + 2].iter().collect();
            Ok(s)
        };
        let size = digits(4)?;
        let thick = digits(6)?;
        let radius = digits(8)?;
        let edge_per_ic = shape.edge_per_ic();
        // Table A.1 first; otherwise the symbol is the edge length with its decimals
        // dropped (5.5), and for metric round inserts (corner symbol M0) the diameter
        // (Table A.2)
        let tabled = shape.size_column().and_then(|col| {
            SIZE_SYMBOLS
                .iter()
                .find(|(_, row)| row[col] == size)
                .map(|(d, _)| *d)
        });
        let ic = match tabled {
            Some(d) if !(shape == InsertShape::R && radius == "M0") => d,
            _ => {
                let size_n: f64 = size
                    .parse()
                    .map_err(|_| invalid(code, "size is not a number"))?;
                size_n / edge_per_ic
            }
        };
        let thickness = match THICKNESS_SYMBOLS.iter().find(|(s, _)| *s == thick) {
            Some((_, t)) => *t,
            None => thick
                .parse::<f64>()
                .map_err(|_| invalid(code, "unknown thickness"))?,
        };
        let nose_radius = match radius.as_str() {
            "MO" | "M0" | "00" => 0.0,
            other => {
                other
                    .parse::<f64>()
                    .map_err(|_| invalid(code, "unknown corner radius"))?
                    / 10.0
            }
        };
        Ok(Self {
            code: norm,
            shape,
            clearance_deg,
            ic,
            edge_length: ic * edge_per_ic,
            thickness,
            nose_radius,
            chipbreaker: suffix,
        })
    }
}

/// Hand of a toolholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hand {
    /// Right hand: cuts towards the chuck on a conventional lathe.
    Right,
    /// Left hand.
    Left,
    /// Neutral.
    Neutral,
}

/// A decoded ISO 5608 external toolholder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HolderSpec {
    /// The designation as given (normalised).
    pub code: String,
    /// Insert shape the holder takes.
    pub insert_shape: InsertShape,
    /// Tool cutting edge angle κr (ISO 3002-1; `KAPR` in ISO 13399), degrees, set by
    /// the holder style letter (ISO 5608).
    pub entering_angle_deg: f64,
    /// Hand.
    pub hand: Hand,
    /// Shank height x width (mm), when given.
    pub shank: Option<(f64, f64)>,
}

impl HolderSpec {
    /// Decodes an ISO 5608 designation such as `PCLNR 2525M12` or `SVJBR2020K16`.
    ///
    /// # Errors
    ///
    /// [`IsoError::Invalid`] for unknown letters.
    pub fn parse(code: &str) -> Result<Self, IsoError> {
        let norm = code.trim().to_ascii_uppercase();
        let c: Vec<char> = norm.chars().filter(|c| !c.is_whitespace()).collect();
        if c.len() < 5 {
            return Err(invalid(code, "expected at least 5 letters"));
        }
        let insert_shape =
            InsertShape::from_char(c[1]).ok_or_else(|| invalid(code, "unknown insert shape"))?;
        let entering_angle_deg = match c[2] {
            'A' | 'C' | 'F' | 'G' => 90.0,
            'B' | 'K' | 'R' => 75.0,
            'D' | 'S' => 45.0,
            'E' | 'T' | 'W' => 60.0,
            'H' | 'Q' => 107.5,
            'J' | 'U' => 93.0,
            'L' => 95.0,
            'M' => 50.0,
            'N' => 63.0,
            'P' => 117.5,
            'V' => 72.5,
            'Y' => 85.0,
            _ => return Err(invalid(code, "unknown holder style")),
        };
        let hand = match c[4] {
            'R' => Hand::Right,
            'L' => Hand::Left,
            'N' => Hand::Neutral,
            _ => return Err(invalid(code, "unknown hand")),
        };
        let digits: String = c[5..].iter().take(4).collect();
        let shank = (digits.len() == 4 && digits.chars().all(|d| d.is_ascii_digit())).then(|| {
            let h: f64 = digits[..2].parse().unwrap_or(0.0);
            let w: f64 = digits[2..].parse().unwrap_or(0.0);
            (h, w)
        });
        Ok(Self {
            code: norm,
            insert_shape,
            entering_angle_deg,
            hand,
            shank,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: ISO 1832:2017 — C = 80° rhombic, N = 0° clearance, M tolerance,
    // G = double-sided with hole, size 12 → IC 12.7 (cutting edge 12.9 in catalogues),
    // thickness 04 = 4.76, nose 08 = 0.8 mm.
    #[test]
    fn cnmg() {
        let i = InsertSpec::parse("CNMG 120408-PM").unwrap();
        assert_eq!(i.shape, InsertShape::C);
        assert!((i.ic - 12.7).abs() < 1e-9);
        assert!((i.edge_length - 12.9).abs() < 0.05);
        assert!((i.thickness - 4.76).abs() < 1e-9);
        assert!((i.nose_radius - 0.8).abs() < 1e-9);
        assert_eq!(i.chipbreaker.as_deref(), Some("PM"));
    }

    // Reference: ISO 1832:2017 — B = 5° clearance; V16, T16 and D11 all have
    // IC 9.525 (3/8"); thickness code T3 = 3.97 mm.
    #[test]
    fn vbmt_tnmg_dcmt() {
        let v = InsertSpec::parse("VBMT160404").unwrap();
        assert!((v.ic - 9.525).abs() < 1e-9, "{}", v.ic);
        assert!((v.clearance_deg - 5.0).abs() < 1e-9);
        let t = InsertSpec::parse("TNMG 160404").unwrap();
        assert!((t.ic - 9.525).abs() < 1e-9);
        let d = InsertSpec::parse("DCMT 11T304").unwrap();
        assert!((d.ic - 9.525).abs() < 1e-9, "{}", d.ic);
        assert!((d.thickness - 3.97).abs() < 1e-9);
    }

    // Reference: ISO 5608:2012 — clamping P (lever), insert C, style L = 95° entering
    // angle, N = 0° clearance insert, R = right hand, shank 25×25, length M = 150,
    // edge size 12; style J = 93°.
    #[test]
    fn holder() {
        let h = HolderSpec::parse("PCLNR 2525M12").unwrap();
        assert_eq!(h.insert_shape, InsertShape::C);
        assert!((h.entering_angle_deg - 95.0).abs() < 1e-9);
        assert_eq!(h.hand, Hand::Right);
        assert_eq!(h.shank, Some((25.0, 25.0)));
        assert!(
            HolderSpec::parse("SVJBR 2020K16")
                .unwrap()
                .entering_angle_deg
                > 92.0
        );
    }

    // Reference: DIN ISO 1832:2017-06, Annex A: Table A.1 (transcribed in SIZE_SYMBOLS)
    // against the edge-length formulas of its note and the rule of 5.5 (the edge length
    // with its decimals dropped). The table rounds where the inch-based d falls a hair
    // short (T at 6.35 mm: 10.998 → 11) and names W at 4.76 mm "L3"; for V at 31.75 mm
    // it gives 54, where the formula gives 55.35: the table is followed.
    #[test]
    fn size_symbols_follow_the_edge_length() {
        let shapes = [
            InsertShape::H,
            InsertShape::O,
            InsertShape::P,
            InsertShape::S,
            InsertShape::T,
            InsertShape::C,
            InsertShape::D,
            InsertShape::E,
            InsertShape::M,
            InsertShape::V,
            InsertShape::W,
            InsertShape::R,
        ];
        let mut checked = 0;
        for (d, row) in SIZE_SYMBOLS {
            for (shape, sym) in shapes.iter().zip(row) {
                assert_eq!(shape.size_column().map(|c| row[c]), Some(sym));
                if sym.is_empty() || sym == "L3" || (d == 31.75 && *shape == InsertShape::V) {
                    continue;
                }
                let l = d * shape.edge_per_ic();
                let n: f64 = sym.parse().unwrap();
                assert!(
                    n == l.floor() || n == l.round(),
                    "{shape:?} d {d}: {sym} vs l = {l:.3}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, 115);
        // and the decoder reads it: W at 4.76 mm, a round inch insert, a metric one
        let w = InsertSpec::parse("WNMG L30404").unwrap();
        assert!((w.ic - 4.76).abs() < 1e-9);
        let r = InsertSpec::parse("RCMT 0602M0").unwrap();
        assert!((r.ic - 6.0).abs() < 1e-9, "Table A.2: metric 06 is 6 mm");
        let r = InsertSpec::parse("RCMX 120400").unwrap();
        assert!((r.ic - 12.7).abs() < 1e-9, "Table A.1: inch 12 is 12.7 mm");
    }

    // Reference: DIN ISO 1832:2017-06, Table 1 (A 85°, B 82°, K 55°, W 80°), Annex B
    // Table B.1 (12 = 12.7 mm) and Table 9 a) 1) (corner radius in 0.1 mm, 00 sharp).
    #[test]
    fn shapes_thicknesses_and_corners() {
        for (code, e) in [
            ("A", 85.0),
            ("B", 82.0),
            ("K", 55.0),
            ("W", 80.0),
            ("O", 135.0),
        ] {
            let s = InsertShape::from_char(code.chars().next().unwrap()).unwrap();
            assert!((s.included_angle_deg() - e).abs() < 1e-9, "{code}");
        }
        let s = InsertSpec::parse("SNMA 251200").unwrap();
        assert!((s.ic - 25.4).abs() < 1e-9 && (s.thickness - 12.7).abs() < 1e-9);
        assert_eq!(s.nose_radius, 0.0);
        assert!(
            InsertSpec::parse("CNMG 12T208").is_err(),
            "T2 is no ISO thickness"
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(InsertSpec::parse("XX").is_err());
        assert!(HolderSpec::parse("PZZZR").is_err());
    }
}
