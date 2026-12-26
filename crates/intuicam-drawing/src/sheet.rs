//! Drawing sheets: size, frame, grid reference and centring marks (ISO 5457:1999 with
//! Amd 1:2010) and scales (ISO 5455:1979).
//!
//! Trimming marks (§4.5) are optional and left out: the drawing is the trimmed sheet.

use crate::line::{LineGroup, Stroke};
use crate::{Anchor, Drawing, Point, Role};

/// Sheet sizes of the ISO A series used for drawings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SheetSize {
    /// 210 × 297, upright.
    A4,
    /// 297 × 210, lying (allowed since Amd 1:2010).
    A4Landscape,
    /// 420 × 297.
    A3,
    /// 594 × 420.
    A2,
    /// 841 × 594.
    A1,
    /// 1189 × 841.
    A0,
}

/// Width of the frame, and of the centring marks (§4.2, §4.3).
pub const FRAME: Stroke = Stroke::continuous(0.7);
/// Width of the grid reference lines (§4.4).
pub const GRID: Stroke = Stroke::continuous(0.35);
/// Height of the grid reference letters and numbers (§4.4).
pub const GRID_LETTERS: f64 = 3.5;
/// Filing margin on the left (§4.2).
pub const LEFT_MARGIN: f64 = 20.0;
/// The other margins (§4.2).
pub const MARGIN: f64 = 10.0;
/// Width of the grid reference border, outside the frame (Figure 4).
pub const BORDER: f64 = 5.0;
/// Length of a grid reference field (§4.4).
pub const FIELD: f64 = 50.0;
/// How far a centring mark reaches into the drawing space (§4.3).
pub const MARK: f64 = 10.0;

impl SheetSize {
    /// Every size, smallest first.
    pub const ALL: [Self; 6] = [
        Self::A4,
        Self::A4Landscape,
        Self::A3,
        Self::A2,
        Self::A1,
        Self::A0,
    ];

