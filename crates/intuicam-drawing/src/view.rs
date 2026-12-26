//! The main view of a turned part on the sheet.
//!
//! The axis lies horizontal with the front face on the right, as the part sits in the lathe
//! (ISO 841). A part without a bore is shown from outside; one with a bore or a groove in its face
//! in half section, outside above the axis and cut below it (ISO 128-3:2022; which half is
//! cut is **unverified** against the text). Between the halves stands only the axis.

use intuicam_geom::exact::{ExactSection, SectionShape};
use intuicam_geom::lathe::Zr;

use crate::line::{LineGroup, Stroke, MIN_SPACING};
use crate::outline::{without, Half, Meridian, Radii};
use crate::sheet::Scale;
use crate::{title_block, Drawing, Element, Point, Role, Shape};

/// Distance of the hatching lines (mm). No standard fixes it; it is halved on a part under
/// [`SMALL`] mm high on the sheet.
const HATCHING: f64 = 2.5;
const SMALL: f64 = 25.0;
/// How far the axis runs past the part (mm).
const PAST: f64 = 4.0;
/// Chords of arcs in the border of the hatching stay within this of them (mm on the sheet).
const CHORD: f64 = 0.01;
/// Offset of the hatching from the corner of the sheet, so that no line runs exactly through
/// a corner of a part with round sizes.
const PHASE: f64 = 0.012_345_67;

/// Which way the part is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Representation {
    /// From outside, or in half section when something is not seen from there.
    #[default]
    Auto,
    /// From outside.
    Outside,
    /// From outside, with what is hidden in dashed lines.
    OutsideWithHidden,
    /// Outside above the axis, cut below it.
    HalfSection,
    /// Cut along the axis on both sides.
    Section,
}

/// Whether a thread is on a shaft or in a bore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadSide {
    /// On a shaft.
    External,
    /// In a bore.
    Internal,
}

/// A thread to show (ISO 6410-1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thread {
    /// On a shaft or in a bore.
    pub side: ThreadSide,
    /// Major diameter (mm).
    pub major: f64,
    /// Minor diameter (mm).
    pub minor: f64,
    /// Stretch with the full depth of thread, along `z`.
    pub z: [f64; 2],
}

/// How to place the view.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewOptions {
    /// Which way the part is shown.
    pub representation: Representation,
    /// The scale; without one the largest recommended scale that fits.
    pub scale: Option<Scale>,
    /// Space kept free around the part for its dimensions (mm on the sheet).
    pub clearance: f64,
    /// Threads on the part.
    pub threads: Vec<Thread>,
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            representation: Representation::Auto,
            scale: None,
            clearance: 20.0,
            threads: Vec::new(),
        }
    }
}

/// Where the part is on the sheet, and what of it is not there.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// The scale.
    pub scale: Scale,
    /// Where `z = 0`, `r = 0` of the part is on the sheet.
    pub origin: Point,
    /// How it is shown, never [`Representation::Auto`].
    pub representation: Representation,
    /// Faces that are not turned, by index: cross holes, flats. They are not drawn.
    pub not_drawn: Vec<usize>,
}

impl View {
    /// The point of the part at a point of the sheet; `r` is negative below the axis.
    #[must_use]
    pub fn part(&self, p: Point) -> Zr {
        let k = self.scale.factor();
        Zr::new((p.0 - self.origin.0) / k, (p.1 - self.origin.1) / k)
    }
}

/// Why a part cannot be drawn.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ViewError {
    /// Nothing turned in the section.
    #[error("the part has no exact section")]
    NoSection,
    /// The section does not close.
    #[error("the section of the part is open at z {z:.3}, r {r:.3}")]
    Open {
        /// Along the axis.
        z: f64,
        /// From the axis.
        r: f64,
    },
    /// Too large for every scale.
    #[error("the part does not fit the sheet at any recommended scale")]
    TooLarge,
    /// The given scale does not fit.
    #[error("the part does not fit the sheet at {0}")]
    ScaleTooLarge(Scale),
    /// A thread is not on the part, or its sizes make no sense.
    #[error("thread {0} is not on the part")]
    NoThread(usize),
}

/// One half of the view being drawn.
struct Side<'a> {
    d: &'a mut Drawing,
    origin: Point,
    k: f64,
    /// 1 above the axis, -1 below.
    up: f64,
    lines: LineGroup,
}

