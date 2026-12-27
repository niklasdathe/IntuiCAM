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
//! - **ISO 965-1** tolerances of the pitch diameter (`Td2`, `TD2`) and of the crest (`Td`,
//!   `TD1`). The thread is cut to the middle of both zones, which leaves the same room for
//!   wear and measuring error either way (#640). A diameter and pitch the tables do not
//!   pair has no tolerance; it is cut to the basic profile shifted by the fundamental
//!   deviation and sized with a gauge.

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
/// The standard restricts some entries: [`MetricThread::restriction`].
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

/// ISO 965-1 pitch diameter tolerance `Td2` of grade 6 (µm): per range of the nominal
/// diameter, its upper end (mm, inclusive; the first range starts above 0.99) and the
/// tolerance by pitch. Every other grade, and `TD2`, follows from it ([`preferred`]).
/// Values as published in IS 14962-1:2001 (the Indian Standard identical to ISO 965-1:1998),
/// Tables 5 and 6; **unverified** against DIN ISO 965-1:2026-09.
#[rustfmt::skip]
const PITCH_DIAMETER_6_UM: [(f64, &[(f64, f64)]); 8] = [
    (
        1.4,
        &[(0.2, 48.0), (0.25, 53.0), (0.3, 56.0)],
    ),
    (
        2.8,
        &[(0.2, 50.0), (0.25, 56.0), (0.35, 63.0), (0.4, 67.0), (0.45, 71.0)],
    ),
    (
        5.6,
        &[(0.35, 67.0), (0.5, 75.0), (0.6, 85.0), (0.7, 90.0), (0.75, 90.0), (0.8, 95.0)],
    ),
    (
        11.2,
        &[(0.75, 100.0), (1.0, 112.0), (1.25, 118.0), (1.5, 132.0)],
    ),
    (
        22.4,
        &[(1.0, 118.0), (1.25, 132.0), (1.5, 140.0), (1.75, 150.0), (2.0, 160.0), (2.5, 170.0)],
    ),
    (
        45.0,
        &[(1.0, 125.0), (1.5, 150.0), (2.0, 170.0), (3.0, 200.0), (3.5, 212.0), (4.0, 224.0), (4.5, 236.0)],
    ),
    (
        90.0,
        &[(1.5, 160.0), (2.0, 180.0), (3.0, 212.0), (4.0, 236.0), (5.0, 250.0), (5.5, 265.0), (6.0, 280.0)],
    ),
    (
        180.0,
        &[(2.0, 190.0), (3.0, 224.0), (4.0, 250.0), (6.0, 300.0), (8.0, 335.0)],
    ),
];

/// ISO 965-1 crest tolerances of grade 6 by pitch (µm): `(P, Td, TD1)`, the major diameter
/// outside and the minor diameter inside. Same source as [`PITCH_DIAMETER_6_UM`], Tables 3
/// and 4. For P 0.2 and 0.25 the standard gives `TD1` at finer grades only.
const CREST_6_UM: [(f64, f64, f64); 24] = [
    (0.2, 56.0, 60.0),
    (0.25, 67.0, 71.0),
    (0.3, 75.0, 85.0),
    (0.35, 85.0, 100.0),
    (0.4, 95.0, 112.0),
    (0.45, 100.0, 125.0),
    (0.5, 106.0, 140.0),
    (0.6, 125.0, 160.0),
    (0.7, 140.0, 180.0),
    (0.75, 140.0, 190.0),
    (0.8, 150.0, 200.0),
    (1.0, 180.0, 236.0),
    (1.25, 212.0, 265.0),
    (1.5, 236.0, 300.0),
    (1.75, 265.0, 335.0),
    (2.0, 280.0, 375.0),
    (2.5, 335.0, 450.0),
    (3.0, 375.0, 500.0),
    (3.5, 425.0, 560.0),
    (4.0, 475.0, 600.0),
    (4.5, 500.0, 670.0),
    (5.0, 530.0, 710.0),
    (5.5, 560.0, 750.0),
    (6.0, 600.0, 800.0),
];

