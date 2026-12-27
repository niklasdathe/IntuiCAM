//! Exact B-rep section through the job: STEP faces → analysis → plan → posted program.
//!
//! Parts are Open CASCADE-written STEP files under `tests/reference/step/` (see its
//! SOURCE.md and `*_section_occt.json`, the section Open CASCADE reports for them).

use geo::Contains;
use intuicam_analysis::TurnProfile;
use intuicam_cam::{MoveKind, OperationKind};
use intuicam_geom::exact::{SectionShape, ToleranceCallout, MERIDIAN_CHORD};
use intuicam_geom::lathe::{revolved_volume, Zr};
use intuicam_nc::{read, Dialect, MotionKind};
use intuicam_project::{Job, Project, Settings, FORMAT_VERSION};
use intuicam_tooling::MissingTool;

fn step_job(file: &str) -> Job {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/step");
    let bytes = std::fs::read(root.join(file)).expect("reference step");
    let m = intuicam_io::read_model(file, &bytes).expect("read");
    assert!(!m.faces.is_empty(), "exact faces read from {file}");
    let mut j = Job::new(Settings::default());
    j.set_part_with_faces(file, m.merged(), m.faces.clone());
    j.set_callouts(m.callouts);
    j
}

fn has(poly: &[Zr], z: f64, r: f64, tol: f64) -> bool {
    poly.iter()
        .any(|p| (p.z - z).abs() < tol && (p.r - r).abs() < tol)
}

/// The fillet head in setup coordinates: `(front z of the drawing, mirrored?)`. The
/// drawing has the Ø16 disc face at z = 0, the R2 fillet about (z, r) = (-2, 8), the Ø20
/// cylinder to z = -20. The setup may stand the part either way round (z' = -20 - z).
fn drawing_to_setup(p: &TurnProfile) -> impl Fn(f64) -> f64 {
    let mirrored = !has(&p.outer, 0.0, 8.0, 1e-9);
    move |z| if mirrored { -20.0 - z } else { z }
}

// Reference: Open CASCADE 8.0.1.1 section of tests/reference/step/fillet_head_occt.step,
// recorded in fillet_head_section_occt.json, which is the drawing: line (0,0)-(0,8), circle
// centre (-2, 8) R2 from (0, 8) to (-2, 10), line to (-20, 10), line down to (-20, 0).
#[test]
fn fillet_head_profile_has_the_drawing_corners_and_the_exact_circle() {
    let mut j = step_job("fillet_head_occt.step");
    let a = j.analysis().unwrap().clone();
    assert!(a.exact.is_some(), "exact section used: {:?}", a.warnings);
    let p = &a.profile;
    let zs = drawing_to_setup(p);
    for (z, r) in [
        (0.0, 0.0),
        (0.0, 8.0),
        (-2.0, 10.0),
        (-20.0, 10.0),
        (-20.0, 0.0),
    ] {
        assert!(
            has(&p.outer, zs(z), r, 1e-9),
            "corner ({z}, {r}) in {:?}",
            p.outer
        );
    }
    assert!((p.length - 20.0).abs() < 1e-9 && (p.max_radius - 10.0).abs() < 1e-9);
    // the fillet's points lie on the circle R2 about (zs(-2), 8)
    let c = Zr::new(zs(-2.0), 8.0);
    let on_arc: Vec<&Zr> = p
        .outer
        .iter()
        .filter(|q| {
            (q.z - c.z) * (zs(0.0) - zs(-2.0)).signum() > 1e-6
                && q.r > 8.0 + 1e-6
                && q.r < 10.0 - 1e-6
        })
        .collect();
    assert!(on_arc.len() > 20, "{} arc points", on_arc.len());
    for q in on_arc {
        assert!((q.distance(c) - 2.0).abs() < 5e-4, "{q:?} off the circle");
    }
    // the exact pieces are tied to their faces: one torus arc
    let sec = a.exact.unwrap();
    assert_eq!(
        sec.pieces
            .iter()
            .filter(|p| matches!(p.shape, SectionShape::Arc { .. }))
            .count(),
        1
    );
}

