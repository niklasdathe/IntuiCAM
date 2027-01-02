//! G-code post-processors for lathe plans.
//!
//! Programs are written in the word-address format of ISO 6983-1 / DIN 66025
//! (`N`, `G`, `X`, `Z`, `F`, `S`, `T`, `M` words), in two dialects:
//!
//! * **Fanuc** lathe, G-code system A: `G99` feed per revolution, `G50 S` spindle
//!   speed clamp, `G96`/`G97`, `T0101` tool and offset (Fanuc 0i-TF operator's manual;
//!   **unverified** here, no Fanuc control or simulator is available to test against).
//! * **LinuxCNC**: `G7` diameter mode, `G95`, `G96 D S`, `T1 M6 G43` (LinuxCNC G-code
//!   reference; programs are checked by LinuxCNC's own interpreter in the tests).
//!
//! `X` is a diameter (ISO 6983-1 recommends diameter programming on lathes; LinuxCNC
//! needs `G7`). Plans carry the path of each tool's nose-radius centre; the program
//! carries the path of the *imaginary tool tip*, the point a machinist touches off on
//! the diameter and the face. The offset between them is that of LinuxCNC's lathe
//! tool orientations (`latheorigin_x`/`latheorigin_z` in its interpreter): orientation
//! 2 (external tools, grooving and parting blades) puts the tip at `(−rε, −rε)` from
//! the centre in `(z, r)`, orientation 3 (boring bars) at `(−rε, +rε)`. Because the
//! centre path is already offset from the part, translating it by a constant is exact
//! on tapers and radii: no `G41`/`G42` is needed.
//!
//! Runs of feed moves that lie on a circle within [`PostOptions::arc_tolerance`] are
//! written as one circular interpolation (ISO 6983-1 `G02` clockwise / `G03`
//! counter-clockwise in the ZX plane seen from +Y, i.e. with Z to the right and X up),
//! with the centre as incremental, radius-valued `I` and `K` from the start point
//! (LinuxCNC reads `I` unscaled in `G7`, `read_i` in its interpreter; Fanuc lathes take
//! `I` as a radius per their operator's manuals, **unverified**).
//!
//! The crate does no I/O: it returns text.

use intuicam_cam::shape::edge_directions;
use intuicam_cam::{
    BarStopUse, Finding, MoveKind, Operation, OperationKind, Plan, Spindle, Toolpath,
};
use intuicam_geom::arc_fit::{fit_arcs, Arc, Piece};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MachineProfile, Tailstock, TailstockPlace, ToolStationMap};
use serde::{Deserialize, Serialize};

/// Path tolerance the LinuxCNC post sets with `G64 P` (LinuxCNC G-code reference, "G64
/// Path Blending": the controlled point stays within P of the programmed path). 0.1 µm,
/// a tenth of the program's last digit, because LinuxCNC does not hold P where an arc and
/// a line meet almost tangentially, as arcs with rounded words do (#467): over 80 such
/// corners on the virtual ModuLathe (R 0.2 to 3 mm, up to 1° off tangent, 200 to
/// 1500 mm/min) it left the path by up to 20.3 µm with P 0.001, 1.2 µm with P 0.0002 and
/// 0.4 µm with P 0.0001, which took 0.7 % longer than P 0.001 (exact stops with `G61`:
/// 7 %). Not from a standard; ISO 6983-1 does not define the word (unverified).
pub const LINUXCNC_PATH_TOLERANCE_MM: f64 = 0.0001;

/// G-code dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dialect {
    /// Fanuc lathe, G-code system A.
    Fanuc,
    /// LinuxCNC (`rs274ngc` interpreter) in lathe mode.
    LinuxCnc,
}

impl Dialect {
    /// The dialect a machine profile's `post` identifier names.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "fanuc" => Some(Self::Fanuc),
            "linuxcnc" => Some(Self::LinuxCnc),
            _ => None,
        }
    }
}

/// Which point of the tool the program moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgrammedPoint {
    /// The imaginary tool tip (tools touched off on diameter and face).
    ImaginaryTip,
    /// The nose-radius centre (tools set to their centre: LinuxCNC orientation 9).
    NoseCentre,
}

/// Post-processor settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostOptions {
    /// Program number (`O` word, Fanuc).
    pub program_number: u32,
    /// Name written in the header comment.
    pub program_name: String,
    /// Write `N` sequence numbers.
    pub line_numbers: bool,
    /// Step between sequence numbers.
    pub line_step: u32,
    /// Write comments.
    pub comments: bool,
    /// Decimals for `X` and `Z` (3 = 1 µm).
    pub decimals: usize,
    /// Point the program moves.
    pub programmed_point: ProgrammedPoint,
    /// LinuxCNC: write each thread as one `G76` cycle instead of its `G33` passes. The
    /// cycle is the planned one: LinuxCNC's G76 makes exactly the planned passes
    /// (`intuicam-cam/tests/threading.rs`). Fanuc's G76 counts its passes differently
    /// and is not written.
    pub linuxcnc_g76: bool,
    /// Largest distance (mm) between a written arc and the planned feed moves it
    /// replaces; 0 writes every move as a line. The default, 3 µm, takes in the 2 µm
    /// chord of meshed STEP surfaces and the 0.5 µm tool polygons of the planner.
    pub arc_tolerance: f64,
    /// Optional work coordinate system (`G54`..`G59`) emitted right after the modal
    /// safety preamble (used for multi-setup `G54`/`G55` programs). `None` leaves
    /// single-setup programs unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_offset: Option<intuicam_cam::WorkOffset>,
    /// What the program starts from, written in the header in place of the bar
    /// (`Bar D38.`): a later setup's blank, such as the part of setup 1 turned end for
    /// end in soft jaws (issue #273). `None` names the bar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blank: Option<String>,
}

fn default_arc_tolerance() -> f64 {
    0.003
}

/// Shortest chord (mm) of a written arc: far above the 1 µm resolution of the words, so
/// that rounding never turns an arc into a full circle.
const MIN_ARC_CHORD: f64 = 0.01;

impl PostOptions {
    /// Largest distance (mm) the written program may stand from the planned moves by
    /// design: the arc tolerance plus half the last written decimal (rounding). The
    /// readback judges what the program cuts beyond the plan against this.
    #[must_use]
    pub fn deviation(&self) -> f64 {
        let decimals = i32::try_from(self.decimals.min(9)).unwrap_or(9);
        self.arc_tolerance + 0.5 * 10f64.powi(-decimals)
    }
}

