//! ISO 1832 insert and ISO 5608 external toolholder designations.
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
            _ => return None,
        })
    }

    /// Included corner angle in degrees (360 for round inserts).
    #[must_use]
    pub fn included_angle_deg(self) -> f64 {
        match self {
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

    /// Cutting edge length per millimetre of inscribed circle.
    fn edge_per_ic(self) -> f64 {
        match self {
            Self::C | Self::D | Self::E | Self::M | Self::V | Self::K => {
                1.0 / self.included_angle_deg().to_radians().sin()
            }
            Self::S | Self::L => 1.0,
            Self::T => 3f64.sqrt(),
            Self::W => 0.685,
            Self::R => 1.0,
            Self::H => 1.0 / 3f64.sqrt(),
            Self::O => 0.414,
            Self::P => 0.727,
        }
    }
}

/// Standard inscribed circle diameters (mm).
const IC_SIZES: [f64; 9] = [3.97, 4.76, 5.56, 6.35, 7.94, 9.525, 12.7, 15.875, 19.05];
const IC_LARGE: [f64; 4] = [20.0, 25.0, 25.4, 31.75];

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
        let size_n: f64 = size
            .parse()
            .map_err(|_| invalid(code, "size is not a number"))?;
        let edge_per_ic = shape.edge_per_ic();
        let ic = if shape == InsertShape::R {
            size_n
        } else {
            IC_SIZES
                .iter()
                .chain(IC_LARGE.iter())
                .copied()
                .find(|ic| {
                    (ic * edge_per_ic).floor() == size_n || (ic * edge_per_ic).round() == size_n
                })
                .unwrap_or(size_n / edge_per_ic)
        };
        let thickness = match thick.as_str() {
            "01" => 1.59,
            "T1" => 1.98,
            "02" => 2.38,
            "T2" => 2.78,
            "03" => 3.18,
            "T3" => 3.97,
            "04" => 4.76,
            "05" => 5.56,
            "06" => 6.35,
            "07" => 7.94,
            "09" => 9.52,
            other => other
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

    #[test]
    fn rejects_garbage() {
        assert!(InsertSpec::parse("XX").is_err());
        assert!(HolderSpec::parse("PZZZR").is_err());
    }
}