// Reference: closed-form offset of a convex arc: the nose centre of a tool of nose radius rε
// finishing a convex R2 fillet moves on the arc of radius 2 + rε about the fillet's
// centre (tool-radius compensation, ISO 6983-1 G41/G42 geometry); drawing from
// fillet_head_section_occt.json. The feed moves of the finishing pass are checked as points
// on that circle (1 µm), and the posted program read back by intuicam-nc must contain arcs
// about the same centre.
#[test]
fn finishing_path_around_the_fillet_is_the_offset_circle() {
    let mut j = step_job("fillet_head_occt.step");
    let a = j.analysis().unwrap().clone();
    let zs = drawing_to_setup(&a.profile);
    let c = Zr::new(zs(-2.0), 8.0);
    let towards_face = (zs(0.0) - zs(-2.0)).signum();
    let plan = j.plan().unwrap().clone();
    let fin = plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .expect("a finishing pass");
    let rho = 2.0 + fin.nose_radius;
    let mut n = 0;
    for m in &fin.path.moves {
        if !matches!(m.kind, MoveKind::Feed { .. }) {
            continue;
        }
        let strictly_on_arc_span = (m.to.z - c.z) * towards_face > 1e-4
            && m.to.r > 8.0 + 1e-4
            && (m.to.z - c.z) * towards_face < rho - 1e-4;
        if strictly_on_arc_span {
            n += 1;
            assert!(
                (m.to.distance(c) - rho).abs() < 1e-3,
                "{:?} is {:.6} from the centre, expected {rho}",
                m.to,
                m.to.distance(c)
            );
        }
    }
    assert!(n >= 3, "{n} feed points on the offset arc");
    // posted program, read back
    let g = j.program().unwrap().clone();
    // read back in the dialect the machine posts (the default ModuLathe v2: LinuxCNC)
    let dialect = if j.settings.machine.post == "linuxcnc" {
        Dialect::LinuxCnc
    } else {
        Dialect::Fanuc
    };
    let nc = read(&g.text, dialect).expect("read back");
    // The program carries the imaginary tool tip, at (-rε, -rε) from the nose centre for an
    // external tool (intuicam-post docs, LinuxCNC lathe tool orientation 2), so the arc is the
    // offset circle translated by that vector. The post fits arcs to the polyline within
    // `arc_tolerance` (3 µm) and writes 1 µm words, so the bound is the post's own
    // `deviation()`, not 1 µm.
    let tol = j.settings.post.deviation();
    let ctr_tip = Zr::new(c.z - fin.nose_radius, c.r - fin.nose_radius);
    let arcs: Vec<_> = nc
        .motions
        .iter()
        .filter_map(|m| match m.kind {
            MotionKind::Arc { centre, .. } => Some((m, centre)),
            _ => None,
        })
        // the finishing tool's arcs (roughing arcs about the same centre keep an allowance)
        .filter(|(m, ctr)| m.tool == Some(fin.tool_number) && ctr.distance(ctr_tip) < tol)
        .collect();
    assert!(
        !arcs.is_empty(),
        "no arc about {ctr_tip:?} in the posted program"
    );
    for (m, ctr) in arcs {
        assert!(
            (m.to.distance(ctr) - rho).abs() < tol && (m.from.distance(ctr) - rho).abs() < tol,
            "radius {:?}",
            m.to
        );
    }
}

// Reference: closed-form Pappus/frustum volume of the collar-shaft drawing
// (intuicam_cam::samples::collar_shaft_section; the same section as the Open CASCADE file
// collar_shaft_fits_occt.step): chamfer frustum π/3·(9² + 9·10 + 10²), Ø20 cylinders
// 20 + 6 mm, groove Ø17 × 3, collar Ø30 × 30, minus the Ø12 bore 10 deep and its 118° drill
// point cone (height 6 / tan 59°).
#[test]
fn collar_shaft_exact_profile_volume_is_the_closed_form() {
    let mut j = step_job("collar_shaft_fits_occt.step");
    let a = j.analysis().unwrap().clone();
    assert!(a.exact.is_some(), "exact section used: {:?}", a.warnings);
    let pi = std::f64::consts::PI;
    let cone_h = 6.0 / 59f64.to_radians().tan();
    let expected =
        pi * (271.0 / 3.0 + 2000.0 + 600.0 + 3.0 * 8.5 * 8.5 + 6750.0 - 360.0 - 12.0 * cone_h);
    let v = revolved_volume(&a.profile.section());
    assert!(
        (v - expected).abs() / expected < 1e-9,
        "{v} vs closed form {expected}"
    );
}

