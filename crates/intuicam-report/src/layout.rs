//! The pages of the report.

use intuicam_analysis::features::Side;
use intuicam_project::gdt::DatumPlace;
use intuicam_project::Decision;
use intuicam_words::Language;

use crate::frame;
use crate::pdf::{self, Anchor, Colour, Fonts, Page};
use crate::{trimmed, Item, Kind, Report};

/// A4 upright (ISO 216) with the frame of ISO 5457: 20 mm filing margin, 10 mm elsewhere.
const SHEET: (f64, f64) = (210.0, 297.0);
const LEFT: f64 = 20.0;
const TOP: f64 = 10.0;
/// Width inside the frame, and of the title block (ISO 7200 §6).
const WIDTH: f64 = 180.0;
const BOTTOM: f64 = 287.0;
/// Height of the title block.
const TITLE: f64 = 27.0;

/// Nominal heights of capitals (mm, ISO 3098).
const SMALL: f64 = 1.8;
const NORMAL: f64 = 2.5;
const LARGE: f64 = 5.0;

/// Line widths (mm, ISO 128-2:2022 Table D.3, line group 0.5).
const WIDE: f64 = 0.5;
pub(crate) const NARROW: f64 = 0.25;
/// Height of dimensions and tolerances in the drawing: one for all of them (ISO 129-1:2018
/// §4.1.7), ten times the narrow line (§5.7.1 note).
const DIM: f64 = NORMAL;
/// How far an extension line goes past its dimension line: eight line widths (§5.5).
const PAST: f64 = 8.0 * NARROW;
/// Gap between a dimension line and its value: at least two line widths (§5.7.2).
const GAP: f64 = 0.75;

pub(crate) const BLACK: Colour = [20, 22, 25];
const GREY: Colour = [95, 102, 112];
const RULE: Colour = [190, 195, 202];
const PALE: Colour = [240, 242, 245];
const WHITE: Colour = [255, 255, 255];

/// The decision in words.
pub fn word(d: Decision) -> &'static str {
    match d {
        Decision::Conform => "conforms",
        Decision::NonConform => "does not conform",
        Decision::Indeterminate => "not proved",
        Decision::Unmeasured => "not measured",
    }
}

/// Green, red and yellow as IEC 60073 uses them for normal, danger and caution; the mark's
/// shape and the word say the same without colour.
fn colour(d: Decision) -> Colour {
    match d {
        Decision::Conform => [22, 125, 60],
        Decision::NonConform => [198, 30, 36],
        Decision::Indeterminate => [176, 118, 0],
        Decision::Unmeasured => [110, 116, 125],
    }
}

/// The mark of a decision, about 3 mm wide, centred on `(x, y)`.
fn mark(p: &mut Page<'_>, x: f64, y: f64, d: Decision) {
    let c = colour(d);
    match d {
        Decision::Conform => {
            p.circle(x, y, 1.5, Some(c), None);
            p.line(
                &[(x - 0.7, y), (x - 0.15, y + 0.6), (x + 0.75, y - 0.55)],
                0.4,
                WHITE,
                &[],
            );
        }
        Decision::NonConform => {
            p.rect(x - 1.4, y - 1.4, 2.8, 2.8, c);
            p.line(&[(x - 0.7, y - 0.7), (x + 0.7, y + 0.7)], 0.4, WHITE, &[]);
            p.line(&[(x - 0.7, y + 0.7), (x + 0.7, y - 0.7)], 0.4, WHITE, &[]);
        }
        Decision::Indeterminate => {
            p.fill(&[(x, y - 1.6), (x + 1.75, y + 1.4), (x - 1.75, y + 1.4)], c);
            p.line(&[(x, y - 0.6), (x, y + 0.35)], 0.4, WHITE, &[]);
            p.line(&[(x, y + 0.7), (x, y + 1.0)], 0.4, WHITE, &[]);
        }
        Decision::Unmeasured => {
            p.circle(x, y, 1.4, None, Some(c));
            p.line(&[(x - 0.6, y), (x + 0.6, y)], 0.4, c, &[]);
        }
    }
}

/// The number of a characteristic in its circle.
fn balloon(p: &mut Page<'_>, x: f64, y: f64, no: usize) {
    p.circle(x, y, 2.1, Some(WHITE), Some(BLACK));
    p.letter(
        x,
        y + 0.5 * SMALL,
        SMALL,
        Anchor::Middle,
        BLACK,
        &no.to_string(),
    );
}

/// A closed filled 30° arrowhead at `tip` pointing along `(dx, dy)`, as long as the
/// lettering is high (ISO 129-1:2018 §5.4.1, Figure A.1 a).
fn arrow(p: &mut Page<'_>, tip: (f64, f64), dx: f64, dy: f64) {
    let (l, w) = (DIM, DIM * 15f64.to_radians().tan());
    let base = (tip.0 - l * dx, tip.1 - l * dy);
    p.fill(
        &[
            tip,
            (base.0 - w * dy, base.1 + w * dx),
            (base.0 + w * dy, base.1 - w * dx),
        ],
        BLACK,
    );
}

/// Numbers as a drawing writes them: decimal comma (ISO 129-1:2018 §4.1.1), a minus sign
/// and not a hyphen before a negative one (§4.1.7), `×` in a thread's designation.
pub(crate) fn shown(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| c.get(i)).is_some_and(char::is_ascii_digit);
    (0..c.len())
        .map(|i| {
            let (before, after) = (i.checked_sub(1), Some(i + 1));
            match c[i] {
                '.' if digit(before) && digit(after) => ',',
                'x' if digit(before) && digit(after) => '×',
                '-' if digit(after) && before.is_none_or(|b| matches!(c[b], ' ' | '/')) => '−',
                other => other,
            }
        })
        .collect()
}

/// A dimension split into its value with class, and the limit deviations that are written
/// one above the other (ISO 129-1:2018 §6.2).
fn split(label: &str) -> (String, Option<[String; 2]>) {
    let label = shown(label);
    if let Some((value, deviations)) = label.rsplit_once(' ') {
        if let Some((up, lo)) = deviations.split_once('/') {
            if up.starts_with(['+', '−', '0']) {
                return (value.to_string(), Some([up.to_string(), lo.to_string()]));
            }
        }
    }
    (label, None)
}

/// Width of a dimension as [`dimension`] writes it.
fn dimension_width(fonts: &Fonts, label: &str) -> f64 {
    let (value, deviations) = split(label);
    let w = fonts.letter_width(DIM, &value);
    deviations.map_or(w, |d| {
        let d = d.map(|d| fonts.letter_width(DIM, &d));
        w + 1.0 + d[0].max(d[1])
    })
}

