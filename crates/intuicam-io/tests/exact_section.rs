//! Exact turning section from the analytic B-rep faces of a STEP file
//! (`intuicam_geom::exact::exact_section`), checked on parts revolved in the solidcore
//! kernel, written as AP242 and read back.

use std::f64::consts::PI;

use intuicam_cam::samples::collar_shaft_section;
use intuicam_geom::exact::{
    exact_section, ExactFace, ExactSection, ExactSurface, PartAxis, SectionShape,
};
use intuicam_geom::lathe::Zr;
use intuicam_io::{read_step, StepOptions};
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_step::write::product::{bodies, ExportBody, Header};

const Z_AXIS: PartAxis = PartAxis {
    origin: [0.0; 3],
    direction: [0.0, 0.0, 1.0],
};

/// (z, r) ↦ (r, 0, z): the drawing plane of the revolve fixtures.
fn p3(z: f64, r: f64) -> [f64; 3] {
    [r, 0.0, z]
}

fn line(a: (f64, f64), b: (f64, f64)) -> Curve {
    Curve::Line {
        start: p3(a.0, a.1),
        end: p3(b.0, b.1),
    }
}

/// Revolves `curves` about world z, returns the STEP text and the kernel's exact volume.
fn step_of(curves: &[Curve]) -> (String, f64) {
    let body = revolve(curves, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false).expect("revolve");
    let volume = body.volume(1e-9).expect("kernel volume");
    let (record, _) = body.to_record().expect("record");
    let text = bodies(
        vec![ExportBody {
            name: "part".into(),
            record: &record,
            color: None,
            faces: vec![],
            layer: String::new(),
            material: None,
        }],
        &Header {
            file_name: "part.step".into(),
            preprocessor_version: "intuicam-io test".into(),
            ..Header::default()
        },
    )
    .expect("write");
    (text, volume)
}

fn read_faces(text: &str) -> Vec<ExactFace> {
    let m = read_step(text, &StepOptions::default()).expect("read");
    assert_eq!(m.bodies.len(), 1, "{:?}", m.failures);
    m.bodies[0]
        .analytic_faces
        .iter()
        .filter_map(|f| f.to_exact())
        .collect()
}

fn collar_curves() -> Vec<Curve> {
    let s = collar_shaft_section();
    let n = s.len();
    (0..n)
        .map(|i| (s[i], s[(i + 1) % n]))
        .filter(|(a, b)| a.r > 0.0 || b.r > 0.0)
        .map(|(a, b)| line((a.z, a.r), (b.z, b.r)))
        .collect()
}

fn ends(s: &SectionShape) -> (Zr, Zr) {
    match *s {
        SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => (a, b),
    }
}

fn same(p: Zr, q: Zr) -> bool {
    (p.z - q.z).abs() < 1e-9 && (p.r - q.r).abs() < 1e-9
}

/// `∮ r² dz` along the pieces chained into one closed loop (the axis closes it, r = 0
/// there), taken as absolute value: `V = π |∮ r² dz|` (Green's theorem on the meridian).
fn volume_of(sec: &ExactSection) -> f64 {
    let mut left: Vec<_> = sec.pieces.iter().map(|p| p.shape).collect();
    let mut total = 0.0;
    let mut cur = ends(&left[0]).0;
    while !left.is_empty() {
        // continue from `cur`; across the axis take any piece that touches it
        let pick = left
            .iter()
            .position(|s| same(ends(s).0, cur) || same(ends(s).1, cur))
            .or_else(|| {
                left.iter()
                    .position(|s| ends(s).0.r < 1e-9 || ends(s).1.r < 1e-9)
            })
            .expect("closed section");
        let s = left.remove(pick);
        let (a, b) = ends(&s);
        let forward = same(a, cur) || (cur.r < 1e-9 && a.r < 1e-9 && !same(b, cur));
        let s = if forward { s } else { reversed(s) };
        total += r2dz(&s);
        cur = ends(&s).1;
    }
    PI * total.abs()
}

fn reversed(s: SectionShape) -> SectionShape {
    match s {
        SectionShape::Line { a, b } => SectionShape::Line { a: b, b: a },
        SectionShape::Arc {
            a,
            b,
            centre,
            radius,
            ccw,
        } => SectionShape::Arc {
            a: b,
            b: a,
            centre,
            radius,
            ccw: !ccw,
        },
    }
}

