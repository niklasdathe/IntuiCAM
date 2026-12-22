//! ISO general purpose metric screw threads.
//!
//! - **ISO 68-1** basic profile: the fundamental triangle of height `H = (√3/2)·P` with a
//!   60° included angle, truncated by `H/8` at the major diameter and `H/4` at the minor
//!   diameter, so `d2 = d − ¾H` and `d1 = d − (5/4)H` (closed form; the tabulated values of
//!   ISO 724 follow from it).
//! - **DIN 13-1** root of the external thread: `h3 = (17/24)·H`, minor diameter
//!   `d3 = d − 2·h3`, with the root radius `H/6` that clears the nut's crest.
//! - **ISO 261** coarse and fine pitches up to 100 mm, checked against Table 2 of
//!   DIN ISO 261:1999-11 (ISO 261:1998). The larger sizes, up to 300 mm, are left out.
//! - **ISO 965-1** designation (`M20×1.5-6g`, `-LH` for left hand) and fundamental
//!   deviations of positions g and G, checked against Table 1 of DIN ISO 965-1:2026-09.
//!   Positions h and H have none.
//!
//! The tolerance grade (the 6 of 6g) is kept and printed, but the thread is cut to the
//! basic profile shifted by the fundamental deviation: the grade's tolerances (`Td2`,
//! `TD2`) are not implemented, so the operator sizes the thread with a gauge and the wear
//! offset, as is common practice.

use serde::{Deserialize, Serialize};

/// Fundamental deviation position of ISO 965-1 (the letter of `6g`, `6H`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Position {
    /// `g` (external) or `G` (internal): a small allowance.
    G,
    /// `h` (external) or `H` (internal): no allowance.
    H,
}

/// A metric thread to cut.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MetricThread {
    /// Nominal (basic major) diameter `d = D` (mm).
    pub diameter: f64,
    /// Pitch `P` (mm).
    pub pitch: f64,
    /// `true` for a nut thread (inside a bore).
    pub internal: bool,
    /// Tolerance grade of the pitch diameter (ISO 965-1: 3 to 9).
    pub grade: u8,
    /// Fundamental deviation position.
    pub position: Position,
    /// Left-hand thread.
    pub left_hand: bool,
}

/// ISO 261 coarse pitches by nominal diameter (mm), see the module docs.
pub const COARSE: [(f64, f64); 40] = [
    (1.0, 0.25),
    (1.1, 0.25),
    (1.2, 0.25),
    (1.4, 0.3),
    (1.6, 0.35),
    (1.8, 0.35),
    (2.0, 0.4),
    (2.2, 0.45),
    (2.5, 0.45),
    (3.0, 0.5),
    (3.5, 0.6),
    (4.0, 0.7),
    (4.5, 0.75),
    (5.0, 0.8),
    (6.0, 1.0),
    (7.0, 1.0),
    (8.0, 1.25),
    (9.0, 1.25),
    (10.0, 1.5),
    (11.0, 1.5),
    (12.0, 1.75),
    (14.0, 2.0),
    (16.0, 2.0),
    (18.0, 2.5),
    (20.0, 2.5),
    (22.0, 2.5),
    (24.0, 3.0),
    (27.0, 3.0),
    (30.0, 3.5),
    (33.0, 3.5),
    (36.0, 4.0),
    (39.0, 4.0),
    (42.0, 4.5),
    (45.0, 4.5),
    (48.0, 5.0),
    (52.0, 5.0),
    (56.0, 5.5),
    (60.0, 5.5),
    (64.0, 6.0),
    (68.0, 6.0),
];

