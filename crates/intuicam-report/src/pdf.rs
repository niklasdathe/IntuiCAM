//! A small PDF writer: vector pages in millimetres with embedded, searchable text.
//!
//! Source of the format: ISO 32000-1:2008 (§7 syntax, §8.4–8.5 graphics state and paths,
//! §9.6.5 Type 3 fonts, §9.7 composite fonts with `Identity-H`, §9.10.3 `ToUnicode`). Prose
//! and tables are set in Roboto, the typeface of the Intui programs; drawing and title block
//! are lettered to ISO 3098 type B, as a Type 3 font of stroked lines.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;

use ttf_parser::Face;

use crate::lettering::{self, Step, GLYPHS, LINE, SPACE};

const REGULAR: &[u8] = include_bytes!("../../intuicam-theme/assets/fonts/Roboto-Regular.ttf");
const MEDIUM: &[u8] = include_bytes!("../../intuicam-theme/assets/fonts/Roboto-Medium.ttf");

/// Millimetres to PDF points.
const PT: f64 = 72.0 / 25.4;

/// An RGB colour, 0–255.
pub type Colour = [u8; 3];

/// Horizontal anchor of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// The two typefaces, for measuring and embedding.
pub struct Fonts {
    faces: [Face<'static>; 2],
}

impl Fonts {
    pub fn new() -> Self {
        Self {
            faces: [REGULAR, MEDIUM].map(|d| Face::parse(d, 0).expect("bundled font")),
        }
    }

    fn face(&self, bold: bool) -> &Face<'static> {
        &self.faces[usize::from(bold)]
    }

    /// The glyph of `c`; a character the font lacks shows as `?`, never as nothing.
    fn glyph(&self, bold: bool, c: char) -> (u16, char) {
        let f = self.face(bold);
        match f.glyph_index(c) {
            Some(g) => (g.0, c),
            None => (f.glyph_index('?').map_or(0, |g| g.0), '?'),
        }
    }

    fn advance(&self, bold: bool, glyph: u16) -> f64 {
        let f = self.face(bold);
        let units = f.glyph_hor_advance(ttf_parser::GlyphId(glyph)).unwrap_or(0);
        f64::from(units) / f64::from(f.units_per_em())
    }

    /// The font size (mm) whose capitals are `h` mm high.
    pub fn size_for_capitals(&self, bold: bool, h: f64) -> f64 {
        let f = self.face(bold);
        h * f64::from(f.units_per_em()) / f64::from(f.capital_height().unwrap_or(1456))
    }

    /// Width (mm) of `text` with capitals `h` mm high.
    pub fn width(&self, bold: bool, h: f64, text: &str) -> f64 {
        let em = self.size_for_capitals(bold, h);
        text.chars()
            .map(|c| self.advance(bold, self.glyph(bold, c).0) * em)
            .sum()
    }

    /// Breaks `text` into lines at most `width` mm wide; a longer word is broken inside.
    pub fn wrap(&self, bold: bool, h: f64, text: &str, width: f64) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in text.split_whitespace() {
            let line = lines.last_mut().expect("never empty");
            let longer = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if self.width(bold, h, &longer) <= width {
                *line = longer;
                continue;
            }
            if !line.is_empty() {
                lines.push(String::new());
            }
            for c in word.chars() {
                let line = lines.last_mut().expect("never empty");
                let mut longer = line.clone();
                longer.push(c);
                if !line.is_empty() && self.width(bold, h, &longer) > width {
                    lines.push(c.to_string());
                } else {
                    *line = longer;
                }
            }
        }
        lines
    }

    /// `text`, shortened with `…` to `width` mm.
    pub fn fit(&self, bold: bool, h: f64, text: &str, width: f64) -> String {
        shorten(text, |s| self.width(bold, h, s) <= width)
    }

    /// `text` in runs that are lettered, or in Roboto: a whole word with a character the
    /// lettering lacks, so that readers of the file still find it as one word.
    fn runs(text: &str) -> Vec<(bool, String)> {
        let mut runs: Vec<(bool, String)> = Vec::new();
        for word in text.split_inclusive(' ') {
            let lettered = word.chars().all(|c| lettering::index(c).is_some());
            match runs.last_mut() {
                Some((same, run)) if *same == lettered => run.push_str(word),
                _ => runs.push((lettered, word.to_string())),
            }
        }
        runs
    }

    /// From the left edge of a run to that of the next (mm).
    fn run_advance(&self, h: f64, lettered: bool, run: &str) -> f64 {
        if !lettered {
            return self.width(false, h, run) + 0.1 * h * SPACE;
        }
        let tenths: f64 = run
            .chars()
            .filter_map(lettering::index)
            .map(|i| GLYPHS[i].advance())
            .sum();
        0.1 * h * tenths
    }

    /// Width (mm) of `text` as [`Page::letter`] writes it.
    pub fn letter_width(&self, h: f64, text: &str) -> f64 {
        let w: f64 = Self::runs(text)
            .iter()
            .map(|(lettered, run)| self.run_advance(h, *lettered, run))
            .sum();
        (w - 0.1 * h * SPACE).max(0.0)
    }

    /// [`Self::fit`] for [`Page::letter`].
    pub fn letter_fit(&self, h: f64, text: &str, width: f64) -> String {
        shorten(text, |s| self.letter_width(h, s) <= width)
    }
}