impl Side<'_> {
    fn at(&self, p: Zr) -> Point {
        (
            self.origin.0 + self.k * p.z,
            self.origin.1 + self.up * self.k * p.r,
        )
    }

    fn shape(&mut self, role: Role, stroke: Stroke, s: &SectionShape) {
        let shape = match *s {
            SectionShape::Line { a, b } => Shape::Line {
                a: self.at(a),
                b: self.at(b),
            },
            SectionShape::Arc {
                a,
                b,
                centre,
                radius,
                ccw,
            } => Shape::Arc {
                a: self.at(a),
                b: self.at(b),
                centre: self.at(centre),
                radius: self.k * radius,
                ccw: ccw == (self.up > 0.0),
            },
        };
        self.d.elements.push(Element {
            role,
            stroke,
            shape,
        });
    }

    fn line(&mut self, role: Role, stroke: Stroke, a: Zr, b: Zr) {
        self.shape(role, stroke, &SectionShape::Line { a, b });
    }

    fn hatch(&mut self, border: &[(Zr, Zr)], pitch: f64) {
        let border: Vec<(Point, Point)> = border
            .iter()
            .map(|(a, b)| (self.at(*a), self.at(*b)))
            .collect();
        for (a, b) in hatching(&border, pitch) {
            self.d.line(Role::Hatching, self.lines.thin(), a, b);
        }
    }
}

/// Lines at 45° inside a closed border, `pitch` apart. Their place depends on the sheet
/// alone, so that neighbouring borders share them.
fn hatching(border: &[(Point, Point)], pitch: f64) -> Vec<(Point, Point)> {
    // a line has one value of y - x
    let step = pitch * std::f64::consts::SQRT_2;
    let values = || border.iter().flat_map(|(a, b)| [a.1 - a.0, b.1 - b.0]);
    let lo = values().fold(f64::INFINITY, f64::min);
    let hi = values().fold(f64::NEG_INFINITY, f64::max);
    let mut out = Vec::new();
    let mut c = ((lo - PHASE) / step).ceil() * step + PHASE;
    while c < hi {
        let mut xs: Vec<f64> = Vec::new();
        for (a, b) in border {
            let (sa, sb) = (a.1 - a.0 - c, b.1 - b.0 - c);
            if (sa < 0.0) != (sb < 0.0) {
                xs.push(a.0 + (b.0 - a.0) * sa / (sa - sb));
            }
        }
        xs.sort_by(f64::total_cmp);
        for w in xs.chunks_exact(2).filter(|w| w[1] - w[0] > 1e-6) {
            out.push(((w[0], w[0] + c), (w[1], w[1] + c)));
        }
        c += step;
    }
    out
}

/// A thread as it is drawn.
struct Drawn {
    side: ThreadSide,
    z: Radii,
    /// Radii on the drawing: the modelled one is true, the other at the distance ISO 6410-1
    /// §3.2.1 asks for.
    crest: f64,
    root: f64,
    /// Whether the model has the crest.
    crest_modelled: bool,
}

impl Drawn {
    fn new(t: &Thread, m: &Meridian, k: f64, lines: LineGroup) -> Option<Self> {
        let z = (t.z[0].min(t.z[1]), t.z[0].max(t.z[1]));
        let (lo, hi) = m.extent();
        let on = z.0 >= lo - 1e-6 && z.1 <= hi + 1e-6 && z.1 > z.0;
        let external = t.side == ThreadSide::External;
        let modelled = m.surface(0.5 * (z.0 + z.1), external)?;
        let (major, minor) = (0.5 * t.major, 0.5 * t.minor);
        // the modelled surface is the crest or the root, give or take the allowances
        let depth = major - minor;
        let near = depth > 0.0 && modelled > minor - depth && modelled < major + depth;
        if !on || !near {
            return None;
        }
        // the depth of the thread, but no less than two wide lines or 0.7 mm (§3.2.1)
        let gap = depth.max((2.0 * lines.wide).max(MIN_SPACING) / k);
        let outer = (major - modelled).abs() < (modelled - minor).abs();
        let (crest, root) = match (external, outer) {
            (true, true) => (modelled, modelled - gap),
            (true, false) => (modelled + gap, modelled),
            (false, true) => (modelled - gap, modelled),
            (false, false) => (modelled, modelled + gap),
        };
        Some(Self {
            side: t.side,
            z,
            crest,
            root,
            crest_modelled: outer == external,
        })
    }