/// Writes a dimension with its left end at `x`; the value and the lower deviation stand on
/// the line `y` (ISO 129-1:2018 §4.1.7).
fn dimension(p: &mut Page<'_>, x: f64, y: f64, label: &str) {
    let (value, deviations) = split(label);
    p.letter(x, y, DIM, Anchor::Start, BLACK, &value);
    if let Some([up, lo]) = deviations {
        // decimal signs over each other: aligned at the comma or where it would be
        let fonts = p.fonts();
        let head = |d: &str| fonts.letter_width(DIM, d.split(',').next().unwrap_or(d));
        let left = x + fonts.letter_width(DIM, &value) + 1.0;
        let (hu, hl) = (head(&up), head(&lo));
        for (d, h, y) in [(&up, hu, y - DIM - 0.8), (&lo, hl, y)] {
            p.letter(left + hu.max(hl) - h, y, DIM, Anchor::Start, BLACK, d);
        }
    }
}

/// A measured value or limit with the places its unit is read to.
fn number(i: &Item, v: f64) -> String {
    shown(&match i.kind {
        Kind::Roughness => format!("{v:.2}"),
        Kind::Length => format!("{v:.3}"),
        _ => format!("{v:.4}"),
    })
}

struct Book<'a> {
    fonts: &'a Fonts,
    r: &'a Report,
    language: Language,
    pages: Vec<Page<'a>>,
    y: f64,
}

impl<'a> Book<'a> {
    /// One of IntuiCAM's texts in the report's language.
    fn say(&self, text: &str) -> String {
        self.language.say(text).into_owned()
    }

    /// What somebody filled in, or that nobody did.
    fn given(&self, value: &str) -> String {
        if value.trim().is_empty() {
            self.say("not given")
        } else {
            value.into()
        }
    }

