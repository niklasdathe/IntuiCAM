//! Reading posted programs back, and trying to slip broken programs past the check.
//!
//! References:
//! * LinuxCNC's own interpreter (`rs274`, see `docs/references.md`): set
//!   `LINUXCNC_RS274` to run the differential tests. Every motion the reader returns
//!   must equal LinuxCNC's canonical motion, and every mutated program LinuxCNC refuses
//!   must be refused by the reader too (it may refuse more, never less).
//! * Closed forms for the sabotage: a finishing move pushed 0.3 mm into the part cuts
//!   it; a feed move turned into a rapid runs through material; a spindle that never
//!   starts cannot cut (ISO 12100: hazards to part, tool and machine).
//! * Where no outside reference exists (the Fanuc dialect: no Fanuc control or
//!   certified simulator here), only round trips are tested; Fanuc readback is
//!   **unverified** against a real control.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::samples::{collar_shaft_mesh, threaded_sleeve_mesh};
use intuicam_cam::{plan, Plan, PlanRequest, Severity, ThreadRequest};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::TriMesh;
use intuicam_nc::{
    check, read, read_by_hand, Dialect, Modes, Motion, MotionKind, Start, StopKind, ToolTableEntry,
};
use intuicam_post::{post, PostOptions, Program, ProgrammedPoint};
use intuicam_tooling::{
    builtin_material, MachineProfile, MetricThread, Quality, StationAssignment, ToolLibrary,
};

fn plan_of(mesh: &TriMesh, thread: Option<&str>, machine: &MachineProfile) -> Plan {
    let a = analyze(mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let threads: Vec<ThreadRequest> = thread
        .map(|t| ThreadRequest {
            thread: MetricThread::parse(t, false).unwrap(),
            length: None,
        })
        .into_iter()
        .collect();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine,
        tools: &ToolLibrary::default_lathe(),
        quality: Quality::default(),
        fits: &[],
        threads: &threads,
    })
    .expect("plan")
}

fn shaft(machine: &MachineProfile) -> Plan {
    plan_of(&collar_shaft_mesh(), Some("M20x1.5"), machine)
}

fn sleeve(machine: &MachineProfile) -> Plan {
    plan_of(&threaded_sleeve_mesh(), Some("M24x1.5-6H"), machine)
}

fn table(p: &Program) -> Vec<ToolTableEntry> {
    p.tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect()
}

fn dialect(d: intuicam_post::Dialect) -> Dialect {
    match d {
        intuicam_post::Dialect::Fanuc => Dialect::Fanuc,
        intuicam_post::Dialect::LinuxCnc => Dialect::LinuxCnc,
    }
}

/// Every way a program is posted: dialect, programmed point, G76 or passes, arcs or
/// lines.
fn variants() -> Vec<(intuicam_post::Dialect, PostOptions)> {
    let mut out = Vec::new();
    for d in [
        intuicam_post::Dialect::LinuxCnc,
        intuicam_post::Dialect::Fanuc,
    ] {
        for point in [ProgrammedPoint::ImaginaryTip, ProgrammedPoint::NoseCentre] {
            for g76 in [false, true] {
                for arcs in [0.003, 0.0] {
                    if g76 && d == intuicam_post::Dialect::Fanuc {
                        continue;
                    }
                    out.push((
                        d,
                        PostOptions {
                            programmed_point: point,
                            linuxcnc_g76: g76,
                            arc_tolerance: arcs,
                            line_numbers: arcs == 0.0,
                            ..PostOptions::default()
                        },
                    ));
                }
            }
        }
    }
    out
}

// Reference: the plan's own simulation (independently checked against closed forms in
// intuicam-cam). A program posted from a clean plan must read back and simulate clean,
// in every dialect and option, with the same material left.
#[test]
fn clean_programs_read_back_clean() {
    // ModuLathe v2: a toolpost changed by hand, every tool change stops (M05, M00)
    let mut pairs = Vec::new();
    for machine in [
        MachineProfile::bench_linuxcnc(),
        MachineProfile::generic_fanuc(),
        MachineProfile::modulathe_v2(),
    ] {
        for p in [shaft(&machine), sleeve(&machine)] {
            assert!(
                p.warnings.iter().all(|f| !f.is_critical()),
                "{:?}",
                p.warnings
            );
            pairs.push((machine.clone(), p));
        }
    }
    let vars = variants();
    let mut tasks = Vec::with_capacity(pairs.len() * vars.len());
    for pair_idx in 0..pairs.len() {
        for (d, opts) in &vars {
            tasks.push((pair_idx, *d, opts.clone()));
        }
    }
    let workers = thread::available_parallelism()
        .map_or(2, usize::from)
        .min(tasks.len());
    let next = AtomicUsize::new(0);
    thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some((pair_idx, d, opts)) = tasks.get(idx) else {
                    break;
                };
                let (machine, p) = &pairs[*pair_idx];
                let prog = post(p, machine, *d, opts);
                let r = check(
                    p,
                    &prog.text,
                    dialect(*d),
                    machine,
                    &table(&prog),
                    opts.deviation(),
                );
                assert!(r.findings.is_empty(), "{d:?} {opts:?}: {:?}", r.findings);
                let v = r.verification.unwrap();
                // arcs stand within 3 µm of the planned points they replace
                assert!(
                    (v.leftover_area - p.verification.leftover_area).abs() < 1e-2,
                    "{d:?} {opts:?}: left {} vs {}",
                    v.leftover_area,
                    p.verification.leftover_area
                );
                assert!(r.motions > 50);
            });
        }
    });
}

