//! Programs written by hand, for LinuxCNC (IntuiGUI issue #151).
//!
//! [`read`](crate::read::read) takes only what IntuiCAM posts, and a program that leans on
//! the machine's start-up modes is an error there. The operator's own programs do more, so
//! [`read_by_hand`] adds, for LinuxCNC:
//!
//! * modes, offsets, tool and position the machine has when the program starts ([`Start`]),
//! * `G17` (straight moves only), `G20`, `G91`, `G90.1`, `G43 H`, `G59.1` to `G59.3`,
//!   `G61.1`, arcs with `R`, `G53` of both axes, `G28`, `G30`, `G28.1`, `G30.1`, `G33.1`,
//!   `G92` to `G92.3`, `M7`, `M48` and `M49`,
//! * parameters, expressions and functions,
//! * subroutines, conditions and loops (`o…`), which are run, not only read: the result
//!   holds every motion in the order the machine makes it, so a line can come twice,
//! * `#5400`, `#5420` and `#5422`: the tool, and where the slides stand. A program that asks
//!   for them and ends inside a condition is read on as the operator starts it again.
//!
//! The rule of the strict reader stays: what is not known is an error, never a guess. So a
//! parameter that the program reads before it sets it is an error, although LinuxCNC would
//! take what an earlier program left there. A subroutine from another file, `G41`/`G42`,
//! `G10`, the drilling and lathe cycles, probing and block delete (`/`) are not read.
//!
//! Sources: LinuxCNC's published documentation ("G-code overview", "G-codes", "O codes").
//! The tests compare every motion with LinuxCNC's own interpreter (`rs274`).

use std::collections::HashMap;

use intuicam_geom::lathe::Zr;

use crate::read::{
    block, strip_comments, Dialect, FeedMode, NcProgram, ReadError, State, Stop, StopKind, COMMENT,
};

/// Most lines a program may run through, loops and subroutines counted each time.
pub const MAX_BLOCKS: usize = 200_000;

/// Longest line, in characters (LinuxCNC, "Format of a line": at most 256 with its end).
const MAX_LINE: usize = 255;

/// Deepest nesting of subroutine calls (LinuxCNC, "O codes", "Subroutines").
const MAX_CALLS: usize = 10;

/// Most times one program is started for one part: far more than the tools and tailstock moves
/// of any one setup.
const MAX_STARTS: usize = 50;

/// The modes in force when the program starts; `None` where the machine does not say, and
/// then the program must set the mode itself before it moves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modes {
    /// `G18` (true) or another plane.
    pub plane_zx: Option<bool>,
    /// `G20` (true) or `G21`.
    pub inches: Option<bool>,
    /// `G91` (true) or `G90`.
    pub incremental: Option<bool>,
    /// `G7` (true) or `G8`.
    pub diameter: Option<bool>,
    /// `G95` or `G94`.
    pub feed: Option<FeedMode>,
    /// `G90.1`: arc centres are absolute.
    pub arc_centres_absolute: bool,
}

impl Modes {
    /// The modes among the active codes a controller reports (`G18`, `G21`, …).
    pub fn from_codes<'a>(codes: impl IntoIterator<Item = &'a str>) -> Modes {
        let mut m = Modes::default();
        for c in codes {
            match c.to_ascii_uppercase().as_str() {
                "G18" => m.plane_zx = Some(true),
                "G17" | "G19" => m.plane_zx = Some(false),
                "G20" => m.inches = Some(true),
                "G21" => m.inches = Some(false),
                "G90" => m.incremental = Some(false),
                "G91" => m.incremental = Some(true),
                "G7" => m.diameter = Some(true),
                "G8" => m.diameter = Some(false),
                "G94" => m.feed = Some(FeedMode::PerMinute),
                "G95" => m.feed = Some(FeedMode::PerRevolution),
                "G90.1" => m.arc_centres_absolute = true,
                _ => {}
            }
        }
        m
    }
}

/// The machine as the program finds it. The default knows nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Start {
    /// Modes in force.
    pub modes: Modes,
    /// Where the slides stand, in machine coordinates (z, radius), mm.
    pub position: Option<Zr>,
    /// The work offset in use: 1 for `G54` to 9 for `G59.3`.
    pub work_offset: Option<u8>,
    /// The work offsets that are known, by number, mm.
    pub work_offsets: Vec<(u8, Zr)>,
    /// Tool in the spindle or turret, 0 for none.
    pub tool: Option<u32>,
    /// The tool offset in use, mm.
    pub tool_offset: Option<Zr>,
    /// The tool table: number and offset, mm.
    pub tools: Option<Vec<(u32, Zr)>>,
    /// Where `G28` and `G30` go, in machine coordinates, if the controller says.
    pub homes: [Option<Zr>; 2],
    /// The spindle turns already.
    pub spindle_turns: bool,
    /// The names with a leading `_` that programs before have set, which LinuxCNC keeps until
    /// it is closed ([`ByHand::names`]). One that is not here does not exist.
    pub names: Vec<(String, f64)>,
}

/// A move whose start is not known in both axes, so it is not among the motions: the first
/// one after a tool change or `G28` that gives one axis only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loose {
    /// Line number, from 1.
    pub line: usize,
    /// Where it ends in z, if it moves there.
    pub z: Option<f64>,
    /// The radius where it ends, if it moves there.
    pub r: Option<f64>,
    /// What to add for machine coordinates, if known.
    pub shift: Option<Zr>,
}

/// A program written by hand, as the machine runs it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ByHand {
    /// Motions, stops, dwells and tools, in the order they happen. Coordinates are mm, in
    /// the work offset in use at the motion, as the machine shows them.
    pub program: NcProgram,
    /// For each motion, what to add for machine coordinates (work, `G92` and tool offset);
    /// `None` when an offset is not known.
    pub shifts: Vec<Option<Zr>>,
    /// Moves that are not among the motions.
    pub loose: Vec<Loose>,
    /// Lines that change to a work offset whose values are not known, with its number.
    pub unknown_offsets: Vec<(usize, u8)>,
    /// For each end from which the program is started again ([`StopKind::StartAgain`]), the
    /// names with a leading `_` it leaves: what [`Start::names`] takes for the next start.
    pub names: Vec<Vec<(String, f64)>>,
}