    fn page(&mut self) -> &mut Page<'a> {
        self.pages.last_mut().expect("begun")
    }

    /// Starts a page: frame, and the banner of simulated data.
    fn begin(&mut self) {
        let mut p = Page::new(self.fonts, SHEET.0, SHEET.1);
        self.y = TOP;
        let banner = self.say("SIMULATED DATA. No part was measured for this report.");
        if self.r.simulated == Some(true) {
            p.rect(LEFT, TOP, WIDTH, 7.0, colour(Decision::NonConform));
            p.text(
                LEFT + 0.5 * WIDTH,
                TOP + 4.8,
                NORMAL,
                true,
                Anchor::Middle,
                WHITE,
                &banner,
            );
            self.y += 7.0;
        }
        p.frame(LEFT, TOP, WIDTH, BOTTOM - TOP, 0.7, BLACK);
        self.pages.push(p);
    }

    /// Room left above the title block.
    fn room(&self) -> f64 {
        BOTTOM - TITLE - self.y
    }

    fn heading(&mut self, text: &str) {
        if self.room() < 20.0 {
            self.begin();
        }
        self.y += 9.0;
        let (y, text) = (self.y, self.say(text));
        self.page()
            .text(LEFT + 4.0, y, 3.5, true, Anchor::Start, BLACK, &text);
        self.y += 2.5;
    }

    /// A paragraph of the report's own.
    fn paragraph(&mut self, text: &str, bullet: bool) {
        self.as_written(&self.say(text), bullet);
    }

    /// A paragraph as somebody wrote it, broken across pages where needed.
    fn as_written(&mut self, text: &str, bullet: bool) {
        let indent = if bullet { 4.0 } else { 0.0 };
        let lines = self.fonts.wrap(false, SMALL, text, WIDTH - 8.0 - indent);
        for (i, line) in lines.iter().enumerate() {
            if self.room() < 6.0 {
                self.begin();
                self.y += 4.0;
            }
            self.y += 3.6;
            let y = self.y;
            let p = self.page();
            if bullet && i == 0 {
                p.circle(LEFT + 5.2, y - 0.9, 0.45, Some(BLACK), None);
            }
            p.text(
                LEFT + 4.0 + indent,
                y,
                SMALL,
                false,
                Anchor::Start,
                BLACK,
                line,
            );
        }
        self.y += 1.0;
    }

    /// Name and value side by side, `columns` to a row.
    fn fields(&mut self, fields: &[(&str, String)], columns: usize) {
        #[allow(clippy::cast_precision_loss)]
        let w = (WIDTH - 8.0) / columns as f64;
        for row in fields.chunks(columns) {
            self.y += 7.6;
            let y = self.y;
            let mut x = LEFT + 4.0;
            for (name, value) in row {
                let missing = value.trim().is_empty();
                let (name, value) = (self.say(name), self.given(value));
                let shown = self.fonts.fit(!missing, NORMAL * 0.8, &value, w - 3.0);
                let p = self.page();
                p.text(x, y - 3.4, 1.5, false, Anchor::Start, GREY, &name);
                let c = if missing { GREY } else { BLACK };
                p.text(x, y, NORMAL * 0.8, !missing, Anchor::Start, c, &shown);
                x += w;
            }
        }
        self.y += 2.0;
    }

    fn cover(&mut self) {
        let r = self.r;
        let h = &r.header;
        self.y += 10.0;
        let (y, title) = (self.y, self.say("Measurement report"));
        self.page()
            .text(LEFT + 4.0, y, LARGE, true, Anchor::Start, BLACK, &title);
        let no = format!("{} {}", self.say("No."), self.given(&h.number));
        let no = self.fonts.fit(false, NORMAL, &no, 95.0);
        self.page().text(
            LEFT + WIDTH - 4.0,
            y,
            NORMAL,
            false,
            Anchor::End,
            BLACK,
            &no,
        );
        self.y += 4.0;
        // the statement of conformity
        let d = r.decision();
        let (c, y) = (colour(d), self.y);
        let total = r.items.len();
        let headline = match d {
            Decision::Conform => "The part conforms to its specification",
            Decision::NonConform => "The part does not conform to its specification",
            Decision::Indeterminate => "Conformity of the part is not proved",
            Decision::Unmeasured => {
                "Conformity of the part is not stated: not everything was measured"
            }
        };
        let counts = [
            Decision::Conform,
            Decision::NonConform,
            Decision::Indeterminate,
            Decision::Unmeasured,
        ]
        .into_iter()
        .filter(|d| r.count(*d) > 0)
        .map(|d| match (d, r.count(d)) {
            (Decision::Conform, n) if n != 1 => self.say(&format!("{n} conform")),
            (Decision::NonConform, n) if n != 1 => self.say(&format!("{n} do not conform")),
            (_, n) => format!("{n} {}", self.say(word(d))),
        })
        .collect::<Vec<_>>()
        .join(", ");
        let headline = self.say(headline);
        let counts = self.say(&format!("{total} characteristics: {counts}. Decided by ISO 14253-1:2017, expanded uncertainty k = 2."));
        let p = self.page();
        p.rect(LEFT + 4.0, y, WIDTH - 8.0, 13.0, PALE);
        p.rect(LEFT + 4.0, y, 1.5, 13.0, c);
        mark(p, LEFT + 10.5, y + 4.6, d);
        p.text(
            LEFT + 14.5,
            y + 5.8,
            NORMAL,
            true,
            Anchor::Start,
            c,
            &headline,
        );
        p.text(
            LEFT + 14.5,
            y + 10.6,
            SMALL,
            false,
            Anchor::Start,
            BLACK,
            &counts,
        );
        self.y += 14.0;
        let temperature = h
            .temperature_c
            .map_or(String::new(), |t| format!("{} °C", shown(&trimmed(t, 1))));
        let fields = [
            ("Part", r.part.clone()),
            ("Drawing, revision", self.item()),
            ("Serial or batch number", h.serial.clone()),
            ("Material", self.say(&r.material)),
            ("Customer", h.customer.clone()),
            ("Order", h.order.clone()),
            ("Measured on", h.measured_on.clone()),
            ("Place", h.place.clone()),
            ("Lathe", r.machine.clone()),
            ("Scanner", h.scanner.clone()),
            ("Scanner calibration", r.scan.calibration.clone()),
            ("Part temperature", temperature),
        ];
        self.fields(&fields, 3);
        let y = self.y;
        self.page()
            .line(&[(LEFT, y), (LEFT + WIDTH, y)], NARROW, BLACK, &[]);
    }

    /// The drawing the part was measured against, with its revision.
    fn item(&self) -> String {
        let h = &self.r.header;
        match (h.drawing.trim(), h.revision.trim()) {
            (a, "") => a.to_string(),
            ("", b) => format!("{} {b}", self.say("revision")),
            (a, b) => format!("{a}, {b}"),
        }
    }

    /// The part with its numbered sizes, in the rest of the page.
    #[allow(clippy::too_many_lines)] // one drawing
    fn drawing(&mut self) {
        let r = self.r;
        let d = &r.drawing;
        let (top, bottom) = (self.y, BOTTOM - TITLE);
        let above: Vec<&Item> = {
            let mut v: Vec<&Item> = r
                .items
                .iter()
                .filter(|i| i.kind != Kind::Length && i.at.is_some())
                .collect();
            v.sort_by(|a, b| target(a).total_cmp(&target(b)));
            v
        };
        let lengths: Vec<&Item> = r.items.iter().filter(|i| i.kind == Kind::Length).collect();

        // Labels: the dimension over a reference line, the result under it, and a leader
        // from its left end (ISO 128-2 §9). No frame around them: that would make the size
        // a theoretically exact one (ISO 129-1 §4.1.5). A staircase of `rows`, so that no
        // leader crosses a label.
        const STEP: f64 = 3.0;
        let fonts = self.fonts;
        let usable = WIDTH - 8.0;
        let language = self.language;
        let result = |i: &Item| {
            i.value.as_ref().map_or_else(
                || language.say(word(i.decision)).into_owned(),
                |v| {
                    let most = i.kind == Kind::Geometry && v.range.is_some();
                    format!("{}{}", if most { "≤ " } else { "" }, number(i, v.mean))
                },
            )
        };
        // a datum hangs from the right end of the reference line
        const DATUM: f64 = 2.0 * DIM + 1.0;
        let box_w = above
            .iter()
            .map(|i| {
                let result = fonts.letter_width(DIM, &result(i));
                let size = match &i.geometry {
                    // the leader, the frame, the number
                    Some(c) => frame::width(fonts, DIM, &c.tolerance) + 1.5,
                    None => dimension_width(fonts, &i.label),
                };
                let datum = if i.datum.is_some() { DATUM } else { 0.0 };
                5.4 + size.max(result + datum) + 1.5
            })
            .fold(0.0, f64::max);
        let datums = above.iter().any(|i| i.datum.is_some());
        let stacked = above.iter().any(|i| split(&i.label).1.is_some());
        #[allow(clippy::cast_precision_loss)]
        let needs = |rows: usize| {
            let full = above.len() / rows;
            let rest = above.len() % rows;
            let group = |n: usize| (n - 1) as f64 * STEP + box_w + 1.0;
            full as f64 * group(rows) + if rest > 0 { group(rest) } else { 0.0 }
        };
        // more than fits: the numbers alone, their sizes are in the list
        let written = (1..=5).find(|r| needs(*r) <= usable);
        let rows = written.unwrap_or(1);
        // width, and heights over and under the reference line
        let (box_w, over, under) = match written {
            Some(_) => (
                box_w,
                if stacked { 7.0 } else { 5.0 },
                if datums { 3.0 * DIM + 0.5 } else { 4.0 },
            ),
            None => (4.4, 4.4, 0.0),
        };
        // the labels and their leaders for a scale: left edges, feet on the part, and the
        // height of the sloping piece, at more than 15° to the lines of the part (§9.1)
        let leaders = |k: f64| {
            let x = |z: f64| LEFT + 0.5 * (WIDTH + k * d.length) + k * z;
            let slots = slots(&above, rows, box_w + 1.0, STEP, &x);
            let feet = feet(&above, &slots, &x);
            let far = slots
                .iter()
                .zip(&feet)
                .map(|(s, f)| (f - s).abs())
                .fold(0.0, f64::max);
            (slots, feet, (0.3 * far).max(3.5))
        };
        #[allow(clippy::cast_precision_loss)]
        let labels_h = |slope: f64| {
            if above.is_empty() {
                0.0
            } else {
                rows as f64 * (over + under + 1.0) + slope + 4.5
            }
        };

        // Lengths: parallel dimensioning from the front face (ISO 129-1 §8.3), those of the
        // bore in a group of their own (§4.2).
        const PITCH: f64 = 7.0;
        const GROUP: f64 = 2.0;
        let room = bottom - top - 14.0;
        // the part keeps at least 25 mm; the overall length always stays
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fits = (((room - labels_h(3.5) - 25.0) / PITCH).floor().max(1.0) as usize).min(9);
        let mut listed: Vec<&Item> = if lengths.len() <= fits {
            lengths.clone()
        } else {
            let mut v = lengths[..fits - 1].to_vec();
            v.extend(lengths.last());
            v
        };
        listed.sort_by_key(|i| i.side != Side::Inner);
        let mut at = 7.0;
        let mut rows_y: Vec<f64> = Vec::new();
        for (n, i) in listed.iter().enumerate() {
            if n > 0 {
                at += PITCH;
                if listed[n - 1].side != i.side {
                    at += GROUP;
                }
            }
            rows_y.push(at);
        }
        let lengths_h = rows_y.last().map_or(0.0, |y| y + 4.0);

        // the largest recommended scale that fits (ISO 5455)
        let scales = [
            50.0, 20.0, 10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1, 0.05, 0.02, 0.01,
        ];
        let part_h = |k: f64| room - labels_h(leaders(k).2) - lengths_h;
        let k = scales
            .into_iter()
            .find(|k| k * d.length <= usable - 16.0 && 2.0 * k * d.radius <= part_h(*k))
            .unwrap_or(0.005);
        let scale = if k >= 1.0 {
            format!("{k:.0}:1")
        } else {
            format!("1:{:.0}", 1.0 / k)
        };
        let (slots, feet, slope) = leaders(k);
        let front = LEFT + 0.5 * (WIDTH + k * d.length);
        // what is left over goes around the drawing
        let slack = (part_h(k) - 2.0 * k * d.radius).max(0.0);
        let axis = top + 6.0 + labels_h(slope) + 0.5 * slack + k * d.radius;
        let x = |z: f64| front + k * z;
        let up = |rad: f64| axis - k * rad;
        let down = |rad: f64| axis + k * rad;
        let p = self.pages.last_mut().expect("begun");
        p.letter(
            LEFT + 4.0,
            top + 5.0,
            SMALL,
            Anchor::Start,
            BLACK,
            &language.say(&format!("Scale {scale}")),
        );
        p.letter(
            LEFT + WIDTH - 4.0,
            top + 5.0,
            SMALL,
            Anchor::End,
            GREY,
            &language.say("Dimensions in mm. Numbers in circles: see the list of results."),
        );

        // The view from outside, or the part in section when there is a bore to show, so
        // that no hidden edge is dimensioned (ISO 129-1 §4.2). Lines are black (ISO 128-2
        // §7), and a view has no tint, which would mean a cut face (ISO 128-3 §7.3).
        for y in [&up as &dyn Fn(f64) -> f64, &down] {
            if d.bored {
                let section: Vec<(f64, f64)> =
                    d.section.iter().map(|(z, rad)| (x(*z), y(*rad))).collect();
                for l in hatch(&section, 2.5) {
                    p.line(&l, NARROW, BLACK, &[]);
                }
                // the cut has no edge on the axis (ISO 128-3 Figure 15)
                for run in off_axis(&d.section) {
                    let run: Vec<_> = run.iter().map(|(z, rad)| (x(*z), y(*rad))).collect();
                    p.line(&run, WIDE, BLACK, &[]);
                }
                // edges of the bore behind the cut
                for w in corners(&d.section) {
                    let bore = !d.outer.iter().any(|o| near(*o, w)) && w.1 > 1e-6;
                    if bore {
                        p.line(&[(x(w.0), y(w.1)), (x(w.0), axis)], WIDE, BLACK, &[]);
                    }
                }
                for end in [0.0, -d.length] {
                    let mouth = d
                        .section
                        .iter()
                        .filter(|q| (q.0 - end).abs() < 1e-6)
                        .map(|q| q.1)
                        .fold(f64::INFINITY, f64::min);
                    if mouth.is_finite() && mouth > 1e-6 {
                        p.line(&[(x(end), y(mouth)), (x(end), axis)], WIDE, BLACK, &[]);
                    }
                }
            } else {
                let mut shape: Vec<(f64, f64)> =
                    d.outer.iter().map(|(z, rad)| (x(*z), y(*rad))).collect();
                shape.insert(0, (front, axis));
                shape.push((x(-d.length), axis));
                p.line(&shape, WIDE, BLACK, &[]);
                for c in corners(&d.outer) {
                    p.line(&[(x(c.0), y(c.1)), (x(c.0), axis)], WIDE, BLACK, &[]);
                }
            }
            // the thread's root as a narrow line (ISO 128-2 Table D.1, 01.1.8)
            for (_, [f, b, rad]) in &d.threads {
                p.line(&[(x(*f), y(*rad)), (x(*b), y(*rad))], NARROW, BLACK, &[]);
            }
        }
        // the axis: long dash 24 d, gap 3 d, dot (ISO 128-2 type 04.1, Table 4)
        p.line(
            &[(x(-d.length) - 5.0, axis), (front + 5.0, axis)],
            NARROW,
            BLACK,
            &[6.0, 0.75, 0.25, 0.75],
        );

        // labels of the diameters and threads
        let part_top = up(d.radius);
        let slope_top = part_top - 3.5 - slope;
        for (n, i) in above.iter().enumerate() {
            let (sx, tx) = (slots[n], feet[n]);
            #[allow(clippy::cast_precision_loss)]
            let below = (rows - 1 - n % rows) as f64;
            let line = slope_top - 1.0 - under - below * (over + under + 1.0);
            let [zf, zb] = i.at.unwrap_or_default();
            let ty = if i.kind == Kind::Thread {
                // as drawn, which may be the crest or the root
                up(radius_at(
                    &d.section,
                    0.5 * (zf + zb),
                    i.side == Side::Inner,
                ))
            } else {
                up(i.geometry
                    .as_ref()
                    .and_then(|c| c.on)
                    .map_or(0.5 * i.nominal, |on| on[2]))
            };
            let mut leader = vec![(sx, line), (sx, slope_top), (tx, part_top - 3.5), (tx, ty)];
            if written.is_none() {
                p.line(&leader, NARROW, BLACK, &[]);
                arrow(p, (tx, ty), 0.0, 1.0);
                balloon(p, sx, line - 2.1, i.no);
                continue;
            }
            if let Some(c) = &i.geometry {
                // the leader starts at the middle of the frame's side
                leader[0].1 = line - DIM;
                leader.insert(0, (sx + 1.5, line - DIM));
                frame::tolerance_frame(p, sx + 1.5, line, DIM, &c.tolerance);
                let w = frame::width(fonts, DIM, &c.tolerance);
                balloon(p, sx + 1.5 + w + 2.6, line - DIM, i.no);
            } else {
                leader.insert(0, (sx + box_w, line));
                balloon(p, sx + 2.4, line - 2.6, i.no);
                dimension(p, sx + 5.4, line - GAP, &i.label);
            }
            p.line(&leader, NARROW, BLACK, &[]);
            arrow(p, (tx, ty), 0.0, 1.0);
            if let Some(letter) = &i.datum {
                frame::datum(p, sx + box_w - DIM - 0.3, line, DIM, letter);
            }
            mark(p, sx + 2.4, line + 2.2, i.decision);
            p.letter(
                sx + 5.4,
                line + 3.4,
                DIM,
                Anchor::Start,
                colour(i.decision),
                &result(i),
            );
        }

        // the lengths: every line first, then the values over them
        let part_bottom = down(d.radius);
        let mut values = Vec::new();
        for (i, y) in listed.iter().zip(&rows_y) {
            let y = part_bottom + y;
            let [zf, zb] = i.at.unwrap_or_default();
            let (a, b) = (x(zb), x(zf));
            // the extension line starts at the edge it belongs to
            let start = if i.side == Side::Inner {
                corners(&d.section)
                    .iter()
                    .filter(|c| (c.0 - zb).abs() < 1e-6 && !d.outer.iter().any(|o| near(*o, **c)))
                    .map(|c| c.1)
                    .fold(0.0, f64::max)
            } else {
                radius_at(&d.outer, zb, false)
            };
            p.line(&[(a, down(start)), (a, y + PAST)], NARROW, BLACK, &[]);
            let measured = i.value.as_ref().map(|v| number(i, v.mean));
            let size_w = dimension_width(fonts, &i.label);
            let measured_w = measured
                .as_ref()
                .map_or(0.0, |m| fonts.letter_width(DIM, m) + 2.0);
            let w = 5.0 + size_w + measured_w + 5.0;
            // over the line, or over its extension when it is too short (§5.7.3 a)
            let inside = b - a > 6.0;
            let out = if inside { 1.0 } else { 6.0 };
            let (mut from, mut to) = if inside { (a, b) } else { (a - 6.0, b + 6.0) };
            let tx = if w <= b - a - 5.0 {
                0.5 * (a + b) - 0.5 * w
            } else if b + out + w <= LEFT + WIDTH - 1.0 {
                to = b + out + w;
                b + out
            } else {
                from = a - out - w;
                a - out - w
            };
            p.line(&[(from, y), (to, y)], NARROW, BLACK, &[]);
            let side = if inside { 1.0 } else { -1.0 };
            arrow(p, (a, y), -side, 0.0);
            arrow(p, (b, y), side, 0.0);
            values.push((tx, y, w, size_w, measured, *i));
        }
        if let Some(last) = rows_y.last() {
            let start = down(radius_at(&d.outer, 0.0, false));
            p.line(
                &[(front, start), (front, part_bottom + last + PAST)],
                NARROW,
                BLACK,
                &[],
            );
        }
        for (tx, y, w, size_w, measured, i) in values {
            // no line crosses a value: extension lines are interrupted (§5.5, §5.7.2)
            let high = if split(&i.label).1.is_some() {
                6.6
            } else {
                5.0
            };
            p.rect(tx - 0.3, y - high, w + 0.6, high - 0.4, WHITE);
            balloon(p, tx + 2.1, y - 2.6, i.no);
            dimension(p, tx + 5.0, y - GAP, &i.label);
            if let Some(m) = &measured {
                p.letter(
                    tx + 5.0 + size_w + 2.0,
                    y - GAP,
                    DIM,
                    Anchor::Start,
                    colour(i.decision),
                    m,
                );
            }
            mark(p, tx + w - 2.0, y - 2.0, i.decision);
        }
        if listed.len() < lengths.len() {
            let more = format!(
                "{} more lengths are in the list of results.",
                lengths.len() - listed.len()
            );
            p.letter(
                LEFT + 4.0,
                bottom - 2.0,
                SMALL,
                Anchor::Start,
                GREY,
                &language.say(&more),
            );
        }
    }

    fn table(&mut self) {
        // right edges of the number columns, measured from the frame
        const COLS: [(f64, &str); 6] = [
            (56.0, "Lower limit"),
            (73.0, "Upper limit"),
            (91.0, "Measured"),
            (108.0, "Smallest"),
            (125.0, "Largest"),
            (137.0, "U"),
        ];
        let language = self.language;
        let header = |b: &mut Self| {
            b.y += 3.0;
            let y = b.y;
            let p = b.page();
            p.rect(LEFT, y, WIDTH, 6.0, PALE);
            p.text(
                LEFT + 4.0,
                y + 4.0,
                SMALL,
                true,
                Anchor::Start,
                BLACK,
                &language.say("No."),
            );
            p.text(
                LEFT + 12.0,
                y + 4.0,
                SMALL,
                true,
                Anchor::Start,
                BLACK,
                &language.say("Specification"),
            );
            for (x, t) in COLS {
                p.text(
                    LEFT + x,
                    y + 4.0,
                    SMALL,
                    true,
                    Anchor::End,
                    BLACK,
                    &language.say(t),
                );
            }
            p.text(
                LEFT + 140.0,
                y + 4.0,
                SMALL,
                true,
                Anchor::Start,
                BLACK,
                &language.say("Decision"),
            );
            b.y += 6.0;
        };
        self.heading("Results");
        self.paragraph(
            "Values in mm, roughness in µm. Measured: mean. Smallest and largest: local diameters (for a scan, their bounds), or the single readings taken by hand. Geometrical tolerances: the deviation; where the scan gives only bounds of it, both, and the upper one as measured. U: expanded uncertainty, k = 2.",
            false,
        );
        header(self);
        let items = &self.r.items;
        for i in items {
            let notes = self.fonts.wrap(
                false,
                1.6,
                &format!("{}; {}", self.say(&i.source), shown(&self.say(&i.method))),
                WIDTH - 16.0,
            );
            #[allow(clippy::cast_precision_loss)]
            let h = 5.4 + 3.0 * notes.len() as f64;
            if self.room() < h + 2.0 {
                self.begin();
                self.y += 2.0;
                header(self);
            }
            let y = self.y + 4.0;
            let name = match (i.kind, i.side) {
                (Kind::Diameter, Side::Inner) => format!("bore {}", i.label),
                (Kind::Groove, Side::Outer) => format!("groove {}", i.label),
                (Kind::Groove, Side::Inner) => format!("bore groove {}", i.label),
                _ => i.label.clone(),
            };
            let name = shown(&self.say(&name));
            let name = self.fonts.fit(true, SMALL, &name, 29.5);
            let p = self.page();
            balloon(p, LEFT + 6.4, y - 0.7, i.no);
            if let Some(c) = &i.geometry {
                let h = 0.85 * SMALL;
                frame::tolerance_frame(p, LEFT + 12.0, y + 0.5 * h, h, &c.tolerance);
            } else {
                p.text(LEFT + 12.0, y, SMALL, true, Anchor::Start, BLACK, &name);
            }
            let v = i.value.as_ref();
            let cells = [
                i.limits[0],
                i.limits[1],
                v.map(|v| v.mean),
                v.and_then(|v| v.range).map(|r| r[0]),
                v.and_then(|v| v.range).map(|r| r[1]),
            ];
            for ((x, _), c) in COLS.iter().zip(cells) {
                if let Some(c) = c {
                    let bold = (*x - COLS[2].0).abs() < 1e-9;
                    p.text(LEFT + x, y, SMALL, bold, Anchor::End, BLACK, &number(i, c));
                }
            }
            if let Some(v) = v {
                p.text(
                    LEFT + COLS[5].0,
                    y,
                    SMALL,
                    false,
                    Anchor::End,
                    BLACK,
                    &number(i, v.uncertainty),
                );
            }
            mark(p, LEFT + 141.6, y - 0.9, i.decision);
            let c = colour(i.decision);
            p.text(
                LEFT + 144.6,
                y,
                SMALL,
                true,
                Anchor::Start,
                c,
                &language.say(word(i.decision)),
            );
            let mut ny = y;
            for n in &notes {
                ny += 3.0;
                p.text(LEFT + 12.0, ny, 1.6, false, Anchor::Start, GREY, n);
            }
            self.y += h;
            let y = self.y;
            self.page()
                .line(&[(LEFT, y), (LEFT + WIDTH, y)], 0.13, RULE, &[]);
        }
    }

    fn method(&mut self) {
        let r = self.r;
        self.heading("How the part was measured and judged");
        let left_out = r
            .left_out()
            .iter()
            .map(|(n, why)| format!("{n} {}", self.say(why)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut scan = format!(
            "Outside diameters: optical profile scan (IntuiSCAN), one section every {} mm, {} of {} sections used.",
            shown(&trimmed(r.scan.spacing_mm, 3)),
            r.scan.count(intuicam_project::scan::Use::Compared),
            r.scan.stations.len() + r.scan.unplaced,
        );
        if !left_out.is_empty() {
            scan.push_str(&format!(" Left out: {left_out}."));
        }
        self.paragraph(&scan, true);
        if let Some(f) = r.scan.surface {
            self.paragraph(&shown(&format!("Surface: {:.1} µm (U = {:.1} µm) were added to every scanned diameter, because a micrometer touches the peaks of the feed marks (Ra {} µm given) and the scan reads their mean line.", f.contact_minus_optical_um, 2.0 * f.u_um, trimmed(f.ra_um, 3))), true);
        }
        for w in &r.scan.warnings {
            self.paragraph(&format!("The scanner warns: {w}"), true);
        }
        self.paragraph("Decision rule (ISO 14253-1:2017 §5.2 to 5.4): a characteristic conforms when its values lie inside the limits by at least U, and does not conform when they lie outside by more than U. In between, neither is proved.", true);
        self.paragraph(&format!("Size (ISO 14405-1, ISO 8015): the drawing names no other operator, so every local two-point diameter has to be inside the limits. The scan gives the mean, smallest and largest radius of each section. The mean proves a size outside its limits; twice the smallest and largest radius bound the local diameters and prove it inside. {}", if r.scan.stations.iter().any(|s| s.form.is_some()) { "They are taken about the centre of the section, without its run-out." } else { "These bounds include the run-out in the chuck, so a good diameter can stay not proved." }), true);
        if !r.scan.geometry.is_empty() {
            let datums: Vec<String> = r.scan.datums.iter().map(datum_words).collect();
            let datums = if datums.is_empty() {
                "none".into()
            } else {
                datums.join("; ")
            };
            self.paragraph(&format!("Geometrical tolerances (ISO 1101) and datums are those of the imported model. Datums: {datums}. A datum axis is the least-squares line through the centres of the measured sections, not the axis of the associated cylinder of ISO 5459. The points are not filtered, and the error motion of the spindle is part of every value. Form and run-out conform only where sections were seen from at least 105 angles."), true);
        }
        self.paragraph(&format!("Limits: ISO 286-2 for tolerance classes, the drawing's own limits where given, otherwise the general tolerance {}. Lengths are taken from the front face, because the model does not say how the drawing dimensions them.", r.general_tolerance), true);

        self.paragraph("Drawing: ISO 128-2, 128-3 and 129-1, lettered to ISO 3098 type B, vertical. Numbers in circles, measured values and marks are additional information (ISO 129-1 §5.10).", true);

        self.heading("What limits this report");
        if r.simulated == Some(true) {
            self.paragraph("The scan is simulated. The results describe a simulated part and show what the report looks like; they say nothing about a real one.", true);
        } else if r.simulated.is_none() {
            self.paragraph(
                "The scanner's file does not say whether its frames were measured or simulated.",
                true,
            );
        }
        if !r.scan.uncertainty_excludes.is_empty() {
            self.paragraph(&format!("The uncertainty of the scan leaves out: {}. Decisions within a few µm of a limit are less certain than stated, so the uncertainty does not yet meet ISO 14253-1.", r.scan.excluded_text()), true);
        }
        self.paragraph(if r.scan.geometry.is_empty() {
            "Not listed, and not checked: chamfers, radii, cones, edge breaks, and form, orientation, location and run-out tolerances (the imported model has none)."
        } else {
            "Not listed, and not checked: chamfers, radii, cones, edge breaks, and tolerances the imported model does not have."
        }, true);
        if r.header.temperature_c.is_none() {
            self.paragraph("The part temperature is not given. Sizes hold at 20 °C (ISO 1), and nothing was corrected.", true);
        } else {
            self.paragraph(
                "Sizes hold at 20 °C (ISO 1). They were not corrected for the part temperature.",
                true,
            );
        }
        let missing = r.missing();
        if !missing.is_empty() {
            self.paragraph(
                &format!(
                    "Required by ISO/IEC 17025 §7.8.2.1 or ISO 7200, but not given: {}.",
                    missing.join(", ")
                ),
                true,
            );
        }
        self.paragraph("The content follows ISO/IEC 17025:2017 §7.8 for test reports. That is not an accreditation, and this is not an inspection certificate to EN 10204.", true);
        self.paragraph(
            "The results relate only to the part named here. Copy this report only as a whole.",
            true,
        );
        if !r.header.remarks.trim().is_empty() {
            self.heading("Remarks");
            self.as_written(&r.header.remarks, false);
        }

        if self.room() < 21.0 {
            self.begin();
        }
        self.y += 12.0;
        let y = self.y;
        let language = self.language;
        let p = self.page();
        for (x, who) in [
            (LEFT + 4.0, "Date, signature: creator"),
            (LEFT + 96.0, "Date, signature: approval"),
        ] {
            p.line(&[(x, y), (x + 78.0, y)], NARROW, BLACK, &[]);
            p.text(
                x,
                y + 3.4,
                SMALL,
                false,
                Anchor::Start,
                GREY,
                &language.say(who),
            );
        }
        self.y += 7.5;
        let y = self.y;
        let end = format!(
            "{} {}",
            self.say("End of report"),
            self.given(&r.header.number)
        );
        self.page().text(
            LEFT + 0.5 * WIDTH,
            y,
            SMALL,
            true,
            Anchor::Middle,
            BLACK,
            &end,
        );
    }

    /// The title block of every page (ISO 7200 Tables 1 to 3, 180 mm wide), once the number
    /// of pages is known.
    fn title_blocks(&mut self) {
        let h = &self.r.header;
        let n = self.pages.len();
        let item = self.item();
        let language = self.language;
        let kind = self.say("Measurement report");
        for (i, p) in self.pages.iter_mut().enumerate() {
            let y = BOTTOM - TITLE;
            let sheet = format!("{} / {n}", i + 1);
            // (left edge, width, name, value)
            let rows: [&[(f64, f64, &str, &str)]; 3] = [
                &[
                    (0.0, 75.0, "Legal owner", &h.owner),
                    (75.0, 45.0, "Creator", &h.creator),
                    (120.0, 60.0, "Approval person", &h.approved_by),
                ],
                &[
                    (0.0, 75.0, "Title", &self.r.part),
                    (75.0, 45.0, "Document type", &kind),
                    (120.0, 60.0, "Supplementary title: drawing, revision", &item),
                ],
                &[
                    (0.0, 75.0, "Identification number", &h.number),
                    (75.0, 45.0, "Date of issue", &h.issued),
                    (120.0, 18.0, "Language", language.code()),
                    (138.0, 18.0, "Paper size", "A4"),
                    (156.0, 24.0, "Sheet", &sheet),
                ],
            ];
            p.rect(LEFT, y, WIDTH, TITLE, WHITE);
            for (row, cells) in rows.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let y = y + row as f64 * TITLE / 3.0;
                for (x, w, name, value) in *cells {
                    p.frame(LEFT + x, y, *w, TITLE / 3.0, NARROW, BLACK);
                    p.letter(
                        LEFT + x + 1.5,
                        y + 3.0,
                        SMALL,
                        Anchor::Start,
                        GREY,
                        &language.say(name),
                    );
                    let missing = value.trim().is_empty();
                    let c = if missing { GREY } else { BLACK };
                    // a long value in the next smaller height, before it is cut
                    let not_given = language.say("not given");
                    let value = if missing { &*not_given } else { value };
                    let long = self.fonts.letter_width(NORMAL, value) > w - 3.0;
                    let high = if long { SMALL } else { NORMAL };
                    let shown = self.fonts.letter_fit(high, value, w - 3.0);
                    p.letter(LEFT + x + 1.5, y + 7.4, high, Anchor::Start, c, &shown);
                }
            }
            p.frame(LEFT, y, WIDTH, TITLE, 0.7, BLACK);
        }
    }
}

