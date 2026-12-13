//! Exact section of faces that are a `SURFACE_OF_REVOLUTION` of a B-spline (ISO 10303-42
//! `surface_of_revolution`), read from parts Open CASCADE built and wrote
//! (`tests/reference/step/write_revolved.py`, sections in `*_section_occt.json`).

use intuicam_geom::exact::{
    exact_section, ExactFace, ExactSurface, Generatrix, PartAxis, SectionShape, MERIDIAN_CHORD,
};
use intuicam_geom::lathe::{point_segment_distance, Zr};
use intuicam_io::{read_step, StepOptions};

const Z_AXIS: PartAxis = PartAxis {
    origin: [0.0; 3],
    direction: [0.0, 0.0, 1.0],
};

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/step")
}

fn faces(step: &str) -> Vec<ExactFace> {
    let text = std::fs::read_to_string(root().join(step)).expect("step");
    let m = read_step(&text, &StepOptions::default()).expect("read");
    assert_eq!(m.bodies.len(), 1, "{:?}", m.failures);
    m.bodies[0]
        .analytic_faces
        .iter()
        .filter_map(|f| f.to_exact())
        .collect()
}

fn segments(shapes: &[SectionShape]) -> Vec<(Zr, Zr)> {
    shapes
        .iter()
        .map(|s| match *s {
            SectionShape::Line { a, b } => (a, b),
            SectionShape::Arc { .. } => panic!("no arcs in these parts: {s:?}"),
        })
        .collect()
}

fn dist(p: Zr, segs: &[(Zr, Zr)]) -> f64 {
    segs.iter()
        .map(|&(a, b)| point_segment_distance(p, a, b))
        .fold(f64::INFINITY, f64::min)
}

fn zr(v: &serde_json::Value) -> Zr {
    Zr::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
}

/// The section's pieces, after checking that every face is read and one is a revolution.
fn section(step: &str) -> Vec<(Zr, Zr)> {
    let f = faces(step);
    assert!(
        f.iter()
            .any(|f| matches!(f.surface, ExactSurface::Revolution { .. })),
        "{step}: a surface of revolution"
    );
    let sec = exact_section(&f, Z_AXIS);
    assert!(
        sec.not_of_revolution.is_empty(),
        "{step}: {:?}",
        sec.not_of_revolution
    );
    segments(&sec.pieces.iter().map(|p| p.shape).collect::<Vec<_>>())
}

