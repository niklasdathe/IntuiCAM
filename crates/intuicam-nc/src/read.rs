//! A strict reader of two-axis lathe G-code.
//!
//! It reads the word-address format of ISO 6983-1 / DIN 66025 as LinuxCNC's RS274NGC
//! interpreter and Fanuc lathe controls (G-code system A) execute it, but only the
//! subset a two-axis turning program needs. Anything outside that subset is an error,
//! never a guess: a reader that skips a word it does not know could pass a program
//! that does something else on the machine.
//!
//! Semantics, with their sources:
//!
//! * Words, numbers, comments and modal groups: ISO 6983-1 and the LinuxCNC G-code
//!   reference ("Overview": modal groups, "Order of Execution"). Two words of one modal
//!   group in one block, or a letter twice, is an error, as in LinuxCNC.
//! * Within a block, the order of execution of the LinuxCNC reference: feed mode, `F`,
//!   spindle mode and `S`, `T`, `M6`, `M3`/`M4`/`M5`, coolant, plane, units, cutter
//!   compensation, tool length, diameter mode, distance mode, motion, stop.
//! * `X` is a diameter under `G7` (LinuxCNC) and always on Fanuc lathes (diameter
//!   programming, the usual parameter setting; **unverified** without a Fanuc control).
//!   `I` and `K` are the arc centre's offsets from the start, radius values in both
//!   dialects (LinuxCNC reads `I` unscaled in `G7`).
//! * Arcs: `G2` clockwise and `G3` counter-clockwise in the ZX plane (`G18`) seen from
//!   +Y, that is with Z to the right and X up. An arc that ends where it starts is a full
//!   circle, as in LinuxCNC.
//! * Threads: `G33 K` (LinuxCNC) and `G32 F` (Fanuc) with the lead; LinuxCNC's `G76`
//!   cycle is returned as one motion with its words, for the checker to expand.
//!
//! Modes the program relies on must be set by the program itself before its first
//! motion (units, plane, distance, feed and, on LinuxCNC, diameter mode): a program
//! that leans on the machine's start-up settings cannot be verified here.

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

/// G-code dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dialect {
    /// Fanuc lathe, G-code system A.
    Fanuc,
    /// LinuxCNC (RS274NGC) in lathe mode.
    LinuxCnc,
}

/// Why a program could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct ReadError {
    /// Line number, from 1.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

/// How the spindle speed is given.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SpindleSpeed {
    /// Fixed speed (rpm), `G97 S`.
    Rpm(f64),
    /// Constant surface speed `vc` (m/min), `G96 S`, with its clamp (rpm): `G96 D`
    /// (LinuxCNC) or `G50 S` (Fanuc). `None` when no clamp is in force.
    Css {
        /// Surface speed (m/min).
        vc: f64,
        /// Speed limit (rpm).
        max_rpm: Option<f64>,
    },
}

/// The spindle as a motion finds it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spindle {
    /// `true` after `M3`/`M4`, `false` after `M5` and at the start.
    pub running: bool,
    /// `true` for `M3` (clockwise), `false` for `M4`.
    pub clockwise: bool,
    /// The speed in force, if one was given.
    pub speed: Option<SpindleSpeed>,
}

/// How `F` is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeedMode {
    /// mm per spindle revolution (`G95`, Fanuc `G99`).
    PerRevolution,
    /// mm per minute (`G94`, Fanuc `G98`).
    PerMinute,
}

/// LinuxCNC's `G76` threading cycle, as written (diameter-mode words converted to radial
/// values under `G7`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct G76 {
    /// `P`: lead (mm).
    pub pitch: f64,
    /// `Z`: where the passes end.
    pub z_end: f64,
    /// `I`: thread crest offset from the drive line, radial (mm).
    pub crest_offset: f64,
    /// `J`: first pass depth, radial (mm).
    pub first_depth: f64,
    /// `K`: full depth, radial (mm).
    pub depth: f64,
    /// `R`: depth degression.
    pub degression: f64,
    /// `Q`: compound angle (degrees).
    pub compound_deg: f64,
    /// `H`: spring passes.
    pub spring_passes: u32,
}

/// What a motion block does.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MotionKind {
    /// `G0`.
    Rapid,
    /// `G1` at `feed` (in the block's feed mode).
    Linear {
        /// Feed.
        feed: f64,
    },
    /// `G2`/`G3` about `centre` at `feed`.
    Arc {
        /// `true` for `G2`.
        clockwise: bool,
        /// Centre (z, radius).
        centre: Zr,
        /// Feed.
        feed: f64,
    },
    /// Spindle-synchronised feed (`G33 K`, `G32 F`) at `lead` mm/rev.
    Thread {
        /// Lead (mm per revolution).
        lead: f64,
    },
    /// LinuxCNC `G76` from the current position (`from`, on the drive line); `to` is
    /// where it ends, on the drive line at the cycle's Z.
    ThreadCycle(G76),
}

