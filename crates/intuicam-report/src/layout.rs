//! The pages of the report.

use intuicam_analysis::features::Side;
use intuicam_project::Decision;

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

/// Line widths (mm, ISO 128-2 line group 0.5).
const WIDE: f64 = 0.5;
const NARROW: f64 = 0.25;

const BLACK: Colour = [20, 22, 25];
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
    p.text(
        x,
        y + 0.5 * SMALL,
        SMALL,
        true,
        Anchor::Middle,
        BLACK,
        &no.to_string(),
    );
}

/// A closed filled arrowhead at `tip` pointing along `(dx, dy)` (ISO 129-1).
fn arrow(p: &mut Page<'_>, tip: (f64, f64), dx: f64, dy: f64) {
    let (l, w) = (2.5, 0.42);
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

fn given(s: &str) -> &str {
    if s.trim().is_empty() {
        "not given"
    } else {
        s
    }
}

/// A measured value or limit with the places its unit is read to.
fn number(i: &Item, v: f64) -> String {
    match i.kind {
        Kind::Roughness => format!("{v:.2}"),
        Kind::Length => format!("{v:.3}"),
        _ => format!("{v:.4}"),
    }
}

struct Book<'a> {
    fonts: &'a Fonts,
    r: &'a Report,
    pages: Vec<Page<'a>>,
    y: f64,
}

