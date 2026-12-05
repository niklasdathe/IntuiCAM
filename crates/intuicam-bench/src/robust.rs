//! Robustness: the workflow fed inputs that are broken, hostile or not turned parts.
//!
//! Every input must end in one of two ways: a clear error, or a program whose own
//! simulation is clean (no gouge or rapid deeper than the model's accuracy, warned of or
//! not) and whose numbers are all finite. A panic, a hang or a NaN in the G-code is a failure.
//!
//! There is no standard for this; the cases follow the classes of input the STEP
//! (ISO 10303-21) and STL readers and the analysis must refuse: syntax broken anywhere,
//! references to missing or cyclic entities, numbers out of range, meshes that are open,
//! inverted, degenerate or not finite, and solids that are not solids of revolution.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DMat4, DVec3, Frame, TriMesh};
use intuicam_project::{Job, Settings};
use intuicam_tooling::ToolLibrary;
use serde::{Deserialize, Serialize};

use crate::case::{GOUGE_DEPTH, GOUGE_LIMIT, RAPID_LIMIT};
use crate::generate::{generate, GeneratorOptions};
use crate::rng::Rng;

/// What a robustness case feeds in.
#[derive(Debug, Clone)]
pub enum Input {
    /// A file: its name and bytes, through the importer.
    File(String, Vec<u8>),
    /// A mesh straight into the analysis.
    Mesh(TriMesh),
}

/// What a case must end in, beyond not panicking or hanging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    /// A clear error or a clean program.
    Any,
    /// A clear error: the input cannot be planned.
    Refused,
    /// A clear error, or a program with at least one warning: the input can be planned,
    /// but not as it is drawn (details left out, odd units, a bar the chuck cannot hold).
    Flagged,
}

/// One robustness case.
#[derive(Debug, Clone)]
pub struct RobustCase {
    /// What it is.
    pub name: String,
    /// The input.
    pub input: Input,
    /// What it must end in.
    pub expect: Expect,
}

impl RobustCase {
    /// The case, required to end as `expect`.
    #[must_use]
    pub fn expect(mut self, expect: Expect) -> Self {
        self.expect = expect;
        self
    }
}

/// How a case ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Refused with this message.
    Refused(String),
    /// A program was made; these are the plan's warnings.
    Planned(Vec<String>),
    /// It panicked.
    Panicked(String),
    /// It did not finish in time.
    Hung,
}

/// What a case found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RobustReport {
    /// The case.
    pub name: String,
    /// How it ended.
    pub outcome: Outcome,
    /// Seconds it took.
    pub seconds: f64,
    /// What is wrong with the outcome; empty when it is acceptable.
    pub problems: Vec<String>,
}

/// The workflow on one input: import, analysis, plan, program.
fn workflow(input: Input, tools: &str) -> (Outcome, Vec<String>) {
    let (mesh, mut warnings) = match input {
        Input::Mesh(m) => (m, vec![]),
        Input::File(name, bytes) => match intuicam_io::read_model(&name, &bytes) {
            Ok(m) => (m.merged(), m.warnings),
            Err(e) => return (Outcome::Refused(e.to_string()), vec![]),
        },
    };
    let mut settings = Settings::default();
    if let Some(lib) = ToolLibrary::builtin_by_id(tools) {
        settings.tools = lib;
    }
    let mut job = Job::new(settings);
    job.set_part("robust", mesh);
    match job.analysis() {
        Ok(a) => warnings.extend(a.warnings.iter().cloned()),
        Err(e) => return (Outcome::Refused(e.to_string()), vec![]),
    }
    let plan = match job.plan() {
        Ok(p) => p.clone(),
        Err(e) => return (Outcome::Refused(e.to_string()), vec![]),
    };
    let mut problems = Vec::new();
    let v = &plan.verification;
    // a gouge or a crash is a broken plan, whether or not the plan warns of it
    if v.gouge_area > GOUGE_LIMIT && v.gouge_depth > GOUGE_DEPTH {
        problems.push(format!(
            "gouge {:.2e} mm², {:.4} mm deep",
            v.gouge_area, v.gouge_depth
        ));
    }
    if v.rapid_collision_area > RAPID_LIMIT && v.rapid_collision_depth > GOUGE_DEPTH {
        problems.push(format!(
            "rapid through {:.2e} mm², {:.4} mm deep",
            v.rapid_collision_area, v.rapid_collision_depth
        ));
    }
    if !plan.cycle_time_s.is_finite() {
        problems.push("cycle time is not finite".into());
    }
    match job.program() {
        Ok(p) => {
            // the words of the program, without its comments
            let t: String = p
                .text
                .lines()
                .map(|l| l.split('(').next().unwrap_or("").to_lowercase())
                .collect::<Vec<_>>()
                .join("\n");
            if t.contains("nan") || t.contains("inf") {
                problems.push("the program holds a NaN or infinite number".into());
            }
        }
        Err(e) => return (Outcome::Refused(e.to_string()), problems),
    }
    warnings.extend(plan.warnings.iter().map(ToString::to_string));
    (Outcome::Planned(warnings), problems)
}