fn r2dz(s: &SectionShape) -> f64 {
    match *s {
        SectionShape::Line { a, b } => (b.z - a.z) * (a.r * a.r + a.r * b.r + b.r * b.r) / 3.0,
        SectionShape::Arc {
            a,
            b,
            centre,
            radius: rad,
            ccw,
        } => {
            // z = cz + R cos t, r = cr + R sin t: ∫ r² dz = -R ∫ (cr + R sin t)² sin t dt
            let ang = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
            let mut d = ang(b) - ang(a);
            if ccw {
                d = d.rem_euclid(2.0 * PI);
            } else {
                d = -((-d).rem_euclid(2.0 * PI));
            }
            let t0 = ang(a);
            let t1 = t0 + d;
            let f = |t: f64| {
                let s1 = -t.cos();
                let s2 = t / 2.0 - (2.0 * t).sin() / 4.0;
                let s3 = -t.cos() + t.cos().powi(3) / 3.0;
                -rad * (centre.r * centre.r * s1 + 2.0 * centre.r * rad * s2 + rad * rad * s3)
            };
            f(t1) - f(t0)
        }
    }
}

// Reference: the analytic drawing section `collar_shaft_section()` the STEP body was revolved
// from (Ø30/Ø20/Ø17/Ø12, 1×45° chamfer, 118° drill point): every non-axis drawing edge is
// matched by exactly one piece, endpoints within 1e-9 mm; ISO 10303-42 plane,
// cylindrical_surface, conical_surface.
#[test]
fn collar_shaft_pieces_are_the_drawing_edges() {
    let faces = read_faces(&step_of(&collar_curves()).0);
    let sec = exact_section(&faces, Z_AXIS);
    assert!(
        sec.not_of_revolution.is_empty(),
        "{:?}",
        sec.not_of_revolution
    );
    let s = collar_shaft_section();
    let n = s.len();
    let edges: Vec<(Zr, Zr)> = (0..n)
        .map(|i| (s[i], s[(i + 1) % n]))
        .filter(|(a, b)| a.r > 0.0 || b.r > 0.0)
        .collect();
    assert_eq!(sec.pieces.len(), edges.len(), "{:?}", sec.pieces);
    for (a, b) in edges {
        let hits = sec
            .pieces
            .iter()
            .filter(|p| {
                let (pa, pb) = ends(&p.shape);
                matches!(p.shape, SectionShape::Line { .. })
                    && ((same(pa, a) && same(pb, b)) || (same(pa, b) && same(pb, a)))
            })
            .count();
        assert_eq!(hits, 1, "drawing edge {a:?} -> {b:?}");
    }
    let mut idx: Vec<usize> = sec.pieces.iter().map(|p| p.face_index).collect();
    idx.sort_unstable();
    idx.dedup();
    assert_eq!(idx.len(), sec.pieces.len(), "each piece has its own face");
}

// Reference: Pappus' centroid theorem (V = 2π·∫r dA, here as the Green's-theorem boundary
// integral π|∮ r² dz|) on the drawing section, and solidcore's exact B-rep volume
// (`Body::volume`) of the revolved body.
#[test]
fn collar_shaft_section_volume_is_pappus_and_kernel() {
    let (text, kernel_v) = step_of(&collar_curves());
    let sec = exact_section(&read_faces(&text), Z_AXIS);
    let v = volume_of(&sec);
    // closed form: ∫ r dA of the drawing polygon
    let s = collar_shaft_section();
    let n = s.len();
    let pappus: f64 = 2.0
        * PI
        * (0..n)
            .map(|i| {
                let (a, b) = (s[i], s[(i + 1) % n]);
                (a.z * b.r - b.z * a.r) * (a.r + b.r) / 6.0
            })
            .sum::<f64>()
            .abs();
    assert!((v - pappus).abs() < 1e-9 * pappus, "{v} vs Pappus {pappus}");
    assert!(
        (v - kernel_v).abs() < 1e-6 * kernel_v,
        "{v} vs kernel {kernel_v}"
    );
}

