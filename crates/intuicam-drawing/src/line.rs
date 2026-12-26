//! Lines of a technical drawing: types, widths and dashes (ISO 128-2:2022).

/// Line widths (mm), a √2 series (ISO 128-2:2022 §5.1).
pub const WIDTHS: [f64; 9] = [0.13, 0.18, 0.25, 0.35, 0.5, 0.7, 1.0, 1.4, 2.0];

/// Smallest space between parallel lines (mm), ISO 128-2:2022 §6.1.
pub const MIN_SPACING: f64 = 0.7;

/// Basic line types used here (ISO 128-2:2022 Table 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineType {
    /// No. 01.
    Continuous,
    /// No. 02.
    Dashed,
    /// No. 04.
    LongDashedDotted,
}

/// A line type with its width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    /// Basic type.
    pub kind: LineType,
    /// Width (mm).
    pub width: f64,
}

impl Stroke {
    /// A continuous line `width` mm wide.
    #[must_use]
    pub const fn continuous(width: f64) -> Self {
        Self {
            kind: LineType::Continuous,
            width,
        }
    }

    /// The line of type B lettering: a tenth of its height (ISO 3098-1:1974 Table 2).
    #[must_use]
    pub fn lettering(height: f64) -> Self {
        Self::continuous(height * crate::lettering::LINE / 10.0)
    }

    /// Lengths of dash, gap, … (mm) for a line `length` mm long; empty for one without a
    /// gap. The elements have the lengths of ISO 128-2:2022 Table 4 (gap 3 d, dot d, dash
    /// 12 d, long dash about 24 d); the dashes are stretched or shortened a little so that
    /// the line starts and ends with a whole one, because lines are to meet at a dash
    /// (§6.2.1). A line too short for two dashes and a gap is drawn through.
    #[must_use]
    pub fn dashes(&self, length: f64) -> Vec<f64> {
        let d = self.width;
        let (dash, between): (f64, &[f64]) = match self.kind {
            LineType::Continuous => return Vec::new(),
            LineType::Dashed => (12.0 * d, &[3.0]),
            LineType::LongDashedDotted => (24.0 * d, &[3.0, 1.0, 3.0]),
        };
        let gap: f64 = between.iter().sum::<f64>() * d;
        let n = ((length - dash) / (dash + gap)).round();
        if n < 1.0 {
            return Vec::new();
        }
        let dash = (length - n * gap) / (n + 1.0);
        std::iter::once(dash)
            .chain(between.iter().map(|b| b * d))
            .collect()
    }
}

/// The wide and the narrow line of a drawing, 2:1 (ISO 128-2:2022 §5.1). What each is for in
/// mechanical engineering is in Annex D, which was not read: **unverified**.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineGroup {
    /// Visible outlines and edges, thread crests.
    pub wide: f64,
    /// Hatching, thread roots, axes, hidden lines.
    pub narrow: f64,
}

impl LineGroup {
    /// 0.5 mm and 0.25 mm.
    pub const W05: Self = Self {
        wide: 0.5,
        narrow: 0.25,
    };
    /// 0.7 mm and 0.35 mm.
    pub const W07: Self = Self {
        wide: 0.7,
        narrow: 0.35,
    };

    /// Visible outline (01.2).
    #[must_use]
    pub const fn outline(self) -> Stroke {
        Stroke::continuous(self.wide)
    }
    /// Narrow continuous line (01.1).
    #[must_use]
    pub const fn thin(self) -> Stroke {
        Stroke::continuous(self.narrow)
    }
    /// Hidden outline (02.1).
    #[must_use]
    pub const fn hidden(self) -> Stroke {
        Stroke {
            kind: LineType::Dashed,
            width: self.narrow,
        }
    }
    /// Axis (04.1).
    #[must_use]
    pub const fn axis(self) -> Stroke {
        Stroke {
            kind: LineType::LongDashedDotted,
            width: self.narrow,
        }
    }
}