/// Runs `case` in its own thread, allowing it `limit`.
#[must_use]
pub fn run_robust(case: RobustCase, tools: &str, limit: Duration) -> RobustReport {
    let name = case.name.clone();
    let expect = case.expect;
    let tools = tools.to_string();
    let (tx, rx) = mpsc::channel();
    let start = Instant::now();
    let handle = std::thread::Builder::new()
        .name(name.clone())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                workflow(case.input, &tools)
            }));
            let _ = tx.send(r);
        });
    let (outcome, mut problems) = match handle {
        Err(e) => (Outcome::Panicked(format!("cannot start: {e}")), vec![]),
        Ok(_) => match rx.recv_timeout(limit) {
            Ok(Ok(r)) => r,
            Ok(Err(p)) => {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()))
                    .unwrap_or_else(|| "panic".into());
                (Outcome::Panicked(msg), vec![])
            }
            Err(_) => (Outcome::Hung, vec![]),
        },
    };
    match &outcome {
        Outcome::Panicked(m) => problems.push(format!("panicked: {m}")),
        Outcome::Hung => problems.push(format!("no answer within {limit:?}")),
        Outcome::Refused(m) if m.trim().is_empty() => {
            problems.push("refused without a reason".into())
        }
        Outcome::Planned(w) if expect == Expect::Refused => problems.push(format!(
            "planned ({} warnings), but this input cannot be turned as drawn",
            w.len()
        )),
        Outcome::Planned(w) if expect == Expect::Flagged && w.is_empty() => {
            problems.push("planned without a warning, but the input is not as it should be".into());
        }
        _ => {}
    }
    RobustReport {
        name,
        outcome,
        seconds: start.elapsed().as_secs_f64(),
        problems,
    }
}

fn step_of(seed: u64) -> String {
    let p = generate(seed, &GeneratorOptions::default());
    intuicam_io::revolved_section_step(&p.section, "part", "robustness").expect("bench part")
}

fn file(name: &str, file_name: &str, bytes: Vec<u8>) -> RobustCase {
    RobustCase {
        name: name.into(),
        input: Input::File(file_name.into(), bytes),
        expect: Expect::Any,
    }
}

fn mesh(name: &str, m: TriMesh) -> RobustCase {
    RobustCase {
        name: name.into(),
        input: Input::Mesh(m),
        expect: Expect::Any,
    }
}

/// A box `[0, a] × [0, b] × [0, c]`.
fn cuboid(a: f64, b: f64, c: f64) -> TriMesh {
    let mut m = TriMesh::new();
    let v: Vec<u32> = (0..8)
        .map(|i| {
            m.push_vertex(DVec3::new(
                if i & 1 == 0 { 0.0 } else { a },
                if i & 2 == 0 { 0.0 } else { b },
                if i & 4 == 0 { 0.0 } else { c },
            ))
        })
        .collect();
    for [p, q, r] in [
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 6],
        [5, 7, 6],
        [0, 1, 4],
        [1, 5, 4],
        [2, 6, 3],
        [3, 6, 7],
        [0, 4, 2],
        [2, 4, 6],
        [1, 3, 5],
        [3, 7, 5],
    ] {
        m.push_triangle(v[p], v[q], v[r]);
    }
    m
}