/// What the reader's [`State`] holds only for a program written by hand.
pub(crate) struct Hand {
    pub(crate) incremental: bool,
    pub(crate) arc_centres_absolute: bool,
    work_offsets: Vec<(u8, Zr)>,
    work_offset: Option<Zr>,
    /// `G92`, and what `G92.2` leaves for `G92.3`.
    g92: Option<Zr>,
    g92_kept: Option<Zr>,
    tool_offset: Option<Zr>,
    /// The unit of length, in mm, in force when the tool offset was taken.
    offset_unit: Option<f64>,
    tools: Option<Vec<(u32, Zr)>>,
    /// Where `G28` and `G30` go, in machine coordinates.
    pub(crate) homes: [Option<Zr>; 2],
    pub(crate) loose: Vec<Loose>,
    unknown_offsets: Vec<(usize, u8)>,
}

const NONE: Zr = Zr::new(0.0, 0.0);

/// A position as the reader keeps it: z and radius, each known or not.
type Pos = (Option<f64>, Option<f64>);

impl Hand {
    fn new(s: &Start) -> Hand {
        let of = |n: u8| s.work_offsets.iter().find(|(k, _)| *k == n);
        Hand {
            incremental: s.modes.incremental == Some(true),
            arc_centres_absolute: s.modes.arc_centres_absolute,
            work_offset: s.work_offset.and_then(of).map(|(_, v)| *v),
            work_offsets: s.work_offsets.clone(),
            g92: Some(NONE),
            g92_kept: Some(NONE),
            tool_offset: s.tool_offset,
            offset_unit: s.modes.inches.map(unit),
            tools: s.tools.clone(),
            homes: s.homes,
            loose: Vec::new(),
            unknown_offsets: Vec::new(),
        }
    }

    /// What to add to the program's coordinates for the machine's.
    pub(crate) fn shift(&self) -> Option<Zr> {
        Some(self.work_offset? + self.g92? + self.tool_offset?)
    }

    /// Changes offsets; the slides stay where they are, so their coordinates change.
    fn change(&mut self, pos: &mut Pos, with: impl FnOnce(&mut Hand)) {
        let parts = |h: &Hand| (h.work_offset, h.g92, h.tool_offset);
        let (before, was) = (self.shift(), parts(self));
        with(self);
        if parts(self) == was {
            return;
        }
        *pos = match (before, self.shift()) {
            (Some(a), Some(b)) => (pos.0.map(|z| z + a.z - b.z), pos.1.map(|r| r + a.r - b.r)),
            _ => (None, None),
        };
    }

    /// `G54` (1) to `G59.3` (9).
    pub(crate) fn use_work_offset(&mut self, pos: &mut Pos, line: usize, n: u8) {
        let to = self.work_offsets.iter().find(|(k, _)| *k == n);
        let to = to.map(|(_, v)| *v);
        if to.is_none() && !self.unknown_offsets.iter().any(|(_, k)| *k == n) {
            self.unknown_offsets.push((line, n));
        }
        self.change(pos, |h| h.work_offset = to);
        if to.is_none() {
            // it may be the one in use, but nothing says so
            *pos = (None, None);
        }
    }

    /// Whether the unit of length has changed to `now` with a tool offset in use. LinuxCNC then
    /// goes on with the offset's old number in the new unit where the offset counts by itself:
    /// 10 mm become 10 inches (observed on `rs274`; the documentation does not say so).
    pub(crate) fn offset_in_other_unit(&self, now: Option<f64>) -> bool {
        self.tool_offset != Some(NONE) && self.offset_unit.is_some() && self.offset_unit != now
    }

    /// `G43` with the tool whose offset counts, 0 for none.
    pub(crate) fn use_tool_offset(&mut self, pos: &mut Pos, tool: Option<u32>, unit: Option<f64>) {
        let to = match (tool, &self.tools) {
            (Some(0), _) => Some(NONE),
            (Some(t), Some(all)) => all.iter().find(|(n, _)| *n == t).map(|(_, o)| *o),
            _ => None,
        };
        self.change(pos, |h| h.tool_offset = to);
        self.offset_unit = unit;
    }

    /// `G92`: the slides stand at `to` from now on. An axis left out keeps its offset: the
    /// documentation says it gets none, but `rs274` keeps it, and that is what runs.
    pub(crate) fn set_here(&mut self, pos: &mut Pos, to: Pos) {
        // the new offset of an axis: what it had, and the step of its coordinate
        let axis = |old: Option<f64>, at: Option<f64>, to: Option<f64>| match to {
            Some(t) => old.zip(at).map(|(o, at)| o + at - t),
            None => old,
        };
        let z = axis(self.g92.map(|o| o.z), pos.0, to.0);
        let r = axis(self.g92.map(|o| o.r), pos.1, to.1);
        self.g92 = z.zip(r).map(|(z, r)| Zr::new(z, r));
        self.g92_kept = self.g92;
        *pos = (to.0.or(pos.0), to.1.or(pos.1));
    }

    /// `G92.1`, `G92.2` (1, 2: no offset, the second keeps it for later), `G92.3`.
    pub(crate) fn change_g92(&mut self, pos: &mut Pos, how: u32) {
        let to = if how == 3 { self.g92_kept } else { Some(NONE) };
        self.change(pos, |h| h.g92 = to);
        if how == 1 {
            self.g92_kept = Some(NONE);
        }
    }
}

