//! Title block (ISO 7200:2004) and the fields beside it.
//!
//! ISO 7200 fixes the fields, their names and lengths, and leaves the arrangement open; the
//! one here is ours, 180 mm wide (the width of an A4 drawing space), in the lower right corner
//! of the drawing space (ISO 5457 §4.1). What depends on the technical field, such as the scale, the
//! projection symbol and the general tolerances, stands outside it (ISO 7200 clause 4): in a
//! row on top.

use crate::line::Stroke;
use crate::sheet::{Scale, FRAME};
use crate::{not_lettered, text_width, Anchor, Drawing, Point, Role};

/// Width of the title block (mm).
pub const WIDTH: f64 = 180.0;
/// Height of the title block (mm).
pub const HEIGHT: f64 = 39.0;
/// Height of the row of fields on top of it (mm).
pub const NOTES: f64 = 10.0;

/// Height of the field names: the smallest of ISO 3098.
const NAME: f64 = 1.8;
/// Height of the values.
const VALUE: f64 = 2.5;
/// Height of the title and the identification number.
const TITLE: f64 = 3.5;
/// Free space at the left and right of a field.
const PAD: f64 = 1.5;

/// What the title block says. Mandatory fields of ISO 7200 may stay empty while the drawing
/// is worked on; [`TitleBlock::issues`] names them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TitleBlock {
    /// Legal owner (§5.1.2, mandatory).
    pub owner: String,
    /// Identification number (§5.1.3, mandatory).
    pub number: String,
    /// Revision index (§5.1.4).
    pub revision: String,
    /// Date of issue (§5.1.5, mandatory), ISO 8601.
    pub issued: String,
    /// Sheet number (§5.1.6, mandatory).
    pub sheet: String,
    /// Number of sheets (§5.1.7).
    pub sheets: String,
    /// Language code (§5.1.8), ISO 639.
    pub language: String,
    /// Title (§5.2.2, mandatory).
    pub title: String,
    /// Supplementary title (§5.2.3), up to two lines.
    pub supplementary: [String; 2],
    /// Responsible department (§5.3.2).
    pub department: String,
    /// Technical reference (§5.3.3).
    pub technical_reference: String,
    /// Approval person (§5.3.4, mandatory).
    pub approved_by: String,
    /// Creator (§5.3.5, mandatory).
    pub creator: String,
    /// Document type (§5.3.6, mandatory).
    pub document_type: String,
    /// Document status (§5.3.8).
    pub status: String,
}

/// The fields beside the title block. The scale and the projection symbol are added to them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notes {
    /// Material, EN 10027 designation.
    pub material: String,
    /// General tolerances, `ISO 2768-mK`.
    pub general_tolerances: String,
    /// Edges of undefined shape, ISO 13715. Its symbol comes with phase D4.
    pub edges: String,
}

/// Something to put right in the title block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// A mandatory field is empty.
    Missing(&'static str),
    /// A value has more characters than ISO 7200 recommends.
    TooLong(&'static str, usize),
    /// Characters the lettering does not have; they are drawn as `?`.
    NotLettered(&'static str, String),
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(n) => write!(f, "{n} is missing"),
            Self::TooLong(n, most) => write!(f, "{n} has more than {most} characters"),
            Self::NotLettered(n, c) => write!(f, "{n} has characters without lettering: {c}"),
        }
    }
}

impl TitleBlock {
    /// Name, value, whether it is mandatory and the recommended number of characters
    /// (ISO 7200:2004 Tables 1 to 3).
    #[must_use]
    pub fn fields(&self) -> [(&'static str, &str, bool, Option<usize>); 16] {
        [
            ("Legal owner", &self.owner, true, None),
            ("Identification number", &self.number, true, Some(16)),
            ("Revision index", &self.revision, false, Some(2)),
            ("Date of issue", &self.issued, true, Some(10)),
            ("Sheet number", &self.sheet, true, Some(4)),
            ("Number of sheets", &self.sheets, false, Some(4)),
            ("Language code", &self.language, false, Some(4)),
            ("Title", &self.title, true, Some(25)),
            (
                "Supplementary title",
                &self.supplementary[0],
                false,
                Some(25),
            ),
            (
                "Supplementary title, line 2",
                &self.supplementary[1],
                false,
                Some(25),
            ),
            ("Responsible department", &self.department, false, Some(10)),
            (
                "Technical reference",
                &self.technical_reference,
                false,
                Some(20),
            ),
            ("Approval person", &self.approved_by, true, Some(20)),
            ("Creator", &self.creator, true, Some(20)),
            ("Document type", &self.document_type, true, Some(30)),
            ("Document status", &self.status, false, Some(20)),
        ]
    }

    /// What ISO 7200 asks for and the fields do not give.
    #[must_use]
    pub fn issues(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        for (name, value, mandatory, most) in self.fields() {
            if mandatory && value.trim().is_empty() {
                out.push(Issue::Missing(name));
            }
            if let Some(n) = most.filter(|n| value.chars().count() > *n) {
                out.push(Issue::TooLong(name, n));
            }
            let unknown = not_lettered(value);
            if !unknown.is_empty() {
                out.push(Issue::NotLettered(name, unknown.into_iter().collect()));
            }
        }
        out
    }
}

/// `text` shortened with `…` to `width`.
fn fitted(height: f64, text: &str, width: f64) -> String {
    if text_width(height, text) <= width {
        return text.to_string();
    }
    let mut s: Vec<char> = text.chars().collect();
    loop {
        s.pop();
        let t: String = s.iter().collect::<String>().trim_end().to_string() + "…";
        if s.is_empty() || text_width(height, &t) <= width {
            return t;
        }
    }
}

impl Drawing {
    fn cell(
        &mut self,
        thin: Stroke,
        min: Point,
        size: Point,
        name: &str,
        value: &str,
        height: f64,
    ) {
        let role = Role::TitleBlock;
        self.rect(role, thin, min, (min.0 + size.0, min.1 + size.1));
        let (x, top) = (min.0 + PAD, min.1 + size.1);
        let start = Anchor::Start;
        self.text(role, (x, top - 1.0 - NAME), NAME, start, name);
        let room = size.0 - 2.0 * PAD;
        // a long value in the next smaller height before it is cut
        let h = if text_width(height, value) > room {
            if height > VALUE {
                VALUE
            } else {
                NAME
            }
        } else {
            height
        };
        let text = fitted(h, value, room);
        self.text(role, (x, min.1 + 1.6), h, start, &text);
    }