/// Where a datum is, in words.
fn datum_words(d: &DatumPlace) -> String {
    match (d.on, d.side) {
        (Some([front, back, r]), side) => format!(
            "{} is the {} Ø{} from {} to {} mm behind the front face",
            d.letter,
            if side == Side::Inner {
                "bore"
            } else {
                "cylinder"
            },
            shown(&trimmed(2.0 * r, 3)),
            shown(&trimmed(-front, 3)),
            shown(&trimmed(-back, 3)),
        ),
        (None, _) => format!("{} is not a cylinder of the part", d.letter),
    }
}

/// Where the leader of a label meets the part (z, mm). A bore's is off the middle, away
/// from the leader of an outside diameter over it.
fn target(i: &Item) -> f64 {
    let [f, b] = i.at.unwrap_or_default();
    let share = if i.side == Side::Inner { 0.3 } else { 0.5 };
    f + share * (b - f)
}

/// The left edges of the labels: as near to their targets
/// as the staircase allows. Within a group of `rows` the leftmost label is the highest, and
/// the next group starts right of the lowest one, so a leader going down passes only labels
/// that start right of it.
fn slots(items: &[&Item], rows: usize, w: f64, step: f64, x: &dyn Fn(f64) -> f64) -> Vec<f64> {
    let gap = |n: usize| if n % rows == 0 { w } else { step };
    let mut out: Vec<f64> = Vec::new();
    for (n, i) in items.iter().enumerate() {
        let wanted = (x(target(i)) - LEFT - 4.0).max(0.0);
        out.push(match out.last() {
            Some(prev) => wanted.max(prev + gap(n)),
            None => wanted,
        });
    }
    // push back what runs over the right edge
    let mut limit = WIDTH - 8.0 - w;
    for n in (0..out.len()).rev() {
        out[n] = out[n].min(limit).max(0.0);
        limit = out[n] - gap(n);
    }
    for s in &mut out {
        *s += LEFT + 4.0;
    }
    out
}