/// ISO 261 Table 2 fine pitches: per nominal diameter (mm), its fine pitches (mm).
///
/// The standard restricts some entries (§5.1): M14×1.25 is for spark plugs and M35×1.5 for
/// bearing lock nuts only, and pitch 3 is to be avoided on M30 and M33.
pub const FINE: [(f64, &[f64]); 66] = [
    (1.0, &[0.2]),
    (1.1, &[0.2]),
    (1.2, &[0.2]),
    (1.4, &[0.2]),
    (1.6, &[0.2]),
    (1.8, &[0.2]),
    (2.0, &[0.25]),
    (2.2, &[0.25]),
    (2.5, &[0.35]),
    (3.0, &[0.35]),
    (3.5, &[0.35]),
    (4.0, &[0.5]),
    (4.5, &[0.5]),
    (5.0, &[0.5]),
    (5.5, &[0.5]),
    (6.0, &[0.75]),
    (7.0, &[0.75]),
    (8.0, &[0.75, 1.0]),
    (9.0, &[0.75, 1.0]),
    (10.0, &[0.75, 1.0, 1.25]),
    (11.0, &[0.75, 1.0]),
    (12.0, &[1.0, 1.25, 1.5]),
    (14.0, &[1.0, 1.25, 1.5]),
    (15.0, &[1.0, 1.5]),
    (16.0, &[1.0, 1.5]),
    (17.0, &[1.0, 1.5]),
    (18.0, &[1.0, 1.5, 2.0]),
    (20.0, &[1.0, 1.5, 2.0]),
    (22.0, &[1.0, 1.5, 2.0]),
    (24.0, &[1.0, 1.5, 2.0]),
    (25.0, &[1.0, 1.5, 2.0]),
    (26.0, &[1.5]),
    (27.0, &[1.0, 1.5, 2.0]),
    (28.0, &[1.0, 1.5, 2.0]),
    (30.0, &[1.0, 1.5, 2.0, 3.0]),
    (32.0, &[1.5, 2.0]),
    (33.0, &[1.5, 2.0, 3.0]),
    (35.0, &[1.5]),
    (36.0, &[1.5, 2.0, 3.0]),
    (38.0, &[1.5]),
    (39.0, &[1.5, 2.0, 3.0]),
    (40.0, &[1.5, 2.0, 3.0]),
    (42.0, &[1.5, 2.0, 3.0, 4.0]),
    (45.0, &[1.5, 2.0, 3.0, 4.0]),
    (48.0, &[1.5, 2.0, 3.0, 4.0]),
    (50.0, &[1.5, 2.0, 3.0]),
    (52.0, &[1.5, 2.0, 3.0, 4.0]),
    (55.0, &[1.5, 2.0, 3.0, 4.0]),
    (56.0, &[1.5, 2.0, 3.0, 4.0]),
    (58.0, &[1.5, 2.0, 3.0, 4.0]),
    (60.0, &[1.5, 2.0, 3.0, 4.0]),
    (62.0, &[1.5, 2.0, 3.0, 4.0]),
    (64.0, &[1.5, 2.0, 3.0, 4.0]),
    (65.0, &[1.5, 2.0, 3.0, 4.0]),
    (68.0, &[1.5, 2.0, 3.0, 4.0]),
    (70.0, &[1.5, 2.0, 3.0, 4.0, 6.0]),
    (72.0, &[1.5, 2.0, 3.0, 4.0, 6.0]),
    (75.0, &[1.5, 2.0, 3.0, 4.0]),
    (76.0, &[1.5, 2.0, 3.0, 4.0, 6.0]),
    (78.0, &[2.0]),
    (80.0, &[1.5, 2.0, 3.0, 4.0, 6.0]),
    (82.0, &[2.0]),
    (85.0, &[2.0, 3.0, 4.0, 6.0]),
    (90.0, &[2.0, 3.0, 4.0, 6.0]),
    (95.0, &[2.0, 3.0, 4.0, 6.0]),
    (100.0, &[2.0, 3.0, 4.0, 6.0]),
];

/// ISO 965-1 Table 1: fundamental deviation of positions G (`EI`, internal) and g (`−es`,
/// external) by pitch, in µm. See the module docs.
pub const DEVIATION_G_UM: [(f64, f64); 24] = [
    (0.2, 17.0),
    (0.25, 18.0),
    (0.3, 18.0),
    (0.35, 19.0),
    (0.4, 19.0),
    (0.45, 20.0),
    (0.5, 20.0),
    (0.6, 21.0),
    (0.7, 22.0),
    (0.75, 22.0),
    (0.8, 24.0),
    (1.0, 26.0),
    (1.25, 28.0),
    (1.5, 32.0),
    (1.75, 34.0),
    (2.0, 38.0),
    (2.5, 42.0),
    (3.0, 48.0),
    (3.5, 53.0),
    (4.0, 60.0),
    (4.5, 63.0),
    (5.0, 71.0),
    (5.5, 75.0),
    (6.0, 80.0),
];

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The ISO 261 coarse pitch of a nominal diameter.
#[must_use]
pub fn coarse_pitch(diameter: f64) -> Option<f64> {
    COARSE
        .iter()
        .find(|(d, _)| same(*d, diameter))
        .map(|(_, p)| *p)
}