// Reference: closed form for a revolved quarter-circle fillet. Section: disc face z = 0 up to
// r = 8, convex fillet R2 about (z, r) = (-2, 8) (ISO 10303-42 toroidal_surface: major
// radius 8, minor radius 2), Ø20 cylinder to z = -20. Volume by Pappus: cylinder
// π·10²·18, Ø16 core 2 mm long, quarter disc of area π with centroid r = 8 + 4R/3π.
#[test]
fn fillet_is_a_torus_arc_with_exact_centre_and_radius() {
    // arc about +y, reference +z: angle θ points along cos θ·z + sin θ·x, so θ = 0 is the
    // face edge (0, 8) and θ = π/2 the cylinder edge (-2, 10)
    let curves = vec![
        line((0.0, 0.0), (0.0, 8.0)),
        Curve::Arc {
            center: p3(-2.0, 8.0),
            axis: [0.0, 1.0, 0.0],
            reference: [0.0, 0.0, 1.0],
            radius: 2.0,
            start: 0.0,
            end: PI / 2.0,
        },
        line((-2.0, 10.0), (-20.0, 10.0)),
        line((-20.0, 10.0), (-20.0, 0.0)),
    ];
    let (text, kernel_v) = step_of(&curves);
    let faces = read_faces(&text);
    let sec = exact_section(&faces, Z_AXIS);
    assert!(
        sec.not_of_revolution.is_empty(),
        "{:?}",
        sec.not_of_revolution
    );
    let arcs: Vec<_> = sec
        .pieces
        .iter()
        .filter(|p| matches!(p.shape, SectionShape::Arc { .. }))
        .collect();
    assert_eq!(arcs.len(), 1, "{:?}", sec.pieces);
    let SectionShape::Arc {
        a,
        b,
        centre,
        radius,
        ..
    } = arcs[0].shape
    else {
        unreachable!()
    };
    assert!(same(centre, Zr::new(-2.0, 8.0)), "{centre:?}");
    assert!((radius - 2.0).abs() < 1e-9);
    let ends_ok = (same(a, Zr::new(-2.0, 10.0)) && same(b, Zr::new(0.0, 8.0)))
        || (same(b, Zr::new(-2.0, 10.0)) && same(a, Zr::new(0.0, 8.0)));
    assert!(ends_ok, "{a:?} {b:?}");
    // it is the quarter (convex) arc, not the other three quarters
    let SectionShape::Arc { ccw, .. } = arcs[0].shape else {
        unreachable!()
    };
    let (from, to) = (a, b);
    let quarter_ccw = same(from, Zr::new(0.0, 8.0)) && same(to, Zr::new(-2.0, 10.0));
    assert_eq!(ccw, quarter_ccw);
    // exact volume: cylinder + fillet body (Pappus on the closed section)
    let v = volume_of(&sec);
    assert!((v - kernel_v).abs() < 1e-6 * kernel_v, "{v} vs {kernel_v}");
    // closed form: cylinder π10²·18 + revolved (rectangle 2×8 + quarter disc R2 at r = 8 + 4R/3π... )
    let rect = PI * 10.0 * 10.0 * 18.0;
    let quarter_disc_area = PI * 4.0 / 4.0;
    let centroid_r = 8.0 + 4.0 * 2.0 / (3.0 * PI);
    // the head region z ∈ [-2, 0]: Ø16 core (rect 2 × 8) + quarter disc beyond r = 8
    let head = PI * 64.0 * 2.0 + 2.0 * PI * centroid_r * quarter_disc_area;
    let closed = rect + head;
    assert!(
        (v - closed).abs() < 1e-9 * closed,
        "{v} vs closed form {closed}"
    );
}

// Reference: closed form for a hemispherical end (ISO 10303-42 spherical_surface): sphere
// R10 centred on the axis at z = -5; the Pappus volume is the cylinder π·10²·15 plus the
// hemisphere 2/3·π·10³.
#[test]
fn hemispherical_end_is_a_sphere_arc_about_the_axis() {
    let curves = vec![
        line((-20.0, 0.0), (-20.0, 10.0)),
        line((-20.0, 10.0), (-5.0, 10.0)),
        Curve::Arc {
            center: p3(-5.0, 0.0),
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 10.0,
            start: 0.0,
            end: PI / 2.0,
        },
    ];
    let (text, kernel_v) = step_of(&curves);
    let sec = exact_section(&read_faces(&text), Z_AXIS);
    assert!(
        sec.not_of_revolution.is_empty(),
        "{:?}",
        sec.not_of_revolution
    );
    let arc = sec
        .pieces
        .iter()
        .find_map(|p| match p.shape {
            SectionShape::Arc {
                centre,
                radius,
                a,
                b,
                ..
            } => Some((centre, radius, a, b)),
            SectionShape::Line { .. } => None,
        })
        .expect("sphere arc");
    assert!(same(arc.0, Zr::new(-5.0, 0.0)), "{:?}", arc.0);
    assert!((arc.1 - 10.0).abs() < 1e-9);
    let pole = Zr::new(5.0, 0.0);
    let rim = Zr::new(-5.0, 10.0);
    assert!((same(arc.2, pole) && same(arc.3, rim)) || (same(arc.3, pole) && same(arc.2, rim)));
    let closed = PI * 100.0 * 15.0 + 2.0 / 3.0 * PI * 1000.0;
    let v = volume_of(&sec);
    assert!((v - closed).abs() < 1e-9 * closed, "{v} vs {closed}");
    assert!((v - kernel_v).abs() < 1e-6 * kernel_v);
}

