//! Stepped-bore drilling: the threaded sleeve (Ø36 × 30, Ø22.376 front bore 16 deep, a
//! Ø24.5 relief groove from z −16 to −19, then a Ø16 passage to the back) planned with the
//! Paulimot 12 mm set and its DIN 1897 drills.
//!
//! References are closed forms of the drill point (cone of half-angle σ/2 = 59°, so
//! h = (D/2)/tan 59°, ISO 5419 / DIN 1412 point angle 118°), the minimum bore of the boring
//! bar (Paulimot article 2285: SWUCR1012J06, Ø17) and volumes of revolution (Pappus:
//! V = 2π·ȳ·A, for a rectangle of radius R and length L that is π R² L).

use std::f64::consts::PI;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::config::rect;
use intuicam_cam::{plan, Operation, OperationKind, Plan, PlanRequest, Severity};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, Tool, ToolKind, ToolLibrary};

fn h(d: f64) -> f64 {
    d / 2.0 / 59f64.to_radians().tan()
}

fn sleeve_plan(tools: &ToolLibrary) -> (Plan, f64) {
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    (p, a.stock.radius())
}

fn lowest_cut(o: &Operation) -> f64 {
    o.path
        .moves
        .iter()
        .filter(|m| m.kind.cuts())
        .map(|m| m.to.z)
        .fold(f64::INFINITY, f64::min)
}

fn only_drills(keep: &[&str]) -> ToolLibrary {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    lib.tools
        .retain(|t| !matches!(t.kind, ToolKind::Drill { .. }) || keep.contains(&t.id.as_str()));
    lib
}

fn index_of(p: &Plan, id: &str) -> usize {
    p.operations
        .iter()
        .position(|o| o.tool_id == id)
        .unwrap_or_else(|| panic!("no operation with {id}"))
}

fn messages(p: &Plan) -> Vec<String> {
    p.warnings.iter().map(|w| w.message.clone()).collect()
}

// Reference: closed form of the drill point, h = (D/2)/tan 59°, and the minimum bore of
// the SWUCR1012J06 (Paulimot 2285, Ø17 ≤ Ø18). A Ø18 drill in the Ø22.376 section stops
// with its tip at −19 − 8/tan 59° = −23.807, where its cone meets the shoulder corner of
// the Ø16 passage; its full diameter ends at −18.40. The Ø16 drill goes through.
#[test]
fn sleeve_gets_a_drill_sequence_and_a_bar() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let (p, _) = sleeve_plan(&lib);
    let i18 = index_of(&p, "drill-18-er32");
    let i16 = index_of(&p, "drill-16-er32");
    // the larger, shallower drill first
    assert!(i18 < i16, "{i18} {i16}");
    let stop = -19.0 - 8.0 / 59f64.to_radians().tan();
    let tip18 = lowest_cut(&p.operations[i18]);
    assert!(tip18 >= stop - 1e-6, "tip {tip18} vs {stop}");
    // the full diameter never passes the shoulder at z = −19
    assert!(tip18 + h(18.0) >= -19.0, "{tip18}");
    // and it does cut deep into the front section
    assert!(tip18 < -16.0, "{tip18}");
    let tip16 = lowest_cut(&p.operations[i16]);
    assert!(tip16 <= -30.0 - h(16.0), "{tip16}");
    // the reason names the order as a rule of thumb
    assert!(p.operations[i18].reason.contains("Sandvik Coromant"));
    // the bar: its minimum bore Ø17 ≤ Ø18
    let bar = lib.get("swucr-1012").unwrap();
    let ToolKind::Turning {
        min_bore_diameter, ..
    } = bar.kind
    else {
        panic!()
    };
    assert!((min_bore_diameter - 17.0).abs() < 1e-12 && min_bore_diameter <= 18.0);
    let boring: Vec<&Operation> = p
        .operations
        .iter()
        .filter(|o| {
            matches!(
                o.kind,
                OperationKind::RoughBoring | OperationKind::FinishBoring
            )
        })
        .collect();
    assert!(boring.iter().any(|o| o.tool_id == "swucr-1012"));
    // the bar stays in front of the point of the Ø18 hole's full diameter
    for o in &boring {
        let deepest = o
            .path
            .moves
            .iter()
            .map(|m| m.to.z)
            .fold(f64::INFINITY, f64::min);
        assert!(deepest >= tip18 + h(18.0) - 0.7, "{deepest}");
    }
    let critical: Vec<_> = p
        .warnings
        .iter()
        .filter(|w| w.severity == Severity::Critical)
        .collect();
    assert!(critical.is_empty(), "{critical:?}");
}