    /// Where along the thread the root lies in the material: not over a chamfer that goes
    /// deeper than the thread.
    fn root_stretch(&self, m: &Meridian) -> Radii {
        if !self.crest_modelled {
            return self.z;
        }
        let external = self.side == ThreadSide::External;
        let inside = |z: f64| {
            m.surface(z, external)
                .is_some_and(|r| (r > self.root) == external)
        };
        let middle = 0.5 * (self.z.0 + self.z.1);
        let end = |far: f64| {
            // the first station from the middle where the root is in the open
            let mut stations: Vec<f64> = m
                .stations()
                .iter()
                .copied()
                .filter(|z| {
                    (z - middle) * (far - middle) > 0.0 && (z - middle).abs() < (far - middle).abs()
                })
                .collect();
            stations.push(far);
            stations.sort_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()));
            let mut good = middle;
            for z in stations {
                // just before the station, where a face may stand
                let before = z - (z - good) * 1e-9;
                if inside(before) {
                    good = z;
                    continue;
                }
                let (mut a, mut b) = (good, before);
                for _ in 0..60 {
                    let c = 0.5 * (a + b);
                    if inside(c) {
                        a = c;
                    } else {
                        b = c;
                    }
                }
                return a;
            }
            far
        };
        (end(self.z.0), end(self.z.1))
    }
}

/// Splits a visible piece into what lies on the root of a thread and the rest.
fn on_root(s: &SectionShape, threads: &[Drawn]) -> (Vec<SectionShape>, Vec<SectionShape>) {
    let SectionShape::Line { a, b } = *s else {
        return (Vec::new(), vec![*s]);
    };
    if (a.r - b.r).abs() > 1e-6 {
        return (Vec::new(), vec![*s]);
    }
    let whole = (a.z.min(b.z), a.z.max(b.z));
    let cuts: Vec<Radii> = threads
        .iter()
        .filter(|t| !t.crest_modelled && (t.root - a.r).abs() < 1e-6)
        .map(|t| t.z)
        .collect();
    let line = |v: &(f64, f64)| SectionShape::Line {
        a: Zr::new(v.0, a.r),
        b: Zr::new(v.1, a.r),
    };
    let rest = without(&[whole], &cuts);
    let root = without(&[whole], &rest);
    if root.is_empty() {
        return (Vec::new(), vec![*s]);
    }
    (
        root.iter().map(line).collect(),
        rest.iter().map(line).collect(),
    )
}

impl Drawing {
    /// Puts the main view of the part with this exact section on the sheet, in the middle of
    /// the space over the title block. The section is in setup coordinates (ISO 841: `z`
    /// grows towards the front face, which comes to lie on the right). Take the one the
    /// analysis of the part keeps: that has been compared with the part's mesh.
    ///
    /// # Errors
    /// When the section is empty or open, the part does not fit, or a thread is not on it.
    pub fn main_view(
        &mut self,
        section: &ExactSection,
        options: &ViewOptions,
    ) -> Result<View, ViewError> {
        let m = Meridian::new(section)?;
        let lines = self.sheet.line_group();
        let ((x0, y0), (x1, y1)) = self.sheet.drawing_space();
        let y0 = y0 + title_block::HEIGHT + title_block::NOTES;
        let (back, front) = m.extent();
        let (length, height) = (front - back, 2.0 * m.radius());
        let room = (
            x1 - x0 - 2.0 * options.clearance,
            y1 - y0 - 2.0 * options.clearance,
        );
        let scale = match options.scale {
            Some(s) => {
                let k = s.factor();
                let fits = k * length <= x1 - x0 && k * height <= y1 - y0;
                fits.then_some(s).ok_or(ViewError::ScaleTooLarge(s))?
            }
            None => Scale::largest(length, height, room).ok_or(ViewError::TooLarge)?,
        };
        let k = scale.factor();
        let origin = (0.5 * (x0 + x1) - 0.5 * k * (back + front), 0.5 * (y0 + y1));
        let threads = options
            .threads
            .iter()
            .enumerate()
            .map(|(i, t)| Drawn::new(t, &m, k, lines).ok_or(ViewError::NoThread(i)))
            .collect::<Result<Vec<_>, _>>()?;

        use Representation as R;
        let representation = match options.representation {
            R::Auto if m.has_inside() => R::HalfSection,
            R::Auto => R::Outside,
            r => r,
        };
        let pitch = if k * height < SMALL {
            0.5 * HATCHING
        } else {
            HATCHING
        };
        for up in [1.0, -1.0] {
            let cut = match representation {
                R::Section => true,
                R::HalfSection => up < 0.0,
                _ => false,
            };
            let mut side = Side {
                d: &mut *self,
                origin,
                k,
                up,
                lines,
            };
            if cut {
                side.hatch(&m.border(CHORD / k), pitch);
            }
            let hidden = representation == R::OutsideWithHidden;
            let half = if cut { m.cut() } else { m.outside(hidden) };
            draw_half(&mut side, &half, &threads);
            for t in &threads {
                let inside = t.side == ThreadSide::Internal;
                if cut || !inside {
                    draw_thread(&mut side, t, &m, &half, cut, pitch);
                } else if hidden {
                    draw_hidden_thread(&mut side, t);
                }
            }
        }
        let k_back = origin.0 + k * back - PAST;
        let k_front = origin.0 + k * front + PAST;
        self.line(
            Role::Axis,
            lines.axis(),
            (k_back, origin.1),
            (k_front, origin.1),
        );
        Ok(View {
            scale,
            origin,
            representation,
            not_drawn: section.not_of_revolution.clone(),
        })
    }
}