fn revolved(section: &[Zr]) -> TriMesh {
    revolve(section, 96, &Frame::default())
}

fn shaft() -> Vec<Zr> {
    vec![
        Zr::new(0.0, 0.0),
        Zr::new(0.0, 10.0),
        Zr::new(-30.0, 10.0),
        Zr::new(-30.0, 15.0),
        Zr::new(-60.0, 15.0),
        Zr::new(-60.0, 0.0),
    ]
}

/// A binary STL of `m`, with the triangle count written as `count`.
fn binary_stl(m: &TriMesh, count: u32) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&count.to_le_bytes());
    for t in m.triangle_points() {
        b.extend_from_slice(&[0u8; 12]);
        for p in t {
            for c in [p.x, p.y, p.z] {
                #[allow(clippy::cast_possible_truncation)]
                b.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
        b.extend_from_slice(&[0u8; 2]);
    }
    b
}

/// The fixed robustness cases.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn robust_cases() -> Vec<RobustCase> {
    let step = step_of(7);
    let bytes = step.as_bytes();
    let mut cases = vec![
        file("empty file", "part.step", vec![]),
        file("whitespace only", "part.step", b"   \n\n  ".to_vec()),
        file("not UTF-8", "part.step", vec![0xFF, 0xFE, 0x00, 0x80, 0x81]),
        file("STL named .step", "part.step", binary_stl(&revolved(&shaft()), 0)),
        file("unknown extension", "part.obj", bytes.to_vec()),
        file("header only", "part.step", {
            let end = step.find("DATA;").map_or(step.len(), |i| i + 5);
            format!("{}\nENDSEC;\nEND-ISO-10303-21;\n", &step[..end]).into_bytes()
        }),
        file("missing END-ISO", "part.step", step.replace("END-ISO-10303-21;", "").into_bytes()),
        file("dangling product reference", "part.step", step.replacen("#1", "#99999999", 3).into_bytes()),
        file("dangling geometry reference", "part.step", {
            // drop the first point: the vertex or placement using it refers to nothing
            let mut out = String::new();
            let mut dropped = false;
            for line in step.lines() {
                if !dropped && line.contains("CARTESIAN_POINT") {
                    dropped = true;
                    continue;
                }
                out.push_str(line);
                out.push('\n');
            }
            out.into_bytes()
        }),
        file("self reference", "part.step", {
            // make the first CARTESIAN_POINT refer to itself
            let s = step.replacen("CARTESIAN_POINT('',(", "CARTESIAN_POINT('',(#1,", 1);
            s.into_bytes()
        }),
        file("huge numbers", "part.step", step.replace("0.,", "1.E308,").into_bytes()),
        file("NaN numbers", "part.step", step.replacen("0.,", "NAN,", 50).into_bytes()),
        file("unbalanced parentheses", "part.step", step.replacen(")", "", 40).into_bytes()),
        file("unterminated string", "part.step", step.replacen("''", "'", 1).into_bytes()),
        file("deep nesting", "part.step", {
            let mut s = String::from("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=X(");
            s.push_str(&"(".repeat(100_000));
            s.push_str(&")".repeat(100_000));
            s.push_str(");\nENDSEC;\nEND-ISO-10303-21;\n");
            s.into_bytes()
        }),
        file("STL empty ASCII", "part.stl", b"solid x\nendsolid x\n".to_vec()),
        file("STL binary, lying count", "part.stl", {
            let mut b = binary_stl(&revolved(&shaft()), 4_000_000_000);
            b.truncate(84 + 50 * 10);
            b
        }),
        file("STL binary, truncated", "part.stl", {
            let m = revolved(&shaft());
            let n = u32::try_from(m.triangles.len()).unwrap_or(0);
            let mut b = binary_stl(&m, n);
            b.truncate(b.len() / 2);
            b
        }),
        file("STL ASCII with NaN", "part.stl", b"solid x\nfacet normal 0 0 1\nouter loop\nvertex nan 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid x\n".to_vec()),
        file("STL ASCII garbage", "part.stl", b"solid x\nfacet normal a b c\nouter loop\nvertex 1 2\nendsolid\n".to_vec()),
    ];
    for frac in [0.1, 0.5, 0.9, 0.999] {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let n = (bytes.len() as f64 * frac) as usize;
        cases.push(file(
            &format!("STEP truncated at {:.1} %", frac * 100.0),
            "part.step",
            bytes[..n].to_vec(),
        ));
    }
    let mut rng = Rng::new(184);
    for size in [1usize, 1000, 100_000] {
        let b: Vec<u8> = (0..size).map(|_| (rng.next_u64() & 0xFF) as u8).collect();
        cases.push(file(
            &format!("{size} random bytes"),
            "part.step",
            b.clone(),
        ));
        cases.push(file(&format!("{size} random bytes as STL"), "part.stl", b));
    }

    // meshes: not turned parts, broken meshes, odd sizes
    cases.push(mesh("empty mesh", TriMesh::new()));
    cases.push(mesh("one triangle", {
        let mut m = TriMesh::new();
        let a = m.push_vertex(DVec3::ZERO);
        let b = m.push_vertex(DVec3::X);
        let c = m.push_vertex(DVec3::Y);
        m.push_triangle(a, b, c);
        m
    }));
    cases.push(mesh("degenerate triangles only", {
        let mut m = TriMesh::new();
        let a = m.push_vertex(DVec3::ZERO);
        let b = m.push_vertex(DVec3::X);
        let c = m.push_vertex(DVec3::X * 2.0);
        m.push_triangle(a, b, c);
        m.push_triangle(a, a, a);
        m
    }));
    cases.push(mesh("NaN vertex", {
        let mut m = revolved(&shaft());
        m.positions[3] = DVec3::new(f64::NAN, 0.0, 0.0);
        m
    }));
    cases.push(mesh("infinite vertex", {
        let mut m = revolved(&shaft());
        m.positions[3] = DVec3::new(f64::INFINITY, 0.0, 0.0);
        m
    }));
    cases.push(mesh("astronomical coordinates", {
        let mut m = revolved(&shaft());
        m.transform(&DMat4::from_scale(DVec3::splat(1e200)));
        m
    }));
    cases.push(mesh("part 1 km long", {
        let mut m = revolved(&shaft());
        m.transform(&DMat4::from_scale(DVec3::splat(1e4)));
        m
    }));
    cases.push(mesh("cube (no turning axis)", cuboid(40.0, 40.0, 40.0)));
    cases.push(mesh("flat plate", cuboid(100.0, 60.0, 0.5)));
    cases.push(mesh("square bar", cuboid(20.0, 20.0, 120.0)));
    cases.push(mesh("sphere", {
        let s: Vec<Zr> = (0..=48)
            .map(|k| {
                let a = std::f64::consts::PI * f64::from(k) / 48.0;
                Zr::new(-20.0 + 20.0 * a.cos(), 20.0 * a.sin())
            })
            .collect();
        revolved(&s)
    }));
    cases.push(mesh(
        "cone to a point",
        revolved(&[Zr::new(0.0, 0.0), Zr::new(-50.0, 20.0), Zr::new(-50.0, 0.0)]),
    ));
    cases.push(mesh(
        "thin disc",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 40.0),
            Zr::new(-0.2, 40.0),
            Zr::new(-0.2, 0.0),
        ]),
    ));
    cases.push(mesh(
        "disc Ø80 × 2",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 40.0),
            Zr::new(-2.0, 40.0),
            Zr::new(-2.0, 0.0),
        ]),
    ));
    cases.push(mesh(
        "washer Ø80 × 2, Ø30 bore",
        revolved(&[
            Zr::new(0.0, 15.0),
            Zr::new(0.0, 40.0),
            Zr::new(-2.0, 40.0),
            Zr::new(-2.0, 15.0),
        ]),
    ));
    cases.push(mesh(
        "needle Ø1 × 200",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 0.5),
            Zr::new(-200.0, 0.5),
            Zr::new(-200.0, 0.0),
        ]),
    ));
    cases.push(mesh(
        "tiny part Ø0.1",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 0.05),
            Zr::new(-0.2, 0.05),
            Zr::new(-0.2, 0.0),
        ]),
    ));
    cases.push(mesh(
        "huge part Ø2000",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 1000.0),
            Zr::new(-500.0, 1000.0),
            Zr::new(-500.0, 0.0),
        ]),
    ));
    cases.push(mesh("metres instead of mm", {
        let mut m = revolved(&shaft());
        m.transform(&DMat4::from_scale(DVec3::splat(0.001)));
        m
    }));
    cases.push(mesh("open mesh (no front face)", revolve_open_shaft()));
    cases.push(mesh("inverted normals", {
        let mut m = revolved(&shaft());
        m.flip();
        m
    }));
    cases.push(mesh("eccentric step", {
        let mut m = revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 10.0),
            Zr::new(-30.0, 10.0),
            Zr::new(-30.0, 0.0),
        ]);
        let mut b = revolved(&[
            Zr::new(-30.0, 0.0),
            Zr::new(-30.0, 15.0),
            Zr::new(-60.0, 15.0),
            Zr::new(-60.0, 0.0),
        ]);
        b.transform(&DMat4::from_translation(DVec3::new(3.0, 0.0, 0.0)));
        m.append(&b);
        m
    }));
    cases.push(mesh("shaft with a flat", {
        let mut m = revolved(&shaft());
        for p in &mut m.positions {
            if p.z > -30.0 && p.x > 8.0 {
                p.x = 8.0;
            }
        }
        m
    }));
    cases.push(mesh("two parts side by side", {
        let mut m = revolved(&shaft());
        let mut b = revolved(&shaft());
        b.transform(&DMat4::from_translation(DVec3::new(80.0, 0.0, 0.0)));
        m.append(&b);
        m
    }));
    cases.push(mesh("two shafts crossed", {
        let mut m = revolved(&shaft());
        let mut b = revolved(&shaft());
        b.transform(&DMat4::from_rotation_y(std::f64::consts::FRAC_PI_2));
        m.append(&b);
        m
    }));
    cases.push(mesh(
        "bore from the back only",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 15.0),
            Zr::new(-60.0, 15.0),
            Zr::new(-60.0, 6.0),
            Zr::new(-30.0, 6.0),
            Zr::new(-30.0, 0.0),
        ]),
    ));
    cases.push(mesh(
        "internal undercut",
        revolved(&[
            Zr::new(0.0, 6.0),
            Zr::new(0.0, 15.0),
            Zr::new(-60.0, 15.0),
            Zr::new(-60.0, 0.0),
            Zr::new(-40.0, 0.0),
            Zr::new(-40.0, 10.0),
            Zr::new(-20.0, 10.0),
            Zr::new(-20.0, 6.0),
        ]),
    ));
    cases.push(mesh(
        "shoulder facing the chuck in the middle",
        revolved(&[
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 10.0),
            Zr::new(-20.0, 10.0),
            Zr::new(-20.0, 15.0),
            Zr::new(-40.0, 15.0),
            Zr::new(-40.0, 8.0),
            Zr::new(-70.0, 8.0),
            Zr::new(-70.0, 12.0),
            Zr::new(-90.0, 12.0),
            Zr::new(-90.0, 0.0),
        ]),
    ));
    cases.push(mesh("hollow sphere shell", {
        let outer: Vec<Zr> = (0..=48)
            .map(|k| {
                let a = std::f64::consts::PI * f64::from(k) / 48.0;
                Zr::new(-20.0 + 20.0 * a.cos(), 20.0 * a.sin())
            })
            .collect();
        let inner: Vec<Zr> = (0..=48)
            .rev()
            .map(|k| {
                let a = std::f64::consts::PI * f64::from(k) / 48.0;
                Zr::new(-20.0 + 18.0 * a.cos(), 18.0 * a.sin())
            })
            .collect();
        let mut m = revolve(&outer, 96, &Frame::default());
        m.append(&revolve(&inner, 96, &Frame::default()));
        m
    }));
    // what each non-turned or doubtful input must end in
    let refused = [
        "empty mesh",
        "one triangle",
        "degenerate triangles only",
        "NaN vertex",
        "infinite vertex",
        "astronomical coordinates",
        "part 1 km long",
        "cube (no turning axis)",
        "flat plate",
        "square bar",
        "two parts side by side",
        "two shafts crossed",
        "empty file",
        "not UTF-8",
        "STL empty ASCII",
    ];
    let flagged = [
        "eccentric step",
        "shaft with a flat",
        "tiny part Ø0.1",
        "metres instead of mm",
        "huge part Ø2000",
        "open mesh (no front face)",
        "hollow sphere shell",
        "dangling geometry reference",
    ];
    cases
        .into_iter()
        .map(|c| {
            let e = if refused.contains(&c.name.as_str()) {
                Expect::Refused
            } else if flagged.contains(&c.name.as_str()) {
                Expect::Flagged
            } else {
                Expect::Any
            };
            c.expect(e)
        })
        .collect()
}