// Reference: Pappus' theorem. The material removed in a bore interval of radius R and
// length L is the volume of revolution V = π R² L, i.e. an area R·L in the (z, r) half-plane
// (centroid at R/2). The Ø16 interval (z −30 … −19) is drilled to its diameter: 8 × 11 =
// 88 mm². The front interval (z −16 … −0.81, r 11.188) is drilled and bored: its corners
// stay within what the nose radius of the bar leaves in a 90° inside corner,
// A = rε²(1 − π/4) per corner (rε 0.2 for WCMT06T304 would be 0.0086; the bar is taken at
// 0.8 as a generous bound: 2 corners ≤ 0.14 mm²).
#[test]
fn removed_area_matches_the_analytic_sections() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let (p, _) = sleeve_plan(&lib);
    let left = p.remaining_material();
    let removed = |z_back: f64, z_front: f64, r: f64| {
        let iv = MultiPolygon(vec![rect(z_back, z_front, 0.0, r)]);
        iv.unsigned_area() - left.intersection(&iv).unsigned_area()
    };
    let a16 = removed(-30.0, -19.0, 8.0);
    assert!((a16 - 88.0).abs() < 1e-3, "{a16}");
    // volume by Pappus: 2π · (R/2) · (R·L) = π R² L
    assert!((2.0 * PI * 4.0 * a16 - PI * 64.0 * 11.0).abs() < 0.1);
    let r_front = 24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.5;
    let r_front = r_front / 2.0;
    let sink = 12.0 - r_front;
    let a_front = removed(-16.0, -sink, r_front);
    let expected = r_front * (16.0 - sink);
    assert!(
        (expected - a_front).abs() < 0.14 + 0.05,
        "{a_front} vs {expected}"
    );
}

// Reference: the bar's minimum bore Ø17 (Paulimot 2285) and the closed-form drill point.
// With only the Ø18 drill, the Ø16 passage has no matching drill: the Ø18 must not enter
// it (tip not deeper than −19 − 8/tan 59°), and the interval is reported unmachined.
#[test]
fn without_a_matching_drill_the_narrow_section_is_reported() {
    let lib = only_drills(&["drill-18-er32"]);
    let (p, _) = sleeve_plan(&lib);
    let op = &p.operations[index_of(&p, "drill-18-er32")];
    let stop = -19.0 - 8.0 / 59f64.to_radians().tan();
    assert!(lowest_cut(op) >= stop - 1e-6, "{}", lowest_cut(op));
    assert!(
        p.operations.iter().all(|o| o.tool_id != "drill-16-er32"),
        "no Ø16 drill in this library"
    );
    let m = p
        .warnings
        .iter()
        .find(|w| w.message.contains("bore Ø16.000"))
        .unwrap_or_else(|| panic!("{:?}", messages(&p)));
    assert_eq!(m.severity, Severity::Incomplete);
    assert!(m.message.contains("no matching drill"), "{}", m.message);
}

// Reference: the bar's minimum bore, Paulimot article 2285: SWUCR1012J06 needs Ø17, so it
// cannot enter a Ø16 hole. With only the Ø16 drill the front section stays unmachined and
// no boring operation runs.
#[test]
fn the_bar_does_not_enter_a_hole_below_its_minimum_bore() {
    let lib = only_drills(&["drill-16-er32"]);
    let (p, _) = sleeve_plan(&lib);
    assert!(p.operations.iter().all(|o| !matches!(
        o.kind,
        OperationKind::RoughBoring | OperationKind::FinishBoring
    )));
    let m = p
        .warnings
        .iter()
        .find(|w| w.message.contains("bore Ø22.376"))
        .unwrap_or_else(|| panic!("{:?}", messages(&p)));
    assert_eq!(m.severity, Severity::Incomplete);
    assert!(m.message.contains("no boring bar fits"), "{}", m.message);
}

