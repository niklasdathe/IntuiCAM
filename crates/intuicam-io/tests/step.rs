//! STEP import, end to end: the collar shaft is modelled in the solidcore kernel (a
//! revolve of its drawing section), written as an AP242 file, read back and meshed, then
//! analysed and planned like any part.
//!
//! References:
//! * Pappus's centroid theorems (closed form): a section of area `A` revolved about an
//!   axis sweeps `V = 2π ∫ r dA`; a profile of length `L` sweeps `S = 2π ∫ r ds`.
//! * A mesh within `c` of the surface it stands for differs from the solid's volume by at
//!   most `c · S` (each facet lies in the shell of thickness `c` about the surface).
//! * The drawing of the part (`intuicam_cam::samples::collar_shaft_section`).

use std::f64::consts::PI;

use intuicam_analysis::{analyze, AnalysisOptions, FeatureKind};
use intuicam_cam::samples::collar_shaft_section;
use intuicam_cam::{plan, OperationKind, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_geom::DVec3;
use intuicam_io::{read_model, read_step, AnalyticFace, StepOptions};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_step::write::product::{bodies, ExportBody, Header};

/// The drawing section's 3D placement: (z, r) ↦ (r, 0, z), turned about the world z
/// axis. Segments on the axis are left out; the revolve closes there.
fn section_curves() -> Vec<Curve> {
    let s = collar_shaft_section();
    let n = s.len();
    (0..n)
        .map(|i| (s[i], s[(i + 1) % n]))
        .filter(|(a, b)| a.r > 0.0 || b.r > 0.0)
        .map(|(a, b)| Curve::Line {
            start: [a.r, 0.0, a.z],
            end: [b.r, 0.0, b.z],
        })
        .collect()
}

/// `∫ r dA` over a polygon in (z, r) (Green's theorem on `r`).
fn first_moment(s: &[Zr]) -> f64 {
    let n = s.len();
    (0..n)
        .map(|i| {
            let (a, b) = (s[i], s[(i + 1) % n]);
            (a.z * b.r - b.z * a.r) * (a.r + b.r) / 6.0
        })
        .sum::<f64>()
        .abs()
}

/// `∫ r ds` along the polygon's edges off the axis.
fn surface_moment(s: &[Zr]) -> f64 {
    let n = s.len();
    (0..n)
        .map(|i| {
            let (a, b) = (s[i], s[(i + 1) % n]);
            (b - a).length() * (a.r + b.r) / 2.0
        })
        .sum()
}

fn shaft_step() -> String {
    let body = revolve(
        &section_curves(),
        [0.0; 3],
        [0.0, 0.0, 1.0],
        2.0 * PI,
        false,
    )
    .expect("revolve");
    let (record, _) = body.to_record().expect("record");
    bodies(
        vec![ExportBody {
            name: "collar shaft".into(),
            record: &record,
            color: None,
            faces: vec![],
            layer: String::new(),
            material: None,
        }],
        &Header {
            file_name: "collar_shaft.step".into(),
            preprocessor_version: "intuicam-io test".into(),
            ..Header::default()
        },
    )
    .expect("write")
}

#[test]
fn round_trip_volume_and_area_match_pappus() {
    let text = shaft_step();
    let s = collar_shaft_section();
    let v = 2.0 * PI * first_moment(&s);
    let area = 2.0 * PI * surface_moment(&s);
    for chord in [0.05, 0.002] {
        let m = read_step(&text, &StepOptions { chord }).expect("read");
        assert_eq!(m.bodies.len(), 1, "{:?}", m.failures);
        let b = &m.bodies[0];
        assert!(
            b.solid && b.left_out_faces.is_empty(),
            "{:?}",
            b.left_out_faces
        );
        let vm = b.mesh.volume();
        eprintln!(
            "chord {chord}: {} triangles, volume {vm:.4} (Pappus {v:.4}, bound ±{:.4}), area {:.4} (Pappus {area:.4})",
            b.mesh.triangles.len(),
            chord * area,
            b.mesh.area()
        );
        assert!((vm - v).abs() <= chord * area, "volume {vm} vs {v}");
        // an inscribed facet is shorter than its arc: area never above, and within
        // the same first-order bound relative to the radii (r ≥ 6 off the cone tip)
        assert!(b.mesh.area() <= area * (1.0 + 1e-9));
        // bounding box: Ø30 × 60, with the front face at z = 0
        let bb = b.mesh.bounds();
        assert!((bb.max.x - 15.0).abs() < 1e-6 && (bb.min.z + 60.0).abs() < 1e-6);
        assert!(bb.max.z.abs() < 1e-6);
    }
}

/// A watertight, consistently oriented mesh uses each directed edge once and its reverse
/// once (the 2-manifold condition); returns the Euler characteristic V − E + F.
fn assert_closed(mesh: &intuicam_geom::mesh::TriMesh) -> i64 {
    let mut edges = std::collections::HashMap::new();
    for t in &mesh.triangles {
        for k in 0..3 {
            *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
        }
    }
    for (&(a, b), &n) in &edges {
        assert_eq!(n, 1, "edge {a}-{b} used {n} times");
        assert_eq!(edges.get(&(b, a)), Some(&1), "edge {a}-{b} has no twin");
    }
    mesh.positions.len() as i64 - edges.len() as i64 / 2 + mesh.triangles.len() as i64
}

#[test]
fn closed_mesh_every_edge_twice() {
    // Euler: χ = 2 for a solid without handles (a sphere's topology)
    let m = read_step(&shaft_step(), &StepOptions::default()).unwrap();
    assert_eq!(assert_closed(&m.bodies[0].mesh), 2);
}

#[test]
fn analysis_of_the_step_part_reads_the_drawing() {
    let m = read_model("collar_shaft.step", shaft_step().as_bytes()).unwrap();
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&m.merged(), &machine.chuck, &AnalysisOptions::default()).unwrap();
    // axis: the world z axis, either way round
    assert!(
        a.axis.direction.cross(DVec3::Z).length() < 1e-6,
        "{:?}",
        a.axis
    );
    assert!(
        (a.profile.length - 60.0).abs() < 1e-3,
        "{}",
        a.profile.length
    );
    assert!((a.profile.max_radius - 15.0).abs() < 1e-3);
    let groove = a
        .features
        .iter()
        .find(|f| f.kind == FeatureKind::Groove)
        .expect("groove");
    // 3 wide to Ø17 at z −24..−21; widths and depths within the chord tolerance
    assert!((groove.z_front - -21.0).abs() < 0.01 && (groove.z_back - -24.0).abs() < 0.01);
    assert!((groove.depth - 1.5).abs() < 0.01, "{}", groove.depth);
    assert!(a.features.iter().any(|f| f.kind == FeatureKind::HoleBottom));
    assert!(a.features.iter().any(|f| f.kind == FeatureKind::Chamfer));

    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::default_lathe();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let kinds: Vec<OperationKind> = p.operations.iter().map(|o| o.kind).collect();
    // the same shop order as for the drawing's own mesh (tests/plan.rs of intuicam-cam)
    assert_eq!(
        kinds,
        [
            OperationKind::Facing,
            OperationKind::RoughTurning,
            OperationKind::Drilling,
            OperationKind::RoughBoring,
            OperationKind::FinishBoring,
            OperationKind::FinishFacing,
            OperationKind::FinishTurning,
            OperationKind::Grooving,
            OperationKind::PartingOff,
        ]
    );
    // the generic chuck gives less force than VDI 3106 asks for here (#443)
    assert!(
        p.warnings
            .iter()
            .all(|w| !w.is_critical() && w.contains("workholding: VDI 3106 asks for")),
        "{:?}",
        p.warnings
    );
}