impl Default for PostOptions {
    fn default() -> Self {
        Self {
            program_number: 1,
            program_name: "INTUICAM".into(),
            line_numbers: false,
            line_step: 10,
            comments: true,
            decimals: 3,
            programmed_point: ProgrammedPoint::ImaginaryTip,
            linuxcnc_g76: false,
            arc_tolerance: default_arc_tolerance(),
            work_offset: None,
            blank: None,
        }
    }
}

/// A tool as the control must know it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolEntry {
    /// Tool number.
    pub number: u32,
    /// Nose (corner) radius (mm).
    pub nose_radius: f64,
    /// LinuxCNC lathe tool orientation (0–9; Fanuc's imaginary tip numbers differ
    /// with the turret position, so only this geometric one is given).
    pub orientation: u8,
    /// The edge that leads along `Z` and the one that trails: LinuxCNC's front and back
    /// angle, degrees from `Z+`, clockwise with `X+` downwards (Lathe User Information,
    /// "Tool Orientation"). `None` for a tool on the spindle axis.
    pub edges: Option<[f64; 2]>,
    /// Diameter of a drill (mm).
    pub drill_diameter: Option<f64>,
    /// Tool name.
    pub name: String,
    /// The turret station it stands in, for a tool no tool set places: the bar stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub station: Option<u32>,
}

/// A posted program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    /// Dialect it was written in.
    pub dialect: Dialect,
    /// The G-code.
    pub text: String,
    /// Tools used, in order of first use.
    pub tools: Vec<ToolEntry>,
}

impl Program {
    /// A LinuxCNC tool table (`tool.tbl`) for the tools of this program, with zero
    /// offsets to be touched off on the machine.
    #[must_use]
    pub fn linuxcnc_tool_table(&self) -> String {
        self.linuxcnc_tool_table_at(&ToolStationMap::default())
    }

    /// [`Self::linuxcnc_tool_table`] with each tool's station in `stations` as its pocket
    /// `P`: the station an automatic turret turns to for `T n M6` (LinuxCNC user manual,
    /// "Tool Table"). A tool that is not in `stations` gets its own number.
    #[must_use]
    pub fn linuxcnc_tool_table_at(&self, stations: &ToolStationMap) -> String {
        let mut s = String::new();
        for t in &self.tools {
            s.push_str(&format!(
                "T{n} P{p} X0 Z0 D{d}{edges} Q{q} ;{name}\n",
                n = t.number,
                p = t
                    .station
                    .or_else(|| stations.pocket_of(t.number))
                    .unwrap_or(t.number),
                d = format_number(t.drill_diameter.unwrap_or(2.0 * t.nose_radius), 4),
                edges = t.edges.map_or_else(String::new, |[front, back]| format!(
                    " I{} J{}",
                    format_number(front, 3),
                    format_number(back, 3)
                )),
                q = t.orientation,
                name = ascii(&t.name)
            ));
        }
        s
    }
}

/// LinuxCNC's front and back angle of an operation's tool ([`ToolEntry::edges`]).
fn edges(op: &Operation) -> Option<[f64; 2]> {
    use OperationKind as K;
    let angles = match op.kind {
        K::Drilling | K::CentreDrilling => return None,
        K::Grooving | K::FaceGrooving | K::PartingOff if op.internal => [270.0, 0.0],
        K::Grooving | K::FaceGrooving | K::PartingOff => [90.0, 0.0],
        _ => {
            let [first, second] = edge_directions(&op.outline, op.nose_radius)?;
            // an inside and a left-hand tool stand mirrored: their other edge comes first
            if op.internal == (op.kind == K::BackTurning) {
                [first, second]
            } else {
                [second, first]
            }
        }
    };
    Some(angles.map(|a| a.rem_euclid(360.0)))
}

/// Diameter of the drill of an operation; a centre drill has no single one.
fn drill_diameter(op: &Operation) -> Option<f64> {
    (op.kind == OperationKind::Drilling)
        .then(|| 2.0 * op.outline.iter().map(|p| p.r).fold(0.0, f64::max))
}

/// LinuxCNC lathe tool orientation of an operation's tool.
#[must_use]
pub fn orientation(op: &Operation, point: ProgrammedPoint) -> u8 {
    if matches!(
        op.kind,
        OperationKind::Drilling | OperationKind::CentreDrilling
    ) || op.nose_radius <= 0.0
    {
        0
    } else if point == ProgrammedPoint::NoseCentre {
        9
    } else if op.internal {
        3
    } else if op.kind == OperationKind::BackTurning {
        // a left-hand tool: its imaginary tip stands towards +z, the mirror of 2 in z
        // (LinuxCNC `interp_queue.cc`, `latheorigin_x`/`_z`: orientation 1 is
        // x − r, z + r from the nose centre)
        1
    } else {
        2
    }
}

/// The programmed point for nose-centre position `c` of `op`'s tool (radius `r`, not
/// diameter), per LinuxCNC's `latheorigin_x`/`latheorigin_z`.
#[must_use]
pub fn control_point(op: &Operation, c: Zr, point: ProgrammedPoint) -> Zr {
    let rn = op.nose_radius;
    match orientation(op, point) {
        1 => Zr::new(c.z + rn, c.r - rn),
        2 => Zr::new(c.z - rn, c.r - rn),
        3 => Zr::new(c.z - rn, c.r + rn),
        _ => c,
    }
}

/// Formats a number with at most `decimals` decimals, always with a decimal point
/// (Fanuc reads `X20` as 20 µm on some controls, `X20.` as 20 mm) and without
/// trailing zeros: `20.`, `-1.25`, `0.`.
#[must_use]
pub fn format_number(v: f64, decimals: usize) -> String {
    let s = format!("{:.*}", decimals, v);
    let s = if s.contains('.') {
        s.trim_end_matches('0').to_string()
    } else {
        format!("{s}.")
    };
    if s == "-0." {
        "0.".into()
    } else {
        s
    }
}