/// Reads `text`, a program written by hand for LinuxCNC, as the machine in `start` runs it.
///
/// # Errors
///
/// The first line on the program's way that is not understood or that LinuxCNC would refuse,
/// a program without its end, or one that runs through more than [`MAX_BLOCKS`] lines.
pub fn read_by_hand(text: &str, start: &Start) -> Result<ByHand, ReadError> {
    let _span = tracing::info_span!("nc.read_by_hand").entered();
    let lines: Vec<Result<Line, String>> = text.lines().map(line_of).collect();
    let mut st = State::new(Dialect::LinuxCnc);
    let m = start.modes;
    st.plane_zx = m.plane_zx;
    st.unit = m.inches.map(unit);
    st.distance_set = m.incremental.is_some();
    st.diameter = m.diameter;
    st.feed_mode = m.feed;
    st.spindle_on = start.spindle_turns;
    st.tool = start.tool;
    let hand = Hand::new(start);
    if let Some((p, s)) = start.position.zip(hand.shift()) {
        st.pos = (Some(p.z - s.z), Some(p.r - s.r));
    }
    st.hand = Some(hand);

    let mut out = ByHand::default();
    let mut run = Run::new(&lines);
    run.values.names.extend(start.names.iter().cloned());
    let mut ran = 0;
    while run.at < lines.len() && !st.ended {
        let n = run.at + 1;
        let err = |message: String| ReadError { line: n, message };
        ran += 1;
        if ran > MAX_BLOCKS {
            return Err(err(format!(
                "the program runs longer than {MAX_BLOCKS} lines"
            )));
        }
        match lines[run.at].as_ref().map_err(|e| err(e.clone()))? {
            Line::Blank => run.at += 1,
            Line::Percent => {
                // "%" on the first line that is not empty wraps the program, the next one
                // ends it
                if run.wrapped {
                    st.ended = true;
                } else if text.lines().take(run.at).any(|l| !l.trim().is_empty()) {
                    return Err(err("a % that does not begin the program".into()));
                }
                run.wrapped = true;
                run.at += 1;
            }
            Line::Flow(o) => {
                run.values.look(&st);
                run.flow(o).map_err(err)?;
            }
            Line::BadFlow(e) => return Err(err(e.clone())),
            Line::Code(code) => {
                run.values.look(&st);
                let (words, set) = run.values.block(code).map_err(err)?;
                let texts: Vec<String> = words.iter().map(|(_, v)| format!("{v}")).collect();
                let words: Vec<(char, f64, &str)> = words
                    .iter()
                    .zip(&texts)
                    .map(|((c, v), t)| (*c, *v, t.as_str()))
                    .collect();
                let before = out.program.motions.len();
                block(&mut st, &mut out.program, n, &words, false).map_err(err)?;
                for (what, v) in set {
                    run.values.set(what, v);
                }
                st.note_tolerance(out.program.motions.len() > before);
                let shift = st.hand.as_ref().and_then(Hand::shift);
                out.shifts.resize(out.program.motions.len(), shift);
                if !(st.ended && run.in_condition() && run.start_again(&mut st, &mut out.program)) {
                    run.at += 1;
                }
            }
        }
    }
    if !st.ended {
        return Err(ReadError {
            line: lines.len(),
            message: "no program end (M02 or M30)".into(),
        });
    }
    out.program.path_tolerance_mm = st.worst_tolerance.flatten();
    out.names = (run.left.into_iter())
        .map(|l| {
            let mut names: Vec<_> = l.names.into_iter().collect();
            names.sort_by(|a, b| a.0.cmp(&b.0));
            names
        })
        .collect();
    if let Some(h) = st.hand {
        out.loose = h.loose;
        out.unknown_offsets = h.unknown_offsets;
    }
    Ok(out)
}

/// Millimetres in a unit of length.
pub(crate) fn unit(inches: bool) -> f64 {
    if inches {
        25.4
    } else {
        1.0
    }
}

/// What an `o` line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Sub,
    EndSub,
    Call,
    Return,
    If,
    ElseIf,
    Else,
    EndIf,
    Do,
    While,
    EndWhile,
    Repeat,
    EndRepeat,
    Break,
    Continue,
}

/// The words of the `o` codes, the longer before those they begin with.
const FLOWS: [(&str, Flow); 15] = [
    ("sub", Flow::Sub),
    ("endsub", Flow::EndSub),
    ("call", Flow::Call),
    ("return", Flow::Return),
    ("if", Flow::If),
    ("elseif", Flow::ElseIf),
    ("else", Flow::Else),
    ("endif", Flow::EndIf),
    ("do", Flow::Do),
    ("while", Flow::While),
    ("endwhile", Flow::EndWhile),
    ("repeat", Flow::Repeat),
    ("endrepeat", Flow::EndRepeat),
    ("break", Flow::Break),
    ("continue", Flow::Continue),
];

/// A line `o<label> word [value]…`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OLine {
    label: String,
    flow: Flow,
    /// What follows the word, without spaces.
    rest: String,
}

/// A line without its comments, spaces and line number, in lower case.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Line {
    Blank,
    Percent,
    Flow(OLine),
    Code(String),
    /// An `o` line that says nothing. LinuxCNC reads the `o` lines of the parts it skips
    /// too, so this is an error there as well.
    BadFlow(String),
}