// Reference: the same closed form, without the bore (Pappus): turned end for end, the bore
// opens at the chuck and this setup leaves it full. A surface of revolution about the
// spindle is turned (ISO 14649-12), so the bore is no "flat, cross hole or keyway" (#433).
#[test]
fn turned_end_for_end_the_exact_section_stands_and_the_back_bore_is_named_once() {
    for exact in [true, false] {
        let mut j = step_job("collar_shaft_fits_occt.step");
        if !exact {
            let mesh = j.part().unwrap().clone();
            j.set_part("mesh only", mesh);
        }
        j.settings.analysis.flip = true;
        let a = j.analysis().unwrap().clone();
        assert_eq!(a.exact.is_some(), exact, "{:?}", a.warnings);
        assert_eq!(a.warnings.len(), 1, "{:?}", a.warnings);
        assert!(a.warnings[0].starts_with("a bore opens at the back"));
        assert!(a.profile.inner.is_empty() && !a.profile.through_bore);
        // the back face ends at the rim of the Ø12 bore
        let rim = a.profile.outer.last().unwrap();
        assert!((rim.z + 60.0).abs() < 1e-6 && (rim.r - 6.0).abs() < 1e-3);
        let full = std::f64::consts::PI * (271.0 / 3.0 + 2600.0 + 3.0 * 8.5 * 8.5 + 6750.0);
        let v = revolved_volume(&a.profile.section());
        let tol = if exact { 1e-9 } else { 1e-3 };
        assert!((v - full).abs() / full < tol, "{v} vs closed form {full}");
    }
}

// Reference: no outside reference for the file format itself (our own JSON); a regression
// test that exact faces and PMI callouts survive a round trip and that a format-1 project,
// written before they existed (literal below), still opens.
#[test]
fn project_keeps_exact_faces_and_callouts_and_opens_the_old_format() {
    let mut j = step_job("collar_shaft_fits_occt.step");
    j.set_callouts(vec![ToleranceCallout {
        size: "diameter".into(),
        nominal: 20.0,
        letter: "h".into(),
        grade: 6,
        limits: None,
        ..Default::default()
    }]);
    let n = j.exact_faces().len();
    let p = j.to_project();
    assert_eq!(p.format, FORMAT_VERSION);
    assert_eq!(p.exact_faces.len(), n);
    let back = Project::from_json(&p.to_json()).unwrap();
    assert_eq!(back, p);
    let k = Job::from_project(back);
    assert_eq!(k.exact_faces(), j.exact_faces());
    assert_eq!(k.callouts(), j.callouts());

    let old = r#"{"format":1,"part_name":"tri","part":{"positions":[[0.0,0.0,0.0],[1.0,0.0,0.0],[0.0,1.0,0.0]],"triangles":[[0,1,2]]}}"#;
    let o = Project::from_json(old).unwrap();
    assert_eq!(o.format, 1);
    assert!(o.exact_faces.is_empty() && o.callouts.is_empty());
    assert_eq!(o.settings, Settings::default());
    let k = Job::from_project(o);
    assert_eq!(k.part().unwrap().positions.len(), 3);
    assert!(k.exact_faces().is_empty());
}

// Reference: regression, mesh-only path: without faces the analysis is exactly `analyze`
// (no exact section, no exact warning).
#[test]
fn without_faces_the_mesh_profile_stands() {
    let mut j = Job::new(Settings::default());
    j.set_part("collar", intuicam_cam::samples::collar_shaft_mesh());
    let a = j.analysis().unwrap();
    assert!(a.exact.is_none());
    assert!(a.warnings.iter().all(|w| !w.contains("exact section")));
}

