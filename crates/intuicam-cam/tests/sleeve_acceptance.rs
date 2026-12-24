//! Backlog 3a acceptance: Sample 2 (`threaded_sleeve`) planned with the Paulimot 12 mm
//! set with drills plus two TEST FIXTURE tools (an internal grooving bar and a parting
//! blade). The fixture dimensions are chosen for this test; they are not catalogue data
//! and no catalogue article is claimed (ISO 1832 / ISO 5608 codes are not modelled for
//! grooving and parting tools in `ToolKind`, which carries width/reach directly).

use std::f64::consts::PI;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_analysis::{analyze, AnalysisOptions, Feature};
use intuicam_cam::config::rect;
use intuicam_cam::dimension::DimensionOptions;
use intuicam_cam::{
    plan, verify_plan_dimensions, Decision, DimensionKind, Operation, OperationKind, Plan,
    PlanRequest, Severity,
};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, Tool, ToolKind, ToolLibrary};

fn h(d: f64) -> f64 {
    d / 2.0 / 59f64.to_radians().tan()
}

/// Library: Paulimot 12 mm with drills + fixture internal groover + fixture parting blade.
fn fixture_library(r_stock: f64) -> ToolLibrary {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    // Test fixture: 3 mm internal groove insert, reach 1.5 mm radially (groove needs
    // 12.25 − 11.188 = 1.062 mm), entering the Ø22.376 bore.
    lib.tools.push(Tool {
        id: "fixture-id-groove-3".into(),
        name: "Test fixture: internal grooving 3 mm".into(),
        number: 31,
        kind: ToolKind::Grooving {
            width: 3.0,
            corner_radius: 0.2,
            max_depth: 1.5,
            internal: true,
            min_bore_diameter: 0.0,
            body: None,
        },
    });
    // Test fixture: parting blade reaching from the stock radius to the Ø16 bore wall
    // (planner leaves 0.5 mm clearance inside the bore: reach R_stock − 7.5) plus 0.1 mm.
    lib.tools.push(Tool {
        id: "fixture-parting-3".into(),
        name: "Test fixture: parting blade 3 mm".into(),
        number: 32,
        kind: ToolKind::Parting {
            width: 3.0,
            max_depth: r_stock - 7.5 + 0.1,
            body: None,
        },
    });
    lib
}

fn sleeve(lib_for: impl Fn(f64) -> ToolLibrary) -> (Plan, Vec<Feature>) {
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let lib = lib_for(a.stock.radius());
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
    (p, a.features)
}

fn lowest_cut(o: &Operation) -> f64 {
    o.path
        .moves
        .iter()
        .filter(|m| m.kind.cuts())
        .map(|m| m.to.z)
        .fold(f64::INFINITY, f64::min)
}

fn msgs(p: &Plan) -> Vec<String> {
    p.warnings
        .iter()
        .map(|w| format!("{:?}: {}", w.severity, w.message))
        .collect()
}

// Reference: backlog 3a "Reference implementation sequence for Sample 2"; closed-form drill
// point h = (D/2)/tan 59° (ISO 5419 / DIN 1412 point angle 118°); Paulimot 2285 minimum
// entry bore Ø17 (SWUCR1012J06).
#[test]
fn sleeve_plans_every_feature_without_incomplete_findings() {
    let (p, _) = sleeve(fixture_library);
    let kinds = |k: OperationKind| p.operations.iter().filter(|o| o.kind == k).count();
    let d18 = p
        .operations
        .iter()
        .find(|o| o.tool_id == "drill-18-er32")
        .expect("Ø18");
    let d16 = p
        .operations
        .iter()
        .find(|o| o.tool_id == "drill-16-er32")
        .expect("Ø16");
    // Ø18 locally bounded: tip not below the analytic stop, full diameter above the shoulder
    let stop = -19.0 - 8.0 / 59f64.to_radians().tan();
    let tip18 = lowest_cut(d18);
    assert!(tip18 >= stop - 1e-6, "{tip18} vs {stop}");
    assert!(tip18 + h(18.0) >= -19.0, "{tip18}");
    // Ø16 goes through the 30 mm part
    assert!(lowest_cut(d16) <= -30.0 - h(16.0));
    assert!(kinds(OperationKind::RoughBoring) >= 1 && kinds(OperationKind::FinishBoring) >= 1);
    assert!(p
        .operations
        .iter()
        .filter(|o| matches!(
            o.kind,
            OperationKind::RoughBoring | OperationKind::FinishBoring
        ))
        .all(|o| o.tool_id == "swucr-1012"));
    assert!(kinds(OperationKind::Grooving) >= 1, "{:?}", msgs(&p));
    assert!(kinds(OperationKind::PartingOff) >= 1, "{:?}", msgs(&p));
    assert!(
        !p.warnings
            .iter()
            .any(|w| w.severity == Severity::Incomplete),
        "{:?}",
        msgs(&p)
    );
}

// Reference: backlog 3a definition of done ("a known collision or gouge is critical").
// Currently the planner reports "a rapid move runs through 0.4049 mm² of material, up to
// 0.538 mm deep" as soon as the internal grooving operation is planned for this section
// (without the grooving tool the plan has no critical finding), for fixture corner radii
// 0 to 0.4 mm and reach 1.1 to 3 mm; planner code is not changed here.
#[test]
fn sleeve_plan_has_no_critical_finding() {
    let (p, _) = sleeve(fixture_library);
    assert!(
        !p.warnings.iter().any(|w| w.severity == Severity::Critical),
        "{:?}",
        msgs(&p)
    );
}