/// `um` moved by `steps` in the series R 40 of ISO 3 preferred numbers, in which ISO 965-1
/// rounds its tolerances: one grade is four steps (a factor of 1.25).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn preferred(um: f64, steps: i32) -> f64 {
    const R40: [f64; 40] = [
        100.0, 106.0, 112.0, 118.0, 125.0, 132.0, 140.0, 150.0, 160.0, 170.0, 180.0, 190.0, 200.0,
        212.0, 224.0, 236.0, 250.0, 265.0, 280.0, 300.0, 315.0, 335.0, 355.0, 375.0, 400.0, 425.0,
        450.0, 475.0, 500.0, 530.0, 560.0, 600.0, 630.0, 670.0, 710.0, 750.0, 800.0, 850.0, 900.0,
        950.0,
    ];
    let place = (40.0 * um.log10()).round() as i32 + steps;
    let decade = 10f64.powi(place.div_euclid(40) - 2);
    // whole micrometres, a half to the even one, as the tables have them
    (R40[place.rem_euclid(40) as usize] * decade).round_ties_even()
}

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
    /// A tolerance grade ISO 965-1 does not have.
    #[error("tolerance grade {0} is not an ISO 965-1 grade (3 to 9)")]
    Grade(u8),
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

    /// What ISO 261 keeps this size for or says of it, `None` for a size without a remark
    /// (DIN ISO 261:1999-11, §5.1 and the notes of Table 2).
    #[must_use]
    pub fn restriction(&self) -> Option<&'static str> {
        let is = |d: f64, p: f64| (self.diameter - d).abs() < 1e-9 && (self.pitch - p).abs() < 1e-9;
        if is(14.0, 1.25) {
            Some("for spark plugs only")
        } else if is(35.0, 1.5) {
            Some("for the lock nuts of rolling bearings only")
        } else if is(30.0, 3.0) || is(33.0, 3.0) {
            Some("pitch 3 is to be avoided on this size")
        } else {
            None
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
            if !(3..=9).contains(&grade) {
                return Err(ThreadError::Grade(grade));
            }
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

    /// Tolerance of the pitch diameter (mm): `Td2` outside, `TD2` inside (ISO 965-1). `None`
    /// where the standard gives none for this diameter, pitch and grade.
    #[must_use]
    pub fn pitch_diameter_tolerance(&self) -> Option<f64> {
        // the finest pitch of the coarser grades, as the tables stop
        let (grades, offset, finest) = if self.internal {
            let finest = match self.grade {
                8 => 0.8,
                7 => 0.5,
                6 => 0.3,
                5 => 0.25,
                _ => 0.0,
            };
            // TD2 is 1.32 Td2 of the same grade: five steps
            (4..=8, 5, finest)
        } else {
            let finest = match self.grade {
                8 | 9 => 0.8,
                7 => 0.35,
                _ => 0.0,
            };
            (3..=9, 0, finest)
        };
        if !grades.contains(&self.grade) || self.pitch < finest - 1e-9 || self.diameter <= 0.99 {
            return None;
        }
        let (_, by_pitch) = PITCH_DIAMETER_6_UM
            .iter()
            .find(|(upper, _)| self.diameter <= upper + 1e-9)?;
        let (_, um) = by_pitch.iter().find(|(p, _)| same(*p, self.pitch))?;
        Some(preferred(*um, 4 * (i32::from(self.grade) - 6) + offset) / 1000.0)
    }

    /// Tolerance of the crest (mm): the major diameter outside (`Td`), the minor diameter
    /// inside (`TD1`). A grade the crest does not have (`Td` has 4, 6 and 8) gets the next
    /// finer one, or the finest. `None` for a pitch ISO 965-1 does not list.
    #[must_use]
    pub fn crest_tolerance(&self) -> Option<f64> {
        let (_, major, minor) = CREST_6_UM.iter().find(|(p, ..)| same(*p, self.pitch))?;
        // above grade 6 the tables start at coarser pitches; the next finer grade stands in
        let has = |g: u8| match (self.internal, g) {
            (false, 8) | (true, 8) => self.pitch >= 0.8 - 1e-9,
            (false, 4 | 6) | (true, 4) => true,
            (true, 7) => self.pitch >= 0.5 - 1e-9,
            (true, 6) => self.pitch >= 0.3 - 1e-9,
            (true, 5) => self.pitch >= 0.25 - 1e-9,
            _ => false,
        };
        let grade = (4..=self.grade).rev().find(|g| has(*g)).unwrap_or(4);
        let um = if self.internal { minor } else { major };
        Some(preferred(*um, 4 * (i32::from(grade) - 6)) / 1000.0)
    }

    /// Limits of a diameter whose limit at maximum material is `at_most_material`.
    fn limits(&self, at_most_material: f64, tolerance: f64) -> [f64; 2] {
        if self.internal {
            [at_most_material, at_most_material + tolerance]
        } else {
            [at_most_material - tolerance, at_most_material]
        }
    }

    /// Smallest and largest pitch diameter (mm) of the tolerance class (ISO 965-1).
    #[must_use]
    pub fn pitch_diameter_limits(&self) -> Option<[f64; 2]> {
        let max_material = self.pitch_diameter() + self.fundamental_deviation();
        Some(self.limits(max_material, self.pitch_diameter_tolerance()?))
    }

    /// Smallest and largest crest diameter (mm): the major diameter outside, the minor one
    /// inside (ISO 965-1).
    #[must_use]
    pub fn crest_limits(&self) -> Option<[f64; 2]> {
        let basic = if self.internal {
            self.minor_diameter()
        } else {
            self.diameter
        };
        let max_material = basic + self.fundamental_deviation();
        Some(self.limits(max_material, self.crest_tolerance()?))
    }

    /// Where the cut starts and ends (diameters, mm): `(crest, root)`. The crest is the
    /// middle of its tolerance. The root is the basic one (`d3` of DIN 13-1 outside, `D`
    /// inside) shifted by the fundamental deviation and half the pitch diameter tolerance:
    /// the insert forms the flanks, so moving it moves the pitch diameter by as much, to
    /// the middle of its zone.
    #[must_use]
    pub fn cut_diameters(&self) -> (f64, f64) {
        let dev = self.fundamental_deviation();
        // both tolerances point into the material
        let sign = if self.internal { 0.5 } else { -0.5 };
        let (crest, root) = if self.internal {
            (self.minor_diameter(), self.diameter)
        } else {
            (self.diameter, self.root_diameter())
        };
        let half = |t: Option<f64>| sign * t.unwrap_or(0.0);
        (
            crest + dev + half(self.crest_tolerance()),
            root + dev + half(self.pitch_diameter_tolerance()),
        )
    }

    /// Total radial depth of the thread cut (mm): `h3 = (17/24)H` outside and `(5/8)H` inside,
    /// less and more by the tolerances ([`Self::cut_diameters`]).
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

    // Reference: DIN ISO 261:1999-11 §5.1 and the notes of Table 2: M14×1.25 for spark plugs,
    // M35×1.5 for bearing lock nuts, pitch 3 to be avoided on M30 and M33; no other size up to
    // 100 mm is restricted.
    #[test]
    fn the_sizes_iso_261_restricts_carry_a_remark() {
        let fine = FINE
            .iter()
            .flat_map(|(d, ps)| ps.iter().map(move |p| (*d, *p)));
        let restricted: Vec<String> = COARSE
            .iter()
            .copied()
            .chain(fine)
            .map(|(d, p)| MetricThread::new(d, p, false))
            .filter(|t| t.restriction().is_some())
            .map(|t| t.designation())
            .collect();
        assert_eq!(
            restricted,
            ["M14x1.25-6g", "M30x3-6g", "M33x3-6g", "M35x1.5-6g"]
        );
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
        // a pitch the tolerance tables do not give this diameter: the basic profile shifted
        // by es from d to d3, depth h3 = 17/24 H; inside from D1 to D, depth 5/8 H
        let (bolt, nut) = (
            MetricThread::new(100.0, 1.0, false),
            MetricThread::new(100.0, 0.9, true),
        );
        assert_eq!(bolt.pitch_diameter_tolerance(), None);
        assert_eq!(nut.crest_tolerance(), None);
        let (_, root) = bolt.cut_diameters();
        assert!((root - (bolt.root_diameter() - 0.026)).abs() < 1e-12);
        assert!((nut.depth() - 0.625 * nut.fundamental_height()).abs() < 1e-12);
    }

    // Reference: DIN 13 limits of size of coarse threads 6g and 6H as Otto Ganter GmbH
    // prints them in the technical annex of its catalogue ("Metric ISO Threads"): d max and
    // min, d2 max and min, D2 min and max, D1 min and max (mm).
    #[test]
    fn limits_of_size_match_the_published_table() {
        #[rustfmt::skip]
        let table = [
            (2.5, [2.480, 2.380, 2.188, 2.117, 2.208, 2.303, 2.013, 2.138]),
            (3.0, [2.980, 2.874, 2.655, 2.580, 2.675, 2.775, 2.459, 2.599]),
            (4.0, [3.978, 3.838, 3.523, 3.433, 3.545, 3.663, 3.242, 3.422]),
            (5.0, [4.976, 4.826, 4.456, 4.361, 4.480, 4.605, 4.134, 4.334]),
            (6.0, [5.974, 5.794, 5.324, 5.212, 5.350, 5.500, 4.917, 5.153]),
            (8.0, [7.972, 7.760, 7.160, 7.042, 7.188, 7.348, 6.647, 6.912]),
            (10.0, [9.968, 9.732, 8.994, 8.862, 9.026, 9.206, 8.376, 8.676]),
            (12.0, [11.966, 11.701, 10.829, 10.679, 10.863, 11.063, 10.106, 10.441]),
            (14.0, [13.962, 13.682, 12.663, 12.503, 12.701, 12.913, 11.835, 12.210]),
            (16.0, [15.962, 15.682, 14.663, 14.503, 14.701, 14.913, 13.835, 14.210]),
            (20.0, [19.958, 19.623, 18.334, 18.164, 18.376, 18.600, 17.294, 17.744]),
            (24.0, [23.952, 23.577, 22.003, 21.803, 22.051, 22.316, 20.752, 21.252]),
        ];
        for (d, is) in table {
            let [bolt, nut] =
                [false, true].map(|i| MetricThread::new(d, coarse_pitch(d).unwrap(), i));
            let [major_min, major_max] = bolt.crest_limits().unwrap();
            let [d2_min, d2_max] = bolt.pitch_diameter_limits().unwrap();
            let [nut2_min, nut2_max] = nut.pitch_diameter_limits().unwrap();
            let [minor_min, minor_max] = nut.crest_limits().unwrap();
            let ours = [
                major_max, major_min, d2_max, d2_min, nut2_min, nut2_max, minor_min, minor_max,
            ];
            for (a, b) in ours.iter().zip(is) {
                // three decimals, the basic size and the tolerance rounded one by one
                assert!((a - b).abs() < 1.1e-3, "M{d}: {ours:?}");
            }
            // cut to the middle: the root moves with the pitch diameter
            let (crest, root) = bolt.cut_diameters();
            assert!((crest - (major_min + major_max) / 2.0).abs() < 1e-9);
            let d2 = root + bolt.pitch_diameter() - bolt.root_diameter();
            assert!((d2 - (d2_min + d2_max) / 2.0).abs() < 1e-9);
            let (crest, root) = nut.cut_diameters();
            assert!((crest - (minor_min + minor_max) / 2.0).abs() < 1e-9);
            let d2 = root + nut.pitch_diameter() - nut.diameter;
            assert!((d2 - (nut2_min + nut2_max) / 2.0).abs() < 1e-9);
        }
    }

    // Reference: ISO 965-1:1998 as published in IS 14962-1:2001, Tables 3 to 6: whole rows
    // over all grades, among them the ends of the tables; 0 where the table has a dash.
    #[test]
    fn other_grades_follow_the_tables() {
        let um = |t: Option<f64>| t.map_or(0.0, |v| (v * 1e6).round() / 1e3);
        let row = |d: f64, p: f64, internal: bool, grades: std::ops::RangeInclusive<u8>| {
            grades
                .map(|grade| {
                    let t = MetricThread {
                        grade,
                        ..MetricThread::new(d, p, internal)
                    };
                    um(t.pitch_diameter_tolerance())
                })
                .collect::<Vec<_>>()
        };
        #[rustfmt::skip]
        let outside = [
            (1.2, 0.25, [26.0, 34.0, 42.0, 53.0, 0.0, 0.0, 0.0]),
            (2.0, 0.4, [34.0, 42.0, 53.0, 67.0, 85.0, 0.0, 0.0]),
            (5.0, 0.8, [48.0, 60.0, 75.0, 95.0, 118.0, 150.0, 190.0]),
            (10.0, 1.5, [67.0, 85.0, 106.0, 132.0, 170.0, 212.0, 265.0]),
            (24.0, 1.0, [63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0]),
            (64.0, 6.0, [140.0, 180.0, 224.0, 280.0, 355.0, 450.0, 560.0]),
            (100.0, 6.0, [150.0, 190.0, 236.0, 300.0, 375.0, 475.0, 600.0]),
        ];
        for (d, p, is) in outside {
            assert_eq!(row(d, p, false, 3..=9), is, "M{d}x{p}");
        }
        #[rustfmt::skip]
        let inside = [
            (1.2, 0.25, [45.0, 56.0, 0.0, 0.0, 0.0]),
            (2.0, 0.4, [56.0, 71.0, 90.0, 0.0, 0.0]),
            (5.0, 0.8, [80.0, 100.0, 125.0, 160.0, 200.0]),
            (10.0, 1.5, [112.0, 140.0, 180.0, 224.0, 280.0]),
            (64.0, 6.0, [236.0, 300.0, 375.0, 475.0, 600.0]),
            (100.0, 2.0, [160.0, 200.0, 250.0, 315.0, 400.0]),
        ];
        for (d, p, is) in inside {
            assert_eq!(row(d, p, true, 4..=8), is, "M{d}x{p}");
        }
        let crest = |p: f64, internal: bool, grade: u8| {
            um(MetricThread {
                grade,
                ..MetricThread::new(20.0, p, internal)
            }
            .crest_tolerance())
        };
        assert_eq!(
            [4, 6, 8].map(|g| crest(1.5, false, g)),
            [150.0, 236.0, 375.0]
        );
        assert_eq!(
            [4, 5, 6, 7, 8].map(|g| crest(1.5, true, g)),
            [190.0, 236.0, 300.0, 375.0, 475.0]
        );
        assert_eq!([4, 6].map(|g| crest(0.5, false, g)), [67.0, 106.0]);
        assert_eq!(
            MetricThread::parse("M20-12g", false),
            Err(ThreadError::Grade(12))
        );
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
