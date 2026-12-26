//! An illustration as an SVG document: for the gallery (`intuicam tips`), the docs and
//! the tests. Plain text, so it works the same natively and in the browser.

use std::fmt::Write as _;

use intuicam_geom::lathe::Zr;

use crate::{Illustration, Item, Panel, Role};

/// Colours for the roles, as CSS colours.
pub type Palette = fn(Role) -> &'static str;

/// The shared light theme's view colours (`intuicam-theme`, light `view` table).
#[must_use]
pub fn light(role: Role) -> &'static str {
    match role {
        Role::Stock => "#e2e6ec",
        Role::Part => "#a0b9dc",
        Role::Leftover => "#f6c98a",
        Role::Feed => "#146edc",
        Role::Rapid => "#dc3c3c",
        Role::Finish => "#e68c14",
        Role::Ink => "#505050",
        Role::Chuck => "#919191",
    }
}

/// Maps a panel's model window onto a `w × h` box: one scale for `z` and for `r` (times
/// the panel's exaggeration), centred.
#[derive(Debug, Clone, Copy)]
pub struct Fit {
    scale: f64,
    exaggerate: f64,
    ox: f64,
    oy: f64,
    z0: f64,
    r0: f64,
    h: f64,
}

impl Fit {
    /// The fit of `p` into a `w × h` box.
    #[must_use]
    pub fn new(p: &Panel, w: f64, h: f64) -> Self {
        let dz = p.z.1 - p.z.0;
        let dr = (p.r.1 - p.r.0) * p.exaggerate;
        let scale = (w / dz).min(h / dr);
        Self {
            scale,
            exaggerate: p.exaggerate,
            ox: (w - dz * scale) / 2.0,
            oy: (h - dr * scale) / 2.0,
            z0: p.z.0,
            r0: p.r.0,
            h,
        }
    }

    /// Box coordinates (`y` down) of model point `q`.
    #[must_use]
    pub fn at(&self, q: Zr) -> (f64, f64) {
        (
            self.ox + (q.z - self.z0) * self.scale,
            self.h - self.oy - (q.r - self.r0) * self.exaggerate * self.scale,
        )
    }
}

fn path(fit: &Fit, pts: &[Zr], close: bool) -> String {
    let mut d = String::new();
    for (i, q) in pts.iter().enumerate() {
        let (x, y) = fit.at(*q);
        let _ = write!(d, "{}{x:.2},{y:.2} ", if i == 0 { 'M' } else { 'L' });
    }
    if close {
        d.push('Z');
    }
    d
}

/// The panel as SVG elements in a `w × h` box at the origin.
#[must_use]
pub fn panel(p: &Panel, w: f64, h: f64, c: Palette) -> String {
    let fit = Fit::new(p, w, h);
    let mut s = format!(
        r##"<rect width="{w}" height="{h}" fill="#f8f9fb"/><clipPath id="c"><rect width="{w}" height="{h}"/></clipPath><g clip-path="url(#c)">"##
    );
    for item in &p.items {
        match item {
            Item::Region {
                rings,
                role,
                outline,
            } => {
                for ring in rings {
                    let stroke = if *outline { "#6f8fbf" } else { "none" };
                    let _ = write!(
                        s,
                        r#"<path d="{}" fill="{}" stroke="{stroke}"/>"#,
                        path(&fit, ring, true),
                        c(*role)
                    );
                }
            }
            Item::Line { pts, role, width } => {
                let _ = write!(
                    s,
                    r#"<path d="{}" fill="none" stroke="{}" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"/>"#,
                    path(&fit, pts, false),
                    c(*role)
                );
            }
            Item::Dim { a, b, label } => {
                let (x0, y0) = fit.at(*a);
                let (x1, y1) = fit.at(*b);
                let ink = c(Role::Ink);
                // a dimension along z has its value centred above it, one along r beside it
                let (tx, ty, anchor) = if (x1 - x0).abs() > (y1 - y0).abs() {
                    ((x0 + x1) / 2.0, y0.min(y1) - 4.0, "middle")
                } else {
                    (x0.max(x1) + 5.0, y0.min(y1) - 3.0, "start")
                };
                let _ = write!(
                    s,
                    r#"<line x1="{x0:.2}" y1="{y0:.2}" x2="{x1:.2}" y2="{y1:.2}" stroke="{ink}" stroke-width="1.2" marker-start="url(#a)" marker-end="url(#a)"/><text x="{tx:.2}" y="{ty:.2}" font-size="11" text-anchor="{anchor}" fill="{ink}">{label}</text>"#
                );
            }
        }
    }
    s.push_str("</g>");
    s
}

/// The whole illustration: panels side by side, each `w × h`, captions under them, the
/// note at the bottom.
#[must_use]
pub fn render(ill: &Illustration, w: f64, h: f64, c: Palette) -> String {
    let gap = 12.0;
    let n = ill.panels.len().max(1) as f64;
    let width = n * w + (n - 1.0) * gap;
    let height = h + 40.0;
    let ink = c(Role::Ink);
    let mut s = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="sans-serif">"#
    );
    let _ = write!(
        s,
        r#"<defs><marker id="a" viewBox="0 0 10 10" refX="5" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="{ink}"/></marker></defs>"#
    );
    for (i, p) in ill.panels.iter().enumerate() {
        let x = i as f64 * (w + gap);
        let _ = write!(
            s,
            r#"<g transform="translate({x},0)">{}<text x="{:.1}" y="{:.1}" font-size="12" text-anchor="middle" fill="{ink}">{}</text></g>"#,
            panel(p, w, h, c)
                .replace("id=\"c\"", &format!("id=\"c{i}\""))
                .replace("url(#c)", &format!("url(#c{i})")),
            w / 2.0,
            h + 15.0,
            p.caption
        );
    }
    let _ = write!(
        s,
        r#"<text x="0" y="{:.1}" font-size="10" fill="{ink}">{}</text></svg>"#,
        h + 34.0,
        ill.note
    );
    s
}