/// Where each leader meets its feature: right under the label where the feature reaches
/// that far, in the order of the labels, so that no leader crosses another (ISO 128-2 §9.1).
fn feet(items: &[&Item], slots: &[f64], x: &dyn Fn(f64) -> f64) -> Vec<f64> {
    const APART: f64 = 1.5;
    let ends = |i: &Item| {
        let [f, b] = i.at.unwrap_or_default().map(x);
        let inset = (0.25 * (f - b)).min(2.0);
        [b + inset, f - inset]
    };
    // how far right each may go and leave room for those after it
    let mut most = vec![f64::INFINITY; items.len()];
    let mut limit = f64::INFINITY;
    for (n, i) in items.iter().enumerate().rev() {
        most[n] = ends(i)[1].min(limit);
        limit = most[n] - APART;
    }
    let mut out: Vec<f64> = Vec::new();
    for ((i, s), most) in items.iter().zip(slots).zip(most) {
        let least = out.last().map_or(f64::NEG_INFINITY, |p| p + APART);
        let least = least.max(ends(i)[0]);
        if least > most + 1e-9 {
            return items.iter().map(|i| x(target(i))).collect();
        }
        out.push(s.min(most).max(least));
    }
    out
}

/// The pieces of a contour that do not run along the axis.
fn off_axis(c: &[(f64, f64)]) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut open = false;
    for (n, a) in c.iter().enumerate() {
        let b = c[(n + 1) % c.len()];
        if (a.1 < 1e-6 && b.1 < 1e-6) || near(*a, b) {
            open &= near(*a, b);
            continue;
        }
        match out.last_mut() {
            Some(run) if open => run.push(b),
            _ => out.push(vec![*a, b]),
        }
        open = true;
    }
    out
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

