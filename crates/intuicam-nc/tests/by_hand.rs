//! Programs written by hand, against LinuxCNC's own interpreter (IntuiGUI issue #151).
//!
//! Reference: LinuxCNC's `rs274` (see `docs/references.md`; set `LINUXCNC_RS274`): every
//! motion `read_by_hand` returns must be LinuxCNC's canonical motion, and what LinuxCNC
//! refuses must be refused. The reader may refuse more, never less. The tests that
//! need `rs274` are ignored by default: run them with `-- --include-ignored`.

use std::process::Command;

use intuicam_geom::lathe::Zr;
use intuicam_nc::{read_by_hand, ByHand, MotionKind, ReadError, Start};

/// `rs274` alone reads its tool table in inches.
const TOOLS: &str = "T1 P1 Z0 D0.8\nT2 P2 X0.4 Z-1.2 D0.8\nT3 P3 X0.1 Z0.2 D0.4\n";

/// `rs274` as it starts: at the machine's zero, no tool, `G54` at zero.
fn start() -> Start {
    let inch = |x: f64, z: f64| Zr::new(25.4 * z, 25.4 * x);
    Start {
        position: Some(Zr::new(0.0, 0.0)),
        work_offset: Some(1),
        work_offsets: (1..=9).map(|n| (n, Zr::new(0.0, 0.0))).collect(),
        tool: Some(0),
        tool_offset: Some(Zr::new(0.0, 0.0)),
        tools: Some(vec![
            (1, inch(0.0, 0.0)),
            (2, inch(0.4, -1.2)),
            (3, inch(0.1, 0.2)),
        ]),
        homes: [Some(Zr::new(0.0, 0.0)); 2],
        ..Start::default()
    }
}

/// One canonical motion, in mm: kind (0 traverse, 1 feed, 2 and 3 arcs, 4 synchronised), end
/// `(z, r)` and arc centre, mm.
#[derive(Debug, Clone, Copy)]
struct Canon {
    kind: u8,
    to: (f64, f64),
    centre: Option<(f64, f64)>,
    /// The end in machine coordinates.
    machine: (f64, f64),
}

const FOR_EVER: &str = "it does not end";

fn rs274(text: &str) -> Result<Vec<Canon>, String> {
    let exe = std::env::var("LINUXCNC_RS274").expect("set LINUXCNC_RS274");
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("intuicam-hand-{}-{k}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.ngc"), text).unwrap();
    std::fs::write(dir.join("t.tbl"), TOOLS).unwrap();
    // a program may loop for ever; `timeout` then ends with 124
    let out = Command::new("timeout")
        .current_dir(&dir)
        .arg("2")
        .arg(exe)
        .args(["-t", "t.tbl", "-g", "p.ngc"])
        .output()
        .unwrap();
    let all =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let _ = std::fs::remove_dir_all(&dir);
    if out.status.code() == Some(124) {
        return Err(FOR_EVER.into());
    }
    let ended = all.contains("PROGRAM_END()") || all.contains("FINISH()");
    if !out.status.success() || !ended {
        return Err(all);
    }
    Ok(canon(&all))
}