/// One motion, in the program's coordinates: z, and the radius (not the diameter) of the
/// programmed point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    /// Line number, from 1.
    pub line: usize,
    /// The tool in the spindle (LinuxCNC: after `M6`) or turret (Fanuc: after `T`).
    pub tool: Option<u32>,
    /// Start.
    pub from: Zr,
    /// End.
    pub to: Zr,
    /// What it does.
    pub kind: MotionKind,
    /// The spindle during the motion.
    pub spindle: Spindle,
    /// How its feed is read.
    pub feed_mode: FeedMode,
    /// `true` for a `G53` move: the radius of `to` is a machine coordinate, which no work
    /// zero or tool offset shifts. It is the part's radius too when `X` 0 is on the
    /// spindle axis for the tool (ISO 841), which is how it is drawn and timed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub machine_x: bool,
}

/// A program stop (`M0`, `M1`) and how many motions came before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    /// Line number.
    pub line: usize,
    /// Motions before the stop.
    pub after_motions: usize,
    /// `true` for `M1`, which stops only when the operator's optional-stop switch is on.
    pub optional: bool,
}

/// A dwell (`G4`): the slides stand still, the spindle turns.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Dwell {
    /// Line number.
    pub line: usize,
    /// Motions before the dwell.
    pub after_motions: usize,
    /// Duration (s).
    pub seconds: f64,
}

/// A program read back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NcProgram {
    /// Every motion, in order.
    pub motions: Vec<Motion>,
    /// Program stops.
    pub stops: Vec<Stop>,
    /// Dwells.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dwells: Vec<Dwell>,
    /// Every tool the program selects, with its line: the control refuses one that its
    /// tool table lacks (LinuxCNC: "Requested tool not found in the tool table").
    pub selected_tools: Vec<(usize, u32)>,
    /// Active work coordinate system (`54`..=`59` for `G54`..`G59`), if explicitly set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_offset: Option<u32>,
    /// The largest path tolerance in force for any motion, mm (LinuxCNC path control
    /// mode, modal group 13): `G61` (exact path) is `0`, `G64 P<p>` is `p`. `None` when
    /// some motion runs without a bound: no path mode set (LinuxCNC's default is `G64`
    /// without `P`) or `G64` without `P`, where the trajectory planner rounds corners as
    /// far as velocity and acceleration need (about 25 µm at finishing feeds, #228).
    /// The readback itself assumes the exact path. Always `None` for Fanuc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_tolerance_mm: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionMode {
    Rapid,
    Linear,
    ArcCw,
    ArcCcw,
    Thread,
    G76,
    Cancelled,
}

/// The reader's state between blocks.
struct State {
    dialect: Dialect,
    pos: (Option<f64>, Option<f64>), // (z, radius)
    /// The last move was `G53 X`: a tool change leaves the slide at that `X`.
    machine_x: bool,
    motion: Option<MotionMode>,
    feed: f64,
    feed_mode: Option<FeedMode>,
    css: bool,
    s: Option<f64>,
    css_clamp: Option<f64>,
    spindle_on: bool,
    clockwise: bool,
    selected: Option<u32>,
    tool: Option<u32>,
    diameter: Option<bool>,
    plane_set: bool,
    units_set: bool,
    distance_set: bool,
    ended: bool,
    /// `G61` / `G64 P` tolerance in force (`None`: unbounded blending).
    path_tolerance: Option<f64>,
    /// Largest tolerance any motion ran with so far: `Some(None)` once one was unbounded.
    worst_tolerance: Option<Option<f64>>,
}

/// Reads `text`.
///
/// # Errors
///
/// The first line the reader does not understand, or a program without its end.
pub fn read(text: &str, dialect: Dialect) -> Result<NcProgram, ReadError> {
    let _span = tracing::info_span!("nc.read").entered();
    let mut st = State {
        dialect,
        pos: (None, None),
        machine_x: false,
        motion: None,
        feed: 0.0,
        feed_mode: None,
        css: false,
        s: None,
        css_clamp: None,
        spindle_on: false,
        clockwise: true,
        selected: None,
        tool: None,
        // Fanuc lathes program X as a diameter (parameter, unverified); LinuxCNC must
        // be told
        diameter: (dialect == Dialect::Fanuc).then_some(true),
        plane_set: false,
        units_set: false,
        distance_set: false,
        ended: false,
        path_tolerance: None,
        worst_tolerance: None,
    };
    let mut out = NcProgram::default();
    let mut first_block = true;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let err = |m: String| ReadError {
            line: n,
            message: m,
        };
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim() == "%" {
            continue;
        }
        let code = strip_comments(line, dialect).map_err(err)?;
        if code.trim().is_empty() {
            continue;
        }
        if st.ended {
            return Err(err("words after the program end".into()));
        }
        let words = words(&code).map_err(err)?;
        let motions_before = out.motions.len();
        block(&mut st, &mut out, n, &words, first_block).map_err(err)?;
        if out.motions.len() > motions_before {
            st.worst_tolerance = Some(match (st.worst_tolerance, st.path_tolerance) {
                (None, t) => t,
                (Some(Some(a)), Some(b)) => Some(a.max(b)),
                _ => None,
            });
        }
        first_block = false;
    }
    if !st.ended {
        return Err(ReadError {
            line: text.lines().count(),
            message: format!(
                "no program end ({})",
                match dialect {
                    Dialect::Fanuc => "M30 or M02",
                    Dialect::LinuxCnc => "M02 or M30",
                }
            ),
        });
    }
    out.path_tolerance_mm = st.worst_tolerance.flatten();
    Ok(out)
}