// Reference: Open CASCADE 8.0 (cadquery-ocp 8.0.1.1) `BRepAlgoAPI_Section` of each solid with
// a half-plane through its axis, recorded by tests/reference/step/occt_section.py: line ends
// and 201 points Open CASCADE evaluates on each B-spline section edge. Every one lies on our
// section within MERIDIAN_CHORD (0.5 µm) plus 1 nm for the file's stored digits.
#[test]
fn revolved_spline_sections_match_open_cascade() {
    for name in ["spline_knob", "poly_spline", "nurbs_ellipse"] {
        let segs = section(&format!("{name}_occt.step"));
        let j: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root().join(format!("{name}_section_occt.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(j["axis"]["direction"], serde_json::json!([0.0, 0.0, 1.0]));
        let mut worst = 0.0f64;
        for e in j["edges"].as_array().unwrap() {
            let mut pts = vec![zr(&e["a"]), zr(&e["b"])];
            if let Some(p) = e["points"].as_array() {
                pts.extend(p.iter().map(zr));
            }
            for p in pts {
                // the axis itself is no piece
                if p.r < 1e-9 && e["kind"] == "line" && zr(&e["a"]).z == zr(&e["b"]).z {
                    continue;
                }
                worst = worst.max(dist(p, &segs));
            }
        }
        assert!(worst <= MERIDIAN_CHORD + 1e-6, "{name}: {worst} mm off");
    }
}

// Reference: the drawing of poly_spline_occt.step (write_revolved.py): the degree-1 B-spline
// through (z, r) (0,8) (-10,8) (-14,12) (-30,12) is three straight segments, so the section is
// exactly those, one chord each, to the file's digits (1e-9 mm).
#[test]
fn degree_one_generatrix_is_its_polyline() {
    let segs = section("poly_spline_occt.step");
    let same = |p: Zr, q: Zr| (p.z - q.z).abs() < 1e-9 && (p.r - q.r).abs() < 1e-9;
    let drawing = [
        (Zr::new(0.0, 8.0), Zr::new(-10.0, 8.0)),
        (Zr::new(-10.0, 8.0), Zr::new(-14.0, 12.0)),
        (Zr::new(-14.0, 12.0), Zr::new(-30.0, 12.0)),
    ];
    for (a, b) in drawing {
        assert_eq!(
            segs.iter()
                .filter(|&&(p, q)| (same(p, a) && same(q, b)) || (same(p, b) && same(q, a)))
                .count(),
            1,
            "{a:?} -> {b:?} in {segs:?}"
        );
    }
}

// Reference: closed form of nurbs_ellipse_occt.step's drawing: the rational B-spline is the
// quarter ellipse about (z, r) = (-4, 7) with semi-axes 4 (z) and 3 (r) from (0, 7) to
// (-4, 10). Every chord end lies on it ((Δz/4)² + (Δr/3)² = 1 to 1e-9) and 2001 points of the
// ellipse's own parametrisation (z, r) = (-4 + 4 cos t, 7 + 3 sin t) lie within
// MERIDIAN_CHORD of the chords.
#[test]
fn rational_generatrix_chords_follow_the_ellipse() {
    let segs = section("nurbs_ellipse_occt.step");
    let on = |p: Zr| ((p.z + 4.0) / 4.0).powi(2) + ((p.r - 7.0) / 3.0).powi(2);
    let arc: Vec<(Zr, Zr)> = segs
        .iter()
        .copied()
        .filter(|(a, b)| (on(*a) - 1.0).abs() < 1e-6 && (on(*b) - 1.0).abs() < 1e-6)
        .collect();
    assert!(arc.len() > 10, "{segs:?}");
    for (a, b) in &arc {
        for p in [a, b] {
            assert!((on(*p) - 1.0).abs() < 1e-9, "{p:?}");
        }
    }
    for i in 0..=2000 {
        let t = std::f64::consts::FRAC_PI_2 * f64::from(i) / 2000.0;
        let p = Zr::new(-4.0 + 4.0 * t.cos(), 7.0 + 3.0 * t.sin());
        assert!(dist(p, &arc) <= MERIDIAN_CHORD + 1e-9, "t = {t}");
    }
}

// Reference: solidcore's own curve evaluator (`solidcore_ops::eval_curve::ExactCurve`, a
// separate implementation) on the swept curve the file holds: our de Boor evaluation of the
// same B-spline / NURBS agrees to 1e-9 mm at 101 parameters.
#[test]
fn generatrix_evaluation_matches_the_kernel() {
    use solidcore_ops::eval_curve::ExactCurve;
    use solidcore_record::brep::{Curve, Surface};
    for name in ["spline_knob", "poly_spline", "nurbs_ellipse"] {
        let text = std::fs::read_to_string(root().join(format!("{name}_occt.step"))).unwrap();
        let breps = intuicam_io::step::read_step_breps(&text).unwrap();
        let mut seen = 0;
        for f in &breps[0].1.faces {
            let Surface::PlacedRevolution { profile, .. } = &f.surface else {
                continue;
            };
            seen += 1;
            let (knots, points) = match profile.as_ref() {
                Curve::Spline { knots, points } => (
                    knots.clone(),
                    points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
                ),
                Curve::RationalSpline { knots, homogeneous } => {
                    (knots.clone(), homogeneous.clone())
                }
                c => panic!("{name}: {c:?}"),
            };
            let (lo, hi) = (knots[0], knots[knots.len() - 1]);
            let g = Generatrix {
                knots,
                points,
                range: [lo, hi],
            };
            let kernel = ExactCurve::new(profile).unwrap();
            for i in 0..=100 {
                let t = lo + (hi - lo) * f64::from(i) / 100.0;
                let ours = g.point(t).unwrap();
                let theirs = kernel.point(t).unwrap();
                let theirs = [theirs.x, theirs.y, theirs.z];
                let d = (0..3)
                    .map(|k| (ours[k] - theirs[k]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(d < 1e-9, "{name} t={t}: {ours:?} vs {theirs:?}");
            }
        }
        assert_eq!(seen, 1, "{name}");
    }
}