/// The program with line `i` (0-based, of the whole text) replaced.
fn with_line(text: &str, i: usize, new: &str) -> String {
    text.lines()
        .enumerate()
        .map(|(k, l)| {
            if k == i {
                new.to_string()
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn critical(p: &Plan, text: &str, prog: &Program, machine: &MachineProfile) -> Vec<String> {
    check(
        p,
        text,
        Dialect::LinuxCnc,
        machine,
        &table(prog),
        PostOptions::default().deviation(),
    )
    .findings
    .into_iter()
    .filter(|f| f.severity == Severity::Critical)
    .map(|f| f.message)
    .collect()
}

// Reference: closed forms and ISO 12100 (see the module comment). Each sabotage of a
// clean program must be found and be critical.
#[test]
fn sabotage_is_caught() {
    let machine = MachineProfile::bench_linuxcnc();
    let p = shaft(&machine);
    let prog = post(
        &p,
        &machine,
        intuicam_post::Dialect::LinuxCnc,
        &PostOptions::default(),
    );
    let t = &prog.text;
    let lines: Vec<&str> = t.lines().collect();
    let find = |pred: &dyn Fn(&str) -> bool| lines.iter().position(|l| pred(l)).unwrap();
    let mut cases: Vec<(&str, String, &str)> = Vec::new();

    // no spindle start: every cut runs with the spindle stopped
    let s = find(&|l| l.ends_with("M03"));
    cases.push((
        "spindle never started",
        t.replace(" M03", ""),
        "spindle stopped",
    ));
    // a spindle limit above the machine's
    cases.push((
        "clamp above the machine",
        with_line(t, s, &lines[s].replace("D2500", "D9000")),
        "above the machine",
    ));
    // constant surface speed without a limit
    cases.push((
        "no clamp",
        with_line(t, s, &lines[s].replace("D2500 ", "")),
        "runs away",
    ));
    // counter-clockwise spindle
    cases.push(("M4", t.replace(" M03", " M04"), "counter-clockwise"));
    // a finishing move pushed 0.3 mm into the part (X is a diameter: 0.6)
    let fin = lines
        .iter()
        .position(|l| l.starts_with("(OP") && l.contains("Finish turning"))
        .unwrap();
    // a feed move whose next motion is a line, not an arc (an arc after it would no
    // longer start on its circle, and the program would not read back at all)
    let cut = (fin..lines.len())
        .find(|&i| {
            lines[i].starts_with("G01 X")
                && lines[i + 1..]
                    .iter()
                    .find(|l| !l.starts_with('('))
                    .is_some_and(|l| {
                        !l.starts_with("G02")
                            && !l.starts_with("G03")
                            && !l.starts_with('X')
                            && !l.starts_with('Z')
                    })
        })
        .unwrap();
    let x: f64 = lines[cut]
        .split_whitespace()
        .find_map(|w| w.strip_prefix('X'))
        .unwrap()
        .parse()
        .unwrap();
    let deeper = lines[cut].replacen(&format!("X{}", fmt(x)), &format!("X{}", fmt(x - 0.6)), 1);
    assert_ne!(deeper, lines[cut]);
    cases.push((
        "finish 0.3 mm deep",
        with_line(t, cut, &deeper),
        "cut from the part",
    ));
    // the same finishing move sent 20 mm past the spindle axis (X-40, a diameter): the
    // stray feed line of issue #190, here outside
    cases.push((
        "past the axis",
        with_line(
            t,
            cut,
            &lines[cut].replacen(&format!("X{}", fmt(x)), "X-40.", 1),
        ),
        "crosses the spindle axis",
    ));
    // a roughing feed turned into a rapid: it runs through the bar
    let rough = (find(&|l| l.contains("Rough turning"))..lines.len())
        .find(|&i| lines[i].starts_with("G01 Z"))
        .unwrap();
    cases.push((
        "feed as rapid",
        with_line(t, rough, &lines[rough].replacen("G01", "G00", 1)),
        "rapid move runs through",
    ));
    // a feed ten times the plan's
    let f = lines.iter().position(|l| l.contains(" F0.")).unwrap();
    let fval: f64 = lines[f]
        .split_whitespace()
        .find_map(|w| w.strip_prefix('F'))
        .unwrap()
        .parse()
        .unwrap();
    cases.push((
        "feed x10",
        with_line(
            t,
            f,
            &lines[f].replace(
                &format!("F{}", fmt(fval)),
                &format!("F{}", fmt(fval * 10.0)),
            ),
        ),
        "above the",
    ));
    // a thread lead of 1.25 instead of 1.5
    cases.push(("thread lead", t.replace("K1.5", "K1.25"), "lead"));
    // radius mode: every X read as a radius (twice the size)
    cases.push((
        "G8",
        t.replacen("G7 ", "G8 ", 1),
        "cut from the part|does not read back",
    ));
    // feed per minute
    cases.push(("G94", t.replacen("G95", "G94", 1), "per minute"));
    // a tool missing from the table
    let t2 = t.replacen("T2 M06", "T12 M06", 1);
    cases.push(("unknown tool", t2, "not in the tool table"));
    // a line the reader does not know
    cases.push((
        "unknown word",
        with_line(t, rough, "G0 X10. Y5. Z1."),
        "does not read back",
    ));
    // the end cut off
    let end = t.rfind("M02").unwrap();
    cases.push(("no end", t[..end].to_string(), "does not read back"));

    for (name, text, want) in &cases {
        assert_ne!(text, t, "{name}: the sabotage changed nothing");
        let c = critical(&p, text, &prog, &machine);
        assert!(
            c.iter().any(|m| want.split('|').any(|w| m.contains(w))),
            "{name}: expected '{want}', got {c:?}"
        );
    }
    assert!(critical(&p, t, &prog, &machine).is_empty());
}

fn fmt(v: f64) -> String {
    intuicam_post::format_number(v, 3)
}

// Reference: closed form. Removing a finishing pass leaves the finishing allowance on
// the part: the posted program then leaves material the plan removes (incomplete, not
// critical: nothing is damaged).
#[test]
fn a_missing_pass_is_incomplete() {
    let machine = MachineProfile::bench_linuxcnc();
    let p = shaft(&machine);
    let prog = post(
        &p,
        &machine,
        intuicam_post::Dialect::LinuxCnc,
        &PostOptions::default(),
    );
    let lines: Vec<&str> = prog.text.lines().collect();
    let fin = lines
        .iter()
        .position(|l| l.starts_with("(OP") && l.contains("Finish turning"))
        .unwrap();
    // drop the whole finishing operation, its tool change included
    let next = (fin + 1..lines.len())
        .find(|&i| lines[i].starts_with("(OP"))
        .unwrap();
    let text: String = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !(*i >= fin && *i < next))
        .map(|(_, l)| format!("{l}\n"))
        .collect();
    let r = check(
        &p,
        &text,
        Dialect::LinuxCnc,
        &machine,
        &table(&prog),
        PostOptions::default().deviation(),
    );
    assert!(
        r.findings
            .iter()
            .any(|f| f.severity == Severity::Incomplete && f.contains("leaves")),
        "{:?}",
        r.findings
    );
}

// Reference: none outside (robustness). Whatever bytes arrive, the reader answers with a
// program or an error, never a panic, and a program it accepts has finite numbers.
#[test]
fn the_reader_survives_garbage() {
    let machine = MachineProfile::bench_linuxcnc();
    let p = shaft(&machine);
    let prog = post(
        &p,
        &machine,
        intuicam_post::Dialect::LinuxCnc,
        &PostOptions::default(),
    );
    let base = prog.text.as_bytes().to_vec();
    let mut rng = Lcg(0x9e37_79b9_7f4a_7c15);
    let alphabet = b"GXZIKFSTMNDPQRJHEL0123456789.-+ ()%;\n\rY/";
    let mut samples = Vec::with_capacity(3000);
    for _ in 0..3000 {
        let mut bytes = base.clone();
        let edits = 1 + rng.below(4);
        for _ in 0..edits {
            let i = rng.below(bytes.len());
            match rng.below(4) {
                0 => bytes[i] = alphabet[rng.below(alphabet.len())],
                1 => {
                    bytes.remove(i);
                }
                2 => bytes.insert(i, alphabet[rng.below(alphabet.len())]),
                _ => bytes[i] = (rng.next() & 0xff) as u8,
            }
        }
        samples.push(bytes);
    }
    let tbl = table(&prog);
    let dev = PostOptions::default().deviation();
    let accepted = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    let workers = thread::available_parallelism()
        .map_or(2, usize::from)
        .min(samples.len());
    thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(bytes) = samples.get(k) else {
                    break;
                };
                let text = String::from_utf8_lossy(bytes);
                for d in [Dialect::LinuxCnc, Dialect::Fanuc] {
                    if let Ok(prog) = read(&text, d) {
                        accepted.fetch_add(1, Ordering::Relaxed);
                        for m in &prog.motions {
                            assert!(m.to.z.is_finite() && m.to.r.is_finite(), "{k}");
                        }
                    }
                }
                // the whole check must not panic either
                let _ = check(&p, &text, Dialect::LinuxCnc, &machine, &tbl, dev);
            });
        }
    });
    let accepted = accepted.load(Ordering::Relaxed);
    // most single edits land in comments or digits and leave a valid program
    assert!(accepted > 100, "{accepted}");
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// One canonical motion: kind, end `(z, r)`, arc centre.
type Canon = (u8, (f64, f64), Option<(f64, f64)>);

