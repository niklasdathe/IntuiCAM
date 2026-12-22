//! Tolerance frames and datum indicators.
//!
//! The frame is divided as in ISO 1101:2017 (symbol, value, datums) and drawn with the
//! proportions of ISO 7083 for lettering of height `h`: `2·h` high, narrow lines. Both are
//! **unverified** against the texts.

use intuicam_geom::exact::{GeometricCharacteristic as G, GeometricTolerance};

use crate::layout::{shown, BLACK, NARROW};
use crate::pdf::{Anchor, Fonts, Page};

/// The tolerance value; a derived axis on a leader to the surface is marked `Ⓐ`.
fn value(t: &GeometricTolerance) -> (String, bool) {
    let zone = if t.diametral { "Ø" } else { "" };
    let axis = matches!(t.characteristic, G::Coaxiality | G::Concentricity);
    (shown(&format!("{zone}{}", t.value)), axis)
}

/// Widths of the compartments after the symbol.
fn compartments(fonts: &Fonts, h: f64, t: &GeometricTolerance) -> Vec<f64> {
    let (v, axis) = value(t);
    let marked = if axis { 2.1 * h } else { 0.0 };
    std::iter::once(fonts.width(false, h, &v) + marked + h)
        .chain(
            t.datums
                .iter()
                .map(|d| (fonts.width(false, h, d) + h).max(2.0 * h)),
        )
        .collect()
}

/// Width of the frame [`tolerance_frame`] draws.
pub fn width(fonts: &Fonts, h: f64, t: &GeometricTolerance) -> f64 {
    2.0 * h + compartments(fonts, h, t).iter().sum::<f64>()
}

/// Draws the frame with its lower left corner at `(x, y)`.
pub fn tolerance_frame(p: &mut Page<'_>, x: f64, y: f64, h: f64, t: &GeometricTolerance) {
    let (high, top) = (2.0 * h, y - 2.0 * h);
    let line = NARROW * h / 2.5;
    p.frame(x, top, high, high, line, BLACK);
    symbol(p, x + h, y - h, 0.68 * h, line * 1.2, t.characteristic);
    let widths = compartments(p.fonts(), h, t);
    let mut left = x + high;
    for (n, w) in widths.iter().enumerate() {
        p.frame(left, top, *w, high, line, BLACK);
        let base = y - 0.5 * h;
        if n == 0 {
            let (v, axis) = value(t);
            p.text(left + 0.5 * h, base, h, false, Anchor::Start, BLACK, &v);
            if axis {
                let (cx, cy) = (left + w - 1.35 * h, y - h);
                p.circle(cx, cy, 0.8 * h, None, Some(BLACK));
                p.text(
                    cx,
                    cy + 0.37 * h,
                    0.74 * h,
                    false,
                    Anchor::Middle,
                    BLACK,
                    "A",
                );
            }
        } else {
            let mid = left + 0.5 * w;
            p.text(mid, base, h, false, Anchor::Middle, BLACK, &t.datums[n - 1]);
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
    let w = (p.fonts().width(false, h, letter) + h).max(2.0 * h);
    p.frame(x - 0.5 * w, top, w, 2.0 * h, NARROW, BLACK);
    p.text(x, top + 1.5 * h, h, false, Anchor::Middle, BLACK, letter);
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