/// `text`, shortened with `…` until it `fits`.
fn shorten(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.to_string();
    }
    let mut s = text.to_string();
    while !s.is_empty() && !fits(&format!("{s}…")) {
        s.pop();
    }
    format!("{}…", s.trim_end())
}

/// One page, drawn in millimetres from its top left corner, `y` downwards.
pub struct Page<'f> {
    fonts: &'f Fonts,
    height: f64,
    width: f64,
    ops: String,
    used: [BTreeMap<u16, char>; 2],
    /// Places in [`GLYPHS`].
    lettered: BTreeSet<usize>,
}

impl<'f> Page<'f> {
    /// The fonts it is written with.
    pub fn fonts(&self) -> &'f Fonts {
        self.fonts
    }

    pub fn new(fonts: &'f Fonts, width: f64, height: f64) -> Self {
        Self {
            fonts,
            height,
            width,
            ops: String::new(),
            used: [BTreeMap::new(), BTreeMap::new()],
            lettered: BTreeSet::new(),
        }
    }

    fn at(&self, x: f64, y: f64) -> (f64, f64) {
        (x * PT, (self.height - y) * PT)
    }

    fn rgb(c: Colour, op: &str) -> String {
        let [r, g, b] = c.map(|v| f64::from(v) / 255.0);
        format!("{r:.3} {g:.3} {b:.3} {op}\n")
    }

    fn path(&mut self, points: &[(f64, f64)], close: bool) {
        for (i, &(x, y)) in points.iter().enumerate() {
            let (x, y) = self.at(x, y);
            let _ = writeln!(self.ops, "{x:.3} {y:.3} {}", if i == 0 { "m" } else { "l" });
        }
        if close {
            self.ops.push_str("h\n");
        }
    }

    /// A polyline `w` mm wide; `dash` in mm, empty for a continuous line.
    pub fn line(&mut self, points: &[(f64, f64)], w: f64, colour: Colour, dash: &[f64]) {
        let pattern: Vec<String> = dash.iter().map(|d| format!("{:.3}", d * PT)).collect();
        let _ = writeln!(
            self.ops,
            "{}{:.3} w [{}] 0 d 1 j",
            Self::rgb(colour, "RG"),
            w * PT,
            pattern.join(" ")
        );
        self.path(points, false);
        self.ops.push_str("S\n");
    }

    /// A filled polygon.
    pub fn fill(&mut self, points: &[(f64, f64)], colour: Colour) {
        self.ops.push_str(&Self::rgb(colour, "rg"));
        self.path(points, true);
        self.ops.push_str("f\n");
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, colour: Colour) {
        self.fill(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], colour);
    }

    pub fn frame(&mut self, x: f64, y: f64, w: f64, h: f64, line: f64, colour: Colour) {
        let p = [
            (x, y),
            (x + w, y),
            (x + w, y + h),
            (x, y + h),
            (x, y),
            (x + w, y),
        ];
        self.line(&p, line, colour, &[]);
    }

    /// A circle as a 48-sided polygon: under 5 µm from round at the sizes used here.
    pub fn circle(&mut self, x: f64, y: f64, r: f64, fill: Option<Colour>, line: Option<Colour>) {
        let p: Vec<(f64, f64)> = (0..=48)
            .map(|i| {
                let a = f64::from(i) * std::f64::consts::TAU / 48.0;
                (x + r * a.cos(), y + r * a.sin())
            })
            .collect();
        if let Some(c) = fill {
            self.fill(&p, c);
        }
        if let Some(c) = line {
            self.line(&p, 0.25, c, &[]);
        }
    }

    /// Text on the baseline `y` with capitals `h` mm high.
    #[allow(clippy::too_many_arguments)] // a drawing primitive
    pub fn text(
        &mut self,
        x: f64,
        y: f64,
        h: f64,
        bold: bool,
        anchor: Anchor,
        colour: Colour,
        text: &str,
    ) {
        let w = self.fonts.width(bold, h, text);
        let x = match anchor {
            Anchor::Start => x,
            Anchor::Middle => x - 0.5 * w,
            Anchor::End => x - w,
        };
        let mut hex = String::new();
        for c in text.chars() {
            let (g, shown) = self.fonts.glyph(bold, c);
            self.used[usize::from(bold)].entry(g).or_insert(shown);
            let _ = write!(hex, "{g:04X}");
        }
        let (px, py) = self.at(x, y);
        let _ = writeln!(
            self.ops,
            "BT {}/F{} {:.3} Tf {px:.3} {py:.3} Td <{hex}> Tj ET",
            Self::rgb(colour, "rg"),
            usize::from(bold),
            self.fonts.size_for_capitals(bold, h) * PT,
        );
    }

    /// Lettering to ISO 3098 type B on the baseline `y`, `h` mm high.
    pub fn letter(&mut self, x: f64, y: f64, h: f64, anchor: Anchor, colour: Colour, text: &str) {
        let w = self.fonts.letter_width(h, text);
        let mut x = match anchor {
            Anchor::Start => x,
            Anchor::Middle => x - 0.5 * w,
            Anchor::End => x - w,
        };
        for (lettered, run) in Fonts::runs(text) {
            if lettered {
                let mut hex = String::new();
                for i in run.chars().filter_map(lettering::index) {
                    self.lettered.insert(i);
                    let _ = write!(hex, "{:02X}", code(i));
                }
                let (px, py) = self.at(x, y);
                let _ = writeln!(
                    self.ops,
                    "BT {}/F2 {:.3} Tf {px:.3} {py:.3} Td <{hex}> Tj ET",
                    Self::rgb(colour, "RG"),
                    h * PT,
                );
            } else {
                self.text(x, y, h, false, Anchor::Start, colour, &run);
            }
            x += self.fonts.run_advance(h, lettered, &run);
        }
    }
}