/// LinuxCNC's canonical motions: (kind 0 traverse, 1 feed, 2 cw arc, 3 ccw arc,
/// 4 synchronised), end (z, r), centre for arcs.
fn canon(out: &str) -> Vec<Canon> {
    let mut v = Vec::new();
    let mut synced = false;
    for line in out.lines() {
        if line.contains("START_SPEED_FEED_SYNC(") {
            synced = true;
        }
        if line.contains("STOP_SPEED_FEED_SYNCH(") {
            synced = false;
        }
        let (g, rest) = if let Some(r) = line.split("STRAIGHT_TRAVERSE(").nth(1) {
            (0u8, r)
        } else if let Some(r) = line.split("STRAIGHT_FEED(").nth(1) {
            (if synced { 4 } else { 1 }, r)
        } else if let Some(r) = line.split("ARC_FEED(").nth(1) {
            (2, r)
        } else {
            continue;
        };
        let n: Vec<f64> = rest
            .trim_end_matches(')')
            .split(',')
            .map(|s| s.trim().parse().unwrap())
            .collect();
        v.push(if g == 2 {
            (
                if n[4] > 0.0 { 3 } else { 2 },
                (n[0], n[1]),
                Some((n[2], n[3])),
            )
        } else {
            (g, (n[2], n[0]), None)
        });
    }
    v
}