impl<'a> Book<'a> {
    fn page(&mut self) -> &mut Page<'a> {
        self.pages.last_mut().expect("begun")
    }

    /// Starts a page: frame, and the banner of simulated data.
    fn begin(&mut self) {
        let mut p = Page::new(self.fonts, SHEET.0, SHEET.1);
        self.y = TOP;
        if self.r.simulated == Some(true) {
            p.rect(LEFT, TOP, WIDTH, 7.0, colour(Decision::NonConform));
            p.text(
                LEFT + 0.5 * WIDTH,
                TOP + 4.8,
                NORMAL,
                true,
                Anchor::Middle,
                WHITE,
                "SIMULATED DATA. No part was measured for this report.",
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
        let y = self.y;
        self.page()
            .text(LEFT + 4.0, y, 3.5, true, Anchor::Start, BLACK, text);
        self.y += 2.5;
    }

    /// A paragraph, broken across pages where needed.
    fn paragraph(&mut self, text: &str, bullet: bool) {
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
                let shown = self
                    .fonts
                    .fit(!missing, NORMAL * 0.8, given(value), w - 3.0);
                let p = self.page();
                p.text(x, y - 3.4, 1.5, false, Anchor::Start, GREY, name);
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
        let y = self.y;
        self.page().text(
            LEFT + 4.0,
            y,
            LARGE,
            true,
            Anchor::Start,
            BLACK,
            "Measurement report",
        );
        let no = self
            .fonts
            .fit(false, NORMAL, &format!("No. {}", given(&h.number)), 95.0);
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
            (Decision::Conform, n) if n != 1 => format!("{n} conform"),
            (Decision::NonConform, n) if n != 1 => format!("{n} do not conform"),
            (_, n) => format!("{n} {}", word(d)),
        })
        .collect::<Vec<_>>()
        .join(", ");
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
            headline,
        );
        p.text(
            LEFT + 14.5,
            y + 10.6,
            SMALL,
            false,
            Anchor::Start,
            BLACK,
            &format!("{total} characteristics: {counts}. Decided by ISO 14253-1:2017, expanded uncertainty k = 2."),
        );
        self.y += 14.0;
        let temperature = h
            .temperature_c
            .map_or(String::new(), |t| format!("{} °C", trimmed(t, 1)));
        let fields = [
            ("Part", r.part.clone()),
            ("Drawing, revision", join(&h.drawing, &h.revision)),
            ("Serial or batch number", h.serial.clone()),
            ("Material", r.material.clone()),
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

        // labels: a staircase of `rows`, so that no leader crosses a label
        const BOX_W: f64 = 29.0;
        const BOX_H: f64 = 9.0;
        const STEP: f64 = 3.0;
        let usable = WIDTH - 8.0;
        #[allow(clippy::cast_precision_loss)]
        let needs = |rows: usize| {
            let full = above.len() / rows;
            let rest = above.len() % rows;
            let group = |n: usize| (n - 1) as f64 * STEP + BOX_W + 1.0;
            full as f64 * group(rows) + if rest > 0 { group(rest) } else { 0.0 }
        };
        let rows = (1..=5).find(|r| needs(*r) <= usable);
        // more than that: the numbers alone, their sizes are in the list
        let (rows, box_w, box_h) = rows.map_or((1, 4.4, 5.0), |r| (r, BOX_W, BOX_H));
        #[allow(clippy::cast_precision_loss)]
        let labels_h = if above.is_empty() {
            0.0
        } else {
            rows as f64 * (box_h + 1.0) + 9.0
        };

        // lengths: parallel dimensioning from the front face
        const PITCH: f64 = 6.5;
        let room = bottom - top - labels_h - 14.0;
        // the part keeps at least 25 mm; the overall length always stays
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fits = (((room - 25.0) / PITCH).floor().max(1.0) as usize).min(9);
        let shown: Vec<&Item> = if lengths.len() <= fits {
            lengths.clone()
        } else {
            let mut v = lengths[..fits - 1].to_vec();
            v.extend(lengths.last());
            v
        };
        #[allow(clippy::cast_precision_loss)]
        let lengths_h = shown.len() as f64 * PITCH + 4.0;

        // the largest recommended scale that fits (ISO 5455)
        let scales = [
            50.0, 20.0, 10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1, 0.05, 0.02, 0.01,
        ];
        let part_h = room - lengths_h;
        let k = scales
            .into_iter()
            .find(|k| k * d.length <= usable - 16.0 && 2.0 * k * d.radius <= part_h)
            .unwrap_or(0.005);
        let scale = if k >= 1.0 {
            format!("{k:.0}:1")
        } else {
            format!("1:{:.0}", 1.0 / k)
        };
        let front = LEFT + 0.5 * (WIDTH + k * d.length);
        // what is left over goes around the drawing
        let slack = (part_h - 2.0 * k * d.radius).max(0.0);
        let axis = top + 6.0 + labels_h + 0.5 * slack + k * d.radius;
        let x = |z: f64| front + k * z;
        let up = |rad: f64| axis - k * rad;
        let down = |rad: f64| axis + k * rad;
        let fonts = self.fonts;
        let p = self.pages.last_mut().expect("begun");
        p.text(
            LEFT + 4.0,
            top + 5.0,
            SMALL,
            true,
            Anchor::Start,
            BLACK,
            &format!("Scale {scale}"),
        );
        p.text(
            LEFT + WIDTH - 4.0,
            top + 5.0,
            SMALL,
            false,
            Anchor::End,
            GREY,
            "Dimensions in mm. Numbers in circles: see the list of results.",
        );

        // the view: the lower half from outside, the upper half too, or in section when
        // there is a bore to show (half section, ISO 128-3)
        let outline = |y: &dyn Fn(f64) -> f64| -> Vec<(f64, f64)> {
            d.outer.iter().map(|(z, rad)| (x(*z), y(*rad))).collect()
        };
        for (y, cut) in [(&up as &dyn Fn(f64) -> f64, d.bored), (&down, false)] {
            let mut shape = outline(y);
            let mut face = shape.clone();
            face.push((x(-d.length), axis));
            face.push((front, axis));
            if cut {
                let section: Vec<(f64, f64)> =
                    d.section.iter().map(|(z, rad)| (x(*z), y(*rad))).collect();
                for l in hatch(&section, 2.5) {
                    p.line(&l, NARROW, GREY, &[]);
                }
                let mut closed = section.clone();
                closed.extend(section.first());
                p.line(&closed, WIDE, BLACK, &[]);
                // edges of the bore behind the cut
                for w in corners(&d.section) {
                    let bore = !d.outer.iter().any(|o| near(*o, w)) && w.1 > 1e-6;
                    if bore {
                        p.line(&[(x(w.0), y(w.1)), (x(w.0), axis)], WIDE, BLACK, &[]);
                    }
                }
                if d.section.iter().any(|q| q.0 > -1e-6 && q.1 > 1e-6) {
                    let mouth = d
                        .section
                        .iter()
                        .filter(|q| q.0 > -1e-6)
                        .map(|q| q.1)
                        .fold(f64::INFINITY, f64::min);
                    p.line(&[(front, y(mouth)), (front, axis)], WIDE, BLACK, &[]);
                }
            } else {
                p.fill(&face, PALE);
                shape.insert(0, (front, axis));
                shape.push((x(-d.length), axis));
                p.line(&shape, WIDE, BLACK, &[]);
                for c in corners(&d.outer) {
                    p.line(&[(x(c.0), y(c.1)), (x(c.0), axis)], WIDE, BLACK, &[]);
                }
            }
            // the thread's root as a narrow line (ISO 6410-1); one in a bore shows in the
            // section only
            for (side, [f, b, rad]) in &d.threads {
                if *side == Side::Inner && !cut {
                    continue;
                }
                p.line(&[(x(*f), y(*rad)), (x(*b), y(*rad))], NARROW, BLACK, &[]);
            }
        }
        // the axis: long dash, dot (ISO 128-2 type 04.1)
        p.line(
            &[(x(-d.length) - 5.0, axis), (front + 5.0, axis)],
            NARROW,
            BLACK,
            &[6.0, 0.75, 0.25, 0.75],
        );

        // labels of the diameters and threads
        let slots = slots(&above, rows, box_w + 1.0, STEP, &x);
        let part_top = up(d.radius);
        for (n, (i, sx)) in above.iter().zip(&slots).enumerate() {
            let sx = LEFT + 4.0 + sx;
            #[allow(clippy::cast_precision_loss)]
            let below = (rows - 1 - n % rows) as f64;
            let by = part_top - 9.0 - below * (box_h + 1.0);
            let tx = x(target(i));
            let [zf, zb] = i.at.unwrap_or_default();
            let ty = if i.kind == Kind::Thread {
                // as drawn, which may be the crest or the root
                up(radius_at(
                    &d.section,
                    0.5 * (zf + zb),
                    i.side == Side::Inner,
                ))
            } else {
                up(0.5 * i.nominal)
            };
            p.line(
                &[
                    (sx, by),
                    (sx, part_top - 7.0),
                    (tx, part_top - 3.5),
                    (tx, ty),
                ],
                NARROW,
                BLACK,
                &[],
            );
            arrow(p, (tx, ty), 0.0, 1.0);
            if (box_h - BOX_H).abs() > 1e-9 {
                balloon(p, sx, by - 2.1, i.no);
                continue;
            }
            p.rect(sx, by - box_h, box_w, box_h, WHITE);
            p.frame(sx, by - box_h, box_w, box_h, NARROW, BLACK);
            balloon(p, sx + 2.9, by - 6.2, i.no);
            let text = fonts.fit(true, SMALL, &i.label, box_w - 6.6);
            p.text(sx + 5.8, by - 5.3, SMALL, true, Anchor::Start, BLACK, &text);
            mark(p, sx + 2.9, by - 2.1, i.decision);
            let result = i
                .value
                .as_ref()
                .map_or_else(|| word(i.decision).to_string(), |v| number(i, v.mean));
            p.text(
                sx + 5.8,
                by - 1.2,
                SMALL,
                false,
                Anchor::Start,
                colour(i.decision),
                &result,
            );
        }

        // the lengths
        let part_bottom = down(d.radius);
        for (n, i) in shown.iter().enumerate() {
            let [zf, zb] = i.at.unwrap_or_default();
            #[allow(clippy::cast_precision_loss)]
            let y = part_bottom + 7.0 + n as f64 * PITCH;
            let (a, b) = (x(zb), x(zf));
            // extension lines start on the part
            let start = down(radius_at(&d.outer, zb, false));
            p.line(&[(a, start), (a, y + 1.5)], NARROW, BLACK, &[]);
            p.line(&[(a, y), (b, y)], NARROW, BLACK, &[]);
            if b - a > 6.0 {
                arrow(p, (a, y), -1.0, 0.0);
                arrow(p, (b, y), 1.0, 0.0);
            } else {
                // no room between them: from outside (ISO 129-1)
                p.line(&[(a - 5.0, y), (b + 5.0, y)], NARROW, BLACK, &[]);
                arrow(p, (a, y), 1.0, 0.0);
                arrow(p, (b, y), -1.0, 0.0);
            }
            let mut text = i.label.clone();
            if let Some(v) = &i.value {
                text = format!("{text}   {}", number(i, v.mean));
            }
            let w = fonts.width(true, SMALL, &text) + 10.5;
            // above the line, or behind it when the line is too short
            let (tx, ty) = if w <= b - a - 4.0 {
                (0.5 * (a + b) - 0.5 * w, y - 1.5)
            } else if front + w + 7.0 <= LEFT + WIDTH {
                (b + 6.0, y + 0.9)
            } else {
                // over the extension lines of the others
                p.rect(a - w - 6.5, y - 2.5, w + 1.0, 5.0, WHITE);
                (a - w - 6.0, y + 0.9)
            };
            balloon(p, tx + 2.1, ty - 1.0, i.no);
            p.text(tx + 5.2, ty, SMALL, true, Anchor::Start, BLACK, &text);
            mark(p, tx + w - 2.0, ty - 0.9, i.decision);
        }
        if let Some(last) = shown.len().checked_sub(1) {
            #[allow(clippy::cast_precision_loss)]
            let y = part_bottom + 7.0 + last as f64 * PITCH + 1.5;
            let start = down(radius_at(&d.outer, 0.0, false));
            p.line(&[(front, start), (front, y)], NARROW, BLACK, &[]);
            if shown.len() < lengths.len() {
                let more = format!(
                    "{} more lengths are in the list of results.",
                    lengths.len() - shown.len()
                );
                p.text(
                    LEFT + 4.0,
                    bottom - 2.0,
                    SMALL,
                    false,
                    Anchor::Start,
                    GREY,
                    &more,
                );
            }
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
                "No.",
            );
            p.text(
                LEFT + 12.0,
                y + 4.0,
                SMALL,
                true,
                Anchor::Start,
                BLACK,
                "Specification",
            );
            for (x, t) in COLS {
                p.text(LEFT + x, y + 4.0, SMALL, true, Anchor::End, BLACK, t);
            }
            p.text(
                LEFT + 140.0,
                y + 4.0,
                SMALL,
                true,
                Anchor::Start,
                BLACK,
                "Decision",
            );
            b.y += 6.0;
        };
        self.heading("Results");
        self.paragraph(
            "Values in mm, roughness in µm. Measured: mean. Smallest and largest: local diameters (for a scan, their bounds), or the single readings taken by hand. U: expanded uncertainty, k = 2.",
            false,
        );
        header(self);
        let items = &self.r.items;
        for i in items {
            let notes = self.fonts.wrap(
                false,
                1.6,
                &format!("{}; {}", i.source, i.method),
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
            let name = self.fonts.fit(true, SMALL, &name, 29.5);
            let p = self.page();
            balloon(p, LEFT + 6.4, y - 0.7, i.no);
            p.text(LEFT + 12.0, y, SMALL, true, Anchor::Start, BLACK, &name);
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
                word(i.decision),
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
            .map(|(n, why)| format!("{n} {why}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut scan = format!(
            "Outside diameters: optical profile scan (IntuiSCAN), one section every {} mm, {} of {} sections used.",
            trimmed(r.scan.spacing_mm, 3),
            r.scan.count(intuicam_project::scan::Use::Compared),
            r.scan.stations.len() + r.scan.unplaced,
        );
        if !left_out.is_empty() {
            scan.push_str(&format!(" Left out: {left_out}."));
        }
        self.paragraph(&scan, true);
        if let Some(f) = r.scan.surface {
            self.paragraph(&format!("Surface: {:.1} µm (U = {:.1} µm) were added to every scanned diameter, because a micrometer touches the peaks of the feed marks (Ra {} µm given) and the scan reads their mean line.", f.contact_minus_optical_um, 2.0 * f.u_um, trimmed(f.ra_um, 3)), true);
        }
        for w in &r.scan.warnings {
            self.paragraph(&format!("The scanner warns: {w}"), true);
        }
        self.paragraph("Decision rule (ISO 14253-1:2017 §5.2 to 5.4): a characteristic conforms when its values lie inside the limits by at least U, and does not conform when they lie outside by more than U. In between, neither is proved.", true);
        self.paragraph("Size (ISO 14405-1, ISO 8015): the drawing names no other operator, so every local two-point diameter has to be inside the limits. The scan gives the mean, smallest and largest radius of each section. The mean proves a size outside its limits; twice the smallest and largest radius bound the local diameters and prove it inside. These bounds include the run-out in the chuck, so a good diameter can stay not proved.", true);
        self.paragraph(&format!("Limits: ISO 286-2 for tolerance classes, the drawing's own limits where given, otherwise the general tolerance {}. Lengths are taken from the front face, because the model does not say how the drawing dimensions them.", r.general_tolerance), true);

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
        self.paragraph("Not listed, and not checked: chamfers, radii, cones, edge breaks, and form, orientation, location and run-out tolerances.", true);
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
            self.paragraph(&r.header.remarks, false);
        }

        if self.room() < 21.0 {
            self.begin();
        }
        self.y += 12.0;
        let y = self.y;
        let p = self.page();
        for (x, who) in [
            (LEFT + 4.0, "Date, signature: creator"),
            (LEFT + 96.0, "Date, signature: approval"),
        ] {
            p.line(&[(x, y), (x + 78.0, y)], NARROW, BLACK, &[]);
            p.text(x, y + 3.4, SMALL, false, Anchor::Start, GREY, who);
        }
        self.y += 7.5;
        let y = self.y;
        let end = format!("End of report {}", given(&r.header.number));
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
        let item = join(&h.drawing, &h.revision);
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
                    (75.0, 45.0, "Document type", "Measurement report"),
                    (120.0, 60.0, "Supplementary title: drawing, revision", &item),
                ],
                &[
                    (0.0, 75.0, "Identification number", &h.number),
                    (75.0, 45.0, "Date of issue", &h.issued),
                    (120.0, 18.0, "Language", "en"),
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
                    p.text(
                        LEFT + x + 1.5,
                        y + 2.9,
                        1.5,
                        false,
                        Anchor::Start,
                        GREY,
                        name,
                    );
                    let missing = value.trim().is_empty();
                    let c = if missing { GREY } else { BLACK };
                    let shown = self.fonts.fit(!missing, 2.0, given(value), w - 3.0);
                    p.text(
                        LEFT + x + 1.5,
                        y + 7.1,
                        2.0,
                        !missing,
                        Anchor::Start,
                        c,
                        &shown,
                    );
                }
            }
            p.frame(LEFT, y, WIDTH, TITLE, 0.7, BLACK);
        }
    }
}

fn join(a: &str, b: &str) -> String {
    match (a.trim(), b.trim()) {
        (a, "") => a.to_string(),
        ("", b) => format!("revision {b}"),
        (a, b) => format!("{a}, {b}"),
    }
}

/// Where the leader of a label meets the part (z, mm). A bore's is off the middle, away
/// from the leader of an outside diameter over it.
fn target(i: &Item) -> f64 {
    let [f, b] = i.at.unwrap_or_default();
    let share = if i.side == Side::Inner { 0.3 } else { 0.5 };
    f + share * (b - f)
}

/// The left edges of the labels, from the left of the drawing area: as near to their targets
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

/// Hatching at 45° inside a closed polygon, lines `pitch` mm apart (ISO 128-3).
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
    let mut c = lo + 0.5 * step;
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

pub fn pdf(r: &Report) -> Vec<u8> {
    let fonts = Fonts::new();
    let mut b = Book {
        fonts: &fonts,
        r,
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
    let title = format!("Measurement report {} {}", r.header.number, r.part);
    pdf::write(&fonts, &b.pages, title.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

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