// Reference: tests/reference/step/collar_shaft_section_occt.json (Open CASCADE 8.0.1.1
// section of the collar shaft): the Ø20 cylinders are z -21..-1 and -30..-24, the Ø12 bore
// z -10..0; CAx-IF PMI linkage puts h6 on the two Ø20 faces and H7 on the bore
// (write_fits.py). The fits resolve to exactly those ranges (a mirrored setup z' = -60 - z).
#[test]
fn linked_fits_apply_to_the_ranges_of_their_faces() {
    use intuicam_cam::FitRequest;
    let mut j = step_job("collar_shaft_fits_occt.step");
    let (fits, left_out, notes) = FitRequest::from_linked_callouts(j.callouts(), j.exact_faces());
    assert!(
        left_out.is_empty() && notes.is_empty(),
        "{left_out:?} {notes:?}"
    );
    assert_eq!(fits.len(), 2, "{fits:?}");
    assert_eq!(fits[0].faces.len(), 2, "h6 on two faces");
    assert_eq!(fits[1].faces.len(), 1, "H7 on the bore");
    let a = j.analysis().unwrap().clone();
    let mirrored = a
        .exact
        .as_ref()
        .unwrap()
        .pieces
        .iter()
        .any(|p| matches!(p.shape, SectionShape::Line { a, b } if a.z > 1e-9 || b.z > 1e-9));
    let zs = |z: f64| if mirrored { -60.0 - z } else { z };
    let um = |lo: f64, hi: f64| {
        let (lo, hi) = (zs(lo).min(zs(hi)), zs(lo).max(zs(hi)));
        [(lo * 1000.0).round() as i64, (hi * 1000.0).round() as i64]
    };
    let mut h6 = fits[0].resolved(a.exact.as_ref()).on_um;
    h6.sort_unstable();
    let mut want = vec![um(-21.0, -1.0), um(-30.0, -24.0)];
    want.sort_unstable();
    assert_eq!(h6, want);
    let h7 = fits[1].resolved(a.exact.as_ref()).on_um;
    assert_eq!(h7, vec![um(-10.0, 0.0)]);
}

// A callout whose face link points at a plane, or at nothing, is matched by diameter and
// the front end is told.
#[test]
fn a_link_to_no_cylinder_falls_back_to_the_diameter() {
    use intuicam_cam::FitRequest;
    let j = step_job("collar_shaft_fits_occt.step");
    let plane = j
        .exact_faces()
        .iter()
        .find(|f| matches!(f.surface, intuicam_geom::exact::ExactSurface::Plane { .. }))
        .unwrap()
        .face_index;
    let mk = |idx: Vec<usize>| ToleranceCallout {
        size: "diameter".into(),
        nominal: 20.0,
        letter: "h".into(),
        grade: 6,
        faces: vec![999],
        face_indices: idx,
        ..Default::default()
    };
    for idx in [vec![plane], vec![], vec![usize::MAX]] {
        let (fits, _, notes) = FitRequest::from_linked_callouts(&[mk(idx)], j.exact_faces());
        assert_eq!(fits.len(), 1);
        assert!(fits[0].faces.is_empty() && fits[0].on_um.is_empty());
        assert!(notes[0].contains("matched by diameter"), "{notes:?}");
    }
}