/// The reader's motions in the same form, G76 expanded as the checker expands it.
fn ours(text: &str) -> Vec<Canon> {
    let p = read(text, Dialect::LinuxCnc).expect("read");
    let mut v = Vec::new();
    for m in &p.motions {
        match m.kind {
            MotionKind::Rapid => v.push((0, (m.to.z, m.to.r), None)),
            MotionKind::Linear { .. } => v.push((1, (m.to.z, m.to.r), None)),
            MotionKind::Thread { .. } => v.push((4, (m.to.z, m.to.r), None)),
            MotionKind::Arc {
                clockwise, centre, ..
            } => v.push((
                if clockwise { 2 } else { 3 },
                (m.to.z, m.to.r),
                Some((centre.z, centre.r)),
            )),
            MotionKind::ThreadCycle(c) => {
                let cycle = intuicam_cam::ThreadCycle {
                    pitch: c.pitch,
                    z_start: m.from.z,
                    z_end: c.z_end,
                    drive_r: m.from.r,
                    crest_r: m.from.r + c.crest_offset,
                    depth: c.depth,
                    first_depth: c.first_depth,
                    degression: c.degression,
                    compound_deg: c.compound_deg,
                    spring_passes: c.spring_passes,
                };
                for mv in &cycle.path().moves {
                    let k = if matches!(mv.kind, intuicam_cam::MoveKind::Thread { .. }) {
                        4
                    } else {
                        0
                    };
                    v.push((k, (mv.to.z, mv.to.r), None));
                }
            }
        }
    }
    v
}

fn rs274(text: &str, tools: &str) -> Result<String, String> {
    let exe = std::env::var("LINUXCNC_RS274").expect("set LINUXCNC_RS274");
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("intuicam-nc-{}-{k}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (ngc, tbl) = (dir.join("p.ngc"), dir.join("t.tbl"));
    std::fs::write(&ngc, text).unwrap();
    std::fs::write(&tbl, tools).unwrap();
    let out = std::process::Command::new(exe)
        .arg("-t")
        .arg(&tbl)
        .arg("-g")
        .arg(&ngc)
        .output()
        .unwrap();
    let all =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let failed = !out.status.success()
        || all.to_lowercase().contains("error")
        || !all.contains("PROGRAM_END()");
    let _ = std::fs::remove_dir_all(&dir);
    if failed {
        Err(all)
    } else {
        Ok(all)
    }
}

/// Same motions within the 4 decimals LinuxCNC prints (G76 passes: 1e-3, the cycle is
/// rounded in its words).
fn same(a: &[Canon], b: &[Canon]) -> Result<(), String> {
    // LinuxCNC drops nothing; it may emit a zero-length traverse at G76's end
    let b: Vec<_> = b
        .iter()
        .enumerate()
        .filter(|(i, m)| {
            *i == 0 || m.0 != 0 || {
                let p = b[i - 1].1;
                (p.0 - m.1 .0).abs() > 1e-9 || (p.1 - m.1 .1).abs() > 1e-9
            }
        })
        .map(|(_, m)| *m)
        .collect();
    let a: Vec<_> = a
        .iter()
        .enumerate()
        .filter(|(i, m)| {
            *i == 0 || m.0 != 0 || {
                let p = a[i - 1].1;
                (p.0 - m.1 .0).abs() > 1e-9 || (p.1 - m.1 .1).abs() > 1e-9
            }
        })
        .map(|(_, m)| *m)
        .collect();
    if a.len() != b.len() {
        return Err(format!(
            "{} motions against LinuxCNC's {}",
            a.len(),
            b.len()
        ));
    }
    for (i, (x, y)) in a.iter().zip(&b).enumerate() {
        let near =
            |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3;
        let ok = x.0 == y.0
            && near(x.1, y.1)
            && match (x.2, y.2) {
                (Some(c), Some(d)) => near(c, d),
                (None, None) => true,
                _ => false,
            };
        if !ok {
            return Err(format!("motion {i}: ours {x:?}, LinuxCNC {y:?}"));
        }
    }
    Ok(())
}

// Reference: LinuxCNC's interpreter on the same programs (differential).
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn linuxcnc_reads_what_we_read() {
    let machine = MachineProfile::bench_linuxcnc();
    for p in [shaft(&machine), sleeve(&machine)] {
        for (d, opts) in variants() {
            if d != intuicam_post::Dialect::LinuxCnc {
                continue;
            }
            let prog = post(&p, &machine, d, &opts);
            let lc = rs274(&prog.text, &prog.linuxcnc_tool_table());
            let lc = lc.expect("LinuxCNC reads the clean program");
            same(&ours(&prog.text), &canon(&lc)).unwrap_or_else(|e| panic!("{opts:?}: {e}"));
        }
    }
}

// The Intui lathe moves X clear in machine coordinates before each tool change (#501).
// Reference: LinuxCNC's interpreter on the same program (differential), and its G-code
// reference, "G53 Move in Machine Coordinates". The interpreter starts at machine X0 Z0,
// where the reader knows no position, so its first move is LinuxCNC's alone.
#[test]
fn tool_changes_are_made_clear_of_the_work() {
    tool_change_moves(false);
}

// Reference: LinuxCNC's interpreter on the same program (differential).
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn tool_change_moves_read_like_linuxcnc() {
    tool_change_moves(true);
}

fn tool_change_moves(linuxcnc: bool) {
    let machine = MachineProfile::intui_lathe();
    let x = machine.tool_change_position.unwrap().r;
    for p in [shaft(&machine), sleeve(&machine)] {
        let prog = post(
            &p,
            &machine,
            intuicam_post::Dialect::LinuxCnc,
            &PostOptions::default(),
        );
        let lines: Vec<&str> = prog.text.lines().collect();
        let changes: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].contains("M06"))
            .collect();
        assert!(changes.len() > 2);
        for &i in &changes {
            assert_eq!(lines[i - 1], "G00 G53 X120.", "before line {}", i + 1);
        }
        let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
        let clear: Vec<_> = nc.motions.iter().filter(|m| m.machine_x).collect();
        assert_eq!(clear.len(), changes.len() - 1);
        for m in clear {
            // X alone, outwards
            assert!((m.to.r - x).abs() < 1e-9 && m.from.r < x);
            assert!((m.to.z - m.from.z).abs() < 1e-12);
        }
        let r = check(
            &p,
            &prog.text,
            Dialect::LinuxCnc,
            &machine,
            &table(&prog),
            PostOptions::default().deviation(),
        );
        assert!(
            r.findings.iter().all(|f| f.severity != Severity::Critical),
            "{:?}",
            r.findings
        );
        if !linuxcnc {
            continue;
        }
        let lc = rs274(&prog.text, &prog.linuxcnc_tool_table());
        let lc = canon(&lc.expect("LinuxCNC reads the program"));
        assert_eq!(lc[0], (0, (0.0, x), None));
        same(&ours(&prog.text), &lc[1..]).unwrap();
    }
}

