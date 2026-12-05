//! SVG rendering of the lathe half-plane: stock, part, configuration spaces, toolpaths
//! and simulated material. Plain text output, so it works the same natively and in the
//! browser.
//!
//! Drawing conventions follow a lathe drawing: `z` to the right (towards the tailstock),
//! `r` upwards, the part's lower half mirrored below the axis.

use std::fmt::Write as _;

use geo::MultiPolygon;
use intuicam_geom::lathe::Zr;

use crate::path::{MoveKind, Toolpath};

/// One drawable layer.
#[derive(Debug, Clone)]
enum Item {
    Region {
        mp: MultiPolygon<f64>,
        fill: String,
        stroke: String,
        opacity: f64,
        mirror: bool,
    },
    Path {
        path: Toolpath,
        feed: String,
        rapid: String,
    },
    Line {
        pts: Vec<Zr>,
        stroke: String,
        width: f64,
        dash: bool,
    },
    Dot {
        at: Zr,
        color: String,
        radius: f64,
    },
    Label {
        at: Zr,
        text: String,
        color: String,
    },
}

/// A scene in model coordinates (mm).
#[derive(Debug, Clone, Default)]
pub struct Scene {
    items: Vec<Item>,
    title: String,
    legend: Vec<(String, String)>,
    view: Option<(f64, f64, f64, f64)>,
}