/// `π ∫ r² dz` of a cubic Bézier meridian `(z, r)` by 4-point Gauss–Legendre, exact for the
/// degree-7 polynomial integrand (Abramowitz & Stegun 25.4.30, Table 25.4).
fn bezier_r2dz(c: [(f64, f64); 4]) -> f64 {
    let bern = |t: f64| {
        let s = 1.0 - t;
        [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
    };
    let dbern = |t: f64| {
        let s = 1.0 - t;
        [
            -3.0 * s * s,
            3.0 * s * s - 6.0 * s * t,
            6.0 * s * t - 3.0 * t * t,
            3.0 * t * t,
        ]
    };
    let (x1, x2) = (0.339_981_043_584_856, 0.861_136_311_594_053);
    let (w1, w2) = (0.652_145_154_862_546, 0.347_854_845_137_454);
    [(-x2, w2), (-x1, w1), (x1, w1), (x2, w2)]
        .iter()
        .map(|&(x, w)| {
            let t = 0.5 * (x + 1.0);
            let (b, d) = (bern(t), dbern(t));
            let r: f64 = (0..4).map(|i| b[i] * c[i].1).sum();
            let dz: f64 = (0..4).map(|i| d[i] * c[i].0).sum();
            0.5 * w * r * r * dz
        })
        .sum::<f64>()
        * std::f64::consts::PI
}

// Reference: closed-form volumes of the drawings in tests/reference/step/write_revolved.py
// (parts built and written by Open CASCADE with a SURFACE_OF_REVOLUTION of a B-spline):
// - poly_spline: degree-1 B-spline (z, r) (0,8) (-10,8) (-14,12) (-30,12): cylinder
//   π·8²·10 + frustum π·4·(8² + 8·12 + 12²)/3 + cylinder π·12²·16; the chords are the
//   drawing's own segments, so to 1e-9.
// - nurbs_ellipse: quarter ellipse about (-4, 7), semi-axes 4 (z) and 3 (r), as a rational
//   B-spline, then Ø20 to z = −25: π(∫₀⁴ (7 + 3√(1 − u²/16))² du + 100·21) = π(2320 + 42π)
//   (Open CASCADE's volume of the solid agrees to 1e-14 relative). Chords within 0.5 µm
//   (MERIDIAN_CHORD) of a curve of length L at radius ≤ R change the volume by at most
//   2π·R·L·0.5 µm, the bound used for both curved cases.
// - spline_knob: Ø20 × 20, the cubic Bézier the file holds (control points copied from
//   spline_knob_occt.step's B_SPLINE_CURVE_WITH_KNOTS), Ø12 × 15: π·100·20 + Bézier integral
//   (Gauss–Legendre, exact) + π·36·15. Open CASCADE's own volume of the solid
//   (spline_knob_section_occt.json) is the second reference, to its 1e-4 precision.
#[test]
fn revolved_spline_faces_give_the_exact_profile() {
    let pi = std::f64::consts::PI;
    let knob = [
        (-20.0, 10.0),
        (-25.51136406397, 10.758929072769),
        (-29.76531568157, 6.653370719511),
        (-35.0, 6.0),
    ];
    let cases = [
        (
            "poly_spline_occt.step",
            pi * (640.0 + 4.0 * (64.0 + 96.0 + 144.0) / 3.0 + 144.0 * 16.0),
            1e-9,
        ),
        (
            "nurbs_ellipse_occt.step",
            pi * (2320.0 + 42.0 * pi),
            // the quarter ellipse is shorter than its 4 + 3 legs
            2.0 * pi * 10.0 * 7.0 * MERIDIAN_CHORD,
        ),
        (
            "spline_knob_occt.step",
            pi * 2000.0 + bezier_r2dz(knob).abs() + pi * 36.0 * 15.0,
            // the Bézier's control polygon (≤ 17 mm) bounds its length; r ≤ 10.76
            2.0 * pi * 10.76 * 17.0 * MERIDIAN_CHORD,
        ),
    ];
    for (file, expected, tol) in cases {
        let mut j = step_job(file);
        let a = j.analysis().unwrap().clone();
        assert!(
            a.exact.is_some(),
            "{file}: exact section used: {:?}",
            a.warnings
        );
        let v = revolved_volume(&a.profile.section());
        assert!(
            (v - expected).abs() <= tol,
            "{file}: {v} vs closed form {expected} (bound {tol})"
        );
    }
    let occt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/reference/step/spline_knob_section_occt.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let occt_v = occt["volume"].as_f64().unwrap();
    let mut j = step_job("spline_knob_occt.step");
    let v = revolved_volume(&j.analysis().unwrap().profile.section());
    assert!(
        (v - occt_v).abs() / occt_v < 1e-4,
        "{v} vs Open CASCADE {occt_v}"
    );
}

// Reference: the drawings in tests/reference/step/write_revolved.py. spline_knob: front face,
// Ø20 × 20, the B-spline shoulder Ø20 → Ø12 over z −20 … −35 (one face, so one feature),
// Ø12 × 15, back face. poly_spline: the one degree-1 face holds Ø16 × 10, a cone and
// Ø24 × 16; its straight runs stay a diameter and the cone between them is the face's only
// curved piece. ISO 14649-12 calls a freeform revolved profile `general_revolution`.
#[test]
fn a_revolved_spline_face_is_one_contour_feature() {
    use intuicam_analysis::FeatureKind as K;
    let mut j = step_job("spline_knob_occt.step");
    let a = j.analysis().unwrap().clone();
    let kinds: Vec<K> = a.features.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        [
            K::FrontFace,
            K::Diameter,
            K::Contour,
            K::Diameter,
            K::BackFace
        ],
        "{:?}",
        a.features
    );
    let c = &a.features[2];
    assert_eq!(c.kind.iso_14649_name(), "general_revolution");
    assert!((c.length() - 15.0).abs() < 1e-9, "{c:?}");
    let (dmax, dmin) = (c.d_front.max(c.d_back), c.d_front.min(c.d_back));
    assert!(
        (dmax - 20.0).abs() < 1e-9 && (dmin - 12.0).abs() < 1e-9,
        "{c:?}"
    );
    let mut j = step_job("poly_spline_occt.step");
    let a = j.analysis().unwrap().clone();
    let d: Vec<f64> = a
        .features
        .iter()
        .filter(|f| f.kind == K::Diameter)
        .map(|f| f.d_front)
        .collect();
    assert_eq!(d.len(), 2, "{:?}", a.features);
    assert!(d.iter().any(|x| (x - 16.0).abs() < 1e-9) && d.iter().any(|x| (x - 24.0).abs() < 1e-9));
}