/// Comment text reduced to printable ASCII without parentheses (controls reject
/// nested parentheses, and Fanuc only takes ISO 646 characters in comments).
#[must_use]
pub fn ascii(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            'Ø' | 'ø' | '⌀' => out.push('D'),
            '°' => out.push_str("deg"),
            'ε' => out.push('e'),
            'κ' => out.push('k'),
            '≤' => out.push_str("<="),
            '≥' => out.push_str(">="),
            '×' => out.push('x'),
            '²' => out.push('2'),
            'µ' | 'μ' => out.push('u'),
            '–' | '—' | '−' | '→' => out.push('-'),
            '…' => out.push_str("..."),
            '·' => out.push('*'),
            '±' => out.push_str("+/-"),
            '≈' => out.push('~'),
            '∈' => out.push_str(" in "),
            '§' => out.push_str("sec. "),
            '½' => out.push_str("1/2"),
            'π' => out.push_str("pi"),
            'θ' => out.push_str("theta"),
            'Δ' => out.push_str("delta"),
            'σ' => out.push_str("sigma"),
            '(' | '[' => out.push('<'),
            ')' | ']' => out.push('>'),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// Where a threading cycle's moves stand in an operation's path: the index of its first
/// move and their count, if the path holds them unchanged after a move to its start.
fn cycle_span(path: &Toolpath, c: &intuicam_cam::ThreadCycle) -> Option<(usize, usize)> {
    let cyc = c.path();
    let n = cyc.moves.len();
    let same = |a: Zr, b: Zr| a.distance(b) < 1e-9;
    (0..=path.moves.len().checked_sub(n)?)
        .find(|&i| {
            let before = if i == 0 {
                path.start
            } else {
                path.moves[i - 1].to
            };
            same(before, cyc.start)
                && path.moves[i..i + n]
                    .iter()
                    .zip(&cyc.moves)
                    .all(|(a, b)| a.kind == b.kind && same(a.to, b.to))
        })
        .map(|i| (i, n))
}

struct Writer<'a> {
    out: String,
    n: u32,
    opts: &'a PostOptions,
    dialect: Dialect,
    pos: Option<Zr>,
    motion: Option<u8>,
    feed: Option<f64>,
    /// How often the program has ended so far for the lid to be opened; `None` where it waits
    /// at `M00` instead.
    ended: Option<u32>,
}

/// Longest comment text on one line. LinuxCNC refuses any block longer than 255
/// characters ("Command too long", `LINELEN` in its rs274ngc interpreter), and other
/// controls display far less, so longer comments go on several comment lines.
const COMMENT_WIDTH: usize = 72;

/// Splits `text` into lines of at most `width` characters, at spaces where it can.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let mut word = word;
        loop {
            let room = if line.is_empty() {
                width
            } else {
                width.saturating_sub(line.len() + 1)
            };
            if word.len() <= room {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                break;
            }
            if line.is_empty() {
                // a word longer than a line is cut (comments are ASCII here)
                lines.push(word[..width].to_string());
                word = &word[width..];
            } else {
                lines.push(std::mem::take(&mut line));
            }
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

impl Writer<'_> {
    fn line(&mut self, words: &str) {
        if self.opts.line_numbers {
            self.n += self.opts.line_step;
            self.out.push_str(&format!("N{} ", self.n));
        }
        self.out.push_str(words);
        self.out.push('\n');
    }

    /// A message LinuxCNC puts on the operator's screen (G-code reference, "Messages"). It
    /// tells what to do next, so it is there without [`PostOptions::comments`] too.
    fn message(&mut self, text: &str) {
        self.line(&format!("(MSG, {})", ascii(text)));
    }

    fn comment(&mut self, text: &str) {
        if self.opts.comments {
            let c = ascii(text);
            let c = if self.dialect == Dialect::Fanuc {
                c.to_ascii_uppercase()
            } else {
                c
            };
            for part in wrap(&c, COMMENT_WIDTH) {
                self.out.push_str(&format!("({part})\n"));
            }
        }
    }

    /// Stops for the operator to do `what`, reaching into the machine: at `M00` (ISO 6983-1), or
    /// by ending the program ([`ask_where`]). What follows is then for the next start, which
    /// knows neither the modal words nor the tool.
    fn stop_for(&mut self, what: &[String]) {
        let Some(k) = self.ended else {
            for (i, text) in what.iter().enumerate() {
                let last = i + 1 == what.len();
                self.comment(&format!(
                    "{text}{}",
                    if last { ", THEN CYCLE START" } else { "" }
                ));
            }
            self.line("M00");
            return;
        };
        // the step counts only once the slides stand: LinuxCNC reads ahead of them, and stops
        // that for M66 (G-code reference, "M66 Wait on Input")
        self.line("M66 E0 L0");
        self.line(&format!("#<_intuicam_step> = {}", k + 1));
        self.line(&format!("#<_intuicam_program> = {PROGRAM_KEY}"));
        self.line("#<_intuicam_tool> = #5400");
        self.line("#<_intuicam_x> = #5420");
        self.line("#<_intuicam_z> = #5422");
        for text in what {
            self.message(text);
        }
        self.message(&format!(
            "SHUT THE LID, THEN START THIS PROGRAM AGAIN. TO BEGIN A NEW PART INSTEAD, FIRST MOVE Z \
             {NEW_PART} MM TOWARDS THE TAILSTOCK"
        ));
        self.line("M02");
        self.line(&format!("O{} endif", SECTION + k));
        self.line(&format!("O{} if [#<step> EQ {}]", SECTION + k + 1, k + 1));
        self.ended = Some(k + 1);
        (self.motion, self.feed, self.pos) = (None, None, None);
    }

    /// Rapid (`g` 0) or feed (`g` 1) to programmed point `p`, writing only what
    /// changes (ISO 6983 modal words).
    fn motion(&mut self, g: u8, p: Zr, feed: Option<f64>) {
        let d = self.opts.decimals;
        let mut words = Vec::new();
        if self.motion != Some(g) {
            words.push(format!("G0{g}"));
        }
        let x = format_number(2.0 * p.r, d);
        let z = format_number(p.z, d);
        let (px, pz) = self.pos.map_or((None, None), |q| {
            (
                Some(format_number(2.0 * q.r, d)),
                Some(format_number(q.z, d)),
            )
        });
        if px.as_deref() != Some(x.as_str()) {
            words.push(format!("X{x}"));
        }
        if pz.as_deref() != Some(z.as_str()) {
            words.push(format!("Z{z}"));
        }
        if let Some(f) = feed {
            if self.feed.is_none_or(|old| (old - f).abs() > 1e-9) {
                words.push(format!("F{}", format_number(f, 4)));
                self.feed = Some(f);
            }
        }
        if words.len() == usize::from(self.motion != Some(g)) && words.len() <= 1 {
            // nothing moves: skip (a lone G word would only change the mode)
            return;
        }
        self.motion = Some(g);
        self.pos = Some(p);
        self.line(&words.join(" "));
    }

    /// Circular interpolation along `a` (programmed points) at `feed`: `G02`/`G03` with
    /// both end words and the centre offsets `I` (radius) and `K` from the start as
    /// written, so that the control's start and end radii agree to the rounding.
    fn arc(&mut self, a: &Arc, feed: f64) {
        let d = self.opts.decimals;
        let g = if a.ccw { 3u8 } else { 2 };
        let mut words = Vec::new();
        if self.motion != Some(g) {
            words.push(format!("G0{g}"));
        }
        let q = 10f64.powi(i32::try_from(d).unwrap_or(3));
        let s = self.pos.unwrap_or(a.start);
        let (sz, sr) = ((s.z * q).round() / q, (2.0 * s.r * q).round() / q / 2.0);
        words.push(format!("X{}", format_number(2.0 * a.end.r, d)));
        words.push(format!("Z{}", format_number(a.end.z, d)));
        words.push(format!("I{}", format_number(a.centre.r - sr, d)));
        words.push(format!("K{}", format_number(a.centre.z - sz, d)));
        if self.feed.is_none_or(|old| (old - feed).abs() > 1e-9) {
            words.push(format!("F{}", format_number(feed, 4)));
            self.feed = Some(feed);
        }
        self.motion = Some(g);
        self.pos = Some(a.end);
        self.line(&words.join(" "));
    }

    /// A LinuxCNC `G76` threading cycle from the current position (the drive line), in
    /// diameter mode, ending at the programmed `z_end` (LinuxCNC G-code reference, G76).
    /// The machine ends where the cycle's last pass leaves it; G76 is not modal there,
    /// so the next move writes its G word.
    fn g76(&mut self, c: &intuicam_cam::ThreadCycle, z_end: f64) {
        let d = self.opts.decimals;
        let words: Vec<String> = c
            .g76_words()
            .iter()
            .map(|&(k, v)| match k {
                'Z' => format!("Z{}", format_number(z_end, d)),
                'H' => format!("H{v:.0}"),
                _ => format!("{k}{}", format_number(v, 4)),
            })
            .collect();
        self.line(&format!("G76 {}", words.join(" ")));
        self.motion = None;
    }

    /// A dwell of at least `seconds`: `G04 P`, in seconds on LinuxCNC (G-code reference,
    /// "G4 Dwell") and in whole milliseconds on Fanuc, whose `P` takes no decimal point
    /// (unverified). `G04` is not modal: the motion mode stays.
    fn dwell(&mut self, seconds: f64) {
        let ms = (seconds * 1000.0).ceil().max(1.0);
        self.line(&match self.dialect {
            Dialect::Fanuc => format!("G04 P{ms:.0}"),
            Dialect::LinuxCnc => format!("G04 P{}", format_number(ms / 1000.0, 3)),
        });
    }

    /// Thread cutting to `p`, synchronised with the spindle at `lead` mm/rev: ISO 6983
    /// `G33` with the lead in `K` (LinuxCNC), Fanuc system A `G32` with the lead in `F`.
    /// The G word and the lead are written on every such line.
    fn thread(&mut self, p: Zr, lead: f64) {
        let d = self.opts.decimals;
        let (g, letter) = match self.dialect {
            Dialect::Fanuc => (32u8, 'F'),
            Dialect::LinuxCnc => (33u8, 'K'),
        };
        let mut words = vec![format!("G{g}")];
        let x = format_number(2.0 * p.r, d);
        let z = format_number(p.z, d);
        let px = self.pos.map(|q| format_number(2.0 * q.r, d));
        let pz = self.pos.map(|q| format_number(q.z, d));
        if px.as_deref() != Some(x.as_str()) {
            words.push(format!("X{x}"));
        }
        if pz.as_deref() != Some(z.as_str()) {
            words.push(format!("Z{z}"));
        }
        if words.len() == 1 {
            return;
        }
        words.push(format!("{letter}{}", format_number(lead, 4)));
        if letter == 'F' {
            self.feed = Some(lead);
        }
        self.motion = Some(g);
        self.pos = Some(p);
        self.line(&words.join(" "));
    }
}