pub(crate) fn line_of(raw: &str) -> Result<Line, String> {
    if raw.chars().count() > MAX_LINE {
        return Err(format!("the line is longer than {MAX_LINE} characters"));
    }
    // the comment that stops a program (LinuxCNC, "Abort Messages")
    let squeezed: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if squeezed.to_ascii_lowercase().contains("(abort,") {
        return Err("the program stops itself here (ABORT)".into());
    }
    let code: String = strip_comments(raw, Dialect::LinuxCnc)?
        .chars()
        .filter(|c| *c == COMMENT || !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let code = code.trim_matches(COMMENT).to_string();
    let code = match code.strip_prefix('n') {
        // a line number: digits, perhaps with a point
        Some(rest) => {
            let body = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            let number = &rest[..rest.len() - body.len()];
            if !number.starts_with(|c: char| c.is_ascii_digit()) || number.matches('.').count() > 1
            {
                return Err("an N word must be a whole number".into());
            }
            body.trim_start_matches(COMMENT).to_string()
        }
        None => code,
    };
    if code.is_empty() {
        return Ok(Line::Blank);
    }
    if raw.trim() == "%" {
        return Ok(Line::Percent);
    }
    if code.starts_with('/') {
        return Err("block delete (/) is not read".into());
    }
    let Some(o) = code.strip_prefix('o') else {
        return Ok(Line::Code(code));
    };
    Ok(o_line(o).map_or_else(Line::BadFlow, Line::Flow))
}

/// What follows the `o`.
fn o_line(o: &str) -> Result<OLine, String> {
    let (label, rest) = if let Some(name) = o.strip_prefix('<') {
        let (name, rest) = name.split_once('>').ok_or("a '<' without its '>'")?;
        (format!("<{name}>"), rest)
    } else {
        let rest = o.trim_start_matches(|c: char| c.is_ascii_digit());
        let digits = &o[..o.len() - rest.len()];
        if digits.is_empty() {
            return Err("an O word is read only with a number or a <name>".into());
        }
        let digits = digits.trim_start_matches('0');
        (
            if digits.is_empty() { "0" } else { digits }.to_string(),
            rest,
        )
    };
    let word = rest.trim_start_matches(|c: char| c.is_ascii_lowercase());
    let (word, rest) = rest.split_at(rest.len() - word.len());
    let flow = FLOWS.iter().find(|(w, _)| *w == word).map(|(_, f)| *f);
    let flow = flow.ok_or_else(|| format!("O{label} {word} is not read"))?;
    let takes_values = matches!(
        flow,
        Flow::Call
            | Flow::Return
            | Flow::EndSub
            | Flow::If
            | Flow::ElseIf
            | Flow::While
            | Flow::Repeat
    );
    if !takes_values && !rest.is_empty() {
        return Err(format!("'{rest}' after an O word"));
    }
    let dry = Values {
        dry: true,
        ..Values::default()
    };
    let n = dry.list(rest)?.len();
    let fits = match flow {
        Flow::If | Flow::ElseIf | Flow::While | Flow::Repeat => n == 1,
        Flow::Return | Flow::EndSub => n <= 1,
        _ => true,
    };
    if !fits {
        return Err(format!("O{label} {word} takes one value in [ ]"));
    }
    Ok(OLine {
        flow,
        label,
        rest: rest.to_string(),
    })
}

/// Where a parameter's value is kept.
#[derive(Debug, Clone, PartialEq)]
enum Param {
    Number(u32),
    Name(String),
}

/// The parameters of one call: `#1` to `#30` and the names without a leading `_`.
#[derive(Default)]
struct Locals {
    numbers: HashMap<u32, f64>,
    names: HashMap<String, f64>,
}

/// The parameters in force.
#[derive(Default)]
struct Values {
    /// Only the form counts: every parameter is 1, and no calculation fails.
    dry: bool,
    local: Locals,
    numbers: HashMap<u32, f64>,
    names: HashMap<String, f64>,
}

impl Values {
    fn get(&self, p: &Param) -> Result<f64, String> {
        if self.dry {
            return Ok(1.0);
        }
        match p {
            Param::Number(n @ 1..=30) => self.local.numbers.get(n),
            Param::Number(n) => self.numbers.get(n),
            Param::Name(n) if n.starts_with('_') => self.names.get(n),
            Param::Name(n) => self.local.names.get(n),
        }
        .copied()
        .ok_or_else(|| match p {
            Param::Number(n) => format!("#{n} is read before the program sets it"),
            Param::Name(n) => format!("#<{n}> is read before the program sets it"),
        })
    }

    /// Takes the tool (0 for none) and the place of the slides from `st`, as LinuxCNC gives them
    /// (documentation, "Numbered Parameters"): in the program's coordinates and units. `X` is
    /// the radius under `G7` too: the documentation does not say so, but `rs274` does it.
    fn look(&mut self, st: &State) {
        // a program that is not written by hand is read as started without a tool
        let tool = st.tool.or(st.hand.is_none().then_some(0));
        let unit = st.unit.unwrap_or(1.0);
        for (n, v) in [
            (5400, tool.map(f64::from)),
            (5420, st.pos.1.map(|r| r / unit)),
            (5422, st.pos.0.map(|z| z / unit)),
        ] {
            match v {
                Some(v) => self.numbers.insert(n, v),
                None => self.numbers.remove(&n),
            };
        }
    }

    fn set(&mut self, p: Param, v: f64) {
        match p {
            Param::Number(n @ 1..=30) => self.local.numbers.insert(n, v),
            Param::Number(n) => self.numbers.insert(n, v),
            Param::Name(n) if n.starts_with('_') => self.names.insert(n, v),
            Param::Name(n) => self.local.names.insert(n, v),
        };
    }

    /// The words of a line and the parameters it sets, which count only after it.
    #[allow(clippy::type_complexity)]
    fn block(&self, code: &str) -> Result<(Vec<(char, f64)>, Vec<(Param, f64)>), String> {
        let mut p = Parser {
            rest: code,
            values: self,
        };
        let (mut words, mut set) = (Vec::new(), Vec::new());
        while let Some(c) = p.rest.chars().next() {
            p.rest = &p.rest[c.len_utf8()..];
            if c == COMMENT {
                continue;
            }
            if c == '#' {
                let what = p.param()?;
                if !p.take("=") {
                    return Err("a parameter without a word or a '='".into());
                }
                if let Param::Number(n) = what {
                    // the rest are the controller's own: offsets, positions, results
                    if !(1..=5000).contains(&n) {
                        return Err(format!("setting #{n} is not read"));
                    }
                }
                set.push((what, p.value()?));
            } else if c.is_ascii_alphabetic() {
                words.push((c.to_ascii_uppercase(), p.value()?));
            } else {
                return Err(format!("'{c}' does not start with a letter"));
            }
        }
        Ok((words, set))
    }

    /// The values `[…][…]` after an `o` word.
    fn list(&self, text: &str) -> Result<Vec<f64>, String> {
        let mut p = Parser {
            rest: text,
            values: self,
        };
        let mut v = Vec::new();
        while !p.rest.is_empty() {
            if !p.rest.starts_with('[') {
                return Err(format!("'{}' where a '[' belongs", p.rest));
            }
            v.push(p.value()?);
        }
        Ok(v)
    }

    fn one(&self, text: &str) -> Result<f64, String> {
        match self.list(text)?.as_slice() {
            [v] => Ok(*v),
            _ => Err("one value in [ ] belongs here".into()),
        }
    }
}

/// Two numbers closer than this are equal (LinuxCNC, "Equality and floating-point values").
const EQUAL: f64 = 1e-6;

/// Reads values off the front of `rest`. A line is at most [`MAX_LINE`] long, which bounds
/// how deep the brackets go.
struct Parser<'a> {
    rest: &'a str,
    values: &'a Values,
}

