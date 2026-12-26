//! Technical drawing of a turned part, derived from its exact section.
//!
//! [`Drawing`] is a list of typed elements in sheet millimetres (origin at the lower left
//! corner of the trimmed sheet, `y` upwards): lines and arcs with an ISO 128-2 type and
//! width, and ISO 3098 lettering. [`sheet`] puts the frame, [`title_block`] the title block,
//! [`view`] the part on it, [`svg`] writes it out.
//!
//! | Element | Standard | Text read |
//! |---|---|---|
//! | sheet, frame, grid reference, centring marks | ISO 5457:1999 + Amd 1:2010 | yes |
//! | title block fields | ISO 7200:2004 clauses 4 and 5 | up to 5.3.7 |
//! | line types, widths, dashes | ISO 128-2:2022 clauses 4 to 6 | yes; Annexes A and D not |
//! | view and half section, hatching | ISO 128-3:2022 | no: **unverified** |
//! | scales | ISO 5455:1979 clause 5 | yes |
//! | projection symbol | ISO 5456-2:1996 Figure 4 | figure; Annex A not |
//! | threads | ISO 6410-1:1993 clause 3.2 | yes |
//! | lettering | ISO 3098-1:1974, ISO 3098-2:2000 type B | yes |
//!
//! "Read" means the publisher's preview of the text. No text or table of a standard is in
//! this repository.
//!
//! Not drawn yet (`docs/plans/drawing-export.md`): dimensions, tolerances, surface and edge
//! symbols, and features that are not turned; [`view::View::not_drawn`] names their faces.
//!
//! Host-independent: no clock and no files. The caller passes the date.

// The characters are shared with the measurement report. They are taken from its source, so
// that there is one set; the module belongs in this crate once the report draws with it.
#[path = "../../intuicam-report/src/lettering.rs"]
mod lettering;
mod outline;

pub mod line;
pub mod sheet;
pub mod svg;
pub mod title_block;
pub mod view;

use line::Stroke;
use sheet::SheetSize;

/// A point on the sheet (mm), `y` upwards.
pub type Point = (f64, f64);

/// What an element of the drawing stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The frame of the drawing space.
    Frame,
    /// Grid reference border, its divisions, letters and numbers, the size designation.
    GridReference,
    /// Centring marks.
    CentringMark,
    /// Title block and the fields beside it.
    TitleBlock,
    /// Projection symbol.
    ProjectionSymbol,
    /// Visible outline: a piece of the exact section, by its index.
    Outline {
        /// Index in [`intuicam_geom::exact::ExactSection::pieces`].
        piece: usize,
    },
    /// Hidden outline: a piece of the exact section, by its index.
    HiddenOutline {
        /// Index in [`intuicam_geom::exact::ExactSection::pieces`].
        piece: usize,
    },
    /// Visible edge seen from the side: the circle where two surfaces meet.
    Edge,
    /// The same, hidden.
    HiddenEdge,
    /// Axis of the part.
    Axis,
    /// Hatching of a cut face.
    Hatching,
    /// Crest of a thread where the model has the root.
    ThreadCrest,
    /// Root of a thread.
    ThreadRoot,
    /// End of the full depth of a thread.
    ThreadLimit,
}

/// Horizontal position of a text at its point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Starts there.
    Start,
    /// Centred there.
    Middle,
}

/// The shape of an element.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A straight line.
    Line {
        /// Start.
        a: Point,
        /// End.
        b: Point,
    },
    /// A circular arc.
    Arc {
        /// Start.
        a: Point,
        /// End.
        b: Point,
        /// Centre.
        centre: Point,
        /// Radius.
        radius: f64,
        /// Counter-clockwise from `a` to `b`, seen with `y` upwards.
        ccw: bool,
    },
    /// A full circle.
    Circle {
        /// Centre.
        centre: Point,
        /// Radius.
        radius: f64,
    },
    /// A line of lettering, ISO 3098 type B, vertical.
    Text {
        /// On the baseline.
        at: Point,
        /// Height of the capitals.
        height: f64,
        /// Where `at` is in the text.
        anchor: Anchor,
        /// The characters.
        text: String,
    },
}

/// One element of the drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    /// What it stands for.
    pub role: Role,
    /// Its line.
    pub stroke: Stroke,
    /// Its shape.
    pub shape: Shape,
}

/// A drawing on one sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The sheet.
    pub sheet: SheetSize,
    /// Its elements, in drawing order.
    pub elements: Vec<Element>,
}

impl Drawing {
    pub(crate) fn line(&mut self, role: Role, stroke: Stroke, a: Point, b: Point) {
        self.elements.push(Element {
            role,
            stroke,
            shape: Shape::Line { a, b },
        });
    }

    pub(crate) fn rect(&mut self, role: Role, stroke: Stroke, min: Point, max: Point) {
        let c = [min, (max.0, min.1), max, (min.0, max.1)];
        for i in 0..4 {
            self.line(role, stroke, c[i], c[(i + 1) % 4]);
        }
    }

    pub(crate) fn text(&mut self, role: Role, at: Point, height: f64, anchor: Anchor, text: &str) {
        if text.is_empty() {
            return;
        }
        self.elements.push(Element {
            role,
            stroke: Stroke::lettering(height),
            shape: Shape::Text {
                at,
                height,
                anchor,
                text: text.to_string(),
            },
        });
    }
}

/// Width of a line of lettering (mm) with capitals `height` mm high, over its lines.
/// Characters the lettering does not have count as `?`, which is drawn for them.
#[must_use]
pub fn text_width(height: f64, text: &str) -> f64 {
    let units: f64 = glyphs(text).map(lettering::Glyph::advance).sum();
    (units - lettering::SPACE).max(0.0) * height / 10.0
}

/// The characters of `text` that ISO 3098 lettering does not have here.
#[must_use]
pub fn not_lettered(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| lettering::index(*c).is_none())
        .collect()
}

pub(crate) fn glyphs(text: &str) -> impl Iterator<Item = &'static lettering::Glyph> + '_ {
    text.chars().map(|c| {
        let i = lettering::index(c).or_else(|| lettering::index('?'));
        &lettering::GLYPHS[i.expect("the lettering has a question mark")]
    })
}