/// Why a designation could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThreadError {
    /// Not of the form `M<d>[x<P>][-<class>][-LH]`.
    #[error("'{0}' is not an ISO metric thread designation such as M20x1.5-6g")]
    Syntax(String),
    /// No pitch given and the diameter has no ISO 261 coarse pitch.
    #[error("M{0} has no ISO 261 coarse pitch: give the pitch, e.g. M{0}x1.5")]
    NoCoarsePitch(String),
    /// A position other than g, h, G, H.
    #[error("tolerance position '{0}' is not supported (g, h, G, H)")]
    Position(String),
}

impl MetricThread {
    /// A right-hand thread of the usual medium class: 6g outside, 6H inside.
    #[must_use]
    pub fn new(diameter: f64, pitch: f64, internal: bool) -> Self {
        Self {
            diameter,
            pitch,
            internal,
            grade: 6,
            position: if internal { Position::H } else { Position::G },
            left_hand: false,
        }
    }

    /// Reads an ISO 965-1 designation: `M20`, `M20x1.5`, `M20×1.5-6g`, `M16-6H-LH`.
    /// The class's letter case gives the side (lower case external, upper case internal);
    /// without a class, `internal` does, with class 6H inside and 6g outside.
    ///
    /// # Errors
    ///
    /// [`ThreadError`] for anything else.
    pub fn parse(text: &str, internal: bool) -> Result<Self, ThreadError> {
        let syntax = || ThreadError::Syntax(text.to_string());
        let t = text.trim();
        let rest = t
            .strip_prefix('M')
            .or_else(|| t.strip_prefix('m'))
            .ok_or_else(syntax)?;
        let mut parts = rest.split('-');
        let size = parts.next().ok_or_else(syntax)?;
        let (d, p) = match size.split_once(['x', 'X', '×']) {
            Some((d, p)) => (d, Some(p)),
            None => (size, None),
        };
        let diameter: f64 = d.trim().parse().map_err(|_| syntax())?;
        let pitch = match p {
            Some(p) => p.trim().parse().map_err(|_| syntax())?,
            None => coarse_pitch(diameter).ok_or_else(|| ThreadError::NoCoarsePitch(d.into()))?,
        };
        if !(diameter > 0.0 && pitch > 0.0 && pitch < diameter) {
            return Err(syntax());
        }
        let mut thread = Self::new(diameter, pitch, internal);
        for part in parts {
            if part.eq_ignore_ascii_case("LH") {
                thread.left_hand = true;
                continue;
            }
            // the pitch-diameter class; a separate crest-diameter class (5g6g) is not read
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            let letter = part[digits.len()..].to_string();
            let grade: u8 = digits.parse().map_err(|_| syntax())?;
            let (position, is_internal) = match letter.as_str() {
                "g" => (Position::G, false),
                "h" => (Position::H, false),
                "G" => (Position::G, true),
                "H" => (Position::H, true),
                "" => return Err(syntax()),
                other => return Err(ThreadError::Position(other.into())),
            };
            thread.grade = grade;
            thread.position = position;
            thread.internal = is_internal;
        }
        Ok(thread)
    }