// Reference: collar_shaft_bodies_fits_occt.step (tests/reference/step/write_bodies.py) is
// collar_shaft_fits_occt.step cut by Open CASCADE into three touching solids at z = -12 and
// z = -30, with the same ISO 286 classes on its faces. The part is the same, so: the exact
// section is used, the closed-form volume of the collar-shaft drawing holds (as in
// collar_shaft_exact_profile_volume_is_the_closed_form), the features and the operations
// equal the one-body file's, and the Ø20 h6 / Ø12 H7 callouts link to cylinders of those
// radii in the bodies (three Ø20 faces in the first two bodies, each with its own callout).
#[test]
fn a_part_of_touching_bodies_plans_like_one_body() {
    let mut one = step_job("collar_shaft_fits_occt.step");
    let mut three = step_job("collar_shaft_bodies_fits_occt.step");
    let (a1, a3) = (
        one.analysis().unwrap().clone(),
        three.analysis().unwrap().clone(),
    );
    assert!(a3.exact.is_some(), "exact section used: {:?}", a3.warnings);
    assert!(
        a3.warnings
            .iter()
            .all(|w| !w.contains("inside the turned outline")),
        "{:?}",
        a3.warnings
    );
    let pi = std::f64::consts::PI;
    let cone_h = 6.0 / 59f64.to_radians().tan();
    let expected =
        pi * (271.0 / 3.0 + 2000.0 + 600.0 + 3.0 * 8.5 * 8.5 + 6750.0 - 360.0 - 12.0 * cone_h);
    let v = revolved_volume(&a3.profile.section());
    assert!((v - expected).abs() / expected < 1e-9, "{v} vs {expected}");
    let kinds = |a: &intuicam_analysis::PartAnalysis| {
        a.features
            .iter()
            .map(|f| (f.kind, f.side))
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&a3), kinds(&a1));
    let ops = |j: &mut Job| {
        j.plan()
            .unwrap()
            .operations
            .iter()
            .map(|o| o.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(ops(&mut three), ops(&mut one));
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/reference/step/collar_shaft_bodies_fits_occt.step"),
    )
    .unwrap();
    let m = intuicam_io::read_model("x.step", &bytes).unwrap();
    assert_eq!(m.bodies.len(), 3);
    for c in &m.callouts {
        assert!(!c.face_indices.is_empty(), "{c:?}");
        for i in &c.face_indices {
            let f = m.faces.iter().find(|f| f.face_index == *i).expect("face");
            match f.surface {
                intuicam_geom::exact::ExactSurface::Cylinder { radius, .. } => {
                    assert!((2.0 * radius - c.nominal).abs() < 1e-9, "{c:?}");
                }
                _ => panic!("{c:?}: face {i} is no cylinder"),
            }
        }
    }
    let mut bodies: Vec<usize> = m
        .callouts
        .iter()
        .filter(|c| c.nominal == 20.0)
        .flat_map(|c| &c.face_indices)
        .map(|i| m.faces.iter().find(|f| f.face_index == *i).unwrap().body)
        .collect();
    bodies.sort_unstable();
    bodies.dedup();
    assert_eq!(bodies, [0, 1], "Ø20 lies in the first two bodies");
}