// The program is started again where the lid was open: for the bar stop (#704) and for tools of
// one station (#722).
// Reference: LinuxCNC's interpreter on the same program (differential). `rs274` starts without
// a tool at machine zero, so blocks in front bring it to where the run before ended.
#[test]
fn a_program_started_again_goes_on_where_it_stopped() {
    started_again(false);
}

// Reference: LinuxCNC's interpreter on the same program (differential).
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn a_program_started_again_reads_like_linuxcnc() {
    started_again(true);
}

fn started_again(linuxcnc: bool) {
    let machine = MachineProfile::intui_lathe();
    // the ends for the bar stop, whether two tools share a station, N words
    let cases = [
        (1, false, false),
        (2, false, false),
        (2, true, true),
        (0, true, false),
    ];
    for (for_the_bar, shared, line_numbers) in cases {
        let mut p = shaft(&machine);
        if for_the_bar > 0 {
            p.pull_bar_to_stop(&machine, &ToolLibrary::intui_standard());
            p.bar_stop.as_mut().expect("a stop").take_out = for_the_bar == 2;
        }
        if shared {
            let first = p.operations[0].tool_number;
            let last = p.operations.last().unwrap().tool_number;
            assert_ne!(first, last);
            p.shared_stations = [first, last]
                .map(|tool| StationAssignment { tool, pocket: 3 })
                .to_vec();
        }
        let opts = PostOptions {
            line_numbers,
            ..PostOptions::default()
        };
        let prog = post(&p, &machine, intuicam_post::Dialect::LinuxCnc, &opts);
        let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
        let ends: Vec<usize> = (nc.stops.iter())
            .filter(|s| s.kind == StopKind::StartAgain)
            .map(|s| s.after_motions)
            .collect();
        assert_eq!(ends.len(), for_the_bar + usize::from(shared));
        // what the start before leaves, as the program itself writes it down (its own number
        // is no outside value)
        let number = (prog.text.split("#<_intuicam_program> = ").nth(1))
            .and_then(|t| t.lines().next())
            .unwrap();
        let left = |step: usize, tool: u32, at: Zr| {
            format!(
                "#<_intuicam_step> = {step}\n#<_intuicam_program> = {number}\n\
                 #<_intuicam_tool> = {tool}\n#<_intuicam_x> = {}\n#<_intuicam_z> = {}\n",
                at.r, at.z
            )
        };
        let mut begins = vec![0];
        begins.extend(&ends);
        let all = ours(&prog.text);
        assert_eq!(all.len(), nc.motions.len());
        for (k, &from) in begins.iter().enumerate().filter(|_| linuxcnc) {
            let to = ends.get(k).copied().unwrap_or(all.len());
            let (before, moves) = match from.checked_sub(1).map(|i| nc.motions[i]) {
                Some(Motion {
                    to: at,
                    tool: Some(tool),
                    ..
                }) => (
                    format!(
                        "G7 G18 G21 G90\nT{tool} M06 G43\nG00 X{} Z{}\n{}",
                        2.0 * at.r,
                        at.z,
                        left(k, tool, at)
                    ),
                    1,
                ),
                // the reader knows no place before the first tool: X clear is LinuxCNC's alone
                _ => (String::new(), 1),
            };
            let text = before + prog.text.trim_start_matches("%\n");
            let lc = rs274(&text, &prog.linuxcnc_tool_table());
            let lc = canon(&lc.expect("LinuxCNC reads the program"));
            same(&all[from..to], &lc[moves..])
                .unwrap_or_else(|e| panic!("start {}, {for_the_bar}, {shared}: {e}", k + 1));
        }
        let Some(front) = p.bar_stop.as_ref().map(|b| b.at.z) else {
            continue;
        };
        // by hand, it goes on from where the machine stands
        let zero = Zr::new(0.0, 0.0);
        let mut names = Vec::new();
        let start = |z: f64, names: &[(String, f64)]| Start {
            names: names.to_vec(),
            modes: Modes::from_codes(["G18", "G21", "G90", "G7", "G94", "G54"]),
            position: Some(Zr::new(z, 0.0)),
            work_offset: Some(1),
            work_offsets: vec![(1, zero)],
            tool: Some(9),
            tool_offset: Some(zero),
            tools: Some(prog.tools.iter().map(|t| (t.number, zero)).collect()),
            ..Start::default()
        };
        let whole = read_by_hand(&prog.text, &start(front, &names)).unwrap();
        assert_eq!(whole.names.len(), ends.len());
        names.clone_from(&whole.names[0]);
        let start = |z: f64| start(z, &names);
        let on = read_by_hand(&prog.text, &start(front)).unwrap();
        let (first, last) = (nc.motions[begins[1]], nc.motions.last().unwrap());
        let place = |m: &intuicam_nc::Motion| (m.from, m.to);
        assert_eq!(on.program.motions.first().map(place), Some(place(&first)));
        assert_eq!(on.program.motions.last().map(place), Some(place(last)));
        // pushed: 0.05 mm is the post's own choice
        assert!(read_by_hand(&prog.text, &start(front - 0.04)).is_ok());
        let e = read_by_hand(&prog.text, &start(front - 0.06)).unwrap_err();
        assert!(e.message.contains("ABORT"), "{e}");
        // moved on, with another tool or after another program it begins anew
        let begins_anew = |s: &Start| {
            let p = read_by_hand(&prog.text, s).unwrap().program;
            p.stops
                .iter()
                .filter(|s| s.kind == StopKind::StartAgain)
                .count()
                == ends.len()
        };
        let moved = start(front + 10.0);
        let other_tool = Start {
            tool: Some(2),
            ..start(front)
        };
        let mut other_program = start(front);
        for (name, v) in &mut other_program.names {
            *v += f64::from(u8::from(name == "_intuicam_program"));
        }
        assert!(!begins_anew(&start(front)));
        for s in [&moved, &other_tool, &other_program] {
            assert!(begins_anew(s), "{s:?}");
        }
    }
}