// Reference: ISO 10303-42 defines a surface of revolution by its axis; a face whose surface
// axis is not the part axis is no surface of revolution about it. The collar shaft read
// against an axis shifted 1 mm sideways: its cylinders and cones are no longer coaxial.
#[test]
fn faces_not_coaxial_with_the_part_axis_are_reported() {
    let faces = read_faces(&step_of(&collar_curves()).0);
    let shifted = PartAxis {
        origin: [1.0, 0.0, 0.0],
        direction: [0.0, 0.0, 1.0],
    };
    let sec = exact_section(&faces, shifted);
    let round: Vec<usize> = faces
        .iter()
        .filter(|f| !matches!(f.surface, ExactSurface::Plane { .. }))
        .map(|f| f.face_index)
        .collect();
    assert!(!round.is_empty());
    for i in &round {
        assert!(sec.not_of_revolution.contains(i), "face {i}");
    }
    assert!(sec.pieces.iter().all(|p| !round.contains(&p.face_index)));
}

// Reference: a flat on a cylinder (or any box face) is a `plane` whose normal is
// perpendicular to the spindle (ISO 10303-42 plane); its section is not a radial line.
// Hand-built face: no outside reference beyond the definition.
#[test]
fn flat_parallel_to_the_axis_is_not_of_revolution() {
    let flat = ExactFace {
        face_index: 7,
        surface: ExactSurface::Plane {
            origin: [9.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
        vertices: vec![[9.0, -3.0, -5.0], [9.0, 3.0, -5.0], [9.0, 3.0, -15.0]],
        body: 0,
        interior: None,
    };
    let sec = exact_section(&[flat], Z_AXIS);
    assert!(sec.pieces.is_empty());
    assert_eq!(sec.not_of_revolution, vec![7]);
}

/// One OCC section edge: kind, endpoints, and for circles centre and radius.
struct OcctEdge {
    circle: bool,
    a: Zr,
    b: Zr,
    centre: Zr,
    radius: f64,
}

fn zr_of(v: &serde_json::Value) -> Zr {
    Zr::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
}

fn occt_edges(json: &str) -> Vec<OcctEdge> {
    let j: serde_json::Value = serde_json::from_str(json).expect("json");
    // the recorded frame is the one `Z_AXIS` names: origin 0, direction +z
    assert_eq!(j["axis"]["origin"], serde_json::json!([0.0, 0.0, 0.0]));
    assert_eq!(j["axis"]["direction"], serde_json::json!([0.0, 0.0, 1.0]));
    j["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let circle = e["kind"] == "circle";
            OcctEdge {
                circle,
                a: zr_of(&e["a"]),
                b: zr_of(&e["b"]),
                centre: if circle {
                    zr_of(&e["centre"])
                } else {
                    Zr::new(0.0, 0.0)
                },
                radius: e.get("radius").and_then(|r| r.as_f64()).unwrap_or(0.0),
            }
        })
        .collect()
}

fn near(p: Zr, q: Zr) -> bool {
    (p.z - q.z).abs() < 1e-6 && (p.r - q.r).abs() < 1e-6
}

fn occt_matches(e: &OcctEdge, s: &SectionShape) -> bool {
    let (a, b) = ends(s);
    let ends_ok = (near(a, e.a) && near(b, e.b)) || (near(a, e.b) && near(b, e.a));
    match *s {
        SectionShape::Line { .. } => !e.circle && ends_ok,
        SectionShape::Arc { centre, radius, .. } => {
            e.circle && ends_ok && near(centre, e.centre) && (radius - e.radius).abs() < 1e-6
        }
    }
}

/// Every Open CASCADE section edge has exactly one matching piece and vice versa. Edges and
/// pieces lying on the axis (r = 0 at both ends) would be excluded from both sides; none of
/// the recorded files has one (the drill cone ends at the axis in a point only).
fn check_against_occt(step: &str, json: &str) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/step");
    let text = std::fs::read_to_string(root.join(step)).expect("step");
    let json = std::fs::read_to_string(root.join(json)).expect("json");
    let sec = exact_section(&read_faces(&text), Z_AXIS);
    assert!(
        sec.not_of_revolution.is_empty(),
        "{:?}",
        sec.not_of_revolution
    );
    let off_axis = |a: Zr, b: Zr| a.r.abs() > 1e-9 || b.r.abs() > 1e-9;
    let edges: Vec<OcctEdge> = occt_edges(&json)
        .into_iter()
        .filter(|e| off_axis(e.a, e.b))
        .collect();
    let pieces: Vec<&SectionShape> = sec
        .pieces
        .iter()
        .map(|p| &p.shape)
        .filter(|s| {
            let (a, b) = ends(s);
            off_axis(a, b)
        })
        .collect();
    assert_eq!(edges.len(), pieces.len(), "{pieces:?}");
    for (i, e) in edges.iter().enumerate() {
        let n = pieces.iter().filter(|s| occt_matches(e, s)).count();
        assert_eq!(n, 1, "OCC edge {i}: {:?} -> {:?}", e.a, e.b);
    }
    for s in &pieces {
        let n = edges.iter().filter(|e| occt_matches(e, s)).count();
        assert_eq!(n, 1, "piece {s:?}");
    }
}