/// The corners of a contour: where it turns by more than 15°, so not the points of an arc.
fn corners(c: &[(f64, f64)]) -> Vec<(f64, f64)> {
    c.windows(3)
        .filter(|w| {
            let a = (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0);
            let b = (w[2].1 - w[1].1).atan2(w[2].0 - w[1].0);
            let t = (b - a).abs() % std::f64::consts::TAU;
            t.min(std::f64::consts::TAU - t) > 15f64.to_radians()
        })
        .map(|w| w[1])
        .collect()
}

/// The largest (or smallest) radius of a contour at `z`, 0 off its ends.
fn radius_at(c: &[(f64, f64)], z: f64, smallest: bool) -> f64 {
    let hits = c.windows(2).filter_map(|w| {
        let (a, b) = if w[0].0 <= w[1].0 {
            (w[0], w[1])
        } else {
            (w[1], w[0])
        };
        if z < a.0 - 1e-9 || z > b.0 + 1e-9 {
            return None;
        }
        if b.0 - a.0 < 1e-9 {
            return Some(if smallest { a.1.min(b.1) } else { a.1.max(b.1) });
        }
        Some(a.1 + (b.1 - a.1) * ((z - a.0) / (b.0 - a.0)).clamp(0.0, 1.0))
    });
    if smallest {
        let r = hits.fold(f64::INFINITY, f64::min);
        if r.is_finite() {
            r
        } else {
            0.0
        }
    } else {
        hits.fold(0.0, f64::max)
    }
}