/// The character code of a letter in its font.
fn code(index: usize) -> u8 {
    u8::try_from(index + 1).expect("fewer than 255 letters")
}

fn flate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).expect("writing to memory");
    e.finish().expect("writing to memory")
}

/// A text string object in UTF-16BE (ISO 32000-1 §7.9.2.2).
fn text_string(s: &str) -> String {
    let mut out = String::from("<FEFF");
    for u in s.encode_utf16() {
        let _ = write!(out, "{u:04X}");
    }
    out.push('>');
    out
}

#[derive(Default)]
struct File {
    out: Vec<u8>,
    offsets: Vec<usize>,
}

impl File {
    /// Writes the next object and returns its number.
    fn object(&mut self, body: &[u8]) -> usize {
        self.offsets.push(self.out.len());
        let n = self.offsets.len();
        self.out.extend(format!("{n} 0 obj\n").bytes());
        self.out.extend(body);
        self.out.extend(b"\nendobj\n");
        n
    }

    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        let z = flate(data);
        let mut body = format!(
            "<< {dict} /Filter /FlateDecode /Length {} >>\nstream\n",
            z.len()
        )
        .into_bytes();
        body.extend(z);
        body.extend(b"\nendstream");
        self.object(&body)
    }

    /// The `ToUnicode` map of character codes `bytes` long, given in hexadecimal.
    fn unicode_map(&mut self, bytes: usize, codes: &[(String, char)]) -> usize {
        let (from, to) = ("00".repeat(bytes), "FF".repeat(bytes));
        let mut map = format!("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /U def /CMapType 2 def 1 begincodespacerange <{from}> <{to}> endcodespacerange\n");
        for part in codes.chunks(100) {
            let _ = writeln!(map, "{} beginbfchar", part.len());
            for (code, c) in part {
                let mut units = [0; 2];
                let _ = write!(map, "<{code}> <");
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(map, "{u:04X}");
                }
                map.push_str(">\n");
            }
            map.push_str("endbfchar\n");
        }
        map.push_str("endcmap CMapName currentdict /CMap defineresource pop end end\n");
        self.stream("", map.as_bytes())
    }

    /// The lettering as a Type 3 font: a tenth of the height is one unit.
    fn lettering(&mut self, used: &BTreeSet<usize>) -> usize {
        let (mut procs, mut names) = (String::new(), String::new());
        let mut widths = vec![0.0; used.last().map_or(1, |i| i + 1)];
        let mut codes = Vec::new();
        for &i in used {
            let g = &GLYPHS[i];
            widths[i] = g.advance();
            // `d0`: the lines take the colour they are given outside
            let mut ops = format!("{} 0 d0 {LINE} w 1 J 1 j [] 0 d\n", g.advance());
            for ((x, y), steps) in &g.strokes {
                let _ = writeln!(ops, "{x} {y} m");
                for s in steps {
                    let _ = match s {
                        Step::Line((x, y)) => writeln!(ops, "{x} {y} l"),
                        Step::Curve(a, b, c) => writeln!(
                            ops,
                            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                            a.0, a.1, b.0, b.1, c.0, c.1
                        ),
                    };
                }
                ops.push_str("S\n");
            }
            let proc = self.stream("", ops.as_bytes());
            let n = code(i);
            let _ = write!(procs, "/g{n} {proc} 0 R ");
            let _ = write!(names, "{n} /g{n} ");
            codes.push((format!("{n:02X}"), g.c));
        }
        let unicode = self.unicode_map(1, &codes);
        let last = widths.len();
        let widths: Vec<String> = widths.iter().map(ToString::to_string).collect();
        self.object(
            format!(
                "<< /Type /Font /Subtype /Type3 /Name /F2 /FontBBox [0 -4 11 13] /FontMatrix [0.1 0 0 0.1 0 0] /CharProcs << {procs}>> /Encoding << /Type /Encoding /Differences [{names}] >> /FirstChar 1 /LastChar {last} /Widths [{}] /Resources << >> /ToUnicode {unicode} 0 R >>",
                widths.join(" ")
            )
            .as_bytes(),
        )
    }

    fn font(&mut self, fonts: &Fonts, bold: bool, used: &BTreeMap<u16, char>) -> usize {
        let (data, name) = if bold {
            (MEDIUM, "Roboto-Medium")
        } else {
            (REGULAR, "Roboto-Regular")
        };
        let f = fonts.face(bold);
        let em = 1000.0 / f64::from(f.units_per_em());
        let k = |v: i16| f64::from(v) * em;
        let file = self.stream(&format!("/Length1 {}", data.len()), data);
        let b = f.global_bounding_box();
        let descriptor = self.object(
            format!(
                "<< /Type /FontDescriptor /FontName /{name} /Flags 32 /FontBBox [{:.0} {:.0} {:.0} {:.0}] /ItalicAngle 0 /Ascent {:.0} /Descent {:.0} /CapHeight {:.0} /StemV {} /FontFile2 {file} 0 R >>",
                k(b.x_min), k(b.y_min), k(b.x_max), k(b.y_max),
                k(f.ascender()), k(f.descender()), k(f.capital_height().unwrap_or(1456)),
                if bold { 110 } else { 80 },
            )
            .as_bytes(),
        );
        let mut widths = String::new();
        for g in used.keys() {
            let _ = write!(widths, "{g} [{:.1}] ", fonts.advance(bold, *g) * 1000.0);
        }
        let codes: Vec<_> = used.iter().map(|(g, c)| (format!("{g:04X}"), *c)).collect();
        let unicode = self.unicode_map(2, &codes);
        let cid = self.object(
            format!(
                "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /W [{widths}] /CIDToGIDMap /Identity >>"
            )
            .as_bytes(),
        );
        self.object(
            format!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {unicode} 0 R >>"
            )
            .as_bytes(),
        )
    }
}