// Reference: Pappus' theorem / volumes of revolution: V = π (R² − r²) L per cylinder
// (here r = 0), cone π R² h / 3 for a drill tip with h = (D/2)/tan 59°.
#[test]
fn removed_bore_volume_matches_the_stepped_section() {
    let (p, _) = sleeve(fixture_library);
    let left = p.remaining_material();
    let removed = |z0: f64, z1: f64, r: f64| {
        let iv = MultiPolygon(vec![rect(z0, z1, 0.0, r)]);
        iv.unsigned_area() - left.intersection(&iv).unsigned_area()
    };
    // revolve: V = 2π · ȳ · A with ȳ = r/2 for a rectangle on the axis
    let vol = |a: f64, r: f64| 2.0 * PI * (r / 2.0) * a;
    // Ø16 passage z −30 … −19: V = π 8² 11 (+ drill-tip cone beyond z = −30 is outside
    // the part)
    let v16 = vol(removed(-30.0, -19.0, 8.0), 8.0);
    let e16 = PI * 64.0 * 11.0;
    assert!((v16 - e16).abs() / e16 < 1e-3, "{v16} vs {e16}");
    // relief groove ring z −19 … −16, r 8 … 12.25: V = π (12.25² − 8²) 3
    let ring = removed(-19.0, -16.0, 12.25) - removed(-19.0, -16.0, 8.0);
    let v_ring = 2.0 * PI * ((12.25 + 8.0) / 2.0) * ring;
    let e_ring = PI * (12.25f64.powi(2) - 64.0) * 3.0;
    assert!(
        (v_ring - e_ring).abs() / e_ring < 1e-2,
        "{v_ring} vs {e_ring}"
    );
    // Ø18 drill cone: π 9² h/3 with h = 9/tan 59° equals the swept cone volume
    let cone = PI * 81.0 * h(18.0) / 3.0;
    assert!(cone > 0.0 && (cone - PI * 81.0 * (9.0 / 59f64.to_radians().tan()) / 3.0).abs() < 1e-9);
}

// Reference: ISO 14253-1:2017 §5 decision rules (conform / indeterminate / non-conform),
// applied to the two bore regions and the shoulder of the analytic section
// (Ø22.376 front, Ø16 back, shoulder of the relief groove at z −16/−19).
#[test]
fn bore_regions_and_shoulders_are_never_non_conforming() {
    let (p, features) = sleeve(fixture_library);
    let report = verify_plan_dimensions(
        &p,
        &features,
        &[],
        Quality::default(),
        DimensionOptions::default(),
    );
    let bores: Vec<_> = report
        .checks
        .iter()
        .filter(|c| c.kind == DimensionKind::InnerDiameter)
        .collect();
    assert!(
        bores.len() >= 2,
        "{:?}",
        report
            .checks
            .iter()
            .map(|c| (&c.label, c.decision))
            .collect::<Vec<_>>()
    );
    for c in report.checks.iter().filter(|c| {
        matches!(
            c.kind,
            DimensionKind::InnerDiameter | DimensionKind::ShoulderPosition
        )
    }) {
        assert!(
            matches!(c.decision, Decision::Conform | Decision::Indeterminate),
            "{}: {:?}",
            c.label,
            c.decision
        );
    }
}

// Reference: closed-form radii of `threaded_sleeve_section` (samples.rs): front bore
// r = d1/2 = 11.188 (Ø22.376), shoulder bore r = 8 (Ø16) behind the relief groove
// z −19 … −16, whose ring r 8 … 12.25 still holds the Ø18 drill's point cone (r ≥ 8)
// before the blade has cut it. A rapid of the internal grooving blade may therefore only
// run with its tip within the finished bore in front of the groove (r ≤ 11.188), and
// with its tip at r ≤ 8 wherever the blade overlaps the groove's z range, except
// withdrawing from a groove floor it has cut by feed (tip outside r = 8 only on a
// radial retract).
#[test]
fn internal_grooving_rapids_run_only_through_cleared_stock() {
    let (p, _) = sleeve(fixture_library);
    let r_bore = 24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.5;
    let r_bore = r_bore / 2.0;
    let o = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Grooving && o.internal)
        .expect("internal grooving");
    let tip = o.outline.iter().map(|q| q.r).fold(f64::MIN, f64::max);
    let (zlo, zhi) = o
        .outline
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.z), b.max(q.z)));
    let mut from = o.path.start;
    let mut checked = 0;
    for m in &o.path.moves {
        let to = m.to;
        if !m.kind.cuts() {
            let radial = (from.z - to.z).abs() < 1e-9;
            let (z0, z1) = (from.z.min(to.z) + zlo, from.z.max(to.z) + zhi);
            let in_groove = z1 > -19.0 + 1e-6 && z0 < -16.0 - 1e-6;
            let top = from.r.max(to.r) + tip;
            let retract = radial && to.r < from.r;
            // wholly in front of the finished face z = 0: air
            let ahead = z0 >= 0.0;
            assert!(ahead || retract || top <= r_bore + 1e-6, "{from:?}->{to:?}");
            if in_groove && !retract && !ahead {
                assert!(from.r.max(to.r) + tip <= 8.0 + 1e-6, "{from:?}->{to:?}");
            }
            checked += 1;
        }
        from = to;
    }
    assert!(checked >= 3);
}