// Reference: Open CASCADE 8.0 (cadquery-ocp 8.0.1.1) `BRepAlgoAPI_Section` of the STEP solid
// with a half-plane through its axis, recorded by tests/reference/step/occt_section.py in
// tests/reference/step/collar_shaft_section_occt.json (12 lines).
#[test]
fn collar_shaft_section_matches_open_cascade() {
    check_against_occt(
        "collar_shaft_fits_occt.step",
        "collar_shaft_section_occt.json",
    );
}

// Reference: as above, on an Open CASCADE-built fillet part (write_fillet.py): the torus arc
// R2 about (z, r) = (-2, 8) is a `circle` edge, the rest lines;
// tests/reference/step/fillet_head_section_occt.json.
#[test]
fn fillet_head_section_matches_open_cascade() {
    check_against_occt("fillet_head_occt.step", "fillet_head_section_occt.json");
}

/// Reference: closed form, the arcs `write_round_grooves.py` gave Open CASCADE: a ball R6 about
/// (-6, 0), a half-round groove R2 about (-27, 10) and one of 240° about (-36, 9). Each arc's
/// middle lies on the far side of its chord (#595: they came out as bulges).
#[test]
fn arcs_of_half_a_turn_and_more_keep_their_side() {
    let text = include_str!("../../../tests/reference/step/round_grooves_occt.step");
    let section = exact_section(&read_faces(text), Z_AXIS);
    assert!(section.not_of_revolution.is_empty(), "{section:?}");
    let mut arcs: Vec<(Zr, f64, Zr, f64)> = (section.pieces.iter())
        .filter_map(|p| match p.shape {
            SectionShape::Arc {
                a,
                b,
                centre,
                radius,
                ccw,
            } => {
                let at = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
                let (from, to) = if ccw { (at(a), at(b)) } else { (at(b), at(a)) };
                let turn = (to - from).rem_euclid(2.0 * PI);
                let (s, c) = (from + turn / 2.0).sin_cos();
                let middle = Zr::new(centre.z + radius * c, centre.r + radius * s);
                Some((centre, radius, middle, turn.to_degrees()))
            }
            SectionShape::Line { .. } => None,
        })
        .collect();
    arcs.sort_by(|a, b| b.0.z.total_cmp(&a.0.z));
    // the ball runs from its pole at (0, 0) to the neck at r 3, 30° short of the other pole
    let half = 75.0_f64.to_radians();
    let ball = Zr::new(-6.0 + 6.0 * half.cos(), 6.0 * half.sin());
    let expected = [
        (Zr::new(-6.0, 0.0), 6.0, ball, 150.0),
        (Zr::new(-27.0, 10.0), 2.0, Zr::new(-27.0, 8.0), 180.0),
        (Zr::new(-36.0, 9.0), 2.0, Zr::new(-36.0, 7.0), 240.0),
    ];
    assert_eq!(arcs.len(), expected.len(), "{arcs:?}");
    for (got, want) in arcs.iter().zip(expected) {
        assert!((got.0.z - want.0.z).hypot(got.0.r - want.0.r) < 1e-6);
        assert!((got.1 - want.1).abs() < 1e-6, "{got:?}");
        assert!(
            (got.2.z - want.2.z).hypot(got.2.r - want.2.r) < 1e-6,
            "{got:?} against {want:?}"
        );
        assert!((got.3 - want.3).abs() < 1e-4, "{got:?}");
    }
}
