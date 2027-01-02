//! Which line finishes which surface (issue #755).

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{SQRT_2, TAU};
use std::io::Read;

use intui_model::{Bulge, Extensions, Frame, Id, Point, Shape, Side, Surface, Towards};
use intuicam_geom::Zr;
use intuicam_nc::playback::ToolShape;
use intuicam_nc::trace::MachineTrace;
use intuicam_nc::{read, Dialect, Finished, SurfaceMap};

fn id(name: &str) -> Id<Surface> {
    Id::of_import(&[7; 32], name)
}

fn x() -> Extensions {
    Extensions::new()
}

fn cylinder(side: Side, diameter_mm: f64, z_front_mm: f64, z_back_mm: f64) -> Shape {
    Shape::Cylinder {
        side,
        diameter_mm,
        z_front_mm,
        z_back_mm,
        extensions: x(),
    }
}

fn face(z_mm: f64, towards: Towards, inner: f64, outer: f64) -> Shape {
    Shape::Face {
        z_mm,
        towards,
        inner_diameter_mm: Some(inner),
        outer_diameter_mm: Some(outer),
        extensions: x(),
    }
}

/// A round nose of 0.4 mm whose programmed point is its front and inner tangent, as tool
/// orientation 2 has it. Nothing else of the tool touches here.
fn nose(number: u32) -> ToolShape {
    let on = |i: i32| {
        let a = f64::from(i) * TAU / 3600.0;
        Zr::new(0.4 + 0.4 * a.cos(), 0.4 + 0.4 * a.sin())
    };
    ToolShape {
        number,
        outline: (0..3600).map(on).collect(),
        offset: Zr::new(0.0, 0.0),
    }
}

fn polygon(number: u32, points: &[(f64, f64)]) -> ToolShape {
    ToolShape {
        number,
        outline: points.iter().map(|p| Zr::new(p.0, p.1)).collect(),
        offset: Zr::new(0.0, 0.0),
    }
}

fn map(code: &str, tools: &[ToolShape], on: &Finished, tolerance: f64) -> SurfaceMap {
    let text = format!("%\nG7 G18 G21 G40 G90 G95 G97\nT1 M06 S1000 M03\n{code}\nM02\n%\n");
    SurfaceMap::of(
        &read(&text, Dialect::LinuxCnc).unwrap(),
        tools,
        on,
        tolerance,
    )
}

/// What finishes `surface`: lines of `code` in [`map`], and how high they run above it.
fn heights(m: &SurfaceMap, surface: &str) -> Vec<(usize, f64)> {
    let of =
        |(n, l): (&usize, &intuicam_nc::LineCuts)| Some((n - 3, *l.finishes.get(&id(surface))?));
    m.lines.iter().filter_map(of).collect()
}

#[track_caller]
fn close(found: &[(usize, f64)], want: &[(usize, f64)]) {
    let same = found.len() == want.len()
        && (found.iter().zip(want)).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-4);
    assert!(same, "{found:?} instead of {want:?}");
}