    /// The ISO 965-1 designation, e.g. `M20x1.5-6g`, coarse pitches left out (`M20-6g`).
    #[must_use]
    pub fn designation(&self) -> String {
        let num = |v: f64| {
            let s = format!("{v:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let mut s = format!("M{}", num(self.diameter));
        if coarse_pitch(self.diameter).is_none_or(|p| !same(p, self.pitch)) {
            s.push_str(&format!("x{}", num(self.pitch)));
        }
        let letter = match (self.position, self.internal) {
            (Position::G, false) => 'g',
            (Position::H, false) => 'h',
            (Position::G, true) => 'G',
            (Position::H, true) => 'H',
        };
        s.push_str(&format!("-{}{letter}", self.grade));
        if self.left_hand {
            s.push_str("-LH");
        }
        s
    }

    /// `true` when ISO 261 lists this diameter with this pitch (coarse or fine).
    #[must_use]
    pub fn is_standard(&self) -> bool {
        coarse_pitch(self.diameter).is_some_and(|p| same(p, self.pitch))
            || FINE
                .iter()
                .any(|(d, ps)| same(*d, self.diameter) && ps.iter().any(|p| same(*p, self.pitch)))
    }

    /// Height of the fundamental triangle `H = (√3/2)·P` (ISO 68-1).
    #[must_use]
    pub fn fundamental_height(&self) -> f64 {
        3f64.sqrt() / 2.0 * self.pitch
    }

    /// Basic pitch diameter `d2 = D2 = d − ¾H` (ISO 68-1).
    #[must_use]
    pub fn pitch_diameter(&self) -> f64 {
        self.diameter - 0.75 * self.fundamental_height()
    }

    /// Basic minor diameter `d1 = D1 = d − (5/4)H` (ISO 68-1).
    #[must_use]
    pub fn minor_diameter(&self) -> f64 {
        self.diameter - 1.25 * self.fundamental_height()
    }

    /// Minor diameter of the external thread at its root `d3 = d − (17/12)H` (DIN 13-1).
    #[must_use]
    pub fn root_diameter(&self) -> f64 {
        self.diameter - 17.0 / 12.0 * self.fundamental_height()
    }

    /// Fundamental deviation (mm) on every diameter: `es ≤ 0` for g, `EI ≥ 0` for G, 0 for
    /// h and H. For a pitch that ISO 965-1 Table 1 does not list, the Table's own law
    /// `15 + 11·P` µm (see the tests) stands in.
    #[must_use]
    pub fn fundamental_deviation(&self) -> f64 {
        let um = match self.position {
            Position::H => 0.0,
            Position::G => DEVIATION_G_UM
                .iter()
                .find(|(p, _)| same(*p, self.pitch))
                .map_or(15.0 + 11.0 * self.pitch, |(_, v)| *v),
        };
        let mm = um / 1000.0;
        if self.internal {
            mm
        } else {
            -mm
        }
    }

    /// Where the cut starts and ends (diameters, mm): `(crest, root)`. External: from the
    /// turned major diameter `d + es` down to `d3 + es`; internal: from the bored minor
    /// diameter `D1 + EI` up to `D + EI`.
    #[must_use]
    pub fn cut_diameters(&self) -> (f64, f64) {
        let dev = self.fundamental_deviation();
        if self.internal {
            (self.minor_diameter() + dev, self.diameter + dev)
        } else {
            (self.diameter + dev, self.root_diameter() + dev)
        }
    }

    /// Total radial depth of the thread cut (mm): `h3 = (17/24)H` outside, `(5/8)H` inside.
    #[must_use]
    pub fn depth(&self) -> f64 {
        let (a, b) = self.cut_diameters();
        (a - b).abs() / 2.0
    }
}

impl std::fmt::Display for MetricThread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.designation())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: ISO 68-1 basic profile, built from its definition: a fundamental triangle
    // of height H (60° included angle) truncated by H/8 at the crest (major diameter) and
    // H/4 at the root (minor diameter). The pitch diameter is where groove and thread are
    // each P/2 wide.
    #[test]
    fn basic_profile_follows_from_the_fundamental_triangle() {
        let t = MetricThread::new(20.0, 2.5, false);
        let p = t.pitch;
        let h = p / 2.0 / (30f64).to_radians().tan(); // 60° triangle on base P
        assert!((t.fundamental_height() - h).abs() < 1e-12);
        // the triangle's apex lies H/8 above the major radius
        let apex = t.diameter / 2.0 + h / 8.0;
        // width of the thread (tooth) at radius r: the triangle's width there
        let width = |r: f64| (apex - r) * 2.0 * (30f64).to_radians().tan();
        assert!(
            (width(t.diameter / 2.0) - p / 8.0).abs() < 1e-12,
            "crest flat P/8"
        );
        assert!(
            (width(t.minor_diameter() / 2.0) - (p - p / 4.0)).abs() < 1e-12,
            "root flat P/4"
        );
        assert!(
            (width(t.pitch_diameter() / 2.0) - p / 2.0).abs() < 1e-12,
            "d2: P/2 each"
        );
    }

