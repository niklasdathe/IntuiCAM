//! Internal rest machining: the corner a boring bar's nose radius leaves at a square
//! internal shoulder is cut with a bar of smaller nose radius.
//!
//! References: closed-form geometry (the corner left between a square shoulder and a nose
//! circle of radius r tangent to both walls is the square of side r minus the quarter
//! circle, r²(1 − π/4)); ISO 1832:2017 (insert code WCMT06T3xx: the last two digits are
//! the corner radius in 1/10 mm, 04 → 0.4, 08 → 0.8); the Paulimot article 2285 minimum
//! bore Ø17 (hard limit, never relaxed).

use std::f64::consts::PI;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::config::rect;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolKind, ToolLibrary};

/// Ø36 × 30 sleeve: Ø22 bore 16 deep, then a Ø18 passage through; a square internal
/// shoulder at z = −16 (no relief groove, so the corner (−16, 11) is a plain 90° corner).
fn shoulder_mesh() -> intuicam_geom::mesh::TriMesh {
    let pts = [
        (-30.0, 9.0),
        (-30.0, 18.0),
        (-1.0, 18.0),
        (0.0, 17.0),
        (0.0, 11.0),
        (-16.0, 11.0),
        (-16.0, 9.0),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|&(z, r)| Zr::new(z, r)).collect();
    v.reverse();
    let frame = Frame::from_z(
        DVec3::new(-12.0, 30.0, 5.0),
        DVec3::new(0.3, 1.0, -0.6).normalize(),
        DVec3::Z,
    );
    revolve(&v, 160, &frame)
}

fn library(nose_codes: &[&str]) -> ToolLibrary {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    let orig = lib.get("swucr-1012").unwrap().clone();
    lib.tools.retain(|t| t.id != "swucr-1012");
    for (i, code) in nose_codes.iter().enumerate() {
        let mut t = orig.clone();
        t.id = format!("bar-{code}");
        t.name = format!("SWUCR1012J06 with WCMT06T3{code}");
        t.number = 20 + i as u32;
        if let ToolKind::Turning { insert, .. } = &mut t.kind {
            *insert = format!("WCMT06T3{code}");
        }
        lib.tools.push(t);
    }
    lib
}

fn run(mesh: &intuicam_geom::mesh::TriMesh, lib: &ToolLibrary) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

/// Material standing in the Ø22 wall interval: the corner left at the shoulder.
fn corner_area(p: &Plan) -> f64 {
    let wide = MultiPolygon(vec![rect(-16.0, 0.0, 0.0, 11.0)]);
    p.remaining_material().intersection(&wide).unsigned_area()
}

fn count(p: &Plan, k: OperationKind) -> usize {
    p.operations.iter().filter(|o| o.kind == k).count()
}

fn no_critical(p: &Plan) -> bool {
    p.warnings.iter().all(|w| w.severity != Severity::Critical)
}

// Reference: closed form, corner area r²(1 − π/4) (square of side r minus the quarter
// circle). Main bar WCMT06T308 (r 0.8): 0.1374 mm². With the second bar WCMT06T304
// (r 0.4) it shrinks to 0.0343 mm². The tolerance covers the 160-facet revolve of the
// model (wall radius off by up to R(1 − cos(π/160)) = 2 µm) and the discretised sweeps.
#[test]
fn corner_shrinks_from_the_main_nose_to_the_rest_nose() {
    let mesh = shoulder_mesh();
    let k = 1.0 - PI / 4.0;

    let alone = run(&mesh, &library(&["08"]));
    assert_eq!(count(&alone, OperationKind::RestBoring), 0);
    let a0 = corner_area(&alone);
    let e0 = 0.8 * 0.8 * k;
    assert!(
        (a0 - e0).abs() < 0.15 * e0 + 5e-3,
        "main bar alone: {a0} vs {e0}"
    );

    let with = run(&mesh, &library(&["08", "04"]));
    assert_eq!(count(&with, OperationKind::RestBoring), 1);
    let rest = with
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::RestBoring)
        .unwrap();
    assert_eq!(rest.tool_id, "bar-04");
    assert!((rest.nose_radius - 0.4).abs() < 1e-9 && rest.internal);
    // it follows the finish bar
    let fin = with
        .operations
        .iter()
        .position(|o| o.kind == OperationKind::FinishBoring)
        .unwrap();
    assert_eq!(with.operations[fin + 1].kind, OperationKind::RestBoring);
    let a1 = corner_area(&with);
    let e1 = 0.4 * 0.4 * k;
    assert!(
        (a1 - e1).abs() < 0.2 * e1 + 5e-3,
        "with rest bar: {a1} vs {e1}"
    );
    assert!(a1 < 0.5 * a0, "{a1} vs {a0}");
    assert!(no_critical(&with));
    // the rest pass cuts along the corner only, not along the whole bore
    let main = with
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishBoring)
        .unwrap();
    let feed_len = |o: &intuicam_cam::Operation| -> f64 {
        let mut at = o.path.start;
        let mut sum = 0.0;
        for m in &o.path.moves {
            if m.kind.cuts() {
                sum += ((m.to.z - at.z).powi(2) + (m.to.r - at.r).powi(2)).sqrt();
            }
            at = m.to;
        }
        sum
    };
    assert!(feed_len(rest) < 0.5 * feed_len(main));
}

// Reference: Paulimot article 2285, minimum bore Ø17 (hard limit). A second bar of smaller
// nose radius whose minimum bore exceeds the drilled hole is not used, and without any
// suitable second bar the corner stays at the closed-form r²(1 − π/4) of the main bar.
#[test]
fn no_rest_bar_means_the_corner_stays() {
    let mesh = shoulder_mesh();
    let mut lib = library(&["08", "04"]);
    // the r 0.4 bar needs a larger bore than any drilled hole offers
    let t = lib.tools.iter_mut().find(|t| t.id == "bar-04").unwrap();
    if let ToolKind::Turning {
        min_bore_diameter, ..
    } = &mut t.kind
    {
        *min_bore_diameter = 40.0;
    }
    let p = run(&mesh, &lib);
    assert_eq!(count(&p, OperationKind::RestBoring), 0);
    let e0 = 0.8 * 0.8 * (1.0 - PI / 4.0);
    assert!((corner_area(&p) - e0).abs() < 0.15 * e0 + 5e-3);
    assert!(no_critical(&p));
    // a second bar of the same nose radius is no rest bar either
    let same = run(&mesh, &library(&["08", "08"]));
    assert_eq!(count(&same, OperationKind::RestBoring), 0);
}

// Reference: regression against the Sample 2 plan (threaded sleeve, Paulimot 12 mm set,
// ISO 14649-12 operation names); no outside value exists for the operation list, see
// docs/references.md. The library's single bar means no rest operation is added.
#[test]
fn sample2_sleeve_with_the_paulimot_set_does_not_regress() {
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    assert_eq!(count(&p, OperationKind::RestBoring), 0);
    assert!(count(&p, OperationKind::RoughBoring) >= 1);
    assert!(count(&p, OperationKind::FinishBoring) >= 1);
    assert_eq!(count(&p, OperationKind::Drilling), 2);
    assert!(no_critical(&p));
}