// Reference: closed form. The nose circle touches a straight line when its centre stands rε off
// it. Programmed at its tangents, a nose follows cylinders and faces exactly and stays
// rε·(√2 − 1) away from a 45° chamfer (without the offset along the chamfer of rε·(2 − √2)).
#[test]
fn a_round_nose_touches_where_geometry_says() {
    let shapes = [
        ("cylinder", cylinder(Side::Outer, 20.0, -1.0, -20.0)),
        ("shoulder", face(-20.0, Towards::Front, 20.0, 40.0)),
        (
            "chamfer",
            Shape::Cone {
                side: Side::Outer,
                front: Point::new(0.0, 18.0),
                back: Point::new(-1.0, 20.0),
                extensions: x(),
            },
        ),
    ];
    let on = Finished::drawn(shapes.iter().map(|(n, s)| (id(n), s)), &Frame::default());
    let code = "G00 X20.6 Z2.\nG01 Z-19.7 F0.1\nX40.\nG00 X50. Z2.\n\
                X18.\nG01 Z0.\nX20. Z-1.\nZ-20.\nX40.\nG00 X50.";
    let m = map(code, &[nose(1)], &on, 0.01);
    close(&heights(&m, "cylinder"), &[(8, 0.0)]);
    close(&heights(&m, "shoulder"), &[(9, 0.0)]);
    close(&heights(&m, "chamfer"), &[]);
    // the roughing pass leaves 0.3 mm on both
    let rough: BTreeSet<_> = ["cylinder", "shoulder"].map(id).into();
    let near: BTreeSet<_> = [5, 6]
        .iter()
        .flat_map(|n| m.lines[n].near.clone())
        .collect();
    assert!(near.is_superset(&rough));
    // the chamfer is where the closed form has it
    let off = 0.4 * (SQRT_2 - 1.0);
    let m = map(code, &[nose(1)], &on, off + 1e-4);
    close(&heights(&m, "chamfer"), &[(7, off)]);
    // with the offset along the chamfer it is finished
    let d = 0.4 * (2.0 - SQRT_2);
    let code = format!(
        "G00 X{:.5} Z0.\nG01 X20. Z{:.5} F0.1",
        18.0 - 2.0 * d,
        -1.0 - d
    );
    let m = map(&code, &[nose(1)], &on, 0.01);
    close(&heights(&m, "chamfer"), &[(2, 0.0)]);
}

// Reference: closed form. In a fillet of radius R the centre of the nose moves on an arc of
// R − rε; cut with the arc of a nose of another radius it stays away.
#[test]
fn a_fillet_is_finished_by_its_arc() {
    let fillet = Shape::Round {
        side: Side::Outer,
        radius_mm: 2.0,
        bulge: Bulge::In,
        front: Point::new(-18.0, 20.0),
        back: Point::new(-20.0, 24.0),
        extensions: x(),
    };
    let cylinder = cylinder(Side::Outer, 20.0, 0.0, -18.0);
    let on = Finished::drawn(
        [(id("fillet"), &fillet), (id("cylinder"), &cylinder)],
        &Frame::default(),
    );
    // the programmed point is the centre less rε each way: z from -18.4 to -20, r 10 to 11.6
    let right = "G00 X20. Z2.\nG01 Z-18.4 F0.1\nG02 X23.2 Z-20. I1.6 K0.\nG01 X30.";
    let m = map(right, &[nose(1)], &on, 0.005);
    close(&heights(&m, "fillet"), &[(3, 0.0)]);
    close(&heights(&m, "cylinder"), &[(2, 0.0)]);
    let corner = "G00 X20. Z2.\nG01 Z-18. F0.1\nX24. Z-20.\nX30.";
    assert!(heights(&map(corner, &[nose(1)], &on, 0.005), "fillet").is_empty());
}

// Reference: closed form. A part 40 mm long turned round has its back 10 mm at z 0 to -10.
#[test]
fn a_part_turned_round_is_seen_from_its_other_end() {
    let shapes = [
        ("back end", cylinder(Side::Outer, 20.0, -30.0, -40.0)),
        ("front end", cylinder(Side::Outer, 20.0, 0.0, -10.0)),
        ("back face", face(-40.0, Towards::Back, 0.0, 20.0)),
        ("collar", face(-30.0, Towards::Back, 20.0, 30.0)),
    ];
    let turned = Frame {
        origin_mm: [0.0, 0.0, -40.0],
        z_axis: [0.0, 0.0, -1.0],
        ..Frame::default()
    };
    let on = Finished::drawn(shapes.iter().map(|(n, s)| (id(n), s)), &turned);
    let m = map(
        "G00 X22. Z0.\nG01 X-1. F0.1\nG00 Z1.\nX20.\nG01 Z-10.\nX30.",
        &[nose(1)],
        &on,
        0.01,
    );
    close(&heights(&m, "back face"), &[(2, 0.0)]);
    close(&heights(&m, "back end"), &[(5, 0.0)]);
    close(&heights(&m, "collar"), &[(6, 0.0)]);
    close(&heights(&m, "front end"), &[]);
}