    /// Puts the title block and the fields beside it on the sheet.
    pub fn title_block(&mut self, t: &TitleBlock, notes: &Notes, scale: Scale) {
        let ((_, low), (right, _)) = self.sheet.drawing_space();
        let left = right - WIDTH;
        let thin = self.sheet.line_group().thin();
        let role = Role::TitleBlock;
        let sheet = if t.sheets.is_empty() {
            t.sheet.clone()
        } else {
            format!("{}/{}", t.sheet, t.sheets)
        };
        let scale = scale.to_string();
        // left, bottom, width, height in the block; field name, value, height of the value
        #[rustfmt::skip]
        let cells: [(f64, f64, f64, f64, &str, &str, f64); 18] = [
            (0.0, 30.0, 40.0, 9.0, "Responsible department", &t.department, VALUE),
            (40.0, 30.0, 45.0, 9.0, "Technical reference", &t.technical_reference, VALUE),
            (85.0, 30.0, 45.0, 9.0, "Creator", &t.creator, VALUE),
            (130.0, 30.0, 50.0, 9.0, "Approval person", &t.approved_by, VALUE),
            (0.0, 0.0, 55.0, 30.0, "Legal owner", &t.owner, TITLE),
            (55.0, 21.0, 70.0, 9.0, "Document type", &t.document_type, VALUE),
            (125.0, 21.0, 55.0, 9.0, "Document status", &t.status, VALUE),
            (55.0, 12.0, 70.0, 9.0, "Title", &t.title, TITLE),
            (125.0, 12.0, 55.0, 9.0, "Identification number", &t.number, TITLE),
            (55.0, 0.0, 70.0, 12.0, "Supplementary title", &t.supplementary[1], VALUE),
            (125.0, 0.0, 9.0, 12.0, "Rev.", &t.revision, VALUE),
            (134.0, 0.0, 22.0, 12.0, "Date of issue", &t.issued, VALUE),
            (156.0, 0.0, 10.0, 12.0, "Lang.", &t.language, VALUE),
            (166.0, 0.0, 14.0, 12.0, "Sheet", &sheet, VALUE),
            // beside the title block
            (0.0, HEIGHT, 55.0, NOTES, "Material", &notes.material, VALUE),
            (55.0, HEIGHT, 44.0, NOTES, "General tolerances", &notes.general_tolerances, VALUE),
            (99.0, HEIGHT, 35.0, NOTES, "Edges", &notes.edges, VALUE),
            (134.0, HEIGHT, 20.0, NOTES, "Scale", &scale, TITLE),
        ];
        for (x, y, w, h, name, value, height) in cells {
            self.cell(thin, (left + x, low + y), (w, h), name, value, height);
        }
        let first = fitted(VALUE, &t.supplementary[0], 70.0 - 2.0 * PAD);
        let at = (left + 55.0 + PAD, low + 5.4);
        self.text(role, at, VALUE, Anchor::Start, &first);
        self.rect(role, FRAME, (left, low), (right, low + HEIGHT));

        let min = (left + 154.0, low + HEIGHT);
        self.rect(role, thin, min, (min.0 + 26.0, min.1 + NOTES));
        self.first_angle_symbol((min.0 + 13.0, min.1 + 0.5 * NOTES), 5.0);
    }

    /// Symbol of first angle projection (ISO 5456-2:1996 Figure 4), its large circle `size`
    /// mm across: a cone seen from the side, small end on the left, and from that end on
    /// its right. The proportions are taken from the figure; Annex A was not read:
    /// **unverified**.
    fn first_angle_symbol(&mut self, at: Point, size: f64) {
        let role = Role::ProjectionSymbol;
        let g = self.sheet.line_group();
        let (o, axis) = (g.outline(), g.axis());
        let (r, y) = (0.5 * size, at.1);
        // the side view and the circles a quarter of the size apart
        let (x0, x1) = (at.0 - 1.125 * size, at.0 - 0.125 * size);
        let cx = at.0 + 0.625 * size;
        self.line(role, o, (x0, y - 0.5 * r), (x0, y + 0.5 * r));
        self.line(role, o, (x0, y + 0.5 * r), (x1, y + r));
        self.line(role, o, (x1, y + r), (x1, y - r));
        self.line(role, o, (x1, y - r), (x0, y - 0.5 * r));
        for radius in [r, 0.5 * r] {
            self.elements.push(crate::Element {
                role,
                stroke: o,
                shape: crate::Shape::Circle {
                    centre: (cx, y),
                    radius,
                },
            });
        }
        // the axes; so short that they are drawn through
        self.line(role, axis, (x0 - 1.0, y), (x1 + 1.0, y));
        self.line(role, axis, (cx - r - 1.0, y), (cx + r + 1.0, y));
        self.line(role, axis, (cx, y - r - 1.0), (cx, y + r + 1.0));
    }
}
