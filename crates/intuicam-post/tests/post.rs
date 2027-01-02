//! Posting the collar shaft's plan.
//!
//! References:
//! * LinuxCNC's own G-code interpreter (`rs274`, built from the LinuxCNC sources, see
//!   `docs/references.md`): the program is run through it and the positions it
//!   commands are compared with the plan. Set `LINUXCNC_RS274` to the interpreter
//!   (a script that runs `bin/rs274` with `LD_LIBRARY_PATH` set) to run that test;
//!   without it the test reports that it was skipped.
//! * ISO 6983-1 modal word semantics, for the replay of both dialects.
//! * The part carries an M20×1.5 thread, so the programs include thread cutting
//!   (Fanuc G32, LinuxCNC G33), which LinuxCNC must run synchronised to the spindle.
//! * LinuxCNC's lathe tool orientations (`latheorigin_x`/`latheorigin_z` in
//!   `src/emc/rs274ngc/interp_queue.cc`) for the imaginary tip.
//! * Arcs: an arc may stand for a run of planned feed moves if it ends on a planned
//!   point, every planned point it replaces lies within the arc tolerance of the circle
//!   (as LinuxCNC computes it from the words: its `ARC_FEED` centre), and it turns the
//!   way they turn (LinuxCNC's rotation sign; ISO 6983 G02 clockwise, G03 counter-
//!   clockwise, seen with Z to the right and X up).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, ThreadRequest};
use intuicam_geom::lathe::Zr;
use intuicam_post::{control_point, post, Dialect, PostOptions, ProgrammedPoint};
use intuicam_tooling::{builtin_material, MachineProfile, MetricThread, Quality, ToolLibrary};

fn sample(machine: &MachineProfile) -> Plan {
    plan_of(&collar_shaft_mesh(), "M20x1.5", machine)
}

/// A sample planned with one thread, which the plan must cut.
fn plan_of(mesh: &intuicam_geom::mesh::TriMesh, thread: &str, machine: &MachineProfile) -> Plan {
    let a = analyze(mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine,
        tools: &ToolLibrary::default_lathe(),
        quality: Quality::default(),
        fits: &[],
        threads: &[ThreadRequest {
            thread: MetricThread::parse(thread, false).unwrap(),
            length: None,
        }],
    })
    .expect("plan");
    assert!(p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::Threading));
    p
}

/// The positions (r, z) and kinds (0 rapid, 1 feed) the plan asks for, as programmed
/// points, without moves that do not move after rounding; after a tool change the
/// first position is always written.
fn expected(plan: &Plan, point: ProgrammedPoint) -> Vec<(u8, Zr)> {
    let mut out: Vec<(u8, Zr)> = Vec::new();
    let mut tool = None;
    for op in &plan.operations {
        let new_tool = tool != Some(op.tool_number);
        tool = Some(op.tool_number);
        let mut force = new_tool;
        let mut push = |g: u8, c: Zr| {
            let p = control_point(op, c, point);
            let same = out
                .last()
                .is_some_and(|(_, q)| (q.r - p.r).abs() < 5e-4 && (q.z - p.z).abs() < 5e-4);
            if force || !same {
                out.push((g, p));
            }
            force = false;
        };
        push(0, op.path.start);
        for m in &op.path.moves {
            push(if m.kind.cuts() { 1 } else { 0 }, m.to);
        }
    }
    out
}

/// A commanded motion: 0 traverse, 1 feed, 2/3 arc clockwise/counter-clockwise, its
/// end point and, for arcs, the centre.
type Step = (u8, Zr, Option<Zr>);

/// Replays a program with ISO 6983 modal semantics: G00/G01/G02/G03 and X/Z stay in
/// force until changed; I and K are the centre's radius-valued offsets from the start.
/// Returns the motion of every line that moves.
fn replay(text: &str) -> Vec<Step> {
    let (mut g, mut x, mut z) = (0u8, f64::NAN, f64::NAN);
    let mut out = Vec::new();
    for line in text.lines() {
        let code = line.split('(').next().unwrap_or("");
        let mut moved = false;
        let start = Zr::new(z, x / 2.0);
        let (mut i, mut k) = (0.0, 0.0);
        for word in code.split_whitespace() {
            let (letter, value) = word.split_at(1);
            let v: f64 = value.parse().unwrap_or(f64::NAN);
            match letter {
                "G" if [0.0, 1.0, 2.0, 3.0].contains(&v) => g = v as u8,
                "I" => i = v,
                "K" => k = v,
                // thread cutting (Fanuc G32, ISO 6983 / LinuxCNC G33) is a cutting move
                "G" if v == 32.0 || v == 33.0 => g = 1,
                "X" => {
                    x = v;
                    moved = true;
                }
                "Z" => {
                    z = v;
                    moved = true;
                }
                _ => {}
            }
        }
        if moved {
            let centre = (g >= 2).then(|| start + Zr::new(k, i));
            out.push((g, Zr::new(z, x / 2.0), centre));
        }
    }
    out
}