fn canon(out: &str) -> Vec<Canon> {
    let mut v: Vec<Canon> = Vec::new();
    let (mut synced, mut unit) = (false, 1.0);
    // work, `G92` and tool offset
    let mut offsets = [(0.0, 0.0); 3];
    for line in out.lines() {
        if line.contains("USE_LENGTH_UNITS(") {
            unit = if line.contains("INCHES") { 25.4 } else { 1.0 };
        }
        if line.contains("START_SPEED_FEED_SYNC(") {
            synced = true;
        }
        if line.contains("STOP_SPEED_FEED_SYNCH(") {
            synced = false;
        }
        let kinds = [
            ("STRAIGHT_TRAVERSE(", 0u8),
            ("STRAIGHT_FEED(", if synced { 4 } else { 1 }),
            ("ARC_FEED(", 2),
            ("RIGID_TAP(", 5),
            ("SET_G5X_OFFSET(", 10),
            ("SET_G92_OFFSET(", 11),
            ("USE_TOOL_LENGTH_OFFSET(", 12),
        ];
        let Some((kind, rest)) = kinds
            .iter()
            .find_map(|(w, k)| Some((*k, line.split_once(w)?.1)))
        else {
            continue;
        };
        let n: Vec<f64> = rest
            .trim_end_matches(')')
            .split([',', ' '])
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<f64>().unwrap() * unit)
            .collect();
        if kind >= 10 {
            let first = usize::from(kind == 10);
            offsets[usize::from(kind) - 10] = (n[first + 2], n[first]);
            continue;
        }
        let machine = |to: (f64, f64)| {
            let sum = |f: fn(&(f64, f64)) -> f64| offsets.iter().map(f).sum::<f64>();
            (to.0 + sum(|o| o.0), to.1 + sum(|o| o.1))
        };
        let mut push = |kind, to, centre| {
            v.push(Canon {
                kind,
                to,
                centre,
                machine: machine(to),
            });
        };
        match kind {
            2 => push(
                if n[4] > 0.0 { 3 } else { 2 },
                (n[0], n[1]),
                Some((n[2], n[3])),
            ),
            5 => {
                // `G33.1` goes in and comes back to where it began
                push(4, (n[2], n[0]), None);
                let back = v.len().checked_sub(2).map_or((0.0, 0.0), |i| v[i].to);
                v.push(Canon {
                    kind: 4,
                    to: back,
                    centre: None,
                    machine: machine(back),
                });
            }
            _ => push(kind, (n[2], n[0]), None),
        }
    }
    v
}

/// The reader's motions in the same form.
fn ours(p: &ByHand) -> Vec<Canon> {
    assert_eq!(p.shifts.len(), p.program.motions.len());
    let moves = p.program.motions.iter().zip(&p.shifts);
    moves
        .map(|(m, shift)| {
            let shift = shift.expect("every offset is known");
            let (kind, centre) = match m.kind {
                MotionKind::Rapid => (0, None),
                MotionKind::Linear { .. } => (1, None),
                MotionKind::Arc {
                    clockwise, centre, ..
                } => (if clockwise { 2 } else { 3 }, Some((centre.z, centre.r))),
                MotionKind::Thread { .. } => (4, None),
                // compared pass for pass in `readback.rs`
                MotionKind::ThreadCycle(_) => (6, None),
            };
            Canon {
                kind,
                to: (m.to.z, m.to.r),
                centre,
                machine: (m.to.z + shift.z, m.to.r + shift.r),
            }
        })
        .collect()
}

/// LinuxCNC prints four decimals, of an inch in `G20`; sums of three offsets add up.
fn near(p: (f64, f64), q: (f64, f64)) -> bool {
    (p.0 - q.0).abs() < 6e-3 && (p.1 - q.1).abs() < 6e-3
}

/// Without rapids that go nowhere (`G28` writes some).
fn moving(all: &[Canon]) -> Vec<Canon> {
    let mut at = (f64::NAN, f64::NAN);
    let mut v = Vec::new();
    for m in all {
        if m.kind != 0 || !near(m.machine, at) {
            v.push(*m);
        }
        at = m.machine;
    }
    v
}

fn same(a: &[Canon], b: &[Canon]) -> Result<(), String> {
    let (a, b) = (moving(a), moving(b));
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        let centres = match (x.centre, y.centre) {
            (Some(p), Some(q)) => near(p, q),
            (p, q) => p.is_none() == q.is_none(),
        };
        if x.kind != y.kind || !near(x.to, y.to) || !near(x.machine, y.machine) || !centres {
            return Err(format!("motion {i}: ours {x:?}, LinuxCNC {y:?}"));
        }
    }
    if a.len() == b.len() {
        Ok(())
    } else {
        Err(format!("{} motions, LinuxCNC {}", a.len(), b.len()))
    }
}

const HEAD: &str = "G18 G21 G90 G7 G94 F100\n";

/// Reads it on the machine as `rs274` starts; a tool its table lacks is refused, as IntuiGUI
/// does.
fn by_hand(body: &str) -> Result<ByHand, ReadError> {
    let p = read_by_hand(&format!("{HEAD}{body}\nM2\n"), &start())?;
    match p.program.selected_tools.iter().find(|(_, t)| *t > 3) {
        Some((line, t)) => Err(ReadError {
            line: *line,
            message: format!("no tool {t}"),
        }),
        None => Ok(p),
    }
}

