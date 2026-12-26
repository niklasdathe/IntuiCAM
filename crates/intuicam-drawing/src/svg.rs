//! The drawing as SVG (W3C SVG 1.1), one user unit per millimetre.

use std::fmt::Write;

use crate::lettering::Step;
use crate::{glyphs, text_width, Anchor, Drawing, Element, Point, Role, Shape};

/// A length with a millionth of a millimetre, without trailing zeros.
fn n(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

fn escaped(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            // not allowed in XML 1.0
            c if c.is_control() => " ".into(),
            c => c.to_string(),
        })
        .collect()
}

/// Class of an element, for style sheets and layers.
fn class(role: Role) -> &'static str {
    match role {
        Role::Frame => "frame",
        Role::GridReference => "grid-reference",
        Role::CentringMark => "centring-mark",
        Role::TitleBlock => "title-block",
        Role::ProjectionSymbol => "projection-symbol",
        Role::Outline { .. } => "outline",
        Role::HiddenOutline { .. } => "hidden-outline",
        Role::Edge => "edge",
        Role::HiddenEdge => "hidden-edge",
        Role::Axis => "axis",
        Role::Hatching => "hatching",
        Role::ThreadCrest => "thread-crest",
        Role::ThreadRoot => "thread-root",
        Role::ThreadLimit => "thread-limit",
    }
}

impl Drawing {
    /// The drawing as an SVG document named `title`.
    #[must_use]
    pub fn to_svg(&self, title: &str) -> String {
        let (w, h) = self.sheet.trimmed();
        let mut s = String::new();
        let _ = writeln!(
            s,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"{w}mm\" \
             height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n<title>{}</title>\n\
             <rect width=\"{w}\" height=\"{h}\" fill=\"white\"/>\n\
             <g fill=\"none\" stroke=\"black\" stroke-linejoin=\"round\">",
            escaped(title)
        );
        for e in &self.elements {
            element(&mut s, e, h);
        }
        s.push_str("</g>\n</svg>\n");
        s
    }
}

fn element(s: &mut String, e: &Element, sheet_height: f64) {
    let p = |q: Point| format!("{} {}", n(q.0), n(sheet_height - q.1));
    let head = format!(
        "class=\"{}\" stroke-width=\"{}\"",
        class(e.role),
        n(e.stroke.width)
    );
    let (path, length) = match &e.shape {
        Shape::Line { a, b } => {
            let l = (b.0 - a.0).hypot(b.1 - a.1);
            (format!("M{}L{}", p(*a), p(*b)), l)
        }
        Shape::Arc {
            a,
            b,
            centre,
            radius,
            ccw,
        } => {
            let angle = |q: &Point| (q.1 - centre.1).atan2(q.0 - centre.0);
            let (from, to) = if *ccw { (a, b) } else { (b, a) };
            let sweep = (angle(to) - angle(from)).rem_euclid(std::f64::consts::TAU);
            let r = n(*radius);
            let large = u8::from(sweep > std::f64::consts::PI);
            // y points down in SVG, so a counter-clockwise arc has the sweep flag 0
            let flag = u8::from(!ccw);
            let d = format!("M{}A{r} {r} 0 {large} {flag} {}", p(*a), p(*b));
            (d, sweep * radius)
        }
        Shape::Circle { centre, radius } => {
            let _ = writeln!(
                s,
                "<circle {head} cx=\"{}\" cy=\"{}\" r=\"{}\"/>",
                n(centre.0),
                n(sheet_height - centre.1),
                n(*radius)
            );
            return;
        }
        Shape::Text {
            at,
            height,
            anchor,
            text,
        } => {
            let _ = writeln!(
                s,
                "<g {head} stroke-linecap=\"round\"><title>{}</title><path d=\"{}\"/></g>",
                escaped(text),
                lettered(*at, *height, *anchor, text, &p)
            );
            return;
        }
    };
    // outlines meet in their corners with round ends; dashes have the lengths of Table 4
    let dashes = e.stroke.dashes(length);
    let ends = if dashes.is_empty() {
        " stroke-linecap=\"round\"".to_string()
    } else {
        let list: Vec<String> = dashes.iter().map(|d| n(*d)).collect();
        format!(" stroke-dasharray=\"{}\"", list.join(" "))
    };
    let _ = writeln!(s, "<path {head}{ends} d=\"{path}\"/>");
}

/// The strokes of a line of lettering.
fn lettered(
    at: Point,
    height: f64,
    anchor: Anchor,
    text: &str,
    p: &dyn Fn(Point) -> String,
) -> String {
    let u = height / 10.0;
    let mut x = match anchor {
        Anchor::Start => at.0,
        Anchor::Middle => at.0 - 0.5 * text_width(height, text),
    };
    let mut d = String::new();
    for g in glyphs(text) {
        let q = |v: (f64, f64)| p((x + u * v.0, at.1 + u * v.1));
        for (start, steps) in &g.strokes {
            let _ = write!(d, "M{}", q(*start));
            for step in steps {
                let _ = match step {
                    Step::Line(b) => write!(d, "L{}", q(*b)),
                    Step::Curve(c1, c2, b) => write!(d, "C{} {} {}", q(*c1), q(*c2), q(*b)),
                };
            }
        }
        x += u * g.advance();
    }
    d
}
