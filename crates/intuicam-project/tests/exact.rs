//! Exact B-rep section through the job: STEP faces → analysis → plan → posted program.
//!
//! Parts are Open CASCADE-written STEP files under `tests/reference/step/` (see its
//! SOURCE.md and `*_section_occt.json`, the section Open CASCADE reports for them).

use intuicam_analysis::TurnProfile;
use intuicam_cam::{MoveKind, OperationKind};
use intuicam_geom::exact::{SectionShape, ToleranceCallout};
use intuicam_geom::lathe::{revolved_volume, Zr};
use intuicam_nc::{read, Dialect, MotionKind};
use intuicam_project::{Job, Project, Settings, FORMAT_VERSION};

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
    let nc = read(&g.text, Dialect::Fanuc).expect("read back");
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