/// Bodies LinuxCNC runs, each with what is new in it. My own programs, after the examples in
/// LinuxCNC's documentation of each code.
const RUNS: [(&str, &str); 36] = [
    ("G43 H", "G0 X20 Z0\nG43 H2\nX22\nG43 H0\nZ1\nT2 M6 G43\nX20 Z5\nG43 H3 X5\nG49\nX7 Z7"),
    ("G91", "G0 X20 Z5\nG91\nG1 Z-10\nX2 Z-1\nG0 X4\nG90 X10\nG91 G3 X10 Z-5 K-5"),
    ("G20", "G0 X20 Z5\nG20\nG1 Z-0.5 F4\nX1\nG2 X1.5 Z-0.75 I0.25\nG21\nG1 X40"),
    ("G28", "G0 X20 Z5\nG28 X40\nG0 X10 Z1\nG28\nG0 X10 Z1\nG28.1\nG30.1\nG0 X50 Z50\nG28\nX50\nG30 Z60"),
    ("G28 relative", "G0 X20 Z5\nG91 G28 Z3\nG90 G0 X6\nG91 G28 X0"),
    ("G33.1", "G0 X0 Z5 S100 M3\nG33.1 Z-10 K1\nG0 X5\nG20 G33.1 Z-0.2 K0.05\nG0 Z1"),
    ("G33", "G0 X20 Z5 S100 M3\nG91 G33 Z-20 K1.5\nG0 X4\nG20 G33 Z-0.5 K0.05"),
    ("G92", "G0 X20 Z5\nG92 X30 Z0\nG0 X40\nG92 Z7\nG0 X40 Z8\nG92.2\nX40 Z8\nG92.3\nX41 Z8\nG92.1\nX40 Z8\nG92.3\nX1"),
    ("G92 with a tool", "T2 M6 G43\nG0 X20 Z5\nG92 X0\nG49\nX1 Z1\nG92.1\nX1 Z1"),
    ("arcs with R", "G0 X20 Z0\nG3 X40 Z-10 R10\nG2 X60 Z-20 R-10\nG2 X80 Z-29 R12\nG3 X60 Z-30 R-7"),
    ("half circle with R", "G0 X20 Z0\nG2 X20 Z-10 R4.9995"),
    ("G90.1", "G0 X20 Z0\nG90.1\nG3 X40 Z-10 I10 K-10\nG91.1\nG2 X60 Z-20 I10"),
    ("G53", "T3 M6 G43\nG0 X20 Z0\nG53 G0 X30 Z3\nG53 X10\nG53 G1 Z1\nX5"),
    ("G17", "G17\nG0 X20 Z0\nG1 Z-5 X22"),
    ("G61.1", "G61.1\nG0 X20 Z0\nG64 P0.01 Q0.01\nG1 Z-5"),
    ("G59.1", "G59.1 G0 X20 Z0\nG54 X3"),
    ("M7 M48 M49", "M7\nM48\nG0 X20 Z0\nM49\nM9"),
    ("signs", "#1=5\nG0 X-#1 Z-[2+3]\nX+#1 Z+[1]\nX[-#1]"),
    ("precedence", "G0 X[-2**2] Z[1-2-3*2/4]\nX[1 OR 0 AND 0] Z[2 GT 1 EQ 1]\nX[2**3**2/100] Z[8/2/2]\nX[1+2*3 LT 8 XOR 1]"),
    ("MOD", "G0 X[-7 MOD 3] Z[7 MOD -3]\nX[7.5 MOD 2] Z[-7.5 MOD -2]"),
    ("rounding", "G0 X[FIX[-2.5]] Z[ROUND[-2.5]]\nX[ROUND[2.5]] Z[FUP[-2.8]]\nX[FIX[2.8]] Z[FUP[2.2]]"),
    ("functions", "G0 X[SIN[30]] Z[COS[60]]\nX[TAN[45]] Z[ATAN[1]/[-1]]\nX[ASIN[0.5]] Z[ACOS[0.5]]\nX[SQRT[2]] Z[LN[EXP[2]]]\nXABS[-3]"),
    ("equal within 1e-6", "G0 X[1 EQ 1.0000005] Z[1 EQ 1.00001]\nX[1 NE 1.0000005] Z[1 GE 1.0000005]\nX[1.0000005 GT 1] Z[1 LE 0.9999995]"),
    ("parameters", "#31=3\n#32=[#31+1]\nG0 X#32\n#31=9 Z#31\n#33=31\nX##33"),
    ("names", "#<wide>=4\n#<_deep>=6\nG0 X#<Wi de> Z#<_deep>\nX[EXISTS[#<wide>]] Z[EXISTS[#<no>]]"),
    ("tool and place", "G0 X[#5400+4] Z1\nT2 M6 G43\nG0 X20 Z5\nG0 X[#5420] Z[#5422+1]\nX[#5400]"),
    ("place in inches", "G0 X20 Z5\nG20\nG0 X[#5420+1] Z[#5422+1]"),
    ("subroutine", "o100 sub\nG0 X#1 Z#2\n#1=50\no100 endsub\n#1=9 #2=8\no100 call [1] [2]\no100 call [3]\no100 call\nX#1"),
    ("return", "o<f> sub\no1 if [#1 GT 2]\no<f> return [#1*2]\no1 endif\no<f> endsub [7]\no<f> call [3]\nG0 X#<_value>\no<f> call [1]\nX#<_value> Z#<_value_returned>"),
    ("recursion", "o<f> sub\no1 if [#1 GT 0]\nG0 X#1\no<f> call [#1-1]\nZ#1\no1 endif\no<f> endsub\no<f> call [4]"),
    ("if", "#1=2\no1 if [#1 EQ 1]\nG0 X1\no1 elseif [#1 EQ 2]\nG0 X2\no1 elseif [#1 EQ 2]\nG0 X9\no1 else\nG0 X3\no1 endif\no2 if [0]\no2 else\nZ4\no2 endif"),
    ("while", "#1=0\no1 while [#1 LT 5]\n#1=[#1+1]\no2 if [#1 EQ 2]\no1 continue\no2 endif\no3 if [#1 EQ 4]\no1 break\no3 endif\nG0 X#1\no1 endwhile\nZ1"),
    ("do", "#1=0\no1 do\n#1=[#1+1]\no2 if [#1 EQ 2]\no1 continue\no2 endif\nG0 X#1\no1 while [#1 LT 4]\nZ1"),
    ("repeat", "G0 X20 Z0\nG91\no1 repeat [3]\nG1 Z-2\no2 repeat [2]\nG0 X1\no2 endrepeat\no1 endrepeat\no3 repeat [0]\nG0 X99\no3 endrepeat"),
    ("line numbers, spaces", "N10G0X +2 0.5Z0\nn20.1 x 1 (a) z 2 ; b\nN30"),
    ("the end", "G0 X1 Z1\nM30\no5 sub\nnothing of this is read [[["),
];