    // Reference: ISO 724 / DIN 13-1 tabulated diameters for common coarse threads, as
    // widely reproduced (d2, d1, d3 in mm, three decimals); not checked here against the
    // standards' own text.
    #[test]
    fn diameters_match_the_tables() {
        for (d, d2, d1, d3) in [
            (6.0, 5.350, 4.917, 4.773),
            (10.0, 9.026, 8.376, 8.160),
            (12.0, 10.863, 10.106, 9.853),
            (20.0, 18.376, 17.294, 16.933),
            (24.0, 22.051, 20.752, 20.319),
        ] {
            let t = MetricThread::new(d, coarse_pitch(d).unwrap(), false);
            assert!((t.pitch_diameter() - d2).abs() < 5e-4, "M{d} d2");
            assert!((t.minor_diameter() - d1).abs() < 5e-4, "M{d} d1");
            assert!((t.root_diameter() - d3).abs() < 5e-4, "M{d} d3");
        }
    }

    // Reference: ISO 261:1998 Table 2 (DIN ISO 261:1999-11), coarse pitch column.
    #[test]
    fn coarse_pitches_match_iso_261() {
        let iso_261 = [
            (1.0, 0.25),
            (1.1, 0.25),
            (1.2, 0.25),
            (1.4, 0.3),
            (1.6, 0.35),
            (1.8, 0.35),
            (2.0, 0.4),
            (2.2, 0.45),
            (2.5, 0.45),
            (3.0, 0.5),
            (3.5, 0.6),
            (4.0, 0.7),
            (4.5, 0.75),
            (5.0, 0.8),
            (6.0, 1.0),
            (7.0, 1.0),
            (8.0, 1.25),
            (9.0, 1.25),
            (10.0, 1.5),
            (11.0, 1.5),
            (12.0, 1.75),
            (14.0, 2.0),
            (16.0, 2.0),
            (18.0, 2.5),
            (20.0, 2.5),
            (22.0, 2.5),
            (24.0, 3.0),
            (27.0, 3.0),
            (30.0, 3.5),
            (33.0, 3.5),
            (36.0, 4.0),
            (39.0, 4.0),
            (42.0, 4.5),
            (45.0, 4.5),
            (48.0, 5.0),
            (52.0, 5.0),
            (56.0, 5.5),
            (60.0, 5.5),
            (64.0, 6.0),
            (68.0, 6.0),
        ];
        assert_eq!(COARSE, iso_261);
        // every fine pitch is finer than the size's coarse pitch
        for (d, ps) in FINE {
            if let Some(c) = coarse_pitch(d) {
                assert!(ps.iter().all(|p| *p < c), "M{d}");
            }
        }
    }

    // Reference: ISO 261:1998 Table 2 (DIN ISO 261:1999-11), read by column: the diameters up
    // to 100 mm that carry each fine pitch.
    #[test]
    fn fine_pitches_match_iso_261() {
        let columns: [(f64, &[u32]); 9] = [
            (6.0, &[70, 72, 76, 80, 85, 90, 95, 100]),
            (
                4.0,
                &[
                    42, 45, 48, 52, 55, 56, 58, 60, 62, 64, 65, 68, 70, 72, 75, 76, 80, 85, 90, 95,
                    100,
                ],
            ),
            (
                3.0,
                &[
                    30, 33, 36, 39, 40, 42, 45, 48, 50, 52, 55, 56, 58, 60, 62, 64, 65, 68, 70, 72,
                    75, 76, 80, 85, 90, 95, 100,
                ],
            ),
            (
                2.0,
                &[
                    18, 20, 22, 24, 25, 27, 28, 30, 32, 33, 36, 39, 40, 42, 45, 48, 50, 52, 55, 56,
                    58, 60, 62, 64, 65, 68, 70, 72, 75, 76, 78, 80, 82, 85, 90, 95, 100,
                ],
            ),
            (
                1.5,
                &[
                    12, 14, 15, 16, 17, 18, 20, 22, 24, 25, 26, 27, 28, 30, 32, 33, 35, 36, 38, 39,
                    40, 42, 45, 48, 50, 52, 55, 56, 58, 60, 62, 64, 65, 68, 70, 72, 75, 76, 80,
                ],
            ),
            (1.25, &[10, 12, 14]),
            (
                1.0,
                &[
                    8, 9, 10, 11, 12, 14, 15, 16, 17, 18, 20, 22, 24, 25, 27, 28, 30,
                ],
            ),
            (0.75, &[6, 7, 8, 9, 10, 11]),
            (0.5, &[4, 5]), // and the half sizes 4.5 and 5.5
        ];
        for (pitch, diameters) in columns {
            let ours: Vec<f64> = FINE
                .iter()
                .filter(|(d, ps)| d.fract() == 0.0 && ps.contains(&pitch))
                .map(|(d, _)| *d)
                .collect();
            let iso: Vec<f64> = diameters.iter().map(|d| f64::from(*d)).collect();
            assert_eq!(ours, iso, "P {pitch}");
        }
        assert!(!MetricThread::new(75.0, 6.0, false).is_standard());
        assert!(MetricThread::new(26.0, 1.5, false).is_standard());
    }