/// An assembly: our drawing of the lathe's three-jaw chuck
/// (`intuicam_io::machine_model::paulimot`; two solids, the jaw placed three times).
///
/// Reference: solidcore's own B-rep volume (`solidcore_ops::body::Body::volume`, a known
/// working implementation, integrating the exact surfaces) for each solid, compared with
/// the mesh's; the bound is again `chord · area`. The placements: a three-jaw chuck's
/// jaws stand 120° apart about its axis (closed form: their centroids lie on one circle
/// about their mean, 120° from each other).
#[test]
fn chuck_file_reads_watertight_and_matches_the_kernel_volume() {
    let text = include_str!("../../../assets/models/three_jaw_chuck.step");
    let options = StepOptions::default();
    let m = read_step(text, &options).unwrap();
    assert!(m.failures.is_empty(), "{:?}", m.failures);
    assert_eq!(m.bodies.len(), 4, "the body and three placed jaws");

    let ex = solidcore_step::p21::parse(text).unwrap();
    let read = solidcore_step::topology::read_solids_with(&ex, &intuicam_io::step::KernelTrims);
    assert_eq!(read.solids.len(), 2);
    let jaw_item = read
        .solids
        .iter()
        .map(|s| s.item)
        .find(|&i| m.bodies.iter().filter(|b| b.item == i).count() == 3)
        .expect("one item placed three times");
    let c: Vec<intuicam_geom::DVec3> = m
        .bodies
        .iter()
        .filter(|b| b.item == jaw_item)
        .map(|b| centroid(&b.mesh))
        .collect();
    let mid = (c[0] + c[1] + c[2]) / 3.0;
    let (a, b, d) = (c[0] - mid, c[1] - mid, c[2] - mid);
    let r = a.length();
    assert!(r > 1.0, "jaws apart: {r}");
    for v in [b, d] {
        assert!((v.length() - r).abs() < 1e-3 * r, "{} vs {r}", v.length());
    }
    for (u, v) in [(a, b), (b, d), (d, a)] {
        let angle = u.angle_between(v).to_degrees();
        assert!((angle - 120.0).abs() < 0.01, "{angle}°");
    }
    for b in &m.bodies {
        let s = read.solids.iter().find(|s| s.item == b.item).unwrap();
        assert!(
            b.solid && b.left_out_faces.is_empty(),
            "{}: {:?}",
            b.name,
            b.left_out_faces
        );
        assert_closed(&b.mesh);
        let (body, _) = solidcore_ops::body::Body::from_record(&s.brep, false).unwrap();
        let exact = body.volume(1e-9).unwrap();
        let vm = b.mesh.volume();
        let bound = options.chord * b.mesh.area() * 1.01;
        eprintln!(
            "{}: mesh {vm:.3}, kernel {exact:.3} mm³, bound ±{bound:.3}",
            b.name
        );
        assert!((vm - exact).abs() <= bound, "{}: {vm} vs {exact}", b.name);
    }
}