// Reference: LinuxCNC user manual, G76: the cycle cuts to thread depth and `H` adds passes there;
// the same passes written out with G33 cut the same thread.
#[test]
fn a_thread_cycle_finishes_what_its_passes_do() {
    let thread = cylinder(Side::Outer, 20.0, 0.0, -20.0);
    let undercut = cylinder(Side::Outer, 16.0, -20.0, -24.0);
    let on = Finished::drawn(
        [(id("thread"), &thread), (id("undercut"), &undercut)],
        &Frame::default(),
    );
    let tool = polygon(1, &[(0.0, 0.0), (3.0, 5.2), (-3.0, 5.2)]);
    let cycle = "G00 X22. Z4.\nG76 P1.5 Z-22. I-1. J0.2 K1.84 R1. Q0. H0 E0 L0";
    let m = map(cycle, std::slice::from_ref(&tool), &on, 0.01);
    let found = heights(&m, "thread");
    assert!(found.len() == 1 && found[0].0 == 2, "{found:?}");
    let pass = |x: f64| format!("G00 X{x}\nG33 Z-22. K1.5\nG00 X22.\nZ4.\n");
    let passes: String = [19.6, 19.0, 18.16, 18.16].map(pass).concat();
    let m = map(&format!("G00 X22. Z4.\n{passes}"), &[tool], &on, 0.01);
    let lines: Vec<_> = heights(&m, "thread").iter().map(|f| f.0).collect();
    assert_eq!(lines, [11, 15]);
    assert!(heights(&m, "undercut").is_empty());
}

/// A program of `tests/reference/closed_loop` and its run on LinuxCNC, in its own coordinates.
fn recorded(name: &str, front: f64) -> (String, Vec<(usize, u32, Zr)>) {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/reference/closed_loop"
    );
    let text = std::fs::read_to_string(format!("{dir}/{name}.ngc")).unwrap();
    let packed = std::fs::File::open(format!("{dir}/{name}.csv.gz")).unwrap();
    let mut csv = String::new();
    flate2::read::GzDecoder::new(packed)
        .read_to_string(&mut csv)
        .unwrap();
    let trace = MachineTrace::parse(&csv).unwrap();
    let trace = trace.with_labels_aligned(trace.label_lead());
    let cuts = trace
        .samples
        .iter()
        .filter(|s| matches!(s.motion_type, 2 | 3));
    let at = |s: &intuicam_nc::trace::TraceSample| {
        let p = Zr::new(s.z_mm - front, s.x_mm);
        (s.line as usize, s.tool as u32, p)
    };
    let cuts = cuts.map(at).collect();
    (text, cuts)
}