// Reference: collar shaft drawing (Ø12 blind bore with a 118° bottom): a drill of the
// bore's own diameter makes the hole directly.
#[test]
fn single_diameter_bore_is_drilled_directly() {
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::collar_shaft_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .unwrap();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::paulimot_12mm_with_drills(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let d = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Drilling)
        .unwrap();
    assert!(
        d.reason
            .contains("Ø12 drill makes the Ø12.000 hole directly"),
        "{}",
        d.reason
    );
}

// Reference: geometry of parting off a drilled-through bore. With the Ø16 hole drilled
// through, the blade has to reach the annular wall only: from the bar's radius R down to
// 8 − 0.5 mm, i.e. R − 7.5 mm of depth, not R. (No catalogue blade is that short; the
// test makes one, a 3 mm blade 0.1 mm longer than needed.)
#[test]
fn parting_needs_only_the_wall_around_a_drilled_through_bore() {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    let (_, r_stock) = sleeve_plan(&lib);
    lib.tools.push(Tool {
        id: "parting-short".into(),
        name: "Parting blade 3 mm, short".into(),
        number: 30,
        kind: ToolKind::Parting {
            width: 3.0,
            max_depth: r_stock - 7.5 + 0.1,
            body: None,
        },
    });
    let (p, _) = sleeve_plan(&lib);
    let part = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::PartingOff)
        .unwrap_or_else(|| panic!("{:?}", messages(&p)));
    assert_eq!(part.tool_id, "parting-short");
    assert!(
        !messages(&p)
            .iter()
            .any(|m| m.contains("reaches the centre")),
        "{:?}",
        messages(&p)
    );
    // without the drills the bore is not opened and the same blade does not do: no blade
    // reaches the centre, so (partial parting is on by default) the cut stops where the
    // longest blade reaches and says so, instead of the old "not cut off" refusal
    let mut bare = ToolLibrary::paulimot_12mm();
    bare.tools.push(lib.get("parting-short").unwrap().clone());
    let (q, _) = sleeve_plan(&bare);
    assert!(q.partial_parting.is_some(), "{:?}", messages(&q));
    assert!(messages(&q).iter().any(|m| m.contains("PARTIAL PARTING")));
    assert!(!messages(&q)
        .iter()
        .any(|m| m.contains("reaches the centre")));
}

// Reference: Sandvik Coromant, Step drilling and chamfer drilling ("Tips for step and
// chamfer drilling", retrieved 2026-12-11, "How to apply"): "First larger diameter, then
// smaller", and "make sure that the drill point angle is equal to or smaller than the large
// drill". With a 118° Ø18 and a 140° Ø16 the rule forbids larger-first: the smaller drill
// goes first and an info finding says why.
#[test]
fn point_angle_rule_decides_the_drill_order() {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    for t in &mut lib.tools {
        if t.id == "drill-16-er32" {
            if let ToolKind::Drill {
                point_angle_deg, ..
            } = &mut t.kind
            {
                *point_angle_deg = 140.0;
            }
        }
    }
    let (p, _) = sleeve_plan(&lib);
    assert!(index_of(&p, "drill-16-er32") < index_of(&p, "drill-18-er32"));
    assert!(p
        .warnings
        .iter()
        .any(|w| w.severity == Severity::Info && w.message.contains("point angle")));
    // equal angles (the library's 118°): larger first, no such note
    let (q, _) = sleeve_plan(&ToolLibrary::paulimot_12mm_with_drills());
    assert!(index_of(&q, "drill-18-er32") < index_of(&q, "drill-16-er32"));
    assert!(!messages(&q).iter().any(|m| m.contains("point angle")));
}