/// Writes the program for `plan` on `machine`.
#[must_use]
pub fn post(
    plan: &Plan,
    machine: &MachineProfile,
    dialect: Dialect,
    opts: &PostOptions,
) -> Program {
    post_with_notes(plan, machine, dialect, opts, &[])
}

/// [`post`], writing `notes` (the part analysis's warnings) and the plan's warnings as
/// header comments, so that a program read on its own still says what it leaves out.
#[must_use]
pub fn post_with_notes(
    plan: &Plan,
    machine: &MachineProfile,
    dialect: Dialect,
    opts: &PostOptions,
    notes: &[String],
) -> Program {
    let mut w = Writer {
        out: String::new(),
        n: 0,
        opts,
        dialect,
        pos: None,
        motion: None,
        feed: None,
        ended: (dialect == Dialect::LinuxCnc && machine.lid_ends_program).then_some(0),
    };
    let mut tools: Vec<ToolEntry> = Vec::new();
    w.out.push_str("%\n");
    match dialect {
        Dialect::Fanuc => {
            w.out.push_str(&format!(
                "O{:04} ({})\n",
                opts.program_number,
                ascii(&opts.program_name).to_ascii_uppercase()
            ));
        }
        Dialect::LinuxCnc => w.comment(&opts.program_name),
    }
    w.comment(&format!("Generated by IntuiCAM for {}", machine.name));
    let blank = opts.blank.clone().unwrap_or_else(|| {
        format!(
            "Bar D{}",
            format_number(2.0 * plan.workpiece.stock_radius, 3)
        )
    });
    w.comment(&format!(
        "{blank} - part length {} - cycle {:.0} s",
        format_number(plan.workpiece.length, 3),
        plan.cycle_time_s
    ));
    w.comment("Work zero on the finished front face, X diameter");
    w.comment("WARNING: EXPERIMENTAL SOFTWARE - PROVIDED AS IS, NO WARRANTY.");
    w.comment("Verify in a simulator and dry-run single-block before cutting.");
    w.comment("Check tool offsets, work zero, speeds and clearances. Operator assumes all risk.");
    for note in notes {
        w.comment(&format!("WARNING: {note}"));
    }
    for f in &plan.warnings {
        w.comment(&format!("{}: {f}", f.severity.label()));
    }
    match dialect {
        // mm, XZ plane, no nose radius compensation, rpm mode, feed per revolution
        Dialect::Fanuc => w.line("G21 G18 G40 G97 G99"),
        Dialect::LinuxCnc => {
            w.line("G7 G18 G21 G40 G80 G90 G95");
            // an explicit path tolerance: without it LinuxCNC runs G64 without P and
            // rounds every corner as far as velocity and acceleration need (25 µm
            // measured on the virtual ModuLathe, #228); the readback assumes the exact path
            w.line(&format!("G64 P{LINUXCNC_PATH_TOLERANCE_MM}"));
        }
    }
    if let Some(wo) = opts.work_offset {
        w.line(wo.g_code());
    }
    // a program the simulation found unsafe stops before the first move, whoever
    // released it (ISO 6983-1 M00 program stop: the operator must restart it)
    if plan.warnings.iter().any(Finding::is_critical) {
        w.comment("NOT VERIFIED: the simulation found the CRITICAL problems above");
        w.line("M00");
    }

    let stop = plan.bar_stop.as_ref();
    let mut check = plan.check_at_start();
    // the bar stop has its station first; its other tool goes in once the bar is clamped
    check.retain(|a| stop.is_none_or(|b| b.stop.station != a.pocket));
    // where the tailstock has to stand before the first move, on a machine that knows it
    let slid = plan.tailstock.zip(machine.tailstock.as_ref());
    let asks = asks_before(plan, machine, slid);
    let ends = asks[..plan.operations.len()]
        .iter()
        .filter(|a| !a.is_empty())
        .count()
        + stop.map_or(0, |b| 1 + usize::from(b.take_out));
    if ends == 0 {
        w.ended = None;
    }
    if w.ended.is_some() {
        ask_where(&mut w, ends + 1);
    }
    if let Some((place, t)) = slid {
        if place.supports || place.reading < t.parked {
            let at = if place.supports {
                t.parked
            } else {
                place.reading
            };
            w.comment(&format!(
                "TAILSTOCK MUST STAND AT {} ON ITS SCALE, QUILL BACK",
                format_number(at, 1)
            ));
        } else {
            w.comment(&format!(
                "Tailstock parked at {} on its scale",
                format_number(t.parked, 1)
            ));
        }
    }
    if slid.is_some_and(|(p, t)| p.supports || p.reading < t.parked)
        || !check.is_empty()
        || stop.is_some()
    {
        // the setup before, or the last run of this program, left another tool there
        for a in &check {
            let op = plan.operations.iter().find(|o| o.tool_number == a.tool);
            w.comment(&format!(
                "STATION {} MUST HOLD T{} {}",
                a.pocket,
                a.tool,
                op.map_or("", |o| o.tool_name.as_str())
            ));
        }
        if let Some(b) = stop {
            w.comment(&format!(
                "STATION {} MUST HOLD T{} {}",
                b.stop.station, b.stop.tool, b.stop.name
            ));
            w.comment(&format!(
                "THE BAR MUST NOT STAND FARTHER OUT OF THE JAWS THAN {} MM",
                format_number(b.loose_stick_out(), 0).trim_end_matches('.')
            ));
        }
        w.comment("CHECK, THEN CYCLE START");
        w.line("M00");
    }
    let mut current_tool: Option<u32> = None;
    let mut clear: Option<f64> = None;
    // X alone, outwards, to where the tools clear everything; `None` where that place is
    // not known
    let leave = |w: &mut Writer<'_>| {
        let r = machine
            .tool_change_x(plan.tool_change.r)
            .filter(|_| dialect == Dialect::LinuxCnc)?;
        w.line(&format!(
            "G00 G53 X{}",
            format_number(2.0 * r, w.opts.decimals)
        ));
        w.motion = Some(0);
        Some(r)
    };
    if let Some(b) = stop {
        tools.push(ToolEntry {
            number: b.stop.tool,
            nose_radius: 0.0,
            orientation: 0,
            edges: None,
            drill_diameter: None,
            name: b.stop.name.clone(),
            station: Some(b.stop.station),
        });
        leave(&mut w);
        pull_bar(&mut w, b);
        clear = leave(&mut w);
        w.pos = None;
        if b.take_out {
            let mut what = vec![format!(
                "STATION {}: TAKE OUT T{} {}",
                b.stop.station, b.stop.tool, b.stop.name
            )];
            if let Some((n, name)) = &b.put_in {
                what.push(format!("PUT IN T{n} {name} BY HAND"));
            }
            w.stop_for(&what);
            if w.ended.is_some() {
                clear = None;
            }
        }
    }
    for (i, op) in plan.operations.iter().enumerate() {
        let point = opts.programmed_point;
        let o = orientation(op, point);
        if !tools.iter().any(|t| t.number == op.tool_number) {
            tools.push(ToolEntry {
                number: op.tool_number,
                nose_radius: op.nose_radius,
                orientation: o,
                edges: edges(op),
                drill_diameter: drill_diameter(op),
                name: op.tool_name.clone(),
                station: None,
            });
        }
        w.comment(&format!(
            "OP{} {} - {} - {}",
            i + 1,
            op.kind.label(),
            op.kind.iso_14649_name(),
            op.reason
        ));
        if current_tool != Some(op.tool_number) {
            w.comment(&format!(
                "T{} {} - r{} orientation {}",
                op.tool_number,
                op.tool_name,
                format_number(op.nose_radius, 3),
                o
            ));
        }
        if !asks[i].is_empty() {
            // the turret or toolpost goes out of the operator's way first, as for a change
            clear = clear.or_else(|| leave(&mut w));
            w.line("M05");
            w.stop_for(&asks[i]);
            if w.ended.is_some() {
                clear = None;
                current_tool = None;
            }
        }
        if current_tool != Some(op.tool_number) {
            // clear the turret or toolpost before the change: X alone, outwards, in machine
            // coordinates, so that no tool's offset shifts it (LinuxCNC G-code reference,
            // "G53 Move in Machine Coordinates")
            clear = clear.or_else(|| leave(&mut w));
            match dialect {
                Dialect::Fanuc => w.line(&format!("T{0:02}{0:02}", op.tool_number)),
                Dialect::LinuxCnc => w.line(&format!("T{} M06 G43", op.tool_number)),
            }
            if current_tool.is_none() && w.ended.is_some() {
                // from here on a start goes from the beginning again. LinuxCNC reads on only
                // once the tool is in
                w.line("#<_intuicam_step> = 0");
            }
            current_tool = Some(op.tool_number);
            w.pos = None; // a new tool: write both axes
        }
        let rpm_cap = machine.effective_max_rpm();
        match (dialect, op.spindle) {
            (Dialect::Fanuc, Spindle::ConstantSurfaceSpeed { vc, max_rpm }) => {
                w.line(&format!("G50 S{:.0}", max_rpm.min(rpm_cap)));
                w.line(&format!("G96 S{vc:.0} M03"));
            }
            (Dialect::LinuxCnc, Spindle::ConstantSurfaceSpeed { vc, max_rpm }) => {
                w.line(&format!("G96 D{:.0} S{vc:.0} M03", max_rpm.min(rpm_cap)));
            }
            (_, Spindle::Fixed { rpm }) => {
                w.line(&format!("G97 S{:.0} M03", rpm.min(rpm_cap)));
            }
        }
        if machine.coolant {
            w.line("M08");
        }
        if let (OperationKind::PartingOff, Some(pp)) = (op.kind, &plan.partial_parting) {
            // the blade is too short: say at the cut what is left (ISO 6983-1 comment)
            w.comment(&format!(
                "PARTIAL PARTING - WEB D{:.1} REMAINS AT Z{:.2} - CUT OFF BY HAND",
                pp.web_diameter, pp.cut_z
            ));
        }
        let start = control_point(op, op.path.start, point);
        if clear.take().is_some() {
            // back in: Z while X is still clear, then X. Both are written, because the
            // part's X and the machine's need not be the same
            w.line(&format!("G00 Z{}", format_number(start.z, w.opts.decimals)));
            w.line(&format!(
                "X{}",
                format_number(2.0 * start.r, w.opts.decimals)
            ));
            w.motion = Some(0);
            w.pos = Some(start);
        }
        w.motion(0, start, None);
        // with G76, the moves the cycle makes are written as one line
        let cycle = op
            .thread
            .filter(|_| dialect == Dialect::LinuxCnc && opts.linuxcnc_g76)
            .and_then(|c| cycle_span(&op.path, &c).map(|span| (c, span)));
        let moves = &op.path.moves;
        let cycle_start = cycle.map_or(usize::MAX, |(_, (first, _))| first);
        let mut from = op.path.start;
        let mut k = 0;
        while k < moves.len() {
            if let Some((c, (first, n))) = cycle.filter(|_| k == cycle_start) {
                w.g76(&c, control_point(op, Zr::new(c.z_end, c.drive_r), point).z);
                from = moves[first + n - 1].to;
                w.pos = Some(control_point(op, from, point));
                k += n;
                continue;
            }
            let m = &moves[k];
            if let (MoveKind::Feed { feed }, true) = (m.kind, opts.arc_tolerance > 0.0) {
                // the run of feed moves at this feed, written as lines and arcs
                let mut e = k + 1;
                while e < moves.len() && e != cycle_start && moves[e].kind == m.kind {
                    e += 1;
                }
                let points: Vec<Zr> = std::iter::once(from)
                    .chain(moves[k..e].iter().map(|m| m.to))
                    .map(|c| control_point(op, c, point))
                    .collect();
                for piece in fit_arcs(&points, opts.arc_tolerance, MIN_ARC_CHORD) {
                    match piece {
                        Piece::Line(p) => w.motion(1, p, Some(feed)),
                        Piece::Arc(a) => w.arc(&a, feed),
                    }
                }
                from = moves[e - 1].to;
                k = e;
                continue;
            }
            let p = control_point(op, m.to, point);
            match m.kind {
                MoveKind::Rapid => w.motion(0, p, None),
                MoveKind::Feed { feed } => w.motion(1, p, Some(feed)),
                MoveKind::Thread { lead } => w.thread(p, lead),
                MoveKind::Dwell { revs } => {
                    let rpm = op.spindle.rpm_at(p.r).min(rpm_cap).max(1.0);
                    w.dwell(revs * 60.0 / rpm);
                }
            }
            from = m.to;
            k += 1;
        }
        if machine.coolant {
            w.line("M09");
        }
    }
    let last = &asks[plan.operations.len()];
    if !last.is_empty() {
        // nothing backed the centre off: the work is taken out by hand
        leave(&mut w);
    }
    if let Some(k) = w.ended {
        w.line(&format!("O{} endif", SECTION + k));
        w.line("M05");
        // nothing follows, so the program need not go on after it
        for text in last {
            w.message(text);
        }
    } else {
        if !last.is_empty() {
            w.line("M05");
            w.stop_for(last);
        }
        w.line("M05");
    }
    w.line(match dialect {
        Dialect::Fanuc => "M30",
        Dialect::LinuxCnc => "M02",
    });
    w.out.push_str("%\n");
    let key = fnv1a(&w.out).to_string();
    Program {
        dialect,
        text: w.out.replace(PROGRAM_KEY, &key),
        tools,
    }
}