    // Reference: ISO 965-1 Table 1 (DIN ISO 965-1:2026-09), positions g and G, compared value
    // by value. The table's values are the law EI = 15 + 11·P µm, rounded: every entry lies
    // within 3 µm of it.
    #[test]
    fn deviations_follow_iso_965_1() {
        for (p, um) in DEVIATION_G_UM {
            assert!((um - (15.0 + 11.0 * p)).abs() <= 3.0, "P {p}");
        }
        let bolt = MetricThread::parse("M20x1.5-6g", false).unwrap();
        assert!((bolt.fundamental_deviation() + 0.032).abs() < 1e-12);
        let nut = MetricThread::parse("M20x1.5-6G", true).unwrap();
        assert!((nut.fundamental_deviation() - 0.032).abs() < 1e-12);
        let h = MetricThread::parse("M20-6H", true).unwrap();
        assert_eq!(h.fundamental_deviation(), 0.0);
        // the cut: external from d + es to d3 + es, depth h3 = 17/24 H
        let (crest, root) = bolt.cut_diameters();
        assert!((crest - 19.968).abs() < 1e-12);
        assert!((bolt.depth() - 17.0 / 24.0 * bolt.fundamental_height()).abs() < 1e-12);
        assert!((root - (bolt.root_diameter() - 0.032)).abs() < 1e-12);
        // internal: from D1 to D, depth 5/8 H
        assert!((nut.depth() - 0.625 * nut.fundamental_height()).abs() < 1e-12);
    }

    // Reference: ISO 965-1 designation: M, nominal diameter, × pitch (left out for coarse
    // pitches), tolerance class (lower case external, upper case internal), LH for left hand.
    #[test]
    fn designations_read_and_write() {
        let t = MetricThread::parse("M20", false).unwrap();
        assert_eq!((t.diameter, t.pitch, t.internal), (20.0, 2.5, false));
        assert_eq!(t.designation(), "M20-6g");
        let t = MetricThread::parse("M20×1.5-6H", false).unwrap();
        assert!(t.internal && t.pitch == 1.5 && t.position == Position::H);
        assert_eq!(t.designation(), "M20x1.5-6H");
        let t = MetricThread::parse("M16-4h-LH", false).unwrap();
        assert!(t.left_hand && t.grade == 4);
        assert_eq!(t.designation(), "M16-4h-LH");
        assert_eq!(
            MetricThread::parse("M8", true).unwrap().designation(),
            "M8-6H"
        );
        assert!(MetricThread::parse("M20x1.5", false).unwrap().is_standard());
        assert!(!MetricThread::parse("M20x1.75", false)
            .unwrap()
            .is_standard());
        assert!(matches!(
            MetricThread::parse("M13", false),
            Err(ThreadError::NoCoarsePitch(_))
        ));
        assert!(matches!(
            MetricThread::parse("M20-6e", false),
            Err(ThreadError::Position(_))
        ));
        assert!(MetricThread::parse("20x1.5", false).is_err());
        assert!(MetricThread::parse("Mx", false).is_err());
    }
}