fn draw_half(side: &mut Side<'_>, half: &Half, threads: &[Drawn]) {
    let g = side.lines;
    for (piece, s) in &half.hidden {
        let role = Role::HiddenOutline { piece: *piece };
        side.shape(role, g.hidden(), s);
    }
    for e in &half.hidden_edges {
        let (a, b) = (Zr::new(e.z, e.radii.0), Zr::new(e.z, e.radii.1));
        side.line(Role::HiddenEdge, g.hidden(), a, b);
    }
    for (piece, s) in &half.visible {
        let (root, rest) = on_root(s, threads);
        for s in &root {
            side.shape(Role::ThreadRoot, g.thin(), s);
        }
        for s in &rest {
            side.shape(Role::Outline { piece: *piece }, g.outline(), s);
        }
    }
    for e in &half.edges {
        let (a, b) = (Zr::new(e.z, e.radii.0), Zr::new(e.z, e.radii.1));
        side.line(Role::Edge, g.outline(), a, b);
    }
}

/// A visible thread (ISO 6410-1:1993 §3.2.1, §3.2.4, §3.2.5).
fn draw_thread(side: &mut Side<'_>, t: &Drawn, m: &Meridian, half: &Half, cut: bool, pitch: f64) {
    let g = side.lines;
    let (z0, z1) = t.z;
    if t.crest_modelled {
        let (a, b) = t.root_stretch(m);
        side.line(
            Role::ThreadRoot,
            g.thin(),
            Zr::new(a, t.root),
            Zr::new(b, t.root),
        );
    } else {
        let (a, b) = (Zr::new(z0, t.crest), Zr::new(z1, t.crest));
        side.line(Role::ThreadCrest, g.outline(), a, b);
        if cut {
            // hatched up to the crest
            let (c, d) = (Zr::new(z1, t.root), Zr::new(z0, t.root));
            side.hatch(&[(a, b), (b, c), (c, d), (d, a)], pitch);
        }
    }
    // the end of the full depth: across the thread, up to its major diameter; in the cut of
    // a shaft only over the thread itself, there is material below
    let across = match (t.side, cut) {
        (ThreadSide::External, true) => (t.root, t.crest),
        (ThreadSide::External, false) => (0.0, t.crest),
        (ThreadSide::Internal, _) => (0.0, t.root),
    };
    for (z, into) in [(z0, 1e-6), (z1, -1e-6)] {
        // not in the open beside a chamfer
        let there = m.surface(z + into, t.side == ThreadSide::External);
        let across = match (t.side, there) {
            (ThreadSide::External, Some(r)) if t.crest_modelled => (across.0, across.1.min(r)),
            _ => across,
        };
        let drawn: Vec<Radii> = half
            .visible
            .iter()
            .filter_map(|(_, s)| match s {
                SectionShape::Line { a, b } if (a.z - z).abs() < 1e-5 && (b.z - z).abs() < 1e-5 => {
                    Some((a.r.min(b.r), a.r.max(b.r)))
                }
                _ => None,
            })
            .chain(
                half.edges
                    .iter()
                    .filter(|e| (e.z - z).abs() < 1e-5)
                    .map(|e| e.radii),
            )
            .collect();
        for r in without(&[across], &drawn) {
            side.line(
                Role::ThreadLimit,
                g.outline(),
                Zr::new(z, r.0),
                Zr::new(z, r.1),
            );
        }
    }
}

/// A hidden thread: crest and root dashed and narrow (§3.2.3). The one the model has is
/// there already.
fn draw_hidden_thread(side: &mut Side<'_>, t: &Drawn) {
    let (role, r) = if t.crest_modelled {
        (Role::ThreadRoot, t.root)
    } else {
        (Role::ThreadCrest, t.crest)
    };
    let stroke = side.lines.hidden();
    side.line(role, stroke, Zr::new(t.z.0, r), Zr::new(t.z.1, r));
}