/// How far (mm) the slides may stand from where the last start left them and still count as
/// standing there: nearer than the place the bar stop backs off to.
const SAME_PLACE: f64 = MachineProfile::BAR_STOP_BACK_OFF - 1.0;

/// How far (mm) the operator moves `Z` for the program to begin again: well past [`SAME_PLACE`].
const NEW_PART: u32 = 10;

/// How far (mm) the operator may push the slide along `Z` with the bar. Assumed, no outside
/// reference: a twentieth of a millimetre is less than the allowance for facing.
const PUSH_ALLOWED: f64 = 0.05;

/// The O number of the part of the program that runs at the first start; the next ones follow.
const SECTION: u32 = 100;

/// Stands for the program's own number until its text is complete.
const PROGRAM_KEY: &str = "PROGRAM_KEY";

/// The FNV-1a hash (32 bit) of `text`, by which a program knows its own steps from another's.
/// Reference: IETF draft-eastlake-fnv, offset basis and prime for 32 bits.
fn fnv1a(text: &str) -> u32 {
    let step = |h: u32, b: u8| (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    text.bytes().fold(0x811c_9dc5, step)
}

/// The program asks where it goes on, for LinuxCNC: `#<step>` is how many of its `starts` are
/// behind it, and each part of it runs at one of them.
///
/// Where an open lid ends any program ([`MachineProfile::lid_ends_program`], issues #704 and
/// #722), the program holds no stop at which the lid is opened: it ends, and is started again.
/// At its end it writes down the step, its own number, the tool and the place
/// ([`Writer::stop_for`]). It goes on only if all four still hold, else it begins anew: after
/// another program, with another tool, or once the slides were moved.
/// LinuxCNC documentation, "O Codes", "Named Parameters" (names with a `_` are global and
/// outlast the program) and "Numbered Parameters": `#5400` is the tool, `#5420` and `#5422` the
/// place in the program's coordinates, `X` as a radius.
fn ask_where(w: &mut Writer<'_>, starts: usize) {
    let times = match starts {
        2 => "TWICE".to_string(),
        n => format!("{n} TIMES"),
    };
    w.comment(&format!(
        "THIS PROGRAM IS STARTED {times}: IT ENDS WHERE THE LID HAS TO BE OPENED, AND GOES ON \
         FROM THERE AT THE NEXT START"
    ));
    w.line("#<step> = 0");
    w.line("O1 if [EXISTS[#<_intuicam_step>]]");
    w.line("G43");
    w.line(&format!(
        "O2 if [[#<_intuicam_program> EQ {PROGRAM_KEY}] AND [#<_intuicam_tool> EQ #5400]]"
    ));
    w.line(&format!(
        "O3 if [[ABS[#5420 - #<_intuicam_x>] LT 1] AND [ABS[#5422 - #<_intuicam_z>] LT {SAME_PLACE}]]"
    ));
    w.line("#<step> = #<_intuicam_step>");
    w.line("O3 endif");
    w.line("O2 endif");
    w.line("O1 endif");
    w.line(&format!("O{SECTION} if [#<step> EQ 0]"));
}

/// What the operator has to do inside the machine before each operation, and after the last:
/// the centre run in or backed off, and the tools changed by hand. No standard code does any of
/// it.
fn asks_before(
    plan: &Plan,
    machine: &MachineProfile,
    slid: Option<(TailstockPlace, &Tailstock)>,
) -> Vec<Vec<String>> {
    let ops = &plan.operations;
    let hand_changes = plan.hand_changes();
    let mut centre_in = false;
    let mut out = Vec::with_capacity(ops.len() + 1);
    for (i, op) in ops.iter().enumerate() {
        let mut asks = Vec::new();
        if centre_in == op.centre.is_empty() {
            centre_in = !centre_in;
            asks.extend(move_tailstock(centre_in, slid));
        }
        let called = i == 0 || ops[i - 1].tool_number != op.tool_number;
        if called && !machine.tool_changer.automatic() {
            asks.push(format!("LOAD T{} {} BY HAND", op.tool_number, op.tool_name));
        }
        if let Some(c) = hand_changes.iter().find(|c| c.before == i) {
            // the turret station holds another tool of this program
            let name = |n| {
                let o = ops.iter().find(|o| o.tool_number == n);
                o.map_or("", |o| o.tool_name.as_str())
            };
            asks.push(format!(
                "STATION {}: TAKE OUT T{} {}",
                c.pocket,
                c.out,
                name(c.out)
            ));
            asks.push(format!("PUT IN T{} {} BY HAND", c.into, op.tool_name));
        }
        out.push(asks);
    }
    out.push(if centre_in {
        move_tailstock(false, slid)
    } else {
        Vec::new()
    });
    out
}

/// Brings the bar stop in and lets the operator pull the bar out against it. Where the program
/// ends for that, its next start compares where the stop stands. The slides move as rapids: the
/// spindle stands, so a feed per revolution would not move.
fn pull_bar(w: &mut Writer<'_>, b: &BarStopUse) {
    w.comment(&format!("BAR STOP - T{} {}", b.stop.tool, b.stop.name));
    w.line("M05");
    w.line(&match w.dialect {
        Dialect::Fanuc => format!("T{0:02}{0:02}", b.stop.tool),
        Dialect::LinuxCnc => format!("T{} M06 G43", b.stop.tool),
    });
    let d = w.opts.decimals;
    let off = format_number(b.at.z + MachineProfile::BAR_STOP_BACK_OFF, d);
    let at = format_number(b.at.z, d);
    w.line(&format!("G00 Z{off}"));
    w.line(&format!("X{}", format_number(2.0 * b.at.r, d)));
    w.line(&format!("Z{at}"));
    let stick_out = format_number(b.stick_out, 1);
    w.stop_for(&[format!(
        "PULL THE BAR OUT UNTIL IT JUST TOUCHES THE STOP, THEN CLAMP THE CHUCK. IT THEN STANDS {} \
         MM OUT OF THE JAWS. TAKE THE CHUCK KEY OUT",
        stick_out.trim_end_matches('.')
    )]);
    if w.ended.is_some() {
        w.line(&format!("#<pushed> = [#5422 - [{at}]]"));
        w.line(&format!("O4 if [ABS[#<pushed>] GT {PUSH_ALLOWED}]"));
        w.line(&format!(
            "(ABORT, THE STOP WAS PUSHED %.2f#<pushed> MM ALONG Z, SO THE BAR IS NOT IN ITS \
             PLACE. MOVE Z {NEW_PART} MM TOWARDS THE TAILSTOCK AND START AGAIN)"
        ));
        w.line("O4 endif");
    }
    w.line(&format!("G00 Z{off}"));
    w.motion = Some(0);
}

/// What the operator does with the tailstock: its place on the scale where that is known.
fn move_tailstock(run_in: bool, slid: Option<(TailstockPlace, &Tailstock)>) -> Vec<String> {
    let centre = if run_in {
        "RUN THE TAILSTOCK CENTRE INTO THE CENTRE HOLE"
    } else {
        "BACK THE TAILSTOCK CENTRE OFF CLEAR OF THE PART"
    };
    let slide = slid.map(|(place, t)| {
        if run_in {
            format!(
                "SLIDE THE TAILSTOCK TO {} ON ITS SCALE AND CLAMP IT",
                format_number(place.reading, 1)
            )
        } else {
            format!(
                "SLIDE THE TAILSTOCK BACK TO {} ON ITS SCALE",
                format_number(t.parked, 1)
            )
        }
    });
    let mut out: Vec<String> = slide.into_iter().collect();
    out.insert(if run_in { out.len() } else { 0 }, centre.into());
    out
}

/// What a posted program tells the operator to do with the tailstock at a stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TailstockOrder {
    /// Program line of the stop, from 1.
    pub line: i32,
    /// Where to stand it, on its scale (mm).
    pub reading: f64,
    /// Whether its centre is run into the work; the quill is back otherwise.
    pub centre_in: bool,
}