    /// The designation, `A3`.
    #[must_use]
    pub const fn designation(self) -> &'static str {
        match self {
            Self::A4 | Self::A4Landscape => "A4",
            Self::A3 => "A3",
            Self::A2 => "A2",
            Self::A1 => "A1",
            Self::A0 => "A0",
        }
    }

    /// Width and height of the trimmed sheet (mm), Table 1.
    #[must_use]
    pub const fn trimmed(self) -> (f64, f64) {
        match self {
            Self::A4 => (210.0, 297.0),
            Self::A4Landscape => (297.0, 210.0),
            Self::A3 => (420.0, 297.0),
            Self::A2 => (594.0, 420.0),
            Self::A1 => (841.0, 594.0),
            Self::A0 => (1189.0, 841.0),
        }
    }

    /// Lower left and upper right corner of the drawing space, the middle of its frame.
    #[must_use]
    pub fn drawing_space(self) -> (Point, Point) {
        let (w, h) = self.trimmed();
        ((LEFT_MARGIN, MARGIN), (w - MARGIN, h - MARGIN))
    }

    /// Number of grid reference fields along the width and the height, Table 2.
    #[must_use]
    pub const fn fields(self) -> (usize, usize) {
        match self {
            Self::A4 => (4, 6),
            Self::A4Landscape => (6, 4),
            Self::A3 => (8, 6),
            Self::A2 => (12, 8),
            Self::A1 => (16, 12),
            Self::A0 => (24, 16),
        }
    }

    /// The line group: 0.5 mm, and 0.7 mm from A1 up. ISO 128-2 §5.1 leaves the choice to
    /// the size of the drawing; the limit is ours.
    #[must_use]
    pub const fn line_group(self) -> LineGroup {
        match self {
            Self::A1 | Self::A0 => LineGroup::W07,
            _ => LineGroup::W05,
        }
    }

    /// Borders of the fields along a side `length` mm long whose frame reaches from `from`
    /// to `to`: 50 mm steps from the middle of the sheet, the rest in the outer fields.
    fn borders(length: f64, fields: usize, from: f64, to: f64) -> Vec<f64> {
        let mut out = vec![from];
        for i in 1..fields {
            #[allow(clippy::cast_precision_loss)]
            out.push(0.5 * length + (i as f64 - 0.5 * fields as f64) * FIELD);
        }
        out.push(to);
        out
    }

    /// An empty sheet: frame, grid reference and centring marks.
    #[must_use]
    pub fn blank(self) -> Drawing {
        let mut d = Drawing {
            sheet: self,
            elements: Vec::new(),
        };
        let (w, h) = self.trimmed();
        let ((x0, y0), (x1, y1)) = self.drawing_space();
        let (across, up) = self.fields();
        // A4 has its grid reference at the top and on the right only
        let all = !matches!(self, Self::A4 | Self::A4Landscape);
        let g = Role::GridReference;

        let xs = Self::borders(w, across, x0, x1);
        let ys = Self::borders(h, up, y0, y1);
        let tops: &[f64] = if all { &[y1, y0 - BORDER] } else { &[y1] };
        let sides: &[f64] = if all { &[x1, x0 - BORDER] } else { &[x1] };
        // the outer line of the border, joined at the corners
        let (left, low) = if all {
            (x0 - BORDER, y0 - BORDER)
        } else {
            (x0, y0)
        };
        let (right, high) = (x1 + BORDER, y1 + BORDER);
        d.line(g, GRID, (left, high), (right, high));
        d.line(g, GRID, (right, low), (right, high));
        if all {
            d.line(g, GRID, (left, low), (right, low));
            d.line(g, GRID, (left, low), (left, high));
        } else {
            d.line(g, GRID, (left, y1), (left, high));
            d.line(g, GRID, (x1, low), (right, low));
        }
        // a border in the middle of a side is the centring mark
        let inner = |b: &[f64], middle: f64| -> Vec<f64> {
            b[1..b.len() - 1]
                .iter()
                .copied()
                .filter(|v| (v - middle).abs() > 1e-9)
                .collect()
        };
        for y in tops {
            for x in inner(&xs, 0.5 * w) {
                d.line(g, GRID, (x, *y), (x, y + BORDER));
            }
            for (i, f) in xs.windows(2).enumerate() {
                let at = (0.5 * (f[0] + f[1]), y + 0.5 * (BORDER - GRID_LETTERS));
                d.text(g, at, GRID_LETTERS, Anchor::Middle, &(i + 1).to_string());
            }
        }
        for x in sides {
            for y in inner(&ys, 0.5 * h) {
                d.line(g, GRID, (*x, y), (x + BORDER, y));
            }
            // letters from top to bottom, without I and O
            let letters = ('A'..='Z').filter(|c| !matches!(c, 'I' | 'O'));
            for (f, c) in ys.windows(2).rev().zip(letters) {
                let at = (x + 0.5 * BORDER, 0.5 * (f[0] + f[1] - GRID_LETTERS));
                d.text(g, at, GRID_LETTERS, Anchor::Middle, &c.to_string());
            }
        }
        // the size on the right of the bottom margin (§3), under the grid reference
        let below = if all { y0 - BORDER } else { y0 };
        let size = self.designation();
        let at = (x1 - text_right(size), below - GRID_LETTERS - 0.75);
        d.text(g, at, GRID_LETTERS, Anchor::Start, size);

        d.rect(Role::Frame, FRAME, (x0, y0), (x1, y1));
        let (cx, cy) = (0.5 * w, 0.5 * h);
        let m = Role::CentringMark;
        d.line(m, FRAME, (0.0, cy), (x0 + MARK, cy));
        d.line(m, FRAME, (w, cy), (x1 - MARK, cy));
        // the length is a recommendation; on A4 the title block is there
        let low = if all { y0 + MARK } else { y0 };
        d.line(m, FRAME, (cx, 0.0), (cx, low));
        d.line(m, FRAME, (cx, h), (cx, y1 - MARK));
        d
    }
}

fn text_right(text: &str) -> f64 {
    crate::text_width(GRID_LETTERS, text) + 1.0
}

/// A scale, drawing to part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    /// Length on the drawing.
    pub drawing: u32,
    /// Length of the part.
    pub part: u32,
}

impl Scale {
    /// The recommended scales, largest first (ISO 5455:1979 §5.1).
    pub const RECOMMENDED: [Self; 18] = [
        Self::new(50, 1),
        Self::new(20, 1),
        Self::new(10, 1),
        Self::new(5, 1),
        Self::new(2, 1),
        Self::new(1, 1),
        Self::new(1, 2),
        Self::new(1, 5),
        Self::new(1, 10),
        Self::new(1, 20),
        Self::new(1, 50),
        Self::new(1, 100),
        Self::new(1, 200),
        Self::new(1, 500),
        Self::new(1, 1000),
        Self::new(1, 2000),
        Self::new(1, 5000),
        Self::new(1, 10000),
    ];

    /// `drawing`:`part`.
    #[must_use]
    pub const fn new(drawing: u32, part: u32) -> Self {
        Self { drawing, part }
    }

    /// Millimetres on the drawing per millimetre of the part.
    #[must_use]
    pub fn factor(self) -> f64 {
        f64::from(self.drawing) / f64::from(self.part)
    }

    /// The largest recommended scale at which a part `length` × `height` fits `room`.
    #[must_use]
    pub fn largest(length: f64, height: f64, room: (f64, f64)) -> Option<Self> {
        Self::RECOMMENDED.into_iter().find(|s| {
            let k = s.factor();
            k * length <= room.0 + 1e-9 && k * height <= room.1 + 1e-9
        })
    }
}

impl std::fmt::Display for Scale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.drawing, self.part)
    }
}
