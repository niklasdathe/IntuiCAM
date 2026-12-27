//! Tolerance frames and datum indicators.
//!
//! The frame is divided as in ISO 1101:2017 (symbol, value, datums) and drawn with the
//! proportions of ISO 7083 for lettering of height `h`: `2·h` high, narrow lines. Both are
//! **unverified** against the texts.

use intuicam_geom::exact::{GeometricCharacteristic as G, GeometricTolerance};

use crate::layout::{shown, BLACK, NARROW};
use crate::pdf::{Anchor, Fonts, Page};

/// A piece of a compartment: lettering, or a letter in a circle.
#[derive(Debug, PartialEq)]
enum Piece {
    Text(String),
    Circled(&'static str),
}

/// Diameter of the circle around a modifier, in lettering heights.
const CIRCLE: f64 = 1.6;
/// Space beside that circle.
const BESIDE: f64 = 0.25;

impl Piece {
    fn width(&self, fonts: &Fonts, h: f64) -> f64 {
        match self {
            Self::Text(s) => fonts.letter_width(h, s),
            Self::Circled(_) => (CIRCLE + 2.0 * BESIDE) * h,
        }
    }

    /// The sign of a modifier of ISO 10303-242 (ISO 1101:2017 and ISO 5459, **unverified**;
    /// `Ⓜ`, `Ⓛ`, `Ⓕ` and `Ⓣ` as on NIST's PMI drawings, ASME Y14.5). `None`: words only.
    fn modifier(name: &str) -> Option<Self> {
        Some(Self::Circled(match name {
            "MAXIMUM_MATERIAL_REQUIREMENT" => "M",
            "LEAST_MATERIAL_REQUIREMENT" => "L",
            "RECIPROCITY_REQUIREMENT" => "R",
            "FREE_STATE" => "F",
            "TANGENT_PLANE" => "T",
            "COMMON_ZONE" => return Some(Self::Text(" CZ".into())),
            _ => return None,
        }))
    }
}

/// What stands in the compartments after the symbol: the value with its modifiers (a
/// derived axis on a leader to the surface is marked `Ⓐ`), then the datums with theirs.
fn compartments(t: &GeometricTolerance) -> Vec<Vec<Piece>> {
    let zone = if t.diametral { "Ø" } else { "" };
    let mut value = vec![Piece::Text(shown(&format!("{zone}{}", t.value)))];
    value.extend(t.modifiers.iter().filter_map(|m| Piece::modifier(m)));
    if matches!(t.characteristic, G::Coaxiality | G::Concentricity) {
        value.push(Piece::Circled("A"));
    }
    let of = |datum: &str| -> Vec<Piece> {
        let own = t.datum_modifiers.iter().filter(|d| d.datum == datum);
        own.flat_map(|d| &d.modifiers)
            .filter_map(|m| Piece::modifier(m))
            .collect()
    };
    let datum = |d: &String| {
        let mut out = Vec::new();
        for (n, letter) in d.split('-').enumerate() {
            let dash = if n > 0 { "-" } else { "" };
            match out.last_mut() {
                Some(Piece::Text(s)) => *s += &format!("{dash}{letter}"),
                _ => out.push(Piece::Text(format!("{dash}{letter}"))),
            }
            if letter != d {
                out.extend(of(letter));
            }
        }
        let whole = of(d);
        if !whole.is_empty() && d.contains('-') {
            out.insert(0, Piece::Text("(".into()));
            out.push(Piece::Text(")".into()));
        }
        out.extend(whole);
        out
    };
    std::iter::once(value)
        .chain(t.datums.iter().map(datum))
        .collect()
}

/// Width of a compartment and that of its content.
fn widths(fonts: &Fonts, h: f64, pieces: &[Piece]) -> (f64, f64) {
    let content = pieces.iter().map(|p| p.width(fonts, h)).sum::<f64>();
    ((content + h).max(2.0 * h), content)
}

/// Width of the frame [`tolerance_frame`] draws.
pub fn width(fonts: &Fonts, h: f64, t: &GeometricTolerance) -> f64 {
    let all = compartments(t);
    2.0 * h + all.iter().map(|c| widths(fonts, h, c).0).sum::<f64>()
}

/// Draws the frame with its lower left corner at `(x, y)`.
pub fn tolerance_frame(p: &mut Page<'_>, x: f64, y: f64, h: f64, t: &GeometricTolerance) {
    let (high, top) = (2.0 * h, y - 2.0 * h);
    let line = NARROW * h / 2.5;
    p.frame(x, top, high, high, line, BLACK);
    symbol(p, x + h, y - h, 0.68 * h, line * 1.2, t.characteristic);
    let mut left = x + high;
    for pieces in compartments(t) {
        let (w, content) = widths(p.fonts(), h, &pieces);
        p.frame(left, top, w, high, line, BLACK);
        let mut at = left + 0.5 * (w - content);
        for piece in &pieces {
            let wide = piece.width(p.fonts(), h);
            match piece {
                Piece::Text(s) => p.letter(at, y - 0.5 * h, h, Anchor::Start, BLACK, s),
                Piece::Circled(c) => {
                    let (cx, cy) = (at + 0.5 * wide, y - h);
                    p.circle(cx, cy, 0.5 * CIRCLE * h, None, Some(BLACK));
                    p.letter(cx, cy + 0.36 * h, 0.72 * h, Anchor::Middle, BLACK, c);
                }
            }
            at += wide;
        }
        left += w;
    }
}

/// A datum indicator hanging from the reference line of a size: the filled triangle with
/// its base on the line at `(x, y)`, and the letter in its frame (ISO 5459, unverified).
pub fn datum(p: &mut Page<'_>, x: f64, y: f64, h: f64, letter: &str) {
    let tip = y + 0.7 * h;
    p.fill(&[(x - 0.45 * h, y), (x + 0.45 * h, y), (x, tip)], BLACK);
    let top = y + 1.0 * h;
    p.line(&[(x, tip), (x, top)], NARROW, BLACK, &[]);
    let w = (p.fonts().letter_width(h, letter) + h).max(2.0 * h);
    p.frame(x - 0.5 * w, top, w, 2.0 * h, NARROW, BLACK);
    p.letter(x, top + 1.5 * h, h, Anchor::Middle, BLACK, letter);
}

/// The symbol of a characteristic within `a` of `(x, y)` (ISO 1101:2017 Table 1,
/// unverified; the shapes were compared with the frames on NIST's PMI drawings).
#[allow(clippy::many_single_char_names)] // coordinates
fn symbol(p: &mut Page<'_>, x: f64, y: f64, a: f64, w: f64, kind: G) {
    let mut line = |points: &[(f64, f64)]| {
        let at: Vec<_> = points.iter().map(|(u, v)| (x + a * u, y - a * v)).collect();
        p.line(&at, w, BLACK, &[]);
    };
    let arc = |r: f64, from: f64, to: f64, dy: f64| -> Vec<(f64, f64)> {
        (0..=32)
            .map(|i| (from + (to - from) * f64::from(i) / 32.0).to_radians())
            .map(|t| (r * t.cos(), r * t.sin() + dy))
            .collect()
    };
    match kind {
        G::Straightness => line(&[(-1.0, 0.0), (1.0, 0.0)]),
        G::Flatness => line(&[
            (-1.0, -0.5),
            (0.5, -0.5),
            (1.0, 0.5),
            (-0.5, 0.5),
            (-1.0, -0.5),
        ]),
        G::Roundness => line(&arc(0.85, 0.0, 360.0, 0.0)),
        G::Cylindricity => {
            line(&arc(0.6, 0.0, 360.0, 0.0));
            // tangents at 60°
            let (s, c) = 60f64.to_radians().sin_cos();
            for side in [-1.0, 1.0] {
                let at = |t: f64| (side * 0.6 * s + t * c, -side * 0.6 * c + t * s);
                line(&[at(-0.9), at(0.9)]);
            }
        }
        G::LineProfile => line(&arc(1.0, 0.0, 180.0, -0.5)),
        G::SurfaceProfile => {
            let mut closed = arc(1.0, 0.0, 180.0, -0.5);
            closed.push(closed[0]);
            line(&closed);
        }
        G::Parallelism => {
            for d in [-0.35, 0.35] {
                line(&[(d - 0.4, -0.8), (d + 0.4, 0.8)]);
            }
        }
        G::Perpendicularity => {
            line(&[(-0.9, -0.8), (0.9, -0.8)]);
            line(&[(0.0, -0.8), (0.0, 0.8)]);
        }
        G::Angularity => line(&[(0.8, 0.5), (-0.9, -0.6), (0.9, -0.6)]),
        G::Position => {
            line(&arc(0.6, 0.0, 360.0, 0.0));
            line(&[(-1.0, 0.0), (1.0, 0.0)]);
            line(&[(0.0, -1.0), (0.0, 1.0)]);
        }
        G::Concentricity | G::Coaxiality => {
            line(&arc(0.5, 0.0, 360.0, 0.0));
            line(&arc(0.95, 0.0, 360.0, 0.0));
        }
        G::Symmetry => {
            line(&[(-1.0, 0.0), (1.0, 0.0)]);
            for v in [-0.5, 0.5] {
                line(&[(-0.55, v), (0.55, v)]);
            }
        }
        G::CircularRunout => run_out(p, x, y, a, w),
        G::TotalRunout => {
            run_out(p, x - 0.45 * a, y, a, w);
            run_out(p, x + 0.45 * a, y, a, w);
            let feet = [x - 0.98 * a, x + 0.08 * a].map(|x| (x, y + 0.75 * a));
            p.line(&feet, w, BLACK, &[]);
        }
    }
}

/// An arrow rising at about 55°, filled head.
fn run_out(p: &mut Page<'_>, x: f64, y: f64, a: f64, w: f64) {
    let (from, tip) = ((x - 0.53 * a, y + 0.75 * a), (x + 0.53 * a, y - 0.75 * a));
    let len = (tip.0 - from.0).hypot(tip.1 - from.1);
    let (dx, dy) = ((tip.0 - from.0) / len, (tip.1 - from.1) / len);
    let base = (tip.0 - 0.8 * a * dx, tip.1 - 0.8 * a * dy);
    p.line(&[from, base], w, BLACK, &[]);
    let half = 0.24 * a;
    p.fill(
        &[
            tip,
            (base.0 - half * dy, base.1 + half * dx),
            (base.0 + half * dy, base.1 - half * dx),
        ],
        BLACK,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: the feature control frames on NIST's drawings nist_ftc_10_asme1_rb.pdf
    // (view B: Ø0.8 | D | EⓂ-FⓂ-GⓂ, and Ø1Ⓜ | A | B | C) and nist_ctc_02_asme1_rc.pdf.
    #[test]
    fn modifiers_stand_beside_what_they_modify() {
        let text = |s: &str| Piece::Text(s.into());
        let tolerance = |value: &str, modifiers: &str, datums: &str, of: &str| {
            let json = format!(
                r#"{{"characteristic":"position","value":{value},"unit_doubtful":false,"diametral":true,
                "modifiers":[{modifiers}],"datums":[{datums}],"datum_modifiers":[{of}],
                "faces":[],"face_indices":[]}}"#
            );
            compartments(&serde_json::from_str(&json).unwrap())
        };
        let m = r#""MAXIMUM_MATERIAL_REQUIREMENT""#;
        let of = |d: &str| format!(r#"{{"datum":"{d}","modifiers":[{m}]}}"#);
        let each = [of("E"), of("F"), of("G")].join(",");
        assert_eq!(
            tolerance("0.8", "", r#""D","E-F-G""#, &each),
            [
                vec![text(&shown("Ø0.8"))],
                vec![text("D")],
                vec![
                    text("E"),
                    Piece::Circled("M"),
                    text("-F"),
                    Piece::Circled("M"),
                    text("-G"),
                    Piece::Circled("M"),
                ],
            ]
        );
        assert_eq!(
            tolerance("1.0", m, r#""A","B-C""#, ""),
            [
                vec![text(&shown("Ø1")), Piece::Circled("M")],
                vec![text("A")],
                vec![text("B-C")],
            ]
        );
    }
}