/// X is written to 1 µm on the diameter: 0.5 µm on the radius.
fn near(a: Zr, b: Zr) -> bool {
    (a.r - b.r).abs() <= 5e-4 + 1e-9 && (a.z - b.z).abs() <= 5e-4 + 1e-9
}

/// Checks that the commanded motion follows the plan: lines move to the planned points
/// one by one; an arc replaces planned feed moves as the module comment says, within
/// `tol` plus the rounding of its words. Returns the number of arcs.
fn assert_follows(got: &[Step], want: &[(u8, Zr)], tol: f64) -> usize {
    let ctx = |i: usize, j: usize| {
        format!(
            "\n got  {:?}\n want {:?}",
            &got[i.saturating_sub(3)..(i + 3).min(got.len())],
            &want[j.saturating_sub(3)..(j + 3).min(want.len())]
        )
    };
    let (mut j, mut arcs) = (0, 0);
    for (i, &(g, p, centre)) in got.iter().enumerate() {
        assert!(j < want.len(), "move {i} beyond the plan{}", ctx(i, j));
        if let Some(c) = centre {
            let start = want[j - 1].1;
            let end = j + want[j..]
                .iter()
                .position(|w| near(w.1, p))
                .unwrap_or_else(|| panic!("arc {i} ends off the plan{}", ctx(i, j)));
            let radius = c.distance(p);
            // the control's start and end radii agree to the rounding of the words
            assert!(
                (c.distance(start) - radius).abs() <= 2e-3,
                "move {i}{}",
                ctx(i, j)
            );
            let mut turned = 0.0;
            let mut prev = start;
            for &(wg, q) in &want[j..=end] {
                assert_eq!(wg, 1, "an arc replaced a rapid at move {i}{}", ctx(i, j));
                let dev = (c.distance(q) - radius).abs();
                assert!(dev <= tol + 2e-3, "move {i}: {dev}{}", ctx(i, j));
                turned += (prev - c).cross(q - c);
                prev = q;
            }
            assert_eq!(
                turned > 0.0,
                g == 3,
                "arc {i} turns the wrong way{}",
                ctx(i, j)
            );
            arcs += 1;
            j = end + 1;
        } else {
            let (wg, q) = want[j];
            assert_eq!(g, wg, "move {i}{}", ctx(i, j));
            assert!(near(p, q), "move {i}: {p:?} vs {q:?}{}", ctx(i, j));
            j += 1;
        }
    }
    assert_eq!(j, want.len(), "number of moves");
    arcs
}

#[test]
fn programs_replay_to_the_plan() {
    let machine = MachineProfile::generic_fanuc();
    let p = sample(&machine);
    for dialect in [Dialect::Fanuc, Dialect::LinuxCnc] {
        for point in [ProgrammedPoint::ImaginaryTip, ProgrammedPoint::NoseCentre] {
            let opts = PostOptions {
                programmed_point: point,
                ..PostOptions::default()
            };
            let prog = post(&p, &machine, dialect, &opts);
            let arcs = assert_follows(
                &replay(&prog.text),
                &expected(&p, point),
                opts.arc_tolerance,
            );
            assert!(arcs > 0, "no arc written");
            // without arcs, every planned move is written as it is
            let lines = post(
                &p,
                &machine,
                dialect,
                &PostOptions {
                    arc_tolerance: 0.0,
                    ..opts
                },
            );
            assert_eq!(
                assert_follows(&replay(&lines.text), &expected(&p, point), 0.0),
                0
            );
        }
    }
}