impl Parser<'_> {
    fn take(&mut self, what: &str) -> bool {
        match self.rest.strip_prefix(what) {
            Some(r) => {
                self.rest = r;
                true
            }
            None => false,
        }
    }

    /// The parameter after a `#`: a name, or a number that may itself be a value.
    fn param(&mut self) -> Result<Param, String> {
        if self.take("<") {
            let (name, rest) = self.rest.split_once('>').ok_or("a '<' without its '>'")?;
            self.rest = rest;
            return Ok(Param::Name(name.to_string()));
        }
        let v = self.value()?;
        let n = v.round();
        if self.values.dry {
            return Ok(Param::Number(1));
        }
        if (v - n).abs() > 1e-4 || !(1.0..=5602.0).contains(&n) {
            return Err(format!("there is no parameter #{v}"));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Ok(Param::Number(n as u32))
    }

    /// A real value: a number, a parameter, `[expression]` or a function.
    fn value(&mut self) -> Result<f64, String> {
        let v = if self.take("[") {
            let v = self.expression(0)?;
            if !self.take("]") {
                return Err("a '[' without its ']'".into());
            }
            v
        } else if self.take("#") {
            let p = self.param()?;
            self.values.get(&p)?
        } else if self.rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            self.function()?
        } else {
            self.number()?
        };
        if v.is_finite() {
            Ok(v)
        } else if self.values.dry {
            Ok(1.0)
        } else {
            Err("a value that is not a number".into())
        }
    }

    fn number(&mut self) -> Result<f64, String> {
        let s = self.rest;
        let signed = s.strip_prefix(['+', '-']).unwrap_or(s);
        // `-#1` and `-[…]`
        if signed.len() < s.len() && signed.starts_with(['#', '[']) {
            self.rest = signed;
            let v = self.value()?;
            return Ok(if s.starts_with('-') { -v } else { v });
        }
        let after = signed.trim_start_matches(|c: char| c.is_ascii_digit());
        let after = match after.strip_prefix('.') {
            Some(f) => f.trim_start_matches(|c: char| c.is_ascii_digit()),
            None => after,
        };
        let text = &s[..s.len() - after.len()];
        let v = text
            .contains(|c: char| c.is_ascii_digit())
            .then(|| text.parse().ok())
            .flatten()
            .ok_or("a word without a valid number")?;
        self.rest = after;
        Ok(v)
    }

    fn function(&mut self) -> Result<f64, String> {
        let after = self
            .rest
            .trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let name = &self.rest[..self.rest.len() - after.len()];
        let name = name.to_string();
        self.rest = after;
        if name == "exists" {
            if !self.take("[#<") {
                return Err("EXISTS takes a named parameter".into());
            }
            let (p, rest) = self.rest.split_once(">]").ok_or("a '[' without its ']'")?;
            self.rest = rest;
            let known = self.values.get(&Param::Name(p.to_string())).is_ok();
            return Ok(f64::from(u8::from(known)));
        }
        if !self.rest.starts_with('[') {
            return Err(format!("'{name}' where a number belongs"));
        }
        let v = self.value()?;
        Ok(match name.as_str() {
            "abs" => v.abs(),
            "acos" => v.acos().to_degrees(),
            "asin" => v.asin().to_degrees(),
            "atan" => {
                if !self.take("/") || !self.rest.starts_with('[') {
                    return Err("ATAN takes [ ]/[ ]".into());
                }
                v.atan2(self.value()?).to_degrees()
            }
            "cos" => v.to_radians().cos(),
            "exp" => v.exp(),
            "fix" => v.floor(),
            "fup" => v.ceil(),
            "ln" => v.ln(),
            "round" => v.round(),
            "sin" => v.to_radians().sin(),
            "sqrt" => v.sqrt(),
            "tan" => v.to_radians().tan(),
            _ => return Err(format!("the function {name} is not read")),
        })
    }

    /// The operator next in `rest` and how strongly it binds.
    fn operator(&self) -> Option<(&'static str, u8)> {
        const ALL: [(&str, u8); 15] = [
            ("**", 5),
            ("*", 4),
            ("/", 4),
            ("mod", 4),
            ("+", 3),
            ("-", 3),
            ("eq", 2),
            ("ne", 2),
            ("gt", 2),
            ("ge", 2),
            ("lt", 2),
            ("le", 2),
            ("and", 1),
            ("or", 1),
            ("xor", 1),
        ];
        ALL.into_iter().find(|(o, _)| self.rest.starts_with(o))
    }

    /// Operators that bind at least as strongly as `least`, from the left.
    fn expression(&mut self, least: u8) -> Result<f64, String> {
        let mut a = self.value()?;
        while let Some((op, binds)) = self.operator().filter(|(_, b)| *b >= least) {
            self.take(op);
            let b = self.expression(binds + 1)?;
            let truth = |t: bool| f64::from(u8::from(t));
            a = match op {
                "**" => a.powf(b),
                "*" => a * b,
                _ if self.values.dry => 1.0,
                "/" | "mod" if b == 0.0 => return Err("a division by zero".into()),
                "/" => a / b,
                "mod" => a.rem_euclid(b.abs()),
                "+" => a + b,
                "-" => a - b,
                "eq" => truth((a - b).abs() < EQUAL),
                "ne" => truth((a - b).abs() >= EQUAL),
                "gt" => truth(a > b),
                // observed on `rs274`: nearly equal counts here, not for GT and LT
                "ge" => truth(a > b - EQUAL),
                "lt" => truth(a < b),
                "le" => truth(a < b + EQUAL),
                "and" => truth(a != 0.0 && b != 0.0),
                "or" => truth(a != 0.0 || b != 0.0),
                _ => truth((a != 0.0) != (b != 0.0)),
            };
            if !a.is_finite() {
                return Err("a value that is not a number".into());
            }
        }
        Ok(a)
    }
}

/// A call under way: where it goes back to, and what it gives back.
struct Call {
    label: String,
    back: usize,
    local: Locals,
    repeats: HashMap<usize, u64>,
}

/// What one run of the program leaves for the next: tool, place and the names with a `_`.
#[derive(Debug, Clone, PartialEq)]
struct Left {
    tool: Option<u32>,
    pos: Pos,
    names: HashMap<String, f64>,
}