#[test]
fn sleeve_file_matches_its_drawing() {
    // assets/models/threaded_sleeve.step, written by `examples/write_sample.rs` from
    // `intuicam_cam::samples::threaded_sleeve_section`; a ring with a through bore
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/models/threaded_sleeve.step"
    );
    let bytes = std::fs::read(path).unwrap();
    let s = intuicam_cam::samples::threaded_sleeve_section();
    // Reference: Pappus (closed form), within the chord bound c·S
    let v = 2.0 * PI * first_moment(&s);
    let area = 2.0 * PI * surface_moment(&s);
    let m = read_model("threaded_sleeve.step", &bytes).unwrap();
    let chord = StepOptions::default().chord;
    let vm = m.merged().volume();
    assert!((vm - v).abs() <= chord * area, "volume {vm} vs {v}");
    // Euler: χ = 0 for a solid with one handle (a torus's topology: the through bore)
    let st = read_step(
        std::str::from_utf8(&bytes).unwrap(),
        &StepOptions::default(),
    )
    .unwrap();
    assert_eq!(assert_closed(&st.bodies[0].mesh), 0);
}

/// Centroid of a closed mesh (divergence theorem over its triangles).
fn centroid(m: &intuicam_geom::mesh::TriMesh) -> intuicam_geom::DVec3 {
    let (mut v, mut c) = (0.0, intuicam_geom::DVec3::ZERO);
    for [a, b, d] in m.triangle_points() {
        let w = a.dot(b.cross(d)) / 6.0;
        v += w;
        c += w * (a + b + d) / 4.0;
    }
    c / v
}