#[test]
fn fanuc_program_structure() {
    let machine = MachineProfile::generic_fanuc();
    let p = sample(&machine);
    let prog = post(&p, &machine, Dialect::Fanuc, &PostOptions::default());
    let lines: Vec<&str> = prog.text.lines().collect();
    assert_eq!(lines[0], "%");
    assert!(lines[1].starts_with("O0001"));
    assert_eq!(*lines.last().unwrap(), "%");
    assert!(prog.text.contains("G21 G18 G40 G97 G99"));
    // every tool is called as T<tool><offset>
    for t in &prog.tools {
        assert!(prog.text.contains(&format!("T{0:02}{0:02}\n", t.number)));
    }
    // comments are upper-case ASCII
    for l in lines.iter().filter(|l| l.starts_with('(')) {
        assert!(l.is_ascii() && *l == l.to_ascii_uppercase(), "{l}");
    }
    assert!(prog.text.lines().any(|l| l == "M30"));
    // Fanuc's G61/G64 take no tolerance; the post sets none for Fanuc
    assert!(!prog.text.contains("G64") && !prog.text.contains("G61"));
}

// Reference: LinuxCNC G-code reference, "G64 Path Blending": without P the planner rounds
// corners without a bound (25 µm measured on the virtual ModuLathe, #228).
#[test]
fn linuxcnc_program_sets_a_path_tolerance_before_any_move() {
    let machine = MachineProfile::modulathe_v2();
    let p = sample(&machine);
    let prog = post(&p, &machine, Dialect::LinuxCnc, &PostOptions::default());
    let lines: Vec<&str> = prog.text.lines().collect();
    let g64 = lines
        .iter()
        .position(|l| *l == "G64 P0.0001")
        .expect("G64 P0.0001");
    let first_move = lines
        .iter()
        .position(|l| l.starts_with("G0") || l.starts_with("G1"))
        .unwrap();
    assert!(g64 < first_move);
}

// Reference: LinuxCNC's tool orientations: external tools 2, boring bars 3, drills 0; front and
// back angle I and J, degrees clockwise from Z+ with X+ downwards (Lathe User Information), of
// ISO 5608 holders: I = 180 - KAPR and J = I - EPSR, mirrored for a bar (360 - angle).
// PCLN 95 deg with C 80 deg, SDUC 93 deg with D 55 deg.
#[test]
fn tool_table_orientations() {
    let machine = MachineProfile::bench_linuxcnc();
    let p = sample(&machine);
    let prog = post(&p, &machine, Dialect::LinuxCnc, &PostOptions::default());
    let table = prog.linuxcnc_tool_table();
    assert!(table.contains("T1 P1 X0 Z0 D1.6 I85. J5. Q2 ;"), "{table}"); // CNMG 120408: rε 0.8
    assert!(
        table.contains("T7 P7 X0 Z0 D0.4 I275. J355. Q3 ;"),
        "{table}"
    ); // CCMT 060202 at 95 deg: rε 0.2
    assert!(table.contains("T3 P3 X0 Z0 D0.4 I90. J0. Q2 ;"), "{table}"); // square blade
    assert!(
        table.contains("T4 P4 X0 Z0 D0.1 I120. J60. Q2 ;"),
        "{table}"
    ); // 60 deg thread, ISO 68-1
    assert!(table.contains("T10 P10 X0 Z0 D10. Q0 ;"), "{table}"); // drill, D its diameter
}

/// Canonical motion LinuxCNC's interpreter emits: traverses, feeds, and arcs
/// (`ARC_FEED(z_end, r_end, z_centre, r_centre, rotation, …)` in the ZX plane, rotation
/// +1 counter-clockwise). Moves that go nowhere are dropped (G76 ends with one), except
/// the first after a tool change, which the program always writes (as [`expected`]
/// keeps it).
fn canon_moves(out: &str) -> Vec<Step> {
    let mut v: Vec<Step> = Vec::new();
    let mut tool_changed = false;
    for line in out.lines() {
        if line.contains("CHANGE_TOOL(") {
            tool_changed = true;
        }
        let (g, rest) = if let Some(r) = line.split("STRAIGHT_TRAVERSE(").nth(1) {
            (0u8, r)
        } else if let Some(r) = line.split("STRAIGHT_FEED(").nth(1) {
            (1u8, r)
        } else if let Some(r) = line.split("ARC_FEED(").nth(1) {
            (2u8, r)
        } else {
            continue;
        };
        let nums: Vec<f64> = rest
            .trim_end_matches(')')
            .split(',')
            .map(|s| s.trim().parse().unwrap())
            .collect();
        let step = if g == 2 {
            let g = if nums[4] > 0.0 { 3 } else { 2 };
            (
                g,
                Zr::new(nums[0], nums[1]),
                Some(Zr::new(nums[2], nums[3])),
            )
        } else {
            (g, Zr::new(nums[2], nums[0]), None)
        };
        let still = v.last().is_some_and(|q| q.1.distance(step.1) < 1e-9);
        if !still || tool_changed {
            v.push(step);
        }
        tool_changed = false;
    }
    v
}