/// The tailstock orders in `program`, in program order: the words this crate posts in the
/// comments in front of a program stop or end (ISO 6983-1 M00, M02, M30). One without them
/// changes nothing.
#[must_use]
pub fn tailstock_orders(program: &str) -> Vec<TailstockOrder> {
    let mut out = Vec::new();
    let mut told: Option<(f64, bool)> = None;
    for (line, text) in (1..).zip(program.lines()) {
        let (mut code, mut comment, mut inside) = (String::new(), String::new(), false);
        for c in text.chars() {
            match c {
                '(' => inside = true,
                ')' => inside = false,
                ';' if !inside => break,
                _ if inside => comment.push(c.to_ascii_uppercase()),
                _ if !c.is_whitespace() => code.push(c.to_ascii_uppercase()),
                _ => {}
            }
        }
        let place = [
            "TAILSTOCK TO ",
            "TAILSTOCK BACK TO ",
            "TAILSTOCK MUST STAND AT ",
        ]
        .iter()
        .find_map(|words| {
            let (_, rest) = comment.split_once(words)?;
            let (number, _) = rest.split_once(" ON ITS SCALE")?;
            number.trim().parse().ok()
        });
        if let Some(reading) = place {
            told = Some((reading, false));
        }
        if let Some((_, centre_in)) = &mut told {
            *centre_in |= comment.contains("CENTRE INTO THE CENTRE HOLE");
        }
        let stops = code.split('M').skip(1).any(|rest| {
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            matches!(rest[..end].parse(), Ok(0_u32 | 2 | 30))
        });
        if stops {
            out.extend(told.take().map(|(reading, centre_in)| TailstockOrder {
                line,
                reading,
                centre_in,
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: the operator's words as linuxcnc-lathe-sim reads them for its own tailstock
    // (`hal/tailstock.py` `orders`, the second implementation; `tests/test_tailstock.py`), and
    // ISO 6983-1 M00 program stop, written M0 or M00.
    #[test]
    fn the_tailstock_orders_are_read_back_from_a_program() {
        let program = "%\n(Tailstock parked at 440. on its scale)\nG0 X20.\n\
            (TAILSTOCK MUST STAND AT 440. ON ITS SCALE, QUILL BACK)\nM00\nT1 M06\nM05\n\
            (SLIDE THE TAILSTOCK TO 243.5 ON ITS SCALE AND CLAMP IT)\n\
            (RUN THE TAILSTOCK CENTRE INTO THE CENTRE HOLE, THEN CYCLE START)\nN90 M0\n\
            M00 (CHECK THE SIZE)\n\
            (BACK THE TAILSTOCK CENTRE OFF CLEAR OF THE PART)\n\
            (SLIDE THE TAILSTOCK BACK TO 440. ON ITS SCALE, THEN CYCLE START)\nM00\nM02\n%\n";
        let order = |line, reading, centre_in| TailstockOrder {
            line,
            reading,
            centre_in,
        };
        assert_eq!(
            tailstock_orders(program),
            [
                order(5, 440.0, false),
                order(10, 243.5, true),
                order(14, 440.0, false)
            ]
        );
    }

    // Reference: ISO 6983-1 word address format with decimal point; Fanuc's rule that a
    // number without a decimal point is read in least input increments.
    #[test]
    fn numbers_always_carry_a_decimal_point() {
        assert_eq!(format_number(20.0, 3), "20.");
        assert_eq!(format_number(-1.25, 3), "-1.25");
        assert_eq!(format_number(0.0004, 3), "0.");
        assert_eq!(format_number(-0.0004, 3), "0.");
        assert_eq!(format_number(12.3456, 3), "12.346");
    }

    #[test]
    fn long_comments_are_wrapped_at_spaces() {
        // Reference: LinuxCNC's interpreter rejects blocks over 255 characters (LINELEN)
        let text = "word ".repeat(100);
        let lines = wrap(text.trim(), COMMENT_WIDTH);
        assert!(lines
            .iter()
            .all(|l| l.len() <= COMMENT_WIDTH && !l.starts_with(' ')));
        assert_eq!(lines.join(" "), text.trim());
        assert_eq!(wrap("short", 72), ["short"]);
        assert_eq!(wrap(&"x".repeat(150), 72).len(), 3);
    }

    #[test]
    fn comments_are_plain_ascii() {
        assert_eq!(
            ascii("Ø10 (κr 95°, εr ≤ 80°)"),
            "D10 <kr 95deg, er <= 80deg>"
        );
        // ISO 13715 edge notes are written with the minus sign U+2212; ISO 646 has
        // only the hyphen-minus
        assert_eq!(ascii("ISO 13715 −0.1 / −0.3"), "ISO 13715 -0.1 / -0.3");
        // issue #253: findings name ranges with an ellipsis and products with a
        // middle dot
        assert_eq!(
            ascii("z −35.00…−44.48, Ø24.00…Ø35.11"),
            "z -35.00...-44.48, D24.00...D35.11"
        );
        assert_eq!(ascii("vc·ap·fn ± 2 ≈ π"), "vc*ap*fn +/- 2 ~ pi");
    }

    // Reference: ISO/IEC 646 (IRV) printable characters 0x20–0x7E, which Fanuc comments
    // take; every finding the planner writes for a real part must reduce to them with
    // no '?' (issue #253).
    #[test]
    fn planner_findings_reduce_to_iso_646_without_substitutes() {
        let machine = MachineProfile::bench_linuxcnc();
        let a = intuicam_analysis::analyze(
            &intuicam_cam::samples::collar_shaft_mesh(),
            &machine.chuck,
            &intuicam_analysis::AnalysisOptions::default(),
        )
        .expect("analysis");
        let plan = intuicam_cam::plan(&intuicam_cam::PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &intuicam_tooling::builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &intuicam_tooling::ToolLibrary::default_lathe(),
            quality: intuicam_tooling::Quality::default(),
            threads: &[],
            fits: &[],
        })
        .expect("plan");
        let texts = plan
            .warnings
            .iter()
            .map(|f| f.message.clone())
            .chain(plan.operations.iter().map(|o| o.reason.clone()));
        for t in texts {
            let a = ascii(&t);
            assert!(
                a.bytes().all(|b| (0x20..=0x7e).contains(&b)) && !a.contains('?'),
                "{t:?} -> {a:?}"
            );
        }
    }

    // Reference: ISO 12100:2010 §6.4 (information for use) and ISO 6983-1 ASCII comments.
    #[test]
    fn posted_program_includes_safety_warning_header() {
        let machine = MachineProfile::bench_linuxcnc();
        let a = intuicam_analysis::analyze(
            &intuicam_cam::samples::collar_shaft_mesh(),
            &machine.chuck,
            &intuicam_analysis::AnalysisOptions::default(),
        )
        .expect("analysis");
        let p = intuicam_cam::plan(&intuicam_cam::PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &intuicam_tooling::builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &intuicam_tooling::ToolLibrary::default_lathe(),
            quality: intuicam_tooling::Quality::default(),
            fits: &[],
            threads: &[],
        })
        .expect("plan");
        for dialect in [Dialect::LinuxCnc, Dialect::Fanuc] {
            let prog = post(&p, &machine, dialect, &PostOptions::default());
            let upper = prog.text.to_ascii_uppercase();
            assert!(upper.contains("EXPERIMENTAL SOFTWARE"), "{dialect:?}");
            assert!(upper.contains("NO WARRANTY"), "{dialect:?}");
            assert!(upper.contains("SINGLE-BLOCK"), "{dialect:?}");
            for line in prog.text.lines().filter(|l| l.starts_with('(')) {
                assert!(line.len() <= COMMENT_WIDTH + 2, "comment too long: {line}");
                assert!(
                    !line.to_ascii_lowercase().contains("error"),
                    "comment must not contain 'error': {line}"
                );
                if dialect == Dialect::Fanuc {
                    assert_eq!(line, line.to_ascii_uppercase(), "{line}");
                }
            }
        }
    }
}