/// The way through the program.
pub(crate) struct Run<'a> {
    lines: &'a [Result<Line, String>],
    /// The line that comes next, from 0.
    pub(crate) at: usize,
    wrapped: bool,
    values: Values,
    calls: Vec<Call>,
    /// Rounds left of each `repeat` under way, by the line of its `endrepeat`.
    repeats: HashMap<usize, u64>,
    /// Subroutines the program has come past, by label: the line of `sub`.
    subs: HashMap<String, usize>,
    /// What each run of the program so far left, the last at the end.
    left: Vec<Left>,
}

impl<'a> Run<'a> {
    pub(crate) fn new(lines: &'a [Result<Line, String>]) -> Run<'a> {
        let mut values = Values::default();
        values.set(Param::Name("_value".into()), 0.0);
        values.set(Param::Name("_value_returned".into()), 0.0);
        Run {
            lines,
            at: 0,
            wrapped: false,
            values,
            calls: Vec::new(),
            repeats: HashMap::new(),
            subs: HashMap::new(),
            left: Vec::new(),
        }
    }

    /// Runs the present line of a program that is not written by hand, if it is a condition or
    /// sets named parameters; `false` for any other.
    pub(crate) fn condition_or_name(&mut self, st: &State) -> Result<bool, String> {
        match self.lines.get(self.at) {
            Some(Ok(Line::Flow(o))) => {
                if !matches!(o.flow, Flow::If | Flow::ElseIf | Flow::Else | Flow::EndIf) {
                    return Err("of the O words only conditions are read".into());
                }
                self.values.look(st);
                self.flow(o)?;
            }
            Some(Ok(Line::BadFlow(e))) => return Err(e.clone()),
            Some(Ok(Line::Code(code))) if code.starts_with('#') => {
                self.values.look(st);
                let (words, set) = self.values.block(code)?;
                let named = |(p, _): &(Param, f64)| matches!(p, Param::Name(_));
                if !words.is_empty() || !set.iter().all(named) {
                    return Err("only named parameters are set, in lines of their own".into());
                }
                for (what, v) in set {
                    self.values.set(what, v);
                }
                self.at += 1;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether the present line stands between an `if` and its `endif`.
    pub(crate) fn in_condition(&self) -> bool {
        let flows = (0..self.at).filter_map(|i| self.o(i).map(|o| o.flow));
        let open = flows.fold(0_i32, |n, f| match f {
            Flow::If => n + 1,
            Flow::EndIf => n - 1,
            _ => n,
        });
        open > 0
    }

    /// Goes on from the end of the program in the present line as the operator starts it again,
    /// if that can lead elsewhere: the program asks where the machine stands, and it does not
    /// stand as after the run before.
    pub(crate) fn start_again(&mut self, st: &mut State, out: &mut NcProgram) -> bool {
        let asks = self.lines.iter().any(|l| {
            matches!(l, Ok(Line::Flow(OLine { rest: t, .. }) | Line::Code(t))
                if ["#5400", "#5420", "#5422"].iter().any(|p| t.contains(p)))
        });
        let now = Left {
            tool: st.tool,
            pos: st.pos,
            names: self.values.names.clone(),
        };
        if !asks || self.left.last() == Some(&now) || self.left.len() + 1 >= MAX_STARTS {
            return false;
        }
        let line = self.at + 1;
        out.stops.push(Stop {
            line,
            after_motions: out.motions.len(),
            kind: StopKind::StartAgain,
        });
        st.start_again(line);
        let mut left = std::mem::take(&mut self.left);
        left.push(now);
        // the numbers and the names with a `_` outlast the program (LinuxCNC, "Parameters")
        let mut values = std::mem::take(&mut self.values);
        values.local = Locals::default();
        *self = Run {
            left,
            values,
            ..Run::new(self.lines)
        };
        true
    }

    fn o(&self, i: usize) -> Option<&'a OLine> {
        match self.lines.get(i) {
            Some(Ok(Line::Flow(o))) => Some(o),
            _ => None,
        }
    }

    /// The first of `kinds` with this label after the present line, in the same subroutine:
    /// labels count within one (LinuxCNC, "O codes", "Numbering").
    fn after(&self, label: &str, kinds: &[Flow]) -> Result<usize, String> {
        for (i, line) in self.lines.iter().enumerate().skip(self.at + 1) {
            let o = match line {
                Ok(Line::Flow(o)) => o,
                Ok(Line::BadFlow(e)) => return Err(e.clone()),
                _ => continue,
            };
            if o.label == label && kinds.contains(&o.flow) {
                return Ok(i);
            }
            if matches!(o.flow, Flow::Sub | Flow::EndSub) {
                break;
            }
        }
        Err(format!("O{label} has no end"))
    }

    /// The last of `kinds` with this label before the present line, in the same subroutine.
    fn before(&self, label: &str, kinds: &[Flow]) -> Option<(usize, Flow)> {
        (0..self.at)
            .rev()
            .filter_map(|i| self.o(i).map(|o| (i, o)))
            .take_while(|(_, o)| !matches!(o.flow, Flow::Sub | Flow::EndSub))
            .find(|(_, o)| o.label == label && kinds.contains(&o.flow))
            .map(|(i, o)| (i, o.flow))
    }

    fn holds(&self, o: &OLine) -> Result<bool, String> {
        Ok(self.values.one(&o.rest)? != 0.0)
    }

    fn flow(&mut self, o: &OLine) -> Result<(), String> {
        let label = o.label.as_str();
        if matches!(o.flow, Flow::If | Flow::Do | Flow::Repeat | Flow::While) {
            // each number opens one block (LinuxCNC, "Numbering"; `rs274` refuses a second)
            const OPEN: [Flow; 4] = [Flow::If, Flow::Do, Flow::Repeat, Flow::While];
            let own_do = |f| f == Flow::Do && o.flow == Flow::While;
            if self.before(label, &OPEN).is_some_and(|(_, f)| !own_do(f)) {
                return Err(format!("O{label} is used twice"));
            }
        }
        self.at = match o.flow {
            Flow::Sub => {
                if self.subs.insert(label.to_string(), self.at).is_some() {
                    return Err(format!("O{label} is defined twice"));
                }
                self.after(label, &[Flow::EndSub])? + 1
            }
            Flow::Call => return self.call(o),
            Flow::Return | Flow::EndSub => return self.give_back(o),
            Flow::If => {
                self.after(label, &[Flow::EndIf])?;
                let mut at = self.at;
                loop {
                    let step = self.o(at).ok_or("an O word is missing")?;
                    if step.flow == Flow::Else || step.flow == Flow::EndIf || self.holds(step)? {
                        break at + 1;
                    }
                    self.at = at;
                    at = self.after(label, &[Flow::ElseIf, Flow::Else, Flow::EndIf])?;
                }
            }
            // reached from the lines above: what belongs to it was done
            Flow::ElseIf | Flow::Else => {
                self.opened(label, &[Flow::If])?;
                self.after(label, &[Flow::EndIf])? + 1
            }
            Flow::EndIf => {
                self.opened(label, &[Flow::If])?;
                self.at + 1
            }
            Flow::Do => {
                self.after(label, &[Flow::While])?;
                self.at + 1
            }
            Flow::While => {
                let begun = self.before(label, &[Flow::Do, Flow::While, Flow::EndWhile]);
                match (begun, self.holds(o)?) {
                    (Some((i, Flow::Do)), true) => i + 1,
                    (Some((_, Flow::Do)), false) => self.at + 1,
                    (_, holds) => {
                        let end = self.after(label, &[Flow::EndWhile])?;
                        if holds {
                            self.at + 1
                        } else {
                            end + 1
                        }
                    }
                }
            }
            Flow::EndWhile => self.opened(label, &[Flow::While])?,
            Flow::Repeat => {
                let end = self.after(label, &[Flow::EndRepeat])?;
                let n = self.values.one(&o.rest)?;
                if n.fract() != 0.0 {
                    return Err("a repeat takes a whole number".into());
                }
                if n < 1.0 {
                    end + 1
                } else {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    self.repeats.insert(end, n as u64);
                    self.at + 1
                }
            }
            Flow::EndRepeat => {
                let begun = self.opened(label, &[Flow::Repeat])?;
                match self.repeats.get_mut(&self.at) {
                    Some(left) if *left > 1 => {
                        *left -= 1;
                        begun + 1
                    }
                    _ => self.at + 1,
                }
            }
            Flow::Break | Flow::Continue => {
                self.opened(label, &[Flow::Do, Flow::While, Flow::Repeat])?;
                let end = self.after(label, &[Flow::EndWhile, Flow::While, Flow::EndRepeat])?;
                end + usize::from(o.flow == Flow::Break)
            }
        };
        Ok(())
    }

    /// The line that opened the block this one belongs to.
    fn opened(&self, label: &str, by: &[Flow]) -> Result<usize, String> {
        self.before(label, by)
            .map(|(i, _)| i)
            .ok_or_else(|| format!("O{label} has no beginning"))
    }

    fn call(&mut self, o: &OLine) -> Result<(), String> {
        let Some(&sub) = self.subs.get(&o.label) else {
            return Err(format!(
                "O{} is called, but the program does not define it before this line",
                o.label
            ));
        };
        if self.calls.len() >= MAX_CALLS {
            return Err(format!("more than {MAX_CALLS} calls inside each other"));
        }
        let args = self.values.list(&o.rest)?;
        if args.len() > 30 {
            return Err("a call with more than 30 values".into());
        }
        // `#1` to `#30` not given are 0: the documentation says they keep their value from
        // outside, but `rs274` gives 0, and that is what runs. Names are the subroutine's own
        let mut local = Locals {
            numbers: (1..=30).map(|n| (n, 0.0)).collect(),
            names: HashMap::new(),
        };
        for (n, v) in (1..).zip(args) {
            local.numbers.insert(n, v);
        }
        self.calls.push(Call {
            label: o.label.clone(),
            back: self.at + 1,
            local: std::mem::replace(&mut self.values.local, local),
            repeats: std::mem::take(&mut self.repeats),
        });
        self.values.set(Param::Name("_value".into()), 0.0);
        self.values.set(Param::Name("_value_returned".into()), 0.0);
        self.at = sub + 1;
        Ok(())
    }

    /// `return` and `endsub`, with or without a value.
    fn give_back(&mut self, o: &OLine) -> Result<(), String> {
        if self.calls.last().is_none_or(|c| c.label != o.label) {
            return Err(format!("O{} returns without a call", o.label));
        }
        if !o.rest.is_empty() {
            let v = self.values.one(&o.rest)?;
            self.values.set(Param::Name("_value".into()), v);
            self.values.set(Param::Name("_value_returned".into()), 1.0);
        }
        if let Some(c) = self.calls.pop() {
            self.values.local = c.local;
            self.repeats = c.repeats;
            self.at = c.back;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::{read, MotionKind, SpindleSpeed};

    fn at(z: f64, r: f64) -> Zr {
        Zr::new(z, r)
    }

    /// A lathe after its start: `G54` at z 100, tool 1 in use without an offset.
    fn lathe() -> Start {
        Start {
            modes: Modes::from_codes(["G18", "G21", "G90", "G7", "G94", "G54"]),
            position: Some(at(150.0, 40.0)),
            work_offset: Some(1),
            work_offsets: vec![(1, at(100.0, 0.0))],
            tool: Some(1),
            tool_offset: Some(at(0.0, 0.0)),
            tools: Some(vec![(1, at(0.0, 0.0)), (2, at(-30.0, 10.0))]),
            ..Start::default()
        }
    }

    fn run(text: &str) -> ByHand {
        read_by_hand(&format!("{text}\nM2\n"), &lathe()).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    fn ends(p: &ByHand) -> Vec<(f64, f64)> {
        p.program.motions.iter().map(|m| (m.to.z, m.to.r)).collect()
    }

    fn refused(text: &str, start: &Start) -> String {
        read_by_hand(&format!("{text}\nM2\n"), start)
            .expect_err(text)
            .to_string()
    }

    // Reference: LinuxCNC G-code reference, "G0", "G7", "G90": modes stay in force until
    // another of their group is programmed, over the end of a program too. `read`, which
    // takes nothing from the machine, refuses the same program.
    #[test]
    fn the_modes_the_machine_starts_in_count() {
        let text = "G0 X20 Z5\nG1 Z-5 F100";
        assert_eq!(ends(&run(text)), [(5.0, 10.0), (-5.0, 10.0)]);
        assert!(read(&format!("{text}\nM2\n"), Dialect::LinuxCnc).is_err());
        assert!(refused(text, &Start::default()).starts_with("line 1: motion before"));
        let radius = Start {
            modes: Modes::from_codes(["G18", "G20", "G91", "G8", "G95"]),
            spindle_turns: true,
            ..lathe()
        };
        // an inch, on from z 50, r 40
        let p = read_by_hand("G0 X1 Z-1\nG1 Z-1 F0.01\nM2\n", &radius).unwrap();
        assert_eq!(ends(&p)[0], (50.0 - 25.4, 40.0 + 25.4));
        let m = p.program.motions[1];
        assert_eq!(m.feed_mode, FeedMode::PerRevolution);
        assert!(m.spindle.running);
        assert_eq!(m.kind, MotionKind::Linear { feed: 0.254 });
    }

    // Reference: LinuxCNC G-code reference, "G20": lengths in inches (25.4 mm, ISO 80000-3);
    // "Order of Execution": F before G20 and G21, so it is in the units before the line;
    // "G96": feet (0.3048 m) per minute.
    #[test]
    fn inch_feeds_leads_and_speeds() {
        let feeds = |text: &str| -> Vec<f64> {
            let of = |k: &MotionKind| match k {
                MotionKind::Linear { feed } => Some(*feed),
                MotionKind::Thread { lead } => Some(*lead),
                _ => None,
            };
            let p = run(text);
            p.program
                .motions
                .iter()
                .filter_map(|m| of(&m.kind))
                .collect()
        };
        assert_eq!(
            feeds("G0 X20 Z5\nG20\nG1 Z0 F4\nG21\nG1 Z1\nG20 G1 Z0 F5\nG1 Z1 F5"),
            [101.6, 101.6, 5.0, 127.0]
        );
        assert_eq!(feeds("G0 X20 Z5 S100 M3\nG20 G33 Z-1 K0.05"), [1.27]);
        let p = run("G20 G96 D2000 S500 M3\nG0 X1 Z1");
        let speed = p.program.motions[0].spindle.speed;
        let Some(SpindleSpeed::Css { vc, max_rpm }) = speed else {
            panic!("{speed:?}")
        };
        assert!((vc - 152.4).abs() < 1e-9);
        assert_eq!(max_rpm, Some(2000.0));
    }

    // Reference: closed form: machine = program + work offset + tool offset (LinuxCNC
    // documentation, "Coordinate Systems").
    #[test]
    fn every_move_knows_its_place_on_the_machine() {
        let p = run("G0 X20 Z5\nG43 H2\nX20\nG49\nG53 G0 Z200 X100\nG54 X10 Z1");
        let machine: Vec<(f64, f64)> = p
            .program
            .motions
            .iter()
            .zip(&p.shifts)
            .map(|(m, s)| m.to + s.unwrap())
            .map(|p| (p.z, p.r))
            .collect();
        assert_eq!(
            machine,
            [(105.0, 10.0), (105.0, 20.0), (200.0, 50.0), (101.0, 5.0)]
        );
        assert_eq!(p.program.selected_tools, [(2, 2)]);
    }

    // Reference: none outside; the rule of this module: what the machine does not say is not
    // guessed. A place that is known in one axis still counts for that axis.
    #[test]
    fn what_is_not_known_is_left_out() {
        // where a tool change leaves the slides is the machine's affair
        let p = run("G0 X20 Z5\nT2 M6 G43\nX30\nZ2\nG1 Z-5 F100");
        assert_eq!(ends(&p), [(5.0, 10.0), (2.0, 15.0), (-5.0, 15.0)]);
        let half = Loose {
            line: 3,
            z: None,
            r: Some(15.0),
            shift: Some(at(70.0, 10.0)),
        };
        assert_eq!(p.loose, [half]);
        // so is the place of G28, unless the program stores it
        let p = run("G0 X20 Z5\nG28 X40\nX30\nZ6");
        assert_eq!(
            ends(&p),
            [(5.0, 10.0), (5.0, 20.0), (5.0, 15.0), (6.0, 15.0)]
        );
        let p = run("G0 X20 Z5\nG28.1\nG0 X50 Z50\nG28");
        assert_eq!(ends(&p)[2], (5.0, 10.0));
        // a work offset the machine did not tell
        let p = run("G0 X20 Z5\nG55 X30 Z4\nG53 G0 X90\nG54 X20 Z5\nG55");
        assert_eq!(p.unknown_offsets, [(2, 2)]);
        assert_eq!(p.shifts, [Some(at(100.0, 0.0)), None, Some(at(100.0, 0.0))]);
        assert_eq!((p.loose[0].r, p.loose[0].shift), (Some(45.0), Some(NONE)));
        for (text, why) in [
            (
                "G0 X20 Z5\nT2 M6 G43\nG1 X30 F100",
                "line 3: the first move",
            ),
            ("T2 M6\nG91 G0 X3", "line 2: a relative move"),
            (
                "G0 X#100",
                "line 1: #100 is read before the program sets it",
            ),
            ("o<probe> call", "line 1: O<probe> is called"),
            ("G41", "line 1: G41 is not read"),
            ("/G0 X1 Z1", "line 1: block delete"),
            // `rs274` takes the 10 mm of tool 2 for 10 inches here
            ("G43 H2\nG20\nG53 G0 X1", "line 3: G20 or G21 changed"),
            ("G43 H2\nG20\nG49", "line 3: G20 or G21 changed"),
        ] {
            let e = refused(text, &lathe());
            assert!(e.starts_with(why), "{text}: {e}");
        }
    }

    // Reference: none outside; a program that never ends must not hold up the screen.
    #[test]
    fn a_program_that_runs_for_ever_is_said() {
        let e = refused("o1 while [1]\no1 endwhile", &lathe());
        assert!(e.contains("runs longer than"), "{e}");
        let e = refused("o1 sub\no1 call\no1 endsub\no1 call", &lathe());
        assert!(e.contains("calls inside each other"), "{e}");
        assert!(refused(&format!("G0 X{}1", "[".repeat(300)), &lathe()).contains("longer"));
    }
}
