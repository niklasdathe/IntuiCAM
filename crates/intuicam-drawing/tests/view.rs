//! The main view of a turned part.
//!
//! References:
//! - Open CASCADE's hidden-line removal on the same STEP solids, recorded by
//!   `tests/reference/drawing/hlr_occt.py`, as an independent implementation,
//! - the section itself: every exact piece is on the drawing exactly once,
//! - ISO 6410-1:1993 §3.2 (threads), ISO 128-2:2022 §5.1 and §6.1 (lines), read as the
//!   publisher's previews,
//! - closed forms: areas of hatched faces.

use std::path::Path;

use intuicam_bench::corpus::Corpus;
use intuicam_bench::generate::generate;
use intuicam_drawing::sheet::{Scale, SheetSize};
use intuicam_drawing::view::{Representation, Thread, ThreadSide, View, ViewError, ViewOptions};
use intuicam_drawing::{Drawing, Point, Role, Shape};
use intuicam_geom::exact::{
    exact_section, ExactFace, ExactSection, PartAxis, SectionPiece, SectionShape,
};
use intuicam_geom::lathe::Zr;
use intuicam_io::{read_step, StepOptions};
use intuicam_tooling::MetricThread;

const MICROMETRE: f64 = 1e-3;

fn reference(file: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference");
    std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn step_section(file: &str) -> ExactSection {
    let m = read_step(&reference(file), &StepOptions::default()).expect("read");
    let faces: Vec<ExactFace> = m.bodies[0]
        .analytic_faces
        .iter()
        .filter_map(|f| f.to_exact())
        .collect();
    let axis = PartAxis {
        origin: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
    };
    exact_section(&faces, axis)
}

fn polygon(points: &[Zr]) -> ExactSection {
    let n = points.len();
    let pieces = (0..n)
        .map(|i| (points[i], points[(i + 1) % n]))
        .filter(|(a, b)| (a.r > 1e-9 || b.r > 1e-9) && a.distance(*b) > 1e-9)
        .enumerate()
        .map(|(face_index, (a, b))| SectionPiece {
            face_index,
            shape: SectionShape::Line { a, b },
        })
        .collect();
    ExactSection {
        pieces,
        ..ExactSection::default()
    }
}

fn draw(section: &ExactSection, options: &ViewOptions) -> (Drawing, View) {
    let mut d = SheetSize::A3.blank();
    let v = d.main_view(section, options).expect("a view");
    (d, v)
}

fn shown(representation: Representation) -> ViewOptions {
    ViewOptions {
        representation,
        ..ViewOptions::default()
    }
}

/// An element as short straight lines, on the sheet.
fn polyline(s: &Shape) -> Vec<Point> {
    match s {
        Shape::Line { a, b } => vec![*a, *b],
        Shape::Arc {
            a,
            b,
            centre,
            radius,
            ccw,
        } => {
            let angle = |p: &Point| (p.1 - centre.1).atan2(p.0 - centre.0);
            let tau = std::f64::consts::TAU;
            let from = angle(a);
            let sweep = if *ccw {
                (angle(b) - from).rem_euclid(tau)
            } else {
                -(from - angle(b)).rem_euclid(tau)
            };
            (0..=2000)
                .map(|i| from + sweep * f64::from(i) / 2000.0)
                .map(|t| (centre.0 + radius * t.cos(), centre.1 + radius * t.sin()))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn distance(p: Zr, line: &[Zr]) -> f64 {
    line.windows(2)
        .map(|w| intuicam_geom::lathe::point_segment_distance(p, w[0], w[1]))
        .fold(f64::INFINITY, f64::min)
}

/// Points along a line, its ends pulled in a little: where three lines meet, the end of one
/// belongs to all.
fn along(line: &[Zr]) -> Vec<Zr> {
    line.windows(2)
        .flat_map(|w| {
            let n = if line.len() > 2 { 2 } else { 40 };
            (0..n).map(move |i| w[0].lerp(w[1], (f64::from(i) + 0.5) / f64::from(n)))
        })
        .collect()
}

/// Lines of the drawing with one of these roles, in the frame of the part.
fn on_part(d: &Drawing, v: &View, roles: fn(Role) -> bool) -> Vec<Vec<Zr>> {
    d.elements
        .iter()
        .filter(|e| roles(e.role))
        .map(|e| polyline(&e.shape).into_iter().map(|p| v.part(p)).collect())
        .collect()
}

fn visible(r: Role) -> bool {
    matches!(r, Role::Outline { .. } | Role::Edge)
}

fn threaded_line(r: Role) -> bool {
    matches!(r, Role::ThreadCrest | Role::ThreadRoot)
}

fn hidden(r: Role) -> bool {
    matches!(r, Role::HiddenOutline { .. } | Role::HiddenEdge)
}

/// Every point of `lines` lies on one of `others`, within 1 µm.
fn covered(lines: &[Vec<Zr>], others: &[&Vec<Zr>], what: &str) {
    for l in lines {
        for p in along(l) {
            let d = others
                .iter()
                .map(|o| distance(p, o))
                .fold(f64::INFINITY, f64::min);
            assert!(
                d < MICROMETRE,
                "{what}: ({:.4}, {:.4}) is {d:.4} off",
                p.z,
                p.r
            );
        }
    }
}

struct Hlr {
    visible: Vec<Vec<Zr>>,
    hidden: Vec<Vec<Zr>>,
}

fn hlr(file: &str, view: &str) -> Hlr {
    let json: serde_json::Value = serde_json::from_str(&reference(file)).unwrap();
    let read = |kind: &str| -> Vec<Vec<Zr>> {
        json[view][kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                let points = e.as_array().unwrap().iter();
                points
                    .map(|p| Zr::new(p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                    .collect()
            })
            .collect()
    };
    let lines = Hlr {
        visible: read("visible"),
        hidden: read("hidden"),
    };
    assert!(lines.visible.len() > 3);
    lines
}

const PARTS: [(&str, &str); 3] = [
    (
        "step/collar_shaft_fits_occt.step",
        "drawing/collar_shaft_fits_hlr_occt.json",
    ),
    (
        "step/fillet_head_occt.step",
        "drawing/fillet_head_hlr_occt.json",
    ),
    (
        "drawing/grooved_sleeve_occt.step",
        "drawing/grooved_sleeve_hlr_occt.json",
    ),
];

// Reference: Open CASCADE 8.0 `HLRBRep_Algo` on the whole solid. Its circles are drawn twice,
// the half behind the part as a hidden line under the visible one, so what it hides has to be
// hidden or visible here; everything hidden here has to be hidden there.
#[test]
fn the_view_from_outside_is_open_cascades() {
    for (step, json) in PARTS {
        let (d, v) = draw(
            &step_section(step),
            &shown(Representation::OutsideWithHidden),
        );
        let theirs = hlr(json, "outside");
        let (seen, not_seen) = (on_part(&d, &v, visible), on_part(&d, &v, hidden));
        covered(
            &seen,
            &theirs.visible.iter().collect::<Vec<_>>(),
            "seen here only",
        );
        covered(
            &theirs.visible,
            &seen.iter().collect::<Vec<_>>(),
            "seen there only",
        );
        covered(
            &not_seen,
            &theirs.hidden.iter().collect::<Vec<_>>(),
            "hidden here only",
        );
        let all: Vec<_> = seen.iter().chain(&not_seen).collect();
        covered(&theirs.hidden, &all, "hidden there only");
    }
}

// Reference: Open CASCADE 8.0 `HLRBRep_Algo` on the solid without the quarter in front of and
// under the axis: what a half section shows (its cut runs along the axis, where the drawing has
// the line of the axis instead).
#[test]
fn the_half_section_is_open_cascades() {
    for (step, json) in PARTS {
        let (d, v) = draw(&step_section(step), &shown(Representation::HalfSection));
        let mut theirs = hlr(json, "half_section").visible;
        theirs.retain(|l| l.iter().any(|p| p.r.abs() > 1e-6));
        let ours = on_part(&d, &v, visible);
        covered(&ours, &theirs.iter().collect::<Vec<_>>(), "here only");
        covered(&theirs, &ours.iter().collect::<Vec<_>>(), "there only");
        assert!(on_part(&d, &v, hidden).is_empty());
    }
}

fn length(l: &[Zr]) -> f64 {
    l.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn piece_length(s: &SectionShape) -> f64 {
    match *s {
        SectionShape::Line { a, b } => a.distance(b),
        SectionShape::Arc {
            a,
            b,
            centre,
            radius,
            ccw,
        } => {
            let angle = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
            let (a, b) = if ccw { (a, b) } else { (b, a) };
            radius * (angle(b) - angle(a)).rem_euclid(std::f64::consts::TAU)
        }
    }
}

/// Every piece of the section is on the drawing exactly once in the half below the axis: its
/// lines have its length together and lie on it.
fn every_piece_once(section: &ExactSection, d: &Drawing, v: &View, name: &str) {
    for (i, p) in section.pieces.iter().enumerate() {
        let mine: Vec<Vec<Zr>> = d
            .elements
            .iter()
            .filter(|e| {
                e.role == Role::Outline { piece: i } || e.role == Role::HiddenOutline { piece: i }
            })
            .map(|e| {
                polyline(&e.shape)
                    .into_iter()
                    .map(|q| v.part(q))
                    .collect::<Vec<_>>()
            })
            .filter(|l| l.iter().map(|q| q.r).sum::<f64>() < 0.0)
            .collect();
        let sum: f64 = mine.iter().map(|l| length(l)).sum();
        let want = piece_length(&p.shape);
        assert!(
            (sum - want).abs() < MICROMETRE,
            "{name}, piece {i}: {sum} of {want}"
        );
        if let SectionShape::Line { a, b } = p.shape {
            let line = [Zr::new(a.z, -a.r), Zr::new(b.z, -b.r)];
            for q in mine.iter().flatten() {
                assert!(distance(*q, &line) < MICROMETRE, "{name}, piece {i}");
            }
        }
    }
}

// Reference: the exact section (gate of phase D1 in docs/plans/drawing-export.md): of the
// Open CASCADE parts, and of every part of the bench corpus, whose sections are constructed.
#[test]
fn every_piece_of_the_section_is_drawn_exactly_once() {
    let half = shown(Representation::HalfSection);
    for (step, _) in PARTS {
        let s = step_section(step);
        let (d, v) = draw(&s, &half);
        every_piece_once(&s, &d, &v, step);
    }
    let mut bored = 0;
    let mut count = 0;
    for p in &Corpus::builtin().profiles {
        for seed in p.seed_start..p.seed_start + p.count {
            let part = generate(seed, &p.generator);
            let s = polygon(&part.section);
            let name = format!("{} {seed}", p.name);
            let (d, v) = draw(&s, &half);
            every_piece_once(&s, &d, &v, &name);
            // a part with a bore is cut without being asked
            let (_, v) = draw(&s, &ViewOptions::default());
            let cut = v.representation == Representation::HalfSection;
            assert_eq!(cut, !part.inner.is_empty(), "{name}");
            bored += usize::from(cut);
            count += 1;
        }
    }
    assert!(count > 100 && bored > 20, "{bored} of {count}");
}

// Reference: closed form. A groove R2 about a point 1 mm under the surface of the shaft is an
// arc of 240°; between its lips, √3 mm to each side of the middle, 120° of it are seen, the
// rest lies under them. In the cut all of it is seen.
#[test]
fn what_lies_under_the_lips_of_a_groove_is_hidden() {
    let w = 3f64.sqrt();
    let mut s = polygon(&[
        Zr::new(0.0, 0.0),
        Zr::new(0.0, 16.0),
        Zr::new(-12.0 + w, 16.0),
        Zr::new(-12.0 - w, 16.0),
        Zr::new(-30.0, 16.0),
        Zr::new(-30.0, 0.0),
    ]);
    s.pieces[2].shape = SectionShape::Arc {
        a: Zr::new(-12.0 + w, 16.0),
        b: Zr::new(-12.0 - w, 16.0),
        centre: Zr::new(-12.0, 15.0),
        radius: 2.0,
        ccw: false,
    };
    let sum = |d: &Drawing, v: &View, role: Role, up: bool| -> f64 {
        d.elements
            .iter()
            .filter(|e| e.role == role)
            .map(|e| {
                polyline(&e.shape)
                    .into_iter()
                    .map(|p| v.part(p))
                    .collect::<Vec<_>>()
            })
            .filter(|l| (l[0].r > 0.0) == up)
            .map(|l| length(&l))
            .sum()
    };
    let third = 2.0 * std::f64::consts::TAU / 3.0;
    let (seen, under) = (Role::Outline { piece: 2 }, Role::HiddenOutline { piece: 2 });
    let (d, v) = draw(&s, &shown(Representation::OutsideWithHidden));
    for up in [true, false] {
        assert!((sum(&d, &v, seen, up) - third).abs() < MICROMETRE);
        assert!((sum(&d, &v, under, up) - third).abs() < MICROMETRE);
    }
    let (d, v) = draw(&s, &shown(Representation::HalfSection));
    assert!((sum(&d, &v, seen, true) - third).abs() < MICROMETRE);
    assert!((sum(&d, &v, seen, false) - 2.0 * third).abs() < MICROMETRE);
    every_piece_once(&s, &d, &v, "groove");
}

/// Area of the section by the shoelace formula, closed along the axis.
fn area(points: &[Zr]) -> f64 {
    let n = points.len();
    let sum: f64 = (0..n).map(|i| points[i].cross(points[(i + 1) % n])).sum();
    0.5 * sum.abs()
}

// Reference: closed form. Lines `p` apart that fill a face of area A have a length of A/p
// together; every line lies in the face. ISO 128-2:2022 §6.1: at least 0,7 mm apart.
#[test]
fn the_hatching_fills_the_cut_and_nothing_else() {
    for p in Corpus::builtin().profiles.iter().filter(|p| p.ci) {
        for seed in p.seed_start..p.seed_start + p.count {
            let part = generate(seed, &p.generator);
            let (d, v) = draw(&polygon(&part.section), &shown(Representation::HalfSection));
            let k = v.scale.factor();
            let mut total = 0.0;
            let mut places = Vec::new();
            for e in d.elements.iter().filter(|e| e.role == Role::Hatching) {
                let Shape::Line { a, b } = e.shape else {
                    panic!("{e:?}")
                };
                total += (b.0 - a.0).hypot(b.1 - a.1);
                places.push((a.1 - a.0) / std::f64::consts::SQRT_2);
                let m = v.part((0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1)));
                assert!(
                    inside(&part.section, Zr::new(m.z, -m.r)),
                    "seed {seed}: {m:?}"
                );
            }
            places.sort_by(f64::total_cmp);
            places.dedup_by(|b, a| *b - *a < 1e-6);
            let pitch = places
                .windows(2)
                .map(|w| w[1] - w[0])
                .fold(f64::INFINITY, f64::min);
            assert!(pitch >= 0.7, "seed {seed}: {pitch}");
            let want = area(&part.section) * k * k / pitch;
            assert!(
                (total / want - 1.0).abs() < 0.05,
                "seed {seed}: {total} of {want}"
            );
        }
    }
}

fn inside(polygon: &[Zr], p: Zr) -> bool {
    let n = polygon.len();
    (0..n)
        .filter(|i| {
            let (a, b) = (polygon[*i], polygon[(*i + 1) % n]);
            (a.z > p.z) != (b.z > p.z) && p.r < a.r + (b.r - a.r) * (p.z - a.z) / (b.z - a.z)
        })
        .count()
        % 2
        == 1
}

/// A bolt M12 with its thread over the front 20 mm, chamfered, and a nut thread M10 in a bore.
fn threaded(modelled_minor: bool) -> (ExactSection, Vec<Thread>) {
    let bolt = MetricThread::new(12.0, 1.75, false);
    let nut = MetricThread::new(10.0, 1.5, true);
    let bore = if modelled_minor {
        0.5 * nut.minor_diameter()
    } else {
        5.0
    };
    let s = polygon(&[
        Zr::new(0.0, 0.0),
        Zr::new(0.0, 4.5),
        Zr::new(-1.5, 6.0),
        Zr::new(-30.0, 6.0),
        Zr::new(-30.0, 10.0),
        Zr::new(-55.0, 10.0),
        Zr::new(-55.0, bore),
        Zr::new(-38.0, bore),
        Zr::new(-38.0, 0.0),
    ]);
    let threads = vec![
        Thread {
            side: ThreadSide::External,
            major: 12.0,
            minor: bolt.minor_diameter(),
            z: [0.0, -20.0],
        },
        Thread {
            side: ThreadSide::Internal,
            major: 10.0,
            minor: nut.minor_diameter(),
            z: [-55.0, -42.0],
        },
    ];
    (s, threads)
}

// Reference: ISO 6410-1:1993 §3.2.1 (crest wide, root narrow, their distance the depth of the
// thread but at least two wide lines and 0,7 mm), §3.2.4 (hatched to the crest), §3.2.5 (its
// end a wide line up to the major diameter), whichever of the two the model has.
#[test]
fn threads_are_drawn_as_iso_6410_1_asks() {
    for modelled_minor in [true, false] {
        for scale in [Scale::new(1, 1), Scale::new(5, 1)] {
            let (s, threads) = threaded(modelled_minor);
            let options = ViewOptions {
                threads: threads.clone(),
                scale: Some(scale),
                ..ViewOptions::default()
            };
            let mut d = SheetSize::A3.blank();
            let v = d.main_view(&s, &options).unwrap();
            assert_eq!(v.representation, Representation::HalfSection);
            let k = scale.factor();
            let level = |z: f64, below: bool, narrow: bool| -> Vec<f64> {
                let mut r: Vec<f64> = d
                    .elements
                    .iter()
                    .filter(|e| (e.stroke.width < 0.3) == narrow)
                    .filter(|e| visible(e.role) || threaded_line(e.role))
                    .filter_map(|e| match e.shape {
                        Shape::Line { a, b } if (a.1 - b.1).abs() < 1e-9 => {
                            let (a, b) = (v.part(a), v.part(b));
                            let on = a.z.min(b.z) < z && z < a.z.max(b.z);
                            (on && (a.r < 0.0) == below && a.r != 0.0).then_some(a.r.abs())
                        }
                        _ => None,
                    })
                    .collect();
                r.sort_by(f64::total_cmp);
                r
            };
            let least = 1f64.max(0.7) / k; // two lines of 0.5 mm

            // the bolt, seen and cut
            for below in [false, true] {
                let (crest, root) = (level(-10.0, below, false), level(-10.0, below, true));
                assert_eq!((crest.len(), root.len()), (1, 1));
                assert!((crest[0] - 6.0).abs() < 1e-9);
                let depth = 0.5 * (threads[0].major - threads[0].minor);
                assert!((crest[0] - root[0] - depth.max(least)).abs() < 1e-9);
            }
            // the nut, in the cut only
            assert!(level(-50.0, false, true).is_empty());
            let (wide, root) = (level(-50.0, true, false), level(-50.0, true, true));
            assert_eq!((wide.len(), root.len()), (2, 1), "{wide:?}");
            assert!((wide[1] - 10.0).abs() < 1e-9);
            let depth = 0.5 * (threads[1].major - threads[1].minor);
            assert!((root[0] - wide[0] - depth.max(least)).abs() < 1e-9);
            let modelled = if modelled_minor { wide[0] } else { root[0] };
            let bore = if modelled_minor {
                0.5 * threads[1].minor
            } else {
                5.0
            };
            assert!((modelled - bore).abs() < 1e-9);

            // hatched to the crest: lines end there, none beyond
            let ends: Vec<Zr> = d
                .elements
                .iter()
                .filter(|e| e.role == Role::Hatching)
                .flat_map(|e| polyline(&e.shape))
                .map(|p| v.part(p))
                .filter(|p| p.z < -42.0)
                .collect();
            let nearest = ends.iter().map(|p| -p.r).fold(f64::INFINITY, f64::min);
            assert!((nearest - wide[0]).abs() < 1e-6, "{nearest} {}", wide[0]);

            // the end of each thread
            let limits: Vec<(Zr, Zr)> = d
                .elements
                .iter()
                .filter(|e| e.role == Role::ThreadLimit && e.stroke.width > 0.4)
                .map(|e| {
                    let l = polyline(&e.shape);
                    (v.part(l[0]), v.part(l[1]))
                })
                .collect();
            let far = |z: f64, below: bool| {
                limits
                    .iter()
                    .filter(|l| (l.0.z - z).abs() < 1e-9 && (l.0.r + l.1.r < 0.0) == below)
                    .flat_map(|l| [l.0.r.abs(), l.1.r.abs()])
                    .fold(0.0, f64::max)
            };
            assert!((far(-20.0, false) - 6.0).abs() < 1e-9);
            assert!((far(-20.0, true) - 6.0).abs() < 1e-9);
            assert!((far(-42.0, true) - root[0]).abs() < 1e-9);
            assert!(far(-42.0, false) == 0.0);
            // at the front face the chamfer leaves nothing to end
            assert!(limits.iter().all(|l| l.0.z < -1.0), "{limits:?}");
        }
    }
}

// Reference: geometry of the chamfer: the root (r = 6 - depth) leaves the 45° chamfer from
// (0, 4.5) at z = root - 4.5 before the front face; with a chamfer deeper than the thread it
// stops there.
#[test]
fn the_root_of_a_thread_ends_on_its_chamfer() {
    let (s, threads) = threaded(true);
    let options = ViewOptions {
        threads,
        scale: Some(Scale::new(5, 1)),
        ..ViewOptions::default()
    };
    let (d, v) = draw(&s, &options);
    let front = on_part(&d, &v, |r| r == Role::ThreadRoot)
        .iter()
        .filter(|l| l[0].r > 0.0)
        .flat_map(|l| [l[0], l[1]])
        .max_by(|a, b| a.z.total_cmp(&b.z))
        .unwrap();
    let depth = 0.625 * 0.75_f64.sqrt() * 1.75;
    assert!((front.r - (6.0 - depth)).abs() < 1e-6, "{front:?}");
    assert!((front.z + (front.r - 4.5)).abs() < 1e-6, "{front:?}");
}

// Reference: ISO 5457 drawing space and ISO 5455 series: the part lies in the space over the
// title block with the clearance around it, and the next larger scale would not.
#[test]
fn the_scale_is_the_largest_that_fits() {
    let s = step_section(PARTS[0].0); // Ø30 × 60
    for (sheet, scale) in [
        // 180 - 40 = 140 mm wide: 2:1 takes 120
        (SheetSize::A4, "2:1"),
        // 390 - 40 = 350 mm wide, 277 - 49 - 40 = 188 high: 5:1 takes 300 × 150
        (SheetSize::A3, "5:1"),
        // 1159 - 40 wide, 821 - 49 - 40 = 732 high: 10:1 takes 600 × 300, 20:1 is 1200 wide
        (SheetSize::A0, "10:1"),
    ] {
        let mut d = sheet.blank();
        let v = d.main_view(&s, &ViewOptions::default()).unwrap();
        assert_eq!(v.scale.to_string(), scale, "{sheet:?}");
        let ((x0, y0), (x1, y1)) = sheet.drawing_space();
        for e in d.elements.iter().filter(|e| visible(e.role)) {
            for p in polyline(&e.shape) {
                assert!(p.0 >= x0 + 20.0 - 1e-9 && p.0 <= x1 - 20.0 + 1e-9);
                assert!(p.1 >= y0 + 49.0 + 20.0 - 1e-9 && p.1 <= y1 - 20.0 + 1e-9);
            }
        }
    }
    let too_large = ViewOptions {
        scale: Some(Scale::new(20, 1)),
        ..ViewOptions::default()
    };
    let err = SheetSize::A4.blank().main_view(&s, &too_large);
    assert_eq!(err, Err(ViewError::ScaleTooLarge(Scale::new(20, 1))));
}

// No outside reference: what cannot be drawn is refused or named, never drawn wrong.
#[test]
fn what_cannot_be_drawn_is_said() {
    let mut d = SheetSize::A4.blank();
    let none = d.main_view(&ExactSection::default(), &ViewOptions::default());
    assert_eq!(none, Err(ViewError::NoSection));

    let mut open = polygon(&[
        Zr::new(0.0, 0.0),
        Zr::new(0.0, 5.0),
        Zr::new(-20.0, 5.0),
        Zr::new(-20.0, 0.0),
    ]);
    open.pieces.remove(1);
    let err = d.main_view(&open, &ViewOptions::default());
    assert!(
        matches!(err, Err(ViewError::Open { r, .. }) if r == 5.0),
        "{err:?}"
    );

    let (s, mut threads) = threaded(true);
    threads[1].major = 16.0;
    threads[1].minor = 14.0;
    let options = ViewOptions {
        threads,
        ..ViewOptions::default()
    };
    assert_eq!(d.main_view(&s, &options), Err(ViewError::NoThread(1)));

    // the hole across this shaft is not turned
    let s = step_section("step/drilled_shoulder_occt.step");
    assert!(!s.not_of_revolution.is_empty());
    match d.main_view(&s, &ViewOptions::default()) {
        Ok(v) => assert_eq!(v.not_drawn, s.not_of_revolution),
        Err(e) => assert!(matches!(e, ViewError::Open { .. }), "{e:?}"),
    }
}