// Reference: LinuxCNC's interpreter (differential). Programs mutated word by word: what
// LinuxCNC refuses, the reader must refuse; what both accept, they must read alike.
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn what_linuxcnc_refuses_we_refuse() {
    let machine = MachineProfile::bench_linuxcnc();
    let n: usize = std::env::var("INTUICAM_MUTANTS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(300);
    // the shaft as posted by default; with G76 and the nose centre programmed; the
    // internal thread of the sleeve with G76
    let g76 = PostOptions {
        linuxcnc_g76: true,
        programmed_point: ProgrammedPoint::NoseCentre,
        ..PostOptions::default()
    };
    let cases = [
        (shaft(&machine), PostOptions::default(), 1u64),
        (shaft(&machine), g76.clone(), 2),
        (
            sleeve(&machine),
            PostOptions {
                linuxcnc_g76: true,
                ..PostOptions::default()
            },
            3,
        ),
    ];
    for (p, opts, seed) in &cases {
        mutate_against_linuxcnc(p, &machine, opts, *seed, n / cases.len());
    }
}

fn mutate_against_linuxcnc(
    p: &Plan,
    machine: &MachineProfile,
    opts: &PostOptions,
    seed: u64,
    n: usize,
) {
    let prog = post(p, machine, intuicam_post::Dialect::LinuxCnc, opts);
    let tools = prog.linuxcnc_tool_table();
    let lines: Vec<&str> = prog.text.lines().collect();
    let code: Vec<usize> = (0..lines.len())
        .filter(|&i| !lines[i].starts_with('(') && lines[i] != "%")
        .collect();
    let words = [
        "G0", "G1", "G2", "G3", "G7", "G8", "G17", "G20", "G33", "G40", "G41", "G80", "G90", "G91",
        "G94", "G95", "G96", "G97", "M3", "M4", "M5", "M6", "M2", "X", "Z", "I", "K", "F", "S",
        "T", "D", "Y1", "R1", "X-", "Z9999", "F0", "S0", "K0", "I0", "X1e3", "X.", "Q1", "P1",
        "H1", "(c", "G33.1", "N5", "G76", "J0.1", "Q30", "R2", "E1", "L1", "M0",
    ];
    let mut rng = Lcg(seed);
    let (mut both_refused, mut both_read, mut stricter) = (0, 0, 0);
    for k in 0..n {
        let i = code[rng.below(code.len())];
        let mut toks: Vec<String> = lines[i].split_whitespace().map(str::to_string).collect();
        match rng.below(4) {
            0 if toks.len() > 1 => {
                toks.remove(rng.below(toks.len()));
            }
            1 => toks.insert(
                rng.below(toks.len() + 1),
                words[rng.below(words.len())].to_string(),
            ),
            2 => {
                let j = rng.below(toks.len());
                let w = words[rng.below(words.len())];
                toks[j] = if w.len() == 1 {
                    format!("{w}{}", &toks[j][1..])
                } else {
                    w.to_string()
                };
            }
            _ => {
                let j = rng.below(toks.len());
                let digits: String = format!("{:.3}", (rng.below(40000) as f64 - 20000.0) / 100.0);
                toks[j] = format!("{}{}", &toks[j][..1], digits);
            }
        }
        let text = with_line(&prog.text, i, &toks.join(" "));
        let lc = rs274(&text, &tools);
        // refused: not read, or a tool selected that the table lacks
        let table: Vec<u32> = prog.tools.iter().map(|t| t.number).collect();
        let us = read(&text, Dialect::LinuxCnc).and_then(|p| {
            match p.selected_tools.iter().find(|(_, n)| !table.contains(n)) {
                Some(&(line, n)) => Err(intuicam_nc::ReadError {
                    line,
                    message: format!("tool {n} not in the table"),
                }),
                None => Ok(p),
            }
        });
        match (lc, us) {
            (Err(_), Err(_)) => both_refused += 1,
            (Err(e), Ok(_)) => panic!(
                "mutant {k}: LinuxCNC refuses line {} '{}', the reader reads it:\n{}",
                i + 1,
                toks.join(" "),
                e.lines().rev().take(3).collect::<Vec<_>>().join("\n")
            ),
            (Ok(_), Err(_)) => stricter += 1,
            (Ok(out), Ok(_)) => {
                both_read += 1;
                same(&ours(&text), &canon(&out)).unwrap_or_else(|e| {
                    panic!("mutant {k}, line {} '{}': {e}", i + 1, toks.join(" "))
                });
            }
        }
    }
    eprintln!("{n} mutants: {both_read} read alike, {both_refused} refused by both, {stricter} refused only by us");
    assert!(both_read > n / 10 && both_refused > n / 20);
}

/// Sample 2 (threaded sleeve) planned with the Paulimot library with drills: the stepped
/// drill sequence (Ø18 to the shoulder, then Ø16 through) posted for LinuxCNC.
fn sleeve_drilled(machine: &MachineProfile) -> Plan {
    let a = analyze(
        &threaded_sleeve_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let threads = [ThreadRequest {
        thread: MetricThread::parse("M24x1.5-6H", false).unwrap(),
        length: None,
    }];
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine,
        tools: &ToolLibrary::paulimot_12mm_with_drills(),
        quality: Quality::default(),
        fits: &[],
        threads: &threads,
    })
    .expect("plan")
}

