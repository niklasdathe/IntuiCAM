//! Lettering of technical drawings: ISO 3098, type B, vertical.
//!
//! Type B has lines a tenth as wide as a capital is high (`d = h/10`),
//! `2/10·h` between characters and `6/10·h` between words (ISO 3098-1:1974
//! Table 2). The characters are our own
//! centrelines on the grid of ISO 3098-2:2000 clause 4, in `lettering.txt`; what the
//! standard does not show is marked there.

use std::sync::LazyLock;

/// Line width, in tenths of the height.
pub const LINE: f64 = 1.0;
/// Space between two characters, in tenths of the height.
pub const SPACE: f64 = 2.0;

/// Control distance of a cubic curve for a quarter circle, relative to its radius.
const QUARTER: f64 = 0.5523;

type Point = (f64, f64);

/// A piece of a stroke, from the end of the one before.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Line(Point),
    Curve(Point, Point, Point),
}

/// A character; lengths in tenths of the height, `y` upwards from the baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub c: char,
    /// Width over the lines.
    pub width: f64,
    pub strokes: Vec<(Point, Vec<Step>)>,
}

impl Glyph {
    /// From its left edge to that of the next character.
    pub fn advance(&self) -> f64 {
        self.width + SPACE
    }

    fn parse(line: &str) -> Option<Self> {
        // the character first: it may be any but the separator
        let c = line.chars().next()?;
        let (width, strokes) = line[c.len_utf8()..].strip_prefix('|')?.split_once('|')?;
        let strokes = strokes
            .split(';')
            .filter(|s| !s.trim().is_empty())
            .map(stroke)
            .collect::<Option<_>>()?;
        Some(Self {
            c,
            width: width.parse().ok()?,
            strokes,
        })
    }
}

fn stroke(s: &str) -> Option<(Point, Vec<Step>)> {
    fn point<'a>(t: &mut impl Iterator<Item = &'a str>) -> Option<Point> {
        Some((t.next()?.parse().ok()?, t.next()?.parse().ok()?))
    }
    let mut t = s.split_whitespace().peekable();
    let start = point(&mut t)?;
    let (mut at, mut steps) = (start, Vec::new());
    while let Some(&kind) = t.peek() {
        let curved = matches!(kind, "h" | "v" | "c");
        if curved {
            t.next();
        }
        let step = if kind == "c" {
            Step::Curve(point(&mut t)?, point(&mut t)?, point(&mut t)?)
        } else {
            let to = point(&mut t)?;
            let (dx, dy) = (QUARTER * (to.0 - at.0), QUARTER * (to.1 - at.1));
            match kind {
                "h" => Step::Curve((at.0 + dx, at.1), (to.0, to.1 - dy), to),
                "v" => Step::Curve((at.0, at.1 + dy), (to.0 - dx, to.1), to),
                _ => Step::Line(to),
            }
        };
        at = match step {
            Step::Line(p) | Step::Curve(_, _, p) => p,
        };
        steps.push(step);
    }
    Some((start, steps))
}

/// Every character, in the order of `lettering.txt`.
pub static GLYPHS: LazyLock<Vec<Glyph>> = LazyLock::new(|| {
    include_str!("lettering.txt")
        .lines()
        .filter(|l| !l.starts_with("//"))
        .map(|l| Glyph::parse(l).unwrap_or_else(|| panic!("bundled lettering: {l}")))
        .collect()
});

/// The place of `c` in [`GLYPHS`].
pub fn index(c: char) -> Option<usize> {
    GLYPHS.iter().position(|g| g.c == c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyph(c: char) -> &'static Glyph {
        &GLYPHS[index(c).unwrap_or_else(|| panic!("no {c}"))]
    }

    /// Extent over the lines: left, bottom, right, top. Curves are sampled.
    fn extent(g: &Glyph) -> [f64; 4] {
        let mut e = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let mut add = |p: Point| {
            let r = 0.5 * LINE;
            e = [
                e[0].min(p.0 - r),
                e[1].min(p.1 - r),
                e[2].max(p.0 + r),
                e[3].max(p.1 + r),
            ];
        };
        for (start, steps) in &g.strokes {
            add(*start);
            let mut at = *start;
            for s in steps {
                match *s {
                    Step::Line(p) => at = p,
                    Step::Curve(a, b, p) => {
                        for i in 1..32 {
                            let t = f64::from(i) / 32.0;
                            let u = 1.0 - t;
                            let mix = |k: fn(Point) -> f64| {
                                u.powi(3) * k(at)
                                    + 3.0 * u * u * t * k(a)
                                    + 3.0 * u * t * t * k(b)
                                    + t.powi(3) * k(p)
                            };
                            add((mix(|p| p.0), mix(|p| p.1)));
                        }
                        at = p;
                    }
                }
                add(at);
            }
        }
        e
    }

    // Reference: ISO 3098-1:1974 Table 2 (type B): capitals 10/10 h high, lower-case letters
    // 7/10 h without stem or tail. The figure of ISO 3098-2:2000 clause 4: which letters
    // have one, and tails 3/10 h under the baseline.
    #[test]
    fn characters_have_the_heights_of_type_b() {
        let heights = |set: &str, bottom: f64, top: f64| {
            for c in set.chars() {
                let e = extent(glyph(c));
                assert!((e[1] - bottom).abs() < 0.02, "{c}: {e:?}");
                assert!((e[3] - top).abs() < 0.02, "{c}: {e:?}");
            }
        };
        heights("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789", 0.0, 10.0);
        heights("acemnorsuvwxz", 0.0, 7.0);
        heights("bdfhiklt", 0.0, 10.0);
        heights("gpqy", -3.0, 7.0);
        heights("j", -3.0, 10.0);
    }

    // Reference: ISO 3098-1:1974 Table 2 (type B): 2/10 h between characters, 6/10 h between
    // words. The spacing holds only if every outline fills its width.
    #[test]
    fn characters_and_words_are_spaced_as_type_b() {
        for g in GLYPHS.iter().filter(|g| !g.strokes.is_empty()) {
            let e = extent(g);
            assert!(e[0].abs() < 0.07, "{}: {e:?}", g.c);
            assert!((e[2] - g.width).abs() < 0.07, "{}: {e:?}", g.c);
        }
        assert!((SPACE - 2.0).abs() < 1e-12);
        assert!((SPACE + glyph(' ').advance() - 6.0).abs() < 1e-12);
    }

    // Reference: ISO 129-1:2018 §4.1.1, §4.1.7 and §7 (decimal comma, minus sign, Ø), ISO 965-1
    // (thread designations) and ISO 286-1 (tolerance classes): what a dimension is made of.
    #[test]
    fn every_character_of_a_dimension_is_lettered() {
        for label in [
            "Ø20 h6",
            "Ø30 ±0,2",
            "−0,013",
            "+0,021",
            "M24×1,5-6H",
            "≤ 0,0025",
            "1:2",
        ] {
            assert!(label.chars().all(|c| index(c).is_some()), "{label}");
        }
    }

    #[test]
    fn no_character_is_listed_twice() {
        for (n, g) in GLYPHS.iter().enumerate() {
            assert_eq!(index(g.c), Some(n), "{}", g.c);
        }
    }
}