/// Our drawing of the Paulimot 4031 has the chuck's published sizes.
///
/// Reference: seller's page of item 4031 (paulimot.de, read 2026-12-26): Ø100, register
/// Ø72, through bore Ø22, 3 x M8 on Ø84. Depths 55 and 74.5 mm: K11-100 tables of other
/// sellers (`IntuiLATHE` `mechanics/params/spindle.yaml`), not measured on this chuck.
#[test]
fn chuck_file_has_the_published_sizes() {
    let text = include_str!("../../../assets/models/three_jaw_chuck.step");
    let m = read_step(text, &StepOptions::default()).unwrap();
    let body = m.bodies.iter().find(|b| b.name.contains("body")).unwrap();
    let cylinders: Vec<(f64, [f64; 3], [f64; 3])> = body
        .analytic_faces
        .iter()
        .filter_map(|f| match f {
            AnalyticFace::Cylinder {
                radius,
                origin,
                axis,
                ..
            } => Some((*radius, *origin, *axis)),
            _ => None,
        })
        .collect();
    let along_z = |r: f64, off: f64| {
        cylinders
            .iter()
            .filter(|(radius, o, a)| {
                a[2].abs() > 1.0 - 1e-9
                    && (radius - r).abs() < 1e-9
                    && (o[0].hypot(o[1]) - off).abs() < 1e-6
            })
            .map(|(_, o, _)| (o[1].atan2(o[0]).to_degrees().round() + 360.0) % 360.0)
            .collect::<Vec<_>>()
    };
    for d in [100.0, 72.0, 22.0] {
        assert!(
            !along_z(d / 2.0, 0.0).is_empty(),
            "no Ø{d} in {cylinders:?}"
        );
    }
    let mut threads = along_z(4.0, 42.0);
    threads.sort_by(f64::total_cmp);
    threads.dedup();
    assert_eq!(threads, [60.0, 180.0, 300.0]);
    let span = |b: &intuicam_io::step::Body| {
        let z = || b.mesh.positions.iter().map(|p| p.z);
        (z().fold(f64::MAX, f64::min), z().fold(f64::MIN, f64::max))
    };
    let (back, front) = span(body);
    assert!((front - back - 55.0).abs() < 1e-9, "{back} to {front}");
    for jaw in m.bodies.iter().filter(|b| b.name.contains("jaw")) {
        assert!((span(jaw).1 - back - 74.5).abs() < 1e-9);
    }
}

// Reference: exact revolved drawing dimensions of `collar_shaft_section()` (Ø30, Ø20, Ø17, Ø12,
// Z planes 0 and -60, 1×45° chamfer cone, 118° drill-point cone) and `threaded_sleeve_section()`
// (Ø36, Ø24.5, ISO 68-1 M24×1.5 minor D1, Ø16 through bore), plus placed bodies of
// `assets/models/three_jaw_chuck.step`.
#[test]
fn analytic_brep_faces_match_exact_drawing_dimensions() {
    let opts = StepOptions::default();
    let shaft = read_step(&shaft_step(), &opts).unwrap();
    let body = &shaft.bodies[0];
    let cyl_radii: Vec<f64> = body
        .analytic_faces
        .iter()
        .filter_map(|f| match f {
            AnalyticFace::Cylinder { radius, .. } => Some(*radius),
            _ => None,
        })
        .collect();
    for expected_r in [15.0_f64, 10.0, 8.5, 6.0] {
        assert!(
            cyl_radii.iter().any(|r| (*r - expected_r).abs() < 1e-9),
            "missing exact cylinder r={expected_r} mm in {cyl_radii:?}"
        );
    }
    let plane_zs: Vec<f64> = body
        .analytic_faces
        .iter()
        .filter_map(|f| match f {
            AnalyticFace::Plane { origin, normal, .. } if normal[2].abs() > 0.99 => Some(origin[2]),
            _ => None,
        })
        .collect();
    for expected_z in [0.0_f64, -60.0] {
        assert!(
            plane_zs.iter().any(|z| (*z - expected_z).abs() < 1e-9),
            "missing exact end plane z={expected_z} mm in {plane_zs:?}"
        );
    }
    let cone_count = body
        .analytic_faces
        .iter()
        .filter(|f| matches!(f, AnalyticFace::Cone { .. }))
        .count();
    assert!(
        cone_count >= 2,
        "expected chamfer + drill cones, got {cone_count}"
    );

    let sleeve_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/models/threaded_sleeve.step"
    );
    let sleeve_text = std::fs::read_to_string(sleeve_path).unwrap();
    let sleeve = read_step(&sleeve_text, &opts).unwrap();
    let sleeve_radii: Vec<f64> = sleeve.bodies[0]
        .analytic_faces
        .iter()
        .filter_map(|f| match f {
            AnalyticFace::Cylinder { radius, .. } => Some(*radius),
            _ => None,
        })
        .collect();
    let d1_half = (24.0 - 1.25 * 3.0_f64.sqrt() / 2.0 * 1.5) * 0.5;
    for expected_r in [18.0_f64, 12.25, d1_half, 8.0] {
        assert!(
            sleeve_radii.iter().any(|r| (*r - expected_r).abs() < 1e-9),
            "missing exact sleeve cylinder r={expected_r:.6} mm in {sleeve_radii:?}"
        );
    }

    let chuck_text = include_str!("../../../assets/models/three_jaw_chuck.step");
    let chuck = read_step(chuck_text, &opts).unwrap();
    assert_eq!(chuck.bodies.len(), 4);
    for b in &chuck.bodies {
        assert!(
            !b.analytic_faces.is_empty(),
            "placed chuck body {} has no analytic faces",
            b.name
        );
    }
}