// Reference: LinuxCNC's interpreter on the same programs (differential).
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn linuxcnc_makes_the_same_moves() {
    let mut wrong = Vec::new();
    for (what, body) in RUNS {
        let p = match by_hand(body) {
            Ok(p) => p,
            Err(e) => {
                wrong.push(format!("{what}: {e}"));
                continue;
            }
        };
        assert_eq!(p.loose, [], "{what}");
        let lc = rs274(&format!("{HEAD}{body}\nM2\n"));
        if let Err(e) = lc.and_then(|lc| same(&ours(&p), &lc)) {
            wrong.push(format!("{what}: {e}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Bodies LinuxCNC refuses.
const REFUSED: [&str; 35] = [
    "G43 H9\nG0 X20",
    "G0 G28 Z60",
    "G0 G92 X20",
    "G92",
    "G0 X20 Z5\nG91 G53 G0 X1",
    "G0 X20 Z5 S100 M3\nG33.1 Z-10 K1\nZ2",
    "G0 X20 Z5 S100\nG33.1 Z-10 K1",
    "G0 X20 Z5 S100 M3\nG33.1 Z-10",
    "G0 X20 Z0\nG2 X20 Z-10 R4.9",
    "G0 X20 Z0\nG2 X20 Z-10 R6 I2",
    "G0 X20 Z0\nG2 X20 Z0 R6",
    "G0 X20 Z0\nG90.1\nG3 X40 Z-10 I20 K-10",
    "G0 X20 Z0\nG90.1\nG3 X40 Z-10 I10",
    "G17\nG0 X20 Z0\nG3 X40 Z-10 K-10",
    "G20 G21 G0 X1",
    "G90 G91 G0 X1",
    "o1 call\no1 sub\no1 endsub",
    "o1 sub\nG0 X1",
    "o1 sub\no2 sub\no2 endsub\no1 endsub\no1 call",
    "o1 endsub",
    "o1 if [1]\no1 endif\no1 if [1]\no1 endif",
    "#1=0\no1 while [#1 LT 1]\n#1=1\no1 endwhile\no1 repeat [2]\no1 endrepeat",
    "o1 endif",
    "o1 else\no1 endif",
    "o1 break",
    "o1 endrepeat",
    "o1 while [0]\nG0 X1",
    "o1 sub\no1 call\no1 endsub\no1 call",
    "G0 X#<unset>",
    "G0 X[1/0]",
    "G0 X[2",
    "G0 X[SQRT[-1]]",
    "#[1+1.9]=5",
    "G0 X[1 PLUS 2]",
    "G0 X1 X2",
];

// Reference: LinuxCNC's interpreter refuses them all, and so does the reader.
#[test]
fn what_linuxcnc_refuses_is_refused() {
    refusals(false);
}

// Reference: LinuxCNC's interpreter, which must refuse the same bodies.
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn linuxcnc_refuses_them_too() {
    refusals(true);
}

fn refusals(linuxcnc: bool) {
    let mut wrong = Vec::new();
    for body in REFUSED {
        if by_hand(body).is_ok() {
            wrong.push(format!("{body:?} is read"));
        }
        if linuxcnc && rs274(&format!("{HEAD}{body}\nM2\n")).is_ok() {
            wrong.push(format!("LinuxCNC runs {body:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let ends = [
        ("G0 X1 Z1\n", false),
        ("%\nG0 X1 Z1\n%\n[[\n", true),
        ("\n%\nG0 X1 Z1\n%\n", true),
        ("(a)\n%\nG0 X1 Z1\n%\n", false),
        ("G0 X1 Z1\n%\n", false),
    ];
    for (text, end) in ends {
        let text = text.replacen("G0", &format!("{}G0", HEAD.replace('\n', " ")), 1);
        assert_eq!(read_by_hand(&text, &start()).is_ok(), end, "{text:?}");
        if linuxcnc {
            assert_eq!(rs274(&text).is_ok(), end, "{text:?}");
        }
    }
}

/// The programs LinuxCNC ships and tests itself with.
fn theirs() -> Vec<std::path::PathBuf> {
    let dir = std::env::var_os("LINUXCNC_DIR").expect("set LINUXCNC_DIR");
    let mut open = ["nc_files", "tests/interp"]
        .map(|d| std::path::Path::new(&dir).join(d))
        .to_vec();
    let mut found = Vec::new();
    while let Some(d) = open.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                open.push(p);
            } else if p.extension().is_some_and(|e| e == "ngc") {
                found.push(p);
            }
        }
    }
    found.sort();
    found
}

// Reference: LinuxCNC's own example and test programs, read by LinuxCNC. Most are for mills
// and are refused; the others must be read alike. Read where they lie, never copied (GPL).
#[test]
#[ignore = "needs LINUXCNC_DIR and LINUXCNC_RS274"]
fn linuxcnc_s_own_programs_are_read_alike() {
    let all = theirs();
    let (mut alike, mut refused, mut wrong) = (0, 0, Vec::new());
    for path in &all {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        // on a lathe, in mm; a "%" stays the first line
        let text = match text.strip_prefix("%\n") {
            Some(rest) => format!("%\n{HEAD}{rest}"),
            None => format!("{HEAD}{text}"),
        };
        let read = read_by_hand(&text, &start());
        let read = read.map(|p| (p.program.selected_tools.iter().any(|(_, t)| *t > 3), p));
        let Ok((false, p)) = read else {
            refused += 1;
            continue;
        };
        match rs274(&text) {
            Ok(lc) => match same(&ours(&p), &lc) {
                Ok(()) => alike += 1,
                Err(e) => wrong.push(format!("{}: {e}", path.display())),
            },
            Err(_) => wrong.push(format!("{}: LinuxCNC refuses it", path.display())),
        }
    }
    eprintln!(
        "{} programs: {alike} read alike, {refused} refused by us",
        all.len()
    );
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

struct Lcg(u64);
impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

const WORDS: [&str; 62] = [
    "G0", "G1", "G2", "G3", "G7", "G8", "G17", "G18", "G20", "G21", "G28", "G28.1", "G30", "G33",
    "G33.1", "G43", "G49", "G53", "G54", "G55", "G59.3", "G61.1", "G80", "G90", "G90.1", "G91",
    "G91.1", "G92", "G92.1", "G92.2", "G92.3", "G94", "G95", "M3", "M5", "M6", "T2", "T3", "H1",
    "H2", "H3", "S100", "F50", "X3", "X-2", "Z4", "Z-7", "I2", "K1", "K-3", "R5", "R-9", "X#1",
    "X[#1+1]", "#1=4", "o1", "endif", "[1]", "/", "M2", "Y1", "%",
];

#[derive(Default)]
struct Mutants {
    alike: usize,
    refused: usize,
    stricter: usize,
    wrong: Vec<String>,
}

fn mutants(seed: u64, n: usize) -> Mutants {
    let mut rng = Lcg(seed);
    let mut m = Mutants::default();
    for _ in 0..n {
        let (_, body) = RUNS[rng.below(RUNS.len())];
        let mut lines: Vec<Vec<String>> = body
            .lines()
            .map(|l| l.split(' ').map(String::from).collect())
            .collect();
        let at = rng.below(lines.len());
        let line = &mut lines[at];
        let word = WORDS[rng.below(WORDS.len())].to_string();
        let k = rng.below(line.len());
        match rng.below(4) {
            0 => {
                line.remove(k);
            }
            1 => line[k] = word,
            2 => line.insert(k, word),
            _ => line.push(word),
        }
        let body: Vec<String> = lines.iter().map(|l| l.join(" ")).collect();
        let body = body.join("\n");
        let lc = rs274(&format!("{HEAD}{body}\nM2\n"));
        match (by_hand(&body), lc) {
            (_, Err(e)) if e == FOR_EVER => {}
            // what is only half known (after a tool change) is not compared
            (Ok(p), Ok(_)) if !p.loose.is_empty() || p.shifts.contains(&None) => {}
            (Err(_), Err(_)) => m.refused += 1,
            (Err(_), Ok(_)) => m.stricter += 1,
            (Ok(_), Err(_)) => m.wrong.push(format!("LinuxCNC refuses, we read: {body:?}")),
            (Ok(p), Ok(lc)) => match same(&ours(&p), &lc) {
                Ok(()) => m.alike += 1,
                Err(e) => m.wrong.push(format!("{e}: {body:?}")),
            },
        }
    }
    m
}

// Reference: LinuxCNC's interpreter (differential). The programs above with a word put in,
// taken out or changed: what LinuxCNC refuses, the reader must refuse; what both accept,
// they must read alike.
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn mutated_programs_are_read_alike_or_refused() {
    let n: usize = std::env::var("INTUICAM_MUTANTS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);
    let threads = 4;
    let parts: Vec<Mutants> = std::thread::scope(|s| {
        let run: Vec<_> = (0..threads)
            .map(|k| s.spawn(move || mutants(151 + k, n / threads as usize)))
            .collect();
        run.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let sum = |f: fn(&Mutants) -> usize| parts.iter().map(f).sum::<usize>();
    let (alike, refused) = (sum(|m| m.alike), sum(|m| m.refused));
    let stricter = sum(|m| m.stricter);
    let wrong: Vec<String> = parts.into_iter().flat_map(|m| m.wrong).collect();
    eprintln!("{n} mutants: {alike} read alike, {refused} refused by both, {stricter} only by us");
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
    assert!(alike > n / 5 && refused > n / 10);
}