/// Reference: closed form of `write_round_grooves.py`: the groove R2 about (-36, 9) is
/// 2·√3 wide at its mouth on Ø20 and reaches r 7. Under each edge of the mouth its arc
/// stands at r 8, so a tool that comes straight in meets a step from r 10 to r 8 there
/// (#709). The rest of the knob stays exact.
#[test]
fn an_undercut_groove_leaves_the_rest_of_the_section_exact() {
    let mut j = step_job("round_grooves_occt.step");
    let a = j.analysis().unwrap().clone();
    assert!(a.exact.is_some(), "exact section used: {:?}", a.warnings);
    let p = &a.profile;
    let mirrored = !has(&p.outer, -20.0, 10.0, 1e-6);
    let zs = |z: f64| if mirrored { -44.0 - z } else { z };
    let w = 3.0_f64.sqrt();
    let mut corners = vec![(-6.0 - 27.0_f64.sqrt(), 3.0), (-20.0, 3.0), (-20.0, 10.0)];
    corners.extend([(-25.0, 10.0), (-29.0, 10.0), (-44.0, 10.0)]);
    for mouth in [-36.0 + w, -36.0 - w] {
        corners.extend([(mouth, 10.0), (mouth, 8.0)]);
    }
    for (z, r) in corners {
        // under the mouth the arc is a chord of its polyline
        let tol = if r == 8.0 { 3.0 * MERIDIAN_CHORD } else { 1e-6 };
        assert!(
            has(&p.outer, zs(z), r, tol),
            "corner ({z}, {r}) in {:?}",
            p.outer
        );
    }
    // it runs from front to back, and every point is one of the drawing's lines and arcs
    assert!(p.outer.windows(2).all(|s| s[1].z <= s[0].z + 1e-9));
    let floor = |c: f64| {
        let near = p.outer.iter().filter(|q| (q.z - zs(c)).abs() < 1.7);
        near.map(|q| q.r).fold(f64::MAX, f64::min)
    };
    assert!((floor(-27.0) - 8.0).abs() < MERIDIAN_CHORD * 2.0);
    assert!((floor(-36.0) - 7.0).abs() < MERIDIAN_CHORD * 2.0);
}

/// Reference: closed form: a square blade w wide in a round groove of radius R touches it
/// R - √(R² - w²/4) above the floor's middle: 0.27 mm for the 2 mm blade of the set on R2,
/// more than the 0.1 mm of ISO 2768-m. The plan says that, not that the blade is too short.
#[test]
fn a_round_groove_is_left_for_its_form_not_for_the_reach() {
    let mut j = step_job("round_grooves_occt.step");
    let plan = j.plan().unwrap();
    let said: Vec<&str> = (plan.warnings.iter().map(|w| w.message.as_str()))
        .filter(|m| m.contains("is left uncut"))
        .collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said.iter().all(|m| m.contains("its floor is round")),
        "{said:?}"
    );
}

/// Reference: closed form: a blade that ends in a half circle R2 plunges into the half-round
/// groove R2 of `write_round_grooves.py` (floor r 8 on Ø20) and leaves nothing, in one
/// plunge. The undercut groove, wider inside than at its mouth, is for no blade (#710).
#[test]
fn a_full_radius_blade_makes_the_half_round_groove() {
    let mut j = step_job("round_grooves_occt.step");
    let blade = j.plan().unwrap().missing_tool.expect("a tool to get");
    let MissingTool::RoundGrooving { radius, depth } = blade else {
        panic!("{blade}");
    };
    assert_eq!(radius, 2.0);
    assert!((depth - 2.0).abs() < 0.01, "{depth}");
    j.settings.tools = j.settings.tools.with_missing(blade);
    let plan = j.plan().unwrap();
    assert_eq!(plan.missing_tool, None);
    let grooving: Vec<_> = (plan.operations.iter())
        .filter(|o| o.tool_id == "round-groove-2.0")
        .collect();
    assert_eq!(grooving.len(), 1);
    assert!(
        grooving[0].reason.contains("1 plunge"),
        "{}",
        grooving[0].reason
    );
    let left = (plan.warnings.iter()).filter(|w| w.message.contains("is left uncut"));
    assert_eq!(left.count(), 1, "{:?}", plan.warnings);
    assert!(
        !plan.warnings.iter().any(|w| w.is_critical()),
        "{:?}",
        plan.warnings
    );
    // nothing of it stands: a strip from its floor to the bar's surface, over its middle half
    let z = if has(&j.analysis().unwrap().profile.outer, -20.0, 10.0, 1e-6) {
        -27.0
    } else {
        -17.0
    };
    let plan = j.plan().unwrap();
    let (_, material) = plan.simulate_material(&plan.cuts());
    let stands = |z: f64, r: f64| material.contains(&geo::Point::new(z, r));
    for (dz, floor) in [
        (0.0, 8.0),
        (1.0, 10.0 - 3.0_f64.sqrt()),
        (-1.0, 10.0 - 3.0_f64.sqrt()),
    ] {
        assert!(!stands(z + dz, floor + 0.05), "{dz}");
        assert!(stands(z + dz, floor - 0.005), "{dz}");
    }
}