/// A shaft with rounded edges and a hole across its shoulder comes in as one closed solid of the
/// right size. The hole meets the rounds in edges without an exact form on the faces; the reader
/// used to refuse the whole solid ("volume sign is not certified").
///
/// Reference: Open CASCADE built, drilled and measured the part
/// (`tests/reference/step/write_drilled.py`): volume and area of the exact solid. A mesh within
/// `c` of the surface differs from it by at most `c · area`.
#[test]
fn a_rounded_shaft_with_a_hole_across_its_shoulder_is_read() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/step");
    let text = std::fs::read_to_string(dir.join("drilled_shoulder_occt.step")).unwrap();
    let measured: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("drilled_shoulder_occt.json")).unwrap(),
    )
    .unwrap();
    let chord = 0.01;
    let m = read_step(&text, &StepOptions { chord }).expect("the solid is read");
    assert!(m.failures.is_empty(), "{:?}", m.failures);
    assert_eq!(m.bodies.len(), 1);
    let volume = measured["volume_mm3"].as_f64().unwrap();
    let room = chord * measured["area_mm2"].as_f64().unwrap();
    let mine = m.bodies[0].mesh.volume();
    assert!(
        (mine - volume).abs() < room,
        "{mine} against {volume} mm3 (within {room})"
    );
}

// Reference: the files' own writers. Open CASCADE 8.0's material tool was given the material
// C45, "Carbon steel" (`write_material.py`; it writes the density in g³·cm², no density unit, so
// none is read); SolidCraft 0.72.0 its "Steel" of 7.85 g/cm³ (`physical_material.assign`).
#[test]
fn the_material_a_file_states_is_read() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/step");
    let of = |name: &str| {
        let bytes = std::fs::read(dir.join(name)).unwrap();
        let m = intuicam_io::read_model(name, &bytes).unwrap();
        m.materials
            .into_iter()
            .map(|m| (m.names, m.density.map(|d| (d * 1e6).round() / 1e6)))
            .collect::<Vec<_>>()
    };
    let names = |n: &[&str]| n.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        of("collar_shaft_material_occt.step"),
        [(names(&["C45", "Carbon steel"]), None)]
    );
    assert_eq!(
        of("cylinder_material_solidcraft.step"),
        [(names(&["Steel"]), Some(7.85))]
    );
    assert_eq!(of("collar_shaft_fits_occt.step"), []);
}

/// Reference: ISO 10303-21 §5: an exchange structure begins with `ISO-10303-21;` and closes
/// with `END-ISO-10303-21;`. The advice in the sentences is ours (#618).
#[test]
fn a_file_that_cannot_be_read_says_what_to_do() {
    let whole = include_str!("../../../tests/reference/step/round_grooves_occt.step");
    let said = |text: &str| {
        let e = intuicam_io::read_step(text, &intuicam_io::StepOptions::default());
        e.expect_err("not readable").to_string()
    };
    assert!(said("hello").contains("no STEP file"));
    let line = whole.lines().position(|l| l.starts_with("#200 ")).unwrap() + 1;
    let at = whole.find("#200 ").unwrap();
    let cut = said(&whole[..at + 12]);
    assert!(
        cut.contains("incomplete") && cut.contains(&format!("line {line}")),
        "{cut}"
    );
    let broken = said(&whole.replacen("#200 = ", "#200 = )", 1));
    assert!(
        broken.contains(&format!("damaged at line {line}")),
        "{broken}"
    );
    let end = said(whole.trim_end().trim_end_matches("END-ISO-10303-21;"));
    assert!(end.contains("incomplete"), "{end}");
    let none = said(&whole.replace("MANIFOLD_SOLID_BREP", "GEOMETRIC_SET"));
    assert!(none.contains("holds no solid"), "{none}");
    let form = said(&whole.replace("TOROIDAL_SURFACE", "FOO_SURFACE"));
    assert!(
        form.contains("FOO_SURFACE") && form.contains("export it again"),
        "{form}"
    );
}