/// The line without its comments; an unclosed or nested comment is an error.
///
/// In LinuxCNC a `;` outside parentheses starts a comment that runs to the end of the
/// line (LinuxCNC documentation, G-code overview, "Comments"). In Fanuc programs `;` is
/// the end-of-block character, which this reader does not take, so it stays an error.
fn strip_comments(line: &str, dialect: Dialect) -> Result<String, String> {
    let mut out = String::new();
    let mut inside = false;
    for c in line.chars() {
        match (inside, c) {
            (false, '(') => inside = true,
            (true, '(') => return Err("a comment inside a comment".into()),
            (true, ')') => inside = false,
            (false, ')') => return Err("a ')' without its '('".into()),
            (false, ';') if dialect == Dialect::LinuxCnc => return Ok(out),
            (false, ';') => return Err("';' comments are not read in Fanuc programs".into()),
            (true, _) => {}
            (false, c) => out.push(c),
        }
    }
    if inside {
        return Err("a comment is not closed".into());
    }
    Ok(out)
}

/// The block's words: a letter and a number each, separated by spaces.
fn words(code: &str) -> Result<Vec<(char, f64, &str)>, String> {
    let mut out = Vec::new();
    for tok in code.split_whitespace() {
        let mut chars = tok.chars();
        let letter = chars.next().expect("non-empty token").to_ascii_uppercase();
        if !letter.is_ascii_alphabetic() {
            return Err(format!("'{tok}' does not start with a letter"));
        }
        let num = chars.as_str();
        let v = number(num).ok_or_else(|| format!("'{tok}' has no valid number"))?;
        out.push((letter, v, num));
    }
    Ok(out)
}

/// A decimal number as ISO 6983 writes it: an optional sign, digits, an optional point
/// and digits. No exponent, no `inf` or `NaN`, at most 16 characters.
fn number(s: &str) -> Option<f64> {
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if body.is_empty() || s.len() > 16 {
        return None;
    }
    let mut point = false;
    let mut digits = 0;
    for c in body.chars() {
        match c {
            '0'..='9' => digits += 1,
            '.' if !point => point = true,
            _ => return None,
        }
    }
    if digits == 0 {
        return None;
    }
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

/// A G or M number: a whole number (`G00` is `G0`); decimal codes such as `G33.1` are not
/// read.
fn code_number(letter: char, v: f64, text: &str) -> Result<u32, String> {
    if text.contains('.') || text.starts_with(['+', '-']) || v > 999.0 {
        return Err(format!("{letter}{text} is not read"));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(v as u32)
}

#[derive(Default)]
struct Block {
    motion: Option<MotionMode>,
    plane: Option<u32>,
    units: Option<u32>,
    distance: Option<u32>,
    feed_mode: Option<FeedMode>,
    spindle_mode: Option<bool>, // true: G96
    comp: Option<u32>,
    diameter: Option<bool>,
    tool_length: Option<u32>,
    work_offset: Option<u32>,
    machine: bool,
    path_mode: Option<u32>,
    g50: bool,
    dwell: bool,
    stop: Option<u32>,
    spindle: Option<u32>,
    coolant: Option<u32>,
    m6: bool,
    letters: Vec<(char, f64)>,
}

impl Block {
    fn get(&self, c: char) -> Option<f64> {
        self.letters.iter().find(|(l, _)| *l == c).map(|(_, v)| *v)
    }
}

fn set<T>(slot: &mut Option<T>, v: T, what: &str) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("two {what} codes in one block"));
    }
    *slot = Some(v);
    Ok(())
}