/// Drilling plunges of a posted program: `(tool number, Z)` for every `G01 Z..` feed
/// without an X word made by a tool numbered 10 or above (the drills).
fn drill_depths(text: &str) -> Vec<(u32, f64)> {
    let mut out = Vec::new();
    let mut tool = 0;
    for l in text.lines() {
        if l.starts_with('T') && l.contains("M06") {
            tool = l[1..].split_whitespace().next().unwrap().parse().unwrap();
        }
        if l.starts_with("G01 Z") && !l.contains('X') && tool >= 10 {
            let z: f64 = l[5..].split_whitespace().next().unwrap().parse().unwrap();
            out.push((tool, z));
        }
    }
    out
}

// Reference: closed form for the 118 deg drill point (DIN 1897 point angle sigma): cone
// height h = (D/2)/tan(sigma/2), the tip lies h below the last point at full diameter.
// D18: full diameter down to z = -18.399 (the Ø16 shoulder is at z = -19 in
// `threaded_sleeve_section`; the cylinder must stop above it), tip
// -18.399 - 9/tan 59 deg = -23.807. D16 goes through the 30 mm part with 1 mm
// breakthrough: tip -31 - 8/tan 59 deg = -35.807. X is a diameter (G7, ISO 6983 /
// DIN 66217): the reader's radius is half the posted X. LinuxCNC part: the interpreter
// (`rs274`) must accept the program and command the same depths.
#[test]
fn stepped_drilling_reads_back() {
    stepped_drilling(false);
}

// Reference: LinuxCNC's interpreter commands the same depths (differential).
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn stepped_drilling_reads_back_in_linuxcnc() {
    stepped_drilling(true);
}

fn stepped_drilling(linuxcnc: bool) {
    let machine = MachineProfile::bench_linuxcnc();
    let p = sleeve_drilled(&machine);
    assert!(
        p.warnings.iter().all(|f| !f.is_critical()),
        "{:?}",
        p.warnings
    );
    let prog = post(
        &p,
        &machine,
        intuicam_post::Dialect::LinuxCnc,
        &PostOptions::default(),
    );
    let h = |d: f64| d / 2.0 / 59f64.to_radians().tan();
    let drills = drill_depths(&prog.text);
    assert_eq!(drills.len(), 2, "{drills:?}");
    let (t18, z18) = drills[0];
    let (t16, z16) = drills[1];
    assert!((z18 - (-18.399 - h(18.0))).abs() < 2e-3, "{z18}");
    assert!((z18 - -23.807).abs() < 1e-3, "{z18}");
    assert!(
        z18 + h(18.0) > -19.0,
        "the Ø18 cylinder reaches the shoulder"
    );
    assert!((z16 - (-31.0 - h(16.0))).abs() < 2e-3, "{z16}");
    // larger drill first (the Sandvik Coromant advice cited in the program)
    let line = |t: u32| {
        prog.text
            .lines()
            .position(|l| l.starts_with(&format!("T{t} M06")))
            .unwrap()
    };
    assert!(line(t18) < line(t16));

    // the reader: the same depths on the axis, and a posted X read as half (diameter)
    let m = ours(&prog.text);
    for z in [z18, z16] {
        assert!(
            m.iter()
                .any(|(k, (mz, r), _)| *k == 1 && (mz - z).abs() < 1e-9 && r.abs() < 1e-9),
            "no feed to z {z} on the axis"
        );
    }
    let bore_x: f64 = prog
        .text
        .lines()
        .skip_while(|l| !l.contains("Rough boring"))
        .find_map(|l| l.strip_prefix('X').and_then(|w| w.parse().ok()))
        .unwrap();
    assert!(m
        .iter()
        .any(|(_, (_, r), _)| (r - bore_x / 2.0).abs() < 1e-9));
    let r = check(
        &p,
        &prog.text,
        Dialect::LinuxCnc,
        &machine,
        &table(&prog),
        PostOptions::default().deviation(),
    );
    assert!(
        r.findings.iter().all(|f| f.severity != Severity::Critical),
        "{:?}",
        r.findings
    );

    if !linuxcnc {
        return;
    }
    let lc = rs274(&prog.text, &prog.linuxcnc_tool_table());
    let lc = canon(&lc.expect("LinuxCNC reads the stepped drilling program"));
    same(&m, &lc).unwrap();
    for z in [z18, z16] {
        assert!(
            lc.iter()
                .any(|(k, (mz, r), _)| *k == 1 && (mz - z).abs() < 1e-3 && r.abs() < 1e-3),
            "LinuxCNC: no feed to z {z} on the axis"
        );
    }
}