/// A straight surface from `a` to `b` with its normal, all `(z, r)`.
type Line = (&'static str, Zr, Zr, Zr);

// Reference: LinuxCNC. `motion_line` of the recorded run says which line the machine was on, and
// the measured position where the nose was; the closed form (centre rε off the surface) says
// what it touched there. The sizes are those of the sample's drawing
// (`intuicam_cam::samples::collar_shaft_section`).
#[test]
fn linuxcnc_was_on_the_same_lines() {
    let (text, cuts) = recorded("c4_collar_shaft_xp0", 28.0);
    let (out, front) = (Zr::new(0.0, 1.0), Zr::new(1.0, 0.0));
    let p = Zr::new;
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let surfaces: [Line; 7] = [
        ("front face", p(0.0, 0.0), p(0.0, 9.0), front),
        ("chamfer", p(0.0, 9.0), p(-1.0, 10.0), p(s, s)),
        ("seat", p(-1.0, 10.0), p(-21.0, 10.0), out),
        ("undercut", p(-24.0, 8.5), p(-24.0, 10.0), front),
        ("behind it", p(-24.0, 10.0), p(-30.0, 10.0), out),
        ("shoulder", p(-30.0, 10.0), p(-30.0, 15.0), front),
        ("collar", p(-30.0, 15.0), p(-60.0, 15.0), out),
    ];
    let shape = |(name, a, b, _): &Line| {
        let shape = if a.r == b.r {
            cylinder(Side::Outer, 2.0 * a.r, a.z, b.z)
        } else if a.z == b.z {
            face(a.z, Towards::Front, 2.0 * a.r, 2.0 * b.r)
        } else {
            Shape::Cone {
                side: Side::Outer,
                front: Point::new(a.z, 2.0 * a.r),
                back: Point::new(b.z, 2.0 * b.r),
                extensions: x(),
            }
        };
        (id(name), shape)
    };
    let shapes: Vec<_> = surfaces.iter().map(shape).collect();
    let on = Finished::drawn(shapes.iter().map(|(i, s)| (*i, s)), &Frame::default());
    let tolerance = 0.014;
    let program = read(&text, Dialect::LinuxCnc).unwrap();
    let ours = SurfaceMap::of(&program, &[nose(1), nose(2)], &on, tolerance);

    for (name, a, b, n) in surfaces {
        let along = (b - a).normalized();
        // by line: first and last place touched
        let mut touched: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
        let mut part: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
        for (line, tool, at) in &cuts {
            let samples = part.entry(*line).or_default();
            samples.1 += 1.0;
            let centre = *at + p(0.4, 0.4) - a;
            let (height, place) = (centre.dot(n) - 0.4, centre.dot(along));
            if *tool < 3 && height.abs() < tolerance && (0.0..=a.distance(b)).contains(&place) {
                let t = touched.entry(*line).or_insert((place, place));
                *t = (t.0.min(place), t.1.max(place));
                samples.0 += 1.0;
            }
        }
        // an arc round the edge beside it only touches the end: √(2·rε·t) = 0.11 mm
        touched.retain(|n, t| t.1 - t.0 > 0.2 || part[n].0 > 0.8 * part[n].1);
        let theirs: Vec<usize> = touched.into_keys().collect();
        let has = |l: &intuicam_nc::LineCuts| l.finishes.contains_key(&id(name));
        let ours: Vec<usize> = (ours.lines.iter())
            .filter(|(_, l)| has(l))
            .map(|(n, _)| *n)
            .collect();
        assert!(!ours.is_empty(), "{name}");
        assert_eq!(ours, theirs, "{name}");
    }
}

// Reference: LinuxCNC. The lines on which the recorded run stood deepest in the thread, M24×1
// inside the sleeve, are those that finish it.
#[test]
fn linuxcnc_cut_the_thread_on_the_same_lines() {
    let (text, cuts) = recorded("showcase_sleeve_thread", 8.0);
    let program = read(&text, Dialect::LinuxCnc).unwrap();
    let passes: BTreeSet<usize> = (program.motions.iter())
        .filter(|m| matches!(m.kind, intuicam_nc::read::MotionKind::Thread { .. }))
        .map(|m| m.line)
        .collect();
    let mut deepest: BTreeMap<usize, f64> = BTreeMap::new();
    for (line, _, at) in cuts.iter().filter(|c| passes.contains(&c.0)) {
        let d = deepest.entry(*line).or_default();
        *d = d.max(at.r);
    }
    let most = deepest.values().copied().fold(0.0, f64::max);
    let theirs: Vec<usize> = (deepest.iter())
        .filter(|(_, r)| **r > most - 1e-3)
        .map(|(n, _)| *n)
        .collect();
    let tool = program.motions.iter().find(|m| passes.contains(&m.line));
    let tool = tool.and_then(|m| m.tool).unwrap();
    let thread = cylinder(Side::Inner, 22.917, 0.0, -20.0);
    let on = Finished::drawn([(id("thread"), &thread)], &Frame::default());
    let tools = [polygon(tool, &[(0.0, 0.0), (1.0, -1.7), (-1.0, -1.7)])];
    let m = SurfaceMap::of(&program, &tools, &on, 0.014);
    let ours: Vec<usize> = (m.lines.iter())
        .filter(|(_, l)| l.finishes.contains_key(&id("thread")))
        .map(|(n, _)| *n)
        .collect();
    assert!(!ours.is_empty() && passes.len() > ours.len());
    assert_eq!(ours, theirs);
}