#[allow(clippy::too_many_lines)] // one pass over the RS274NGC order of execution
fn block(
    st: &mut State,
    out: &mut NcProgram,
    line: usize,
    words: &[(char, f64, &str)],
    first_block: bool,
) -> Result<(), String> {
    let linuxcnc = st.dialect == Dialect::LinuxCnc;
    let mut b = Block::default();
    for (k, &(letter, v, text)) in words.iter().enumerate() {
        match letter {
            'N' => {
                if k != 0 || text.contains('.') || text.starts_with(['+', '-']) {
                    return Err("an N word must come first and be a whole number".into());
                }
            }
            'O' => {
                if linuxcnc || !first_block || k != 0 {
                    return Err("O words are read only as a Fanuc program number".into());
                }
            }
            'G' => {
                let g = code_number('G', v, text)?;
                match (g, linuxcnc) {
                    (0, _) => set(&mut b.motion, MotionMode::Rapid, "motion")?,
                    (1, _) => set(&mut b.motion, MotionMode::Linear, "motion")?,
                    (2, _) => set(&mut b.motion, MotionMode::ArcCw, "motion")?,
                    (3, _) => set(&mut b.motion, MotionMode::ArcCcw, "motion")?,
                    (32, false) | (33, true) => set(&mut b.motion, MotionMode::Thread, "motion")?,
                    (76, true) => set(&mut b.motion, MotionMode::G76, "motion")?,
                    (80, true) => set(&mut b.motion, MotionMode::Cancelled, "motion")?,
                    (4, _) => b.dwell = true,
                    (18, _) => set(&mut b.plane, 18, "plane")?,
                    (21, _) => set(&mut b.units, 21, "units")?,
                    (90, true) => set(&mut b.distance, 90, "distance mode")?,
                    (95, true) | (99, false) => {
                        set(&mut b.feed_mode, FeedMode::PerRevolution, "feed mode")?;
                    }
                    (94, true) | (98, false) => {
                        set(&mut b.feed_mode, FeedMode::PerMinute, "feed mode")?;
                    }
                    (96, _) => set(&mut b.spindle_mode, true, "spindle mode")?,
                    (97, _) => set(&mut b.spindle_mode, false, "spindle mode")?,
                    (40, _) => set(&mut b.comp, 40, "cutter compensation")?,
                    (7, true) => set(&mut b.diameter, true, "diameter mode")?,
                    (8, true) => set(&mut b.diameter, false, "diameter mode")?,
                    (43 | 49, true) => set(&mut b.tool_length, g, "tool length")?,
                    (53, true) => b.machine = true,
                    (54..=59, _) => set(&mut b.work_offset, g, "work coordinate system")?,
                    // LinuxCNC G-code reference, "G61, G61.1 Exact Path Mode" and
                    // "G64 Path Blending" (G61.1 has a decimal and is not read)
                    (61 | 64, true) => set(&mut b.path_mode, g, "path control mode")?,
                    (50, false) => {
                        if b.g50 {
                            return Err("two G50 in one block".into());
                        }
                        b.g50 = true;
                    }
                    _ => return Err(format!("G{g} is not read")),
                }
            }
            'M' => {
                let m = code_number('M', v, text)?;
                match (m, linuxcnc) {
                    (0 | 1 | 2 | 30, _) => set(&mut b.stop, m, "stop")?,
                    (3..=5, _) => set(&mut b.spindle, m, "spindle")?,
                    (8 | 9, _) => set(&mut b.coolant, m, "coolant")?,
                    (6, true) => {
                        if b.m6 {
                            return Err("two M6 in one block".into());
                        }
                        b.m6 = true;
                    }
                    _ => return Err(format!("M{m} is not read")),
                }
            }
            'X' | 'Z' | 'I' | 'K' | 'F' | 'S' | 'T' => b.letters.push((letter, v)),
            // on Fanuc only a dwell's time is read
            'P' if b.dwell => b.letters.push((letter, v)),
            'D' | 'P' | 'Q' | 'R' | 'J' | 'H' | 'E' | 'L' if linuxcnc => {
                b.letters.push((letter, v));
            }
            _ => return Err(format!("the letter {letter} is not read")),
        }
        if !matches!(letter, 'G' | 'M' | 'N' | 'O') {
            let n = b.letters.iter().filter(|(l, _)| *l == letter).count();
            if n > 1 {
                return Err(format!("the letter {letter} twice in one block"));
            }
        }
    }

    if b.dwell {
        // LinuxCNC G-code reference, "G4 Dwell": `G4 P-`, P in seconds. Fanuc: P in
        // whole milliseconds (unverified). Read only alone in its block, as written.
        if words.iter().any(|w| !matches!(w.0, 'N' | 'G' | 'P'))
            || words.iter().filter(|w| w.0 == 'G').count() != 1
        {
            return Err("G4 with other words than P".into());
        }
        let (_, p, text) = words
            .iter()
            .copied()
            .find(|w| w.0 == 'P')
            .ok_or("G4 without P")?;
        if p < 0.0 {
            return Err("a negative G4 P".into());
        }
        if !linuxcnc && text.contains('.') {
            return Err("G04 P is in whole milliseconds".into());
        }
        out.dwells.push(Dwell {
            line,
            after_motions: out.motions.len(),
            seconds: if linuxcnc { p } else { p / 1000.0 },
        });
        return Ok(());
    }

    // words that belong to a code that is not in the block
    let motion_now = b.motion.or(st.motion);
    let g76 = b.motion == Some(MotionMode::G76);
    for (letter, _) in &b.letters {
        let ok = match letter {
            'I' => matches!(motion_now, Some(MotionMode::ArcCw | MotionMode::ArcCcw)) || g76,
            'K' => {
                matches!(motion_now, Some(MotionMode::ArcCw | MotionMode::ArcCcw))
                    || g76
                    || (linuxcnc && motion_now == Some(MotionMode::Thread))
            }
            'D' => b.spindle_mode == Some(true),
            'P' => g76 || b.path_mode == Some(64) || b.dwell,
            'Q' | 'R' | 'J' | 'H' | 'E' | 'L' => g76,
            _ => true,
        };
        if !ok {
            return Err(format!("{letter} without the code it belongs to"));
        }
    }

    // 1. feed mode, F
    if let Some(m) = b.feed_mode {
        // LinuxCNC sets the feed rate to 0 with every feed mode word (its canonical
        // SET_FEED_RATE(0) after SET_FEED_MODE), changed or not: F must follow
        st.feed_mode = Some(m);
        st.feed = 0.0;
    }
    if let Some(f) = b.get('F') {
        if f < 0.0 {
            return Err("a negative F".into());
        }
        st.feed = f;
    }
    // 2. spindle mode, S (and the Fanuc G50 S clamp, which takes the S word)
    if b.g50 {
        if b.get('X').is_some() || b.get('Z').is_some() {
            return Err("G50 with X or Z (setting coordinates) is not read".into());
        }
        let s = b.get('S').ok_or("G50 without S")?;
        if s <= 0.0 {
            return Err("G50 S must be positive".into());
        }
        st.css_clamp = Some(s);
        if b.spindle_mode.is_some() || b.spindle.is_some() {
            return Err("G50 S with a spindle code in the same block".into());
        }
    } else {
        if let Some(css) = b.spindle_mode {
            // LinuxCNC: "S word missing with G96"; the surface speed is given with the mode
            if css && b.get('S').is_none() {
                return Err("G96 without S".into());
            }
            st.css = css;
            if linuxcnc {
                // LinuxCNC: G96 D clamps; G97 drops the clamp
                st.css_clamp = if css { b.get('D') } else { None };
                if css && st.css_clamp.is_some_and(|d| d <= 0.0) {
                    return Err("G96 D must be positive".into());
                }
            }
        }
        if let Some(s) = b.get('S') {
            if s < 0.0 {
                return Err("a negative S".into());
            }
            st.s = Some(s);
        }
    }
    // 3. T, M6
    if let Some(t) = b.get('T') {
        if t < 0.0 || t.fract() != 0.0 {
            return Err("T must be a whole number".into());
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let t = t as u32;
        out.selected_tools
            .push((line, if linuxcnc { t } else { t / 100 }));
        if linuxcnc {
            st.selected = Some(t);
        } else {
            // Fanuc T0101: tool 1, offset 1; the turret indexes at once
            let (tool, offset) = (t / 100, t % 100);
            if tool == 0 || offset != tool {
                return Err(format!(
                    "T{t:04}: tool {tool} with offset {offset} (IntuiCAM writes offset = tool)"
                ));
            }
            st.tool = Some(tool);
            st.pos = (None, None);
        }
    }
    if b.m6 {
        st.tool = Some(st.selected.ok_or("M6 without a tool selected")?);
        // LinuxCNC stops the spindle for a tool change (STOP_SPINDLE_TURNING before
        // CHANGE_TOOL): it must be started again
        st.spindle_on = false;
        // the new tool's position is unknown until both axes are given, except for the
        // machine X that the program moved to before the change
        st.pos = (None, st.pos.1.filter(|_| st.machine_x));
    }
    // 4. spindle
    match b.spindle {
        Some(3) => (st.spindle_on, st.clockwise) = (true, true),
        Some(4) => (st.spindle_on, st.clockwise) = (true, false),
        Some(5) => st.spindle_on = false,
        _ => {}
    }
    if st.spindle_on && st.s.is_none() {
        return Err("spindle started without a speed".into());
    }
    // 5. modes
    if b.plane.is_some() {
        st.plane_set = true;
    }
    if b.units.is_some() {
        st.units_set = true;
    }
    if let Some(d) = b.diameter {
        st.diameter = Some(d);
    }
    if b.distance.is_some() {
        st.distance_set = true;
    }
    if let Some(wo) = b.work_offset {
        out.work_offset = Some(wo);
    }
    match b.path_mode {
        Some(61) => st.path_tolerance = Some(0.0),
        Some(64) => {
            let p = if g76 { None } else { b.get('P') };
            if p.is_some_and(|p| p < 0.0) {
                return Err("G64 P must not be negative".into());
            }
            st.path_tolerance = p;
        }
        _ => {}
    }
    // 6. motion
    let axes = (b.get('Z'), b.get('X'));
    let has_axes = axes.0.is_some() || axes.1.is_some();
    if let Some(m) = b.motion {
        st.motion = Some(m);
    }
    if b.machine {
        machine_move(st, out, line, axes)?;
    } else if has_axes || b.motion.is_some_and(|m| m != MotionMode::Cancelled) {
        st.machine_x = false;
        motion(st, out, line, &b, axes)?;
    }
    // 7. stop
    match b.stop {
        Some(m @ (0 | 1)) => out.stops.push(Stop {
            line,
            after_motions: out.motions.len(),
            optional: m == 1,
        }),
        Some(_) => st.ended = true,
        None => {}
    }
    Ok(())
}

/// `G0 G53 X`: a rapid of X alone to a machine coordinate (LinuxCNC G-code reference,
/// "G53 Move in Machine Coordinates": not modal, G0 or G1 must be active). The way the
/// post moves the slide clear before a tool change; other `G53` moves are not read.
fn machine_move(
    st: &mut State,
    out: &mut NcProgram,
    line: usize,
    (z, x): (Option<f64>, Option<f64>),
) -> Result<(), String> {
    let (None, Some(x), Some(MotionMode::Rapid)) = (z, x, st.motion) else {
        return Err("G53 is read only as a rapid (G0) of X alone".into());
    };
    if !(st.plane_set && st.units_set && st.distance_set) {
        return Err("G53 before the program set its plane, units and distance mode".into());
    }
    let (Some(diameter), Some(feed_mode)) = (st.diameter, st.feed_mode) else {
        return Err("G53 before the program set its diameter and feed modes".into());
    };
    let r = if diameter { 0.5 * x } else { x };
    if let (Some(z), Some(from_r)) = st.pos {
        out.motions.push(Motion {
            line,
            tool: st.tool,
            from: Zr::new(z, from_r),
            to: Zr::new(z, r),
            kind: MotionKind::Rapid,
            spindle: spindle(st),
            feed_mode,
            machine_x: true,
        });
    }
    st.pos.1 = Some(r);
    st.machine_x = true;
    Ok(())
}

fn motion(
    st: &mut State,
    out: &mut NcProgram,
    line: usize,
    b: &Block,
    (z, x): (Option<f64>, Option<f64>),
) -> Result<(), String> {
    let mode = st.motion.ok_or("axis words without a motion code")?;
    if mode == MotionMode::Cancelled {
        return Err("axis words after G80".into());
    }
    if !(st.plane_set && st.units_set) {
        return Err("motion before the program set its plane (G18) and units (G21)".into());
    }
    if st.dialect == Dialect::LinuxCnc && !st.distance_set {
        return Err("motion before the program set absolute distance (G90)".into());
    }
    let diameter = st
        .diameter
        .ok_or("motion before the program set diameter or radius mode (G7/G8)")?;
    let feed_mode = st
        .feed_mode
        .ok_or("motion before the program set its feed mode")?;
    let scale = if diameter { 0.5 } else { 1.0 };
    let to_z = z.or(st.pos.0);
    let to_r = x.map(|x| x * scale).or(st.pos.1);
    let (Some(tz), Some(tr)) = (to_z, to_r) else {
        return Err("the first move after a tool change must give both X and Z".into());
    };
    let to = Zr::new(tz, tr);
    if mode != MotionMode::G76 && (z.is_none() && x.is_none()) {
        return Err("a motion code without X or Z".into());
    }
    let from = match st.pos {
        (Some(z), Some(r)) => Zr::new(z, r),
        _ if mode == MotionMode::Rapid => to,
        _ => return Err("a cutting move from an unknown position".into()),
    };
    let feed = st.feed;
    // LinuxCNC: "Cannot feed with zero spindle speed in feed per rev mode"
    if mode != MotionMode::Rapid
        && feed_mode == FeedMode::PerRevolution
        && st.s.is_none_or(|s| s <= 0.0)
    {
        return Err("a feed per revolution with no spindle speed (S)".into());
    }
    // LinuxCNC: "Spindle not turning in G33"
    if matches!(mode, MotionMode::Thread | MotionMode::G76) && !st.spindle_on {
        return Err("a thread with the spindle stopped".into());
    }
    let kind = match mode {
        MotionMode::Rapid => MotionKind::Rapid,
        MotionMode::Linear => {
            if feed <= 0.0 {
                return Err("G1 with no feed (F)".into());
            }
            MotionKind::Linear { feed }
        }
        MotionMode::ArcCw | MotionMode::ArcCcw => {
            if feed <= 0.0 {
                return Err("an arc with no feed (F)".into());
            }
            if b.get('I').is_none() && b.get('K').is_none() {
                return Err("an arc without I or K".into());
            }
            let centre = from + Zr::new(b.get('K').unwrap_or(0.0), b.get('I').unwrap_or(0.0));
            let (r0, r1) = (centre.distance(from), centre.distance(to));
            if r0 < 1e-6 {
                return Err("an arc of zero radius".into());
            }
            // LinuxCNC refuses arcs whose end radius differs from the start radius by
            // more than its tolerance; 2 µm here, so that 1 µm rounding of the words passes
            if (r0 - r1).abs() > 0.002 {
                return Err(format!(
                    "an arc whose end is {:.4} mm off its circle",
                    (r0 - r1).abs()
                ));
            }
            MotionKind::Arc {
                clockwise: mode == MotionMode::ArcCw,
                centre,
                feed,
            }
        }
        MotionMode::Thread => {
            let lead = if st.dialect == Dialect::LinuxCnc {
                // LinuxCNC: "F word used with a g33"
                if b.get('F').is_some() {
                    return Err("F with G33 (the lead is K)".into());
                }
                b.get('K').ok_or("G33 without K")?
            } else {
                feed
            };
            if lead <= 0.0 {
                return Err("a thread with no lead".into());
            }
            MotionKind::Thread { lead }
        }
        MotionMode::G76 => {
            if z.is_none() || x.is_some() {
                return Err("G76 takes Z, not X (it starts where the tool stands)".into());
            }
            let need = |c: char| b.get(c).ok_or(format!("G76 without {c}"));
            for c in ['E', 'L'] {
                if b.get(c).is_some_and(|v| v != 0.0) {
                    return Err(format!("G76 {c} (tapered ends) is not read"));
                }
            }
            let h = b.get('H').unwrap_or(0.0);
            if h < 0.0 || h.fract() != 0.0 {
                return Err("G76 H must be a whole number".into());
            }
            let c = G76 {
                pitch: need('P')?,
                z_end: tz,
                crest_offset: need('I')? * scale,
                first_depth: need('J')? * scale,
                depth: need('K')? * scale,
                degression: b.get('R').unwrap_or(1.0),
                compound_deg: b.get('Q').unwrap_or(0.0),
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                spring_passes: h as u32,
            };
            if c.pitch <= 0.0 || c.first_depth <= 0.0 || c.depth <= 0.0 || c.degression < 1.0 {
                return Err("G76 needs P, J, K > 0 and R ≥ 1".into());
            }
            if !(0.0..90.0).contains(&c.compound_deg) {
                return Err("G76 Q must be in [0, 90)".into());
            }
            // it starts where the tool stands and ends on the drive line at Z (LinuxCNC's
            // canonical motion after G76)
            let end = Zr::new(tz, from.r);
            out.motions.push(Motion {
                line,
                tool: st.tool,
                from,
                to: end,
                kind: MotionKind::ThreadCycle(c),
                spindle: spindle(st),
                feed_mode,
                machine_x: false,
            });
            st.pos = (Some(end.z), Some(end.r));
            // the next motion must name its code
            st.motion = None;
            return Ok(());
        }
        MotionMode::Cancelled => unreachable!(),
    };
    out.motions.push(Motion {
        line,
        tool: st.tool,
        from,
        to,
        kind,
        spindle: spindle(st),
        feed_mode,
        machine_x: false,
    });
    st.pos = (Some(tz), Some(tr));
    Ok(())
}

fn spindle(st: &State) -> Spindle {
    Spindle {
        running: st.spindle_on,
        clockwise: st.clockwise,
        speed: st.s.map(|s| {
            if st.css {
                SpindleSpeed::Css {
                    vc: s,
                    max_rpm: st.css_clamp,
                }
            } else {
                SpindleSpeed::Rpm(s)
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "G7 G18 G21 G40 G80 G90 G95\nT1 M06 G43\nG96 D2000 S200 M03\n";

    fn lcnc(body: &str) -> Result<NcProgram, ReadError> {
        read(&format!("{HEAD}{body}M05\nM02\n"), Dialect::LinuxCnc)
    }

    // Reference: ISO 6983-1 number format; RS274NGC rejects exponents and letters in
    // numbers.
    #[test]
    fn numbers_are_plain_decimals() {
        for good in ["1", "-1.", "+.5", "0.250", "12.345"] {
            assert!(number(good).is_some(), "{good}");
        }
        for bad in [
            "", "-", ".", "1e3", "inf", "NaN", "1.2.3", "0x10", "1,5", "--1",
        ] {
            assert!(number(bad).is_none(), "{bad}");
        }
    }

    // Reference: LinuxCNC G-code reference, "G61, G61.1 Exact Path Mode" and "G64 Path
    // Blending" (modal group 13; G64 without P blends without a bound). Measured in the
    // virtual ModuLathe (#228): plain G64 misses corners by about 25 µm.
    #[test]
    fn path_control_mode_sets_the_tolerance() {
        let plain = lcnc("G0 X20. Z1.\nG1 Z-5. F0.2\n").unwrap();
        assert_eq!(plain.path_tolerance_mm, None);
        let p = read(
            &format!("G64 P0.001\n{HEAD}G0 X20. Z1.\nG1 Z-5. F0.2\nM05\nM02\n"),
            Dialect::LinuxCnc,
        )
        .unwrap();
        assert_eq!(p.path_tolerance_mm, Some(0.001));
        let exact = lcnc("G61\nG0 X20. Z1.\nG1 Z-5. F0.2\n").unwrap();
        assert_eq!(exact.path_tolerance_mm, Some(0.0));
        // the largest tolerance any motion ran with; one unbounded motion makes it None
        let mixed = lcnc("G64 P0.01\nG0 X20. Z1.\nG61\nG1 Z-5. F0.2\n").unwrap();
        assert_eq!(mixed.path_tolerance_mm, Some(0.01));
        let loose = lcnc("G61\nG0 X20. Z1.\nG64\nG1 Z-5. F0.2\n").unwrap();
        assert_eq!(loose.path_tolerance_mm, None);
        assert!(lcnc("G64 P-0.1\nG0 X20. Z1.\n").is_err());
        assert!(lcnc("G61 P0.1\nG0 X20. Z1.\n").is_err());
        // Fanuc's G61/G64 (exact stop / cutting mode) take no P and are not read
        assert!(read("G21 G18 G40 G97 G99\nG64\nM30\n", Dialect::Fanuc).is_err());
    }

    // Reference: LinuxCNC documentation, G-code overview, "Comments": a `;` outside
    // parentheses starts a comment to the end of the line; inside parentheses it is
    // comment text. Fanuc programs use `;` as the end of block (ISO 6983-1 "LF/NL"
    // character), which this reader does not take.
    #[test]
    fn semicolon_comments_in_linuxcnc_programs() {
        let plain = lcnc("G0 X20. Z1.\nG1 Z-5. F0.2\n").unwrap();
        let commented =
            lcnc("; roughing\nG0 X20. Z1. ; approach (not closed\n(a ; b) G1 Z-5. F0.2 ;; cut\n")
                .unwrap();
        let shifted: Vec<_> = plain
            .motions
            .iter()
            .map(|m| Motion {
                line: m.line + 1,
                ..*m
            })
            .collect();
        assert_eq!(commented.motions, shifted);
        assert_eq!(
            lcnc("G0 X20. Z1. ; X30.\n").unwrap().motions[0].to,
            Zr::new(1.0, 10.0)
        );
        assert!(read("G21 G18 G40 G97 G99\nG0 X20. Z1. ;\nM30\n", Dialect::Fanuc).is_err());
    }

    // Reference: LinuxCNC G-code reference, "G53 Move in Machine Coordinates": not modal,
    // an error unless G0 or G1 is active; only the way the post writes it is read.
    #[test]
    fn a_machine_coordinate_move_is_a_rapid_of_x_alone() {
        let p = lcnc("G0 X20. Z1.\nG0 G53 X120.\nX20.\n").unwrap();
        assert_eq!(p.motions[1].to, Zr::new(1.0, 60.0));
        let flags: Vec<bool> = p.motions.iter().map(|m| m.machine_x).collect();
        assert_eq!(flags, [false, true, false]);
        for bad in [
            "G1 G53 X120. F0.2\n",
            "G0 G53 X120. Z1.\n",
            "G0 G53 Z1.\n",
            "G0 G53\n",
        ] {
            assert!(lcnc(&format!("G0 X20. Z1.\n{bad}")).is_err(), "{bad}");
        }
        // Fanuc's G53 is not written, so it is not read
        assert!(read("G21 G18 G40 G97 G99\nG00 G53 X120.\nM30\n", Dialect::Fanuc).is_err());
        // after a tool change X is still known, Z is not
        let change = lcnc("G0 G53 X120.\nT2 M6\nG0 Z5.\nX20.\n").unwrap();
        assert_eq!(change.motions[0].to, Zr::new(5.0, 60.0));
        assert!(lcnc("G0 X20. Z1.\nT2 M6\nG0 Z5.\n").is_err());
    }

    // Reference: LinuxCNC G-code reference, G7: X is a diameter; the canonical
    // position is the radius.
    #[test]
    fn diameter_mode_halves_x() {
        let p = lcnc("G0 X20. Z1.\nG1 Z-5. F0.2\n").unwrap();
        assert_eq!(p.motions[0].to, Zr::new(1.0, 10.0));
        assert_eq!(p.motions[1].to, Zr::new(-5.0, 10.0));
        assert!(p.motions[1].spindle.running);
    }

    // Reference: LinuxCNC G-code reference, "Overview" (one word of a modal group per
    // block, a letter once per block) and its error for a G1 without a feed.
    #[test]
    fn what_linuxcnc_refuses_is_refused() {
        for bad in [
            "G0 G1 X1. Z1.\n",
            "G0 X1. X2. Z1.\n",
            "G1 X1. Z1. F0\n",
            "G0 X1. Z1. I1.\n",
            "G0 X1. Y1. Z1.\n",
            "G2 X1. Z1. F0.1\n",
            "G0 X1. Z1. (open\n",
            "G0 X1e2 Z1.\n",
            "G91 G0 X1. Z1.\n",
            "G41 G0 X1. Z1.\n",
            "G33.1 Z1. K1.\n",
        ] {
            assert!(lcnc(bad).is_err(), "{bad}");
        }
        assert!(read("G7 G18 G21 G90 G95\nG0 X1. Z1.\n", Dialect::LinuxCnc).is_err());
    }

    // Reference: LinuxCNC G-code reference, "G4 Dwell": "G4 P- [dwell time in seconds]";
    // it moves nothing and leaves the motion mode alone.
    #[test]
    fn a_dwell_is_read_and_keeps_the_motion_mode() {
        let p = lcnc("G0 X20. Z1.\nG1 Z-5. F0.2\nG04 P0.25\nZ-6.\n").unwrap();
        assert_eq!(p.motions.len(), 3);
        assert_eq!(p.motions[2].kind, MotionKind::Linear { feed: 0.2 });
        assert_eq!(p.dwells.len(), 1);
        assert_eq!((p.dwells[0].after_motions, p.dwells[0].seconds), (2, 0.25));
        for bad in ["G4\n", "G4 P-1\n", "G4 P1 X3.\n", "G4 G1 P1\n"] {
            assert!(lcnc(&format!("G0 X20. Z1.\n{bad}")).is_err(), "{bad}");
        }
        let fanuc = |b: &str| {
            read(
                &format!("G21 G18 G40 G97 G99\nT0101\nG97 S500 M03\nG0 X20. Z1.\n{b}M30\n"),
                Dialect::Fanuc,
            )
        };
        assert_eq!(fanuc("G04 P250\n").unwrap().dwells[0].seconds, 0.25);
        assert!(fanuc("G04 P0.25\n").is_err());
        assert!(fanuc("P250\n").is_err());
    }

    #[test]
    fn parses_work_offset_codes() {
        let g54 = lcnc("G54\nG0 X20. Z1.\n").unwrap();
        assert_eq!(g54.work_offset, Some(54));
        let g55 = lcnc("G55\nG0 X20. Z1.\n").unwrap();
        assert_eq!(g55.work_offset, Some(55));
        assert!(lcnc("G54 G55\nG0 X20. Z1.\n").is_err());
    }
}