#[test]
fn linuxcnc_interprets_the_program_as_planned() {
    let machine = MachineProfile::bench_linuxcnc();
    run_in_linuxcnc("shaft", &sample(&machine), &machine);
}

#[test]
fn linuxcnc_cuts_the_internal_thread_as_planned() {
    // an internal M24×1.5 (G76 with I > 0, the passes going outwards)
    let machine = MachineProfile::bench_linuxcnc();
    let p = plan_of(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        "M24x1.5-6H",
        &machine,
    );
    run_in_linuxcnc("sleeve", &p, &machine);
}

/// Runs the plan's LinuxCNC program, as G33 passes and as G76 cycles, for both
/// programmed points, through LinuxCNC's interpreter and compares the motion.
fn run_in_linuxcnc(name: &str, p: &Plan, machine: &MachineProfile) {
    let Ok(rs274) = std::env::var("LINUXCNC_RS274") else {
        eprintln!("skipped: set LINUXCNC_RS274 to LinuxCNC's rs274 interpreter");
        return;
    };
    let dir = std::env::temp_dir().join(format!("intuicam-post-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [ProgrammedPoint::ImaginaryTip, ProgrammedPoint::NoseCentre]
        .into_iter()
        .flat_map(|point| [(point, false), (point, true)]);
    for (point, g76) in cases {
        let opts = PostOptions {
            programmed_point: point,
            linuxcnc_g76: g76,
            ..PostOptions::default()
        };
        let prog = post(p, machine, Dialect::LinuxCnc, &opts);
        // with G76 the thread is one cycle line, which LinuxCNC expands to the passes
        let cycles = prog.text.lines().filter(|l| l.starts_with("G76")).count();
        let passes = prog.text.lines().filter(|l| l.starts_with("G33")).count();
        assert_eq!((cycles > 0, passes > 0), (g76, !g76), "{}", prog.text);
        let ngc = dir.join("part.ngc");
        let tbl = dir.join("tool.tbl");
        std::fs::write(&ngc, &prog.text).unwrap();
        std::fs::write(&tbl, prog.linuxcnc_tool_table()).unwrap();
        let out = std::process::Command::new(&rs274)
            .arg("-t")
            .arg(&tbl)
            .arg("-g")
            .arg(&ngc)
            .output()
            .expect("run rs274");
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(!text.to_lowercase().contains("error"), "{text}");
        assert!(text.contains("PROGRAM_END()"), "{text}");
        // feed per revolution (G95) and constant surface speed with the clamp (G96 D)
        assert!(text.contains("SET_FEED_MODE(0, 1)"), "{text}");
        // an explicit path tolerance before the first move (#228): LinuxCNC's canonical
        // SET_MOTION_CONTROL_MODE(CANON_CONTINUOUS, P) for G64 P
        let mode = text
            .find("SET_MOTION_CONTROL_MODE(CANON_CONTINUOUS, 0.000100)")
            .unwrap_or_else(|| panic!("no G64 P0.0001 in the canon:\n{text}"));
        assert!(mode < text.find("STRAIGHT_").unwrap(), "{text}");
        assert!(
            text.contains(&format!("SET_SPINDLE_MODE(0 {:.4})", machine.max_rpm)),
            "{text}"
        );
        let arcs = assert_follows(&canon_moves(&text), &expected(p, point), opts.arc_tolerance);
        assert!(arcs > 0, "no arc in LinuxCNC's motion");
        // the thread's passes, and only those, run synchronised at the pitch
        let synced: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("START_SPEED_FEED_SYNC("))
            .collect();
        let passes = p
            .operations
            .iter()
            .filter_map(|o| o.thread)
            .map(|c| c.depths().len())
            .sum::<usize>();
        assert_eq!(synced.len(), passes, "{text}");
        assert!(
            synced.iter().all(|l| l.contains("SYNC(1.500000,")),
            "{synced:?}"
        );
    }
}