impl Scene {
    /// Empty scene with a title.
    #[must_use]
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_string(),
            ..Self::default()
        }
    }

    /// Fixes the visible window `z ∈ [z0, z1]`, `r ∈ [r0, r1]`.
    #[must_use]
    pub fn view(mut self, z0: f64, z1: f64, r0: f64, r1: f64) -> Self {
        self.view = Some((z0, z1, r0, r1));
        self
    }

    /// Adds a filled region; `mirror` also draws it below the axis.
    pub fn region(
        &mut self,
        mp: &MultiPolygon<f64>,
        fill: &str,
        stroke: &str,
        opacity: f64,
        mirror: bool,
    ) -> &mut Self {
        self.items.push(Item::Region {
            mp: mp.clone(),
            fill: fill.into(),
            stroke: stroke.into(),
            opacity,
            mirror,
        });
        self
    }

    /// Adds a toolpath: feed moves solid, rapids dashed.
    pub fn toolpath(&mut self, path: &Toolpath, feed: &str, rapid: &str) -> &mut Self {
        self.items.push(Item::Path {
            path: path.clone(),
            feed: feed.into(),
            rapid: rapid.into(),
        });
        self
    }

    /// Adds a polyline.
    pub fn line(&mut self, pts: &[Zr], stroke: &str, width: f64, dash: bool) -> &mut Self {
        self.items.push(Item::Line {
            pts: pts.to_vec(),
            stroke: stroke.into(),
            width,
            dash,
        });
        self
    }

    /// Adds a dot.
    pub fn dot(&mut self, at: Zr, color: &str, radius: f64) -> &mut Self {
        self.items.push(Item::Dot {
            at,
            color: color.into(),
            radius,
        });
        self
    }

    /// Adds a text label.
    pub fn label(&mut self, at: Zr, text: &str, color: &str) -> &mut Self {
        self.items.push(Item::Label {
            at,
            text: text.into(),
            color: color.into(),
        });
        self
    }

    /// Adds a legend entry.
    pub fn legend(&mut self, color: &str, text: &str) -> &mut Self {
        self.legend.push((color.into(), text.into()));
        self
    }

    fn bounds(&self) -> (f64, f64, f64, f64) {
        if let Some(v) = self.view {
            return v;
        }
        let (mut z0, mut z1, mut r0, mut r1) =
            (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64, f64::NEG_INFINITY);
        let mut eat = |p: Zr, mirror: bool| {
            z0 = z0.min(p.z);
            z1 = z1.max(p.z);
            r1 = r1.max(p.r);
            r0 = r0.min(if mirror { -p.r.abs() } else { p.r });
        };
        for it in &self.items {
            match it {
                Item::Region { mp, mirror, .. } => {
                    for poly in &mp.0 {
                        for c in &poly.exterior().0 {
                            eat(Zr::new(c.x, c.y), *mirror);
                        }
                    }
                }
                Item::Path { path, .. } => {
                    eat(path.start, false);
                    for m in &path.moves {
                        eat(m.to, false);
                    }
                }
                Item::Line { pts, .. } => pts.iter().for_each(|p| eat(*p, false)),
                Item::Dot { at, .. } | Item::Label { at, .. } => eat(*at, false),
            }
        }
        let m = 0.04 * (z1 - z0).max(r1 - r0).max(1.0);
        (z0 - m, z1 + m, r0 - m, r1 + m)
    }

    /// Renders to an SVG document `width` pixels wide.
    #[must_use]
    pub fn to_svg(&self, width: f64) -> String {
        let (z0, z1, r0, r1) = self.bounds();
        let s = width / (z1 - z0);
        let head = 34.0;
        let foot = if self.legend.is_empty() { 8.0 } else { 26.0 };
        let height = (r1 - r0) * s + head + foot;
        let x = |z: f64| (z - z0) * s;
        let y = |r: f64| head + (r1 - r) * s;
        let mut o = String::new();
        let _ = write!(
            o,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.1} {height:.1}" font-family="Helvetica,Arial,sans-serif">"#
        );
        o.push_str(r##"<rect width="100%" height="100%" fill="#fbfbf8"/>"##);
        let _ = write!(
            o,
            r##"<text x="10" y="22" font-size="15" font-weight="600" fill="#222">{}</text>"##,
            esc(&self.title)
        );
        let _ = write!(
            o,
            r#"<defs><clipPath id="c"><rect x="0" y="{head}" width="{width}" height="{}"/></clipPath></defs><g clip-path="url(#c)">"#,
            (r1 - r0) * s
        );
        // axis
        if r0 < 0.0 && r1 > 0.0 {
            let _ = write!(
                o,
                r##"<line x1="0" y1="{0:.2}" x2="{width:.1}" y2="{0:.2}" stroke="#777" stroke-width="0.8" stroke-dasharray="12 3 2 3"/>"##,
                y(0.0)
            );
        }
        let ring_d = |pts: &mut dyn Iterator<Item = (f64, f64)>, flip: f64| -> String {
            let mut d = String::new();
            for (k, (zz, rr)) in pts.enumerate() {
                let _ = write!(
                    d,
                    "{}{:.2},{:.2}",
                    if k == 0 { "M" } else { "L" },
                    x(zz),
                    y(rr * flip)
                );
            }
            d.push('Z');
            d
        };
        for it in &self.items {
            match it {
                Item::Region {
                    mp,
                    fill,
                    stroke,
                    opacity,
                    mirror,
                } => {
                    for flip in if *mirror { vec![1.0, -1.0] } else { vec![1.0] } {
                        let op = if flip < 0.0 { opacity * 0.45 } else { *opacity };
                        let mut d = String::new();
                        for poly in &mp.0 {
                            d += &ring_d(&mut poly.exterior().0.iter().map(|c| (c.x, c.y)), flip);
                            for h in poly.interiors() {
                                d += &ring_d(&mut h.0.iter().map(|c| (c.x, c.y)), flip);
                            }
                        }
                        let _ = write!(
                            o,
                            r#"<path d="{d}" fill="{fill}" fill-opacity="{op:.2}" fill-rule="evenodd" stroke="{stroke}" stroke-width="0.9"/>"#
                        );
                    }
                }
                Item::Path { path, feed, rapid } => {
                    for (a, m) in path.segments() {
                        let (c, dash, w) = match m.kind {
                            MoveKind::Feed { .. } | MoveKind::Thread { .. } => (feed, "", 1.3),
                            MoveKind::Rapid => (rapid, r#" stroke-dasharray="4 3""#, 0.9),
                        };
                        let _ = write!(
                            o,
                            r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{c}" stroke-width="{w}"{dash}/>"#,
                            x(a.z),
                            y(a.r),
                            x(m.to.z),
                            y(m.to.r)
                        );
                    }
                }
                Item::Line {
                    pts,
                    stroke,
                    width,
                    dash,
                } => {
                    let d: Vec<String> = pts
                        .iter()
                        .map(|p| format!("{:.2},{:.2}", x(p.z), y(p.r)))
                        .collect();
                    let da = if *dash {
                        r#" stroke-dasharray="5 3""#
                    } else {
                        ""
                    };
                    let _ = write!(
                        o,
                        r#"<polyline points="{}" fill="none" stroke="{stroke}" stroke-width="{width}"{da}/>"#,
                        d.join(" ")
                    );
                }
                Item::Dot { at, color, radius } => {
                    let _ = write!(
                        o,
                        r#"<circle cx="{:.2}" cy="{:.2}" r="{radius}" fill="{color}"/>"#,
                        x(at.z),
                        y(at.r)
                    );
                }
                Item::Label { at, text, color } => {
                    let _ = write!(
                        o,
                        r#"<text x="{:.2}" y="{:.2}" font-size="11" fill="{color}">{}</text>"#,
                        x(at.z) + 4.0,
                        y(at.r) - 4.0,
                        esc(text)
                    );
                }
            }
        }
        o.push_str("</g>");
        // scale bar: 10 mm
        let bar = 10.0 * s;
        let yb = height - 8.0;
        let _ = write!(
            o,
            r##"<line x1="{:.1}" y1="{yb:.1}" x2="{:.1}" y2="{yb:.1}" stroke="#333" stroke-width="2"/><text x="{:.1}" y="{:.1}" font-size="10" fill="#333">10 mm</text>"##,
            width - bar - 10.0,
            width - 10.0,
            width - bar - 10.0,
            yb - 4.0
        );
        let mut lx = 10.0;
        for (c, t) in &self.legend {
            let _ = write!(
                o,
                r##"<rect x="{lx:.1}" y="{:.1}" width="12" height="10" fill="{c}"/><text x="{:.1}" y="{:.1}" font-size="11" fill="#333">{}</text>"##,
                height - 18.0,
                lx + 16.0,
                height - 9.0,
                esc(t)
            );
            #[allow(clippy::cast_precision_loss)]
            {
                lx += 28.0 + 6.2 * t.chars().count() as f64;
            }
        }
        o.push_str("</svg>");
        o
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