/// Hatching at 45° inside a closed polygon, lines `pitch` mm apart (ISO 128-3 §7.2). The
/// lines of two polygons continue each other.
fn hatch(polygon: &[(f64, f64)], pitch: f64) -> Vec<[(f64, f64); 2]> {
    // along a line x + y = c
    let step = pitch * std::f64::consts::SQRT_2;
    let sums = polygon.iter().map(|(x, y)| x + y);
    let (lo, hi) = sums.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), s| {
        (l.min(s), h.max(s))
    });
    let mut out = Vec::new();
    if polygon.len() < 3 {
        return out;
    }
    let mut c = ((lo / step).floor() + 0.5) * step;
    while c < hi {
        let mut cuts: Vec<f64> = Vec::new();
        for (i, a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            let (sa, sb) = (a.0 + a.1 - c, b.0 + b.1 - c);
            if (sa < 0.0) != (sb < 0.0) {
                cuts.push(a.0 + (b.0 - a.0) * sa / (sa - sb));
            }
        }
        cuts.sort_by(f64::total_cmp);
        for w in cuts.chunks_exact(2) {
            out.push([(w[0], c - w[0]), (w[1], c - w[1])]);
        }
        c += step;
    }
    out
}

pub fn pdf(r: &Report, language: Language) -> Vec<u8> {
    let fonts = Fonts::new();
    let mut b = Book {
        fonts: &fonts,
        r,
        language,
        pages: Vec::new(),
        y: 0.0,
    };
    b.begin();
    b.cover();
    b.drawing();
    b.begin();
    b.table();
    b.method();
    b.title_blocks();
    let title = format!(
        "{} {} {}",
        b.say("Measurement report"),
        r.header.number,
        r.part
    );
    pdf::write(&fonts, &b.pages, title.trim(), language.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: DIN EN ISO 129-1:2022 §4.1.1 (decimal comma), §4.1.7 (examples 1 and 2:
    // signs, none at zero), §6.2 (value, space, upper over lower deviation).
    #[test]
    fn dimensions_are_written_as_iso_129_1_asks() {
        let two = |v: &str, up: &str, lo: &str| (v.to_string(), Some([up.into(), lo.into()]));
        assert_eq!(split("55 +0.2/-0.15"), two("55", "+0,2", "−0,15"));
        assert_eq!(split("55 0/-0.15"), two("55", "0", "−0,15"));
        assert_eq!(split("Ø9.5 ±0.2"), ("Ø9,5 ±0,2".into(), None));
        assert_eq!(split("Ø20 h6"), ("Ø20 h6".into(), None));
        assert_eq!(split("M24x1.5-6H"), ("M24×1,5-6H".into(), None));
        // names and dates stay as they are
        assert_eq!(shown("shaft-2 v1. 2026-12-21"), "shaft-2 v1. 2026-12-21");
    }

    // Reference: DIN EN ISO 128-3:2024 Figure 15: the cut ends at the centre line without
    // an edge of its own.
    #[test]
    fn a_section_has_no_edge_on_the_axis() {
        let blind = [
            (-20.0, 0.0),
            (-20.0, 8.0),
            (0.0, 8.0),
            (0.0, 5.0),
            (-10.0, 5.0),
            (-10.0, 0.0),
        ];
        assert_eq!(off_axis(&blind), [blind.to_vec()]);
        let through = [(-20.0, 5.0), (-20.0, 8.0), (0.0, 8.0), (0.0, 5.0)];
        let runs = off_axis(&through);
        assert_eq!(runs.len(), 1);
        assert_eq!(
            (runs[0].len(), runs[0][0], runs[0][4]),
            (5, through[0], through[0])
        );
    }

    // Reference: DIN EN ISO 128-2:2023 §9.1: leader lines do not cross.
    #[test]
    fn leaders_keep_the_order_of_their_labels() {
        let item = |f: f64, b: f64, side| Item {
            no: 1,
            kind: Kind::Diameter,
            side,
            label: "Ø20 h6".into(),
            source: String::new(),
            limits: [None, None],
            nominal: 20.0,
            at: Some([f, b]),
            value: None,
            method: String::new(),
            decision: Decision::Unmeasured,
            geometry: None,
            datum: None,
        };
        let items = [
            item(-30.0, -60.0, Side::Outer),
            item(-21.0, -24.0, Side::Outer),
            item(0.0, -21.0, Side::Outer),
            item(0.0, -10.0, Side::Inner),
        ];
        let items: Vec<&Item> = items.iter().collect();
        for (k, w) in [(2.0, 30.0), (0.5, 40.0), (0.1, 40.0)] {
            let x = |z: f64| 160.0 + k * z;
            let slots = slots(&items, 1, w, 3.0, &x);
            let feet = feet(&items, &slots, &x);
            for n in 0..items.len() {
                let [f, b] = items[n].at.unwrap().map(x);
                assert!(feet[n] >= b - 1e-9 && feet[n] <= f + 1e-9);
                if n > 0 {
                    assert!(slots[n] > slots[n - 1] && feet[n] > feet[n - 1], "{feet:?}");
                }
            }
        }
    }

    // Reference: closed form. Hatch lines `p` apart cover a polygon of area A with a total
    // length of A / p.
    #[test]
    fn the_hatching_stays_inside_the_section() {
        // an L: 40 × 20 less 30 × 10
        let l = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 10.0),
            (10.0, 10.0),
            (10.0, 20.0),
            (0.0, 20.0),
        ];
        let lines = hatch(&l, 0.05);
        let total: f64 = lines
            .iter()
            .map(|[a, b]| (a.0 - b.0).hypot(a.1 - b.1))
            .sum();
        assert!((total * 0.05 - 500.0).abs() < 1.0, "{}", total * 0.05);
        for [a, b] in lines {
            let m = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
            assert!(m.0 < 10.0 + 1e-9 || m.1 < 10.0 + 1e-9, "{m:?}");
        }
    }
}