fn revolve_open_shaft() -> TriMesh {
    let s = shaft();
    intuicam_geom::mesh::revolve_open(&s[1..], 96, &Frame::default())
}

/// `count` mutations of generated STEP files: bytes deleted, duplicated, flipped or
/// replaced, lines dropped or repeated, numbers swapped for extreme ones.
#[must_use]
pub fn mutated_cases(seed: u64, count: usize) -> Vec<RobustCase> {
    let mut rng = Rng::new(seed);
    (0..count)
        .map(|k| {
            let step = step_of(rng.next_u64() % 1000);
            let mut b = step.into_bytes();
            let edits = 1 + rng.next_u64() % 8;
            let mut what = Vec::new();
            for _ in 0..edits {
                if b.is_empty() {
                    break;
                }
                #[allow(clippy::cast_possible_truncation)]
                let at = (rng.next_u64() % b.len() as u64) as usize;
                match rng.next_u64() % 6 {
                    0 => {
                        let n = (1 + rng.next_u64() % 64) as usize;
                        b.drain(at..(at + n).min(b.len()));
                        what.push("delete");
                    }
                    1 => {
                        let n = (1 + rng.next_u64() % 64) as usize;
                        let piece: Vec<u8> = b[at..(at + n).min(b.len())].to_vec();
                        b.splice(at..at, piece);
                        what.push("duplicate");
                    }
                    2 => {
                        b[at] ^= 1 << (rng.next_u64() % 8);
                        what.push("flip");
                    }
                    3 => {
                        b[at] = rng.pick(b"#(),;'.=E-0123456789");
                        what.push("replace");
                    }
                    4 => {
                        let num = rng.pick(&[
                            "1.E308",
                            "-1.E308",
                            "0.",
                            "1.E-320",
                            "NAN",
                            "999999999999",
                        ]);
                        b.splice(at..at, num.bytes());
                        what.push("number");
                    }
                    _ => {
                        let s = String::from_utf8_lossy(&b).to_string();
                        let mut lines: Vec<&str> = s.lines().collect();
                        if lines.len() > 2 {
                            #[allow(clippy::cast_possible_truncation)]
                            let i = (rng.next_u64() % lines.len() as u64) as usize;
                            if rng.chance(0.5) {
                                lines.remove(i);
                            } else {
                                lines.insert(i, lines[i]);
                            }
                        }
                        b = lines.join("\n").into_bytes();
                        what.push("line");
                    }
                }
            }
            file(&format!("mutant {k} ({})", what.join(", ")), "part.step", b)
        })
        .collect()
}