/// The finished file.
pub fn write(fonts: &Fonts, pages: &[Page<'_>], title: &str, language: &str) -> Vec<u8> {
    let mut f = File::default();
    f.out.extend(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
    let font = [false, true].map(|bold| {
        let mut used = BTreeMap::new();
        for p in pages {
            used.extend(p.used[usize::from(bold)].iter().map(|(g, c)| (*g, *c)));
        }
        f.font(fonts, bold, &used)
    });
    let lettered = pages
        .iter()
        .flat_map(|p| p.lettered.iter().copied())
        .collect();
    let lettering = f.lettering(&lettered);
    let contents: Vec<usize> = pages
        .iter()
        .map(|p| f.stream("", p.ops.as_bytes()))
        .collect();
    // the page tree comes after its pages, so its number is known in advance
    let tree = f.offsets.len() + pages.len() + 1;
    let mut kids = String::new();
    for (p, c) in pages.iter().zip(contents) {
        let n = f.object(
            format!(
                "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {:.3} {:.3}] /Resources << /Font << /F0 {} 0 R /F1 {} 0 R /F2 {lettering} 0 R >> >> /Contents {c} 0 R >>",
                p.width * PT, p.height * PT, font[0], font[1]
            )
            .as_bytes(),
        );
        let _ = write!(kids, "{n} 0 R ");
    }
    f.object(format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()).as_bytes());
    let catalog = f.object(
        format!("<< /Type /Catalog /Pages {tree} 0 R /Lang ({language}) /ViewerPreferences << /DisplayDocTitle true >> >>")
            .as_bytes(),
    );
    let info =
        f.object(format!("<< /Title {} /Producer (IntuiCAM) >>", text_string(title)).as_bytes());
    let xref = f.out.len();
    let n = f.offsets.len() + 1;
    let mut end = format!("xref\n0 {n}\n0000000000 65535 f \n");
    for o in &f.offsets {
        let _ = writeln!(end, "{o:010} 00000 n ");
    }
    let _ = write!(
        end,
        "trailer\n<< /Size {n} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    );
    f.out.extend(end.bytes());
    f.out
}