// Reference: closed form, `t = 60·revs/n` seconds for whole turns at `n` rpm. LinuxCNC's
// G-code reference, "G4 Dwell": `P` is in seconds. Fanuc's `P` is in whole milliseconds
// (**unverified**: no control here).
#[test]
fn a_dwell_lasts_the_turns_it_was_planned_for() {
    for machine in [
        MachineProfile::generic_fanuc(),
        MachineProfile::modulathe_v2(),
    ] {
        let p = plan_of(&collar_shaft_mesh(), None, &machine);
        for (dialect, posted) in [
            (Dialect::Fanuc, intuicam_post::Dialect::Fanuc),
            (Dialect::LinuxCnc, intuicam_post::Dialect::LinuxCnc),
        ] {
            let prog = post(&p, &machine, posted, &PostOptions::default());
            let lines: Vec<&str> = prog.text.lines().collect();
            // the drill turns at a fixed speed (G97 S…), so its dwell is known exactly
            let (at, rpm) = lines
                .iter()
                .enumerate()
                .find_map(|(i, l)| {
                    let s = l
                        .strip_prefix("G97 ")?
                        .split_whitespace()
                        .find(|w| w.starts_with('S'))?;
                    Some((i, s[1..].parse::<f64>().unwrap()))
                })
                .expect("G97");
            let word = lines[at..]
                .iter()
                .find_map(|l| l.strip_prefix("G04 P"))
                .expect("dwell");
            let mut seconds: f64 = word.parse().unwrap();
            if dialect == Dialect::Fanuc {
                assert!(!word.contains('.'), "{word}");
                seconds /= 1000.0;
            }
            let revs = seconds * rpm / 60.0;
            // rounded up to a whole millisecond
            assert!(
                (2.0..=2.0 + rpm / 60.0 * 1e-3 + 1e-3).contains(&revs),
                "{revs}"
            );
            let back = read(&prog.text, dialect).unwrap();
            let planned = p
                .operations
                .iter()
                .flat_map(|o| &o.path.moves)
                .filter(|m| matches!(m.kind, intuicam_cam::MoveKind::Dwell { .. }))
                .count();
            assert_eq!(back.dwells.len(), planned);
            assert!(back
                .dwells
                .iter()
                .any(|d| (d.seconds - seconds).abs() < 1e-9));
        }
    }
}

// Reference: LinuxCNC's interpreter (differential) and the LinuxCNC documentation, G-code
// overview, "Comments" (issue #348). The posted program with `;` comments on their own
// lines, after the words, and inside a parenthesis comment must read as LinuxCNC reads it.
#[test]
fn semicolon_comments_change_nothing() {
    semicolon_comments(false);
}

// Reference: LinuxCNC's interpreter on the same program (differential).
#[test]
#[ignore = "needs LINUXCNC_RS274"]
fn semicolon_comments_read_as_linuxcnc_reads_them() {
    semicolon_comments(true);
}

fn semicolon_comments(linuxcnc: bool) {
    let machine = MachineProfile::bench_linuxcnc();
    let p = shaft(&machine);
    let prog = post(
        &p,
        &machine,
        intuicam_post::Dialect::LinuxCnc,
        &PostOptions::default(),
    );
    let mut text = String::new();
    for (i, line) in prog.text.lines().enumerate() {
        if line.trim() == "%" {
            text.push_str("%\n");
            continue;
        }
        match i % 3 {
            0 => text.push_str(&format!("; note {i}\n{line}\n")),
            1 if !line.trim().is_empty() && !line.contains('(') => {
                text.push_str(&format!("{line} ; X99 after the words\n"))
            }
            _ => text.push_str(&format!("{line} (a ; inside)\n")),
        }
    }
    let ours_plain = ours(&prog.text);
    assert_eq!(ours(&text), ours_plain, "comments change nothing");
    if !linuxcnc {
        return;
    }
    let lc = rs274(&text, &prog.linuxcnc_tool_table());
    let lc = lc.expect("LinuxCNC reads the commented program");
    same(&ours(&text), &canon(&lc)).unwrap();
}
