//! Planning wires in the station check and the drilled-hole capability.
//!
//! Sample 1 (collar shaft, `samples.rs`): Ø20 shaft, Ø30 collar, Ø12 blind bore.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::dimension::DimensionOptions;
use intuicam_cam::{
    plan, verify_plan_dimensions, Decision, DimensionKind, FitRequest, OperationKind, Plan,
    PlanRequest, Severity,
};
use intuicam_tooling::{
    builtin_material, DrillMaterial, IndexAxis, MachineProfile, Quality, ToolChanger, ToolKind,
    ToolLibrary,
};

fn plan_with(
    machine: &MachineProfile,
    lib: &ToolLibrary,
    fits: &[FitRequest],
) -> (Plan, Vec<intuicam_analysis::Feature>) {
    let mesh = intuicam_cam::samples::collar_shaft_mesh();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine,
        tools: lib,
        quality: Quality::default(),
        fits,
        threads: &[],
    })
    .expect("plan");
    (p, a.features)
}

fn bore_check(
    p: &Plan,
    features: &[intuicam_analysis::Feature],
    fits: &[FitRequest],
) -> intuicam_cam::DimensionCheck {
    verify_plan_dimensions(
        p,
        features,
        fits,
        Quality::default(),
        DimensionOptions::default(),
    )
    .checks
    .into_iter()
    .find(|c| c.kind == DimensionKind::InnerDiameter)
    .expect("bore check")
}

fn without_boring_bars(mut lib: ToolLibrary) -> ToolLibrary {
    lib.tools
        .retain(|t| !matches!(t.kind, ToolKind::Turning { internal: true, .. }));
    lib
}

// Reference: DIN EN ISO 286-2 Table 6: H7 at Ø12 = 0/+0.018 mm (zone 18 µm); Gühring
// technical section "Drill hole qualities" p. 15: HSS drills cut IT12 (0.18 mm at Ø12);
// ISO 14253-1:2017 §5.4: a range wider than the zone is not provably conforming.
#[test]
fn drilled_only_h7_bore_is_indeterminate_with_a_quality_finding() {
    let machine = MachineProfile::generic_fanuc();
    let fits = [FitRequest::parse("Ø12 H7").unwrap()];
    let lib = without_boring_bars(ToolLibrary::paulimot_12mm_with_drills());
    let (p, features) = plan_with(&machine, &lib, &fits);
    assert!(!p.operations.iter().any(|o| matches!(
        o.kind,
        OperationKind::RoughBoring | OperationKind::FinishBoring
    )));
    assert!(p
        .drilled_bores
        .iter()
        .any(|b| (b.diameter_mm - 12.0).abs() < 1e-6));
    let c = bore_check(&p, &features, &fits);
    assert_eq!(c.decision, Decision::Indeterminate);
    assert!(c.process_note.is_some());
    let report = verify_plan_dimensions(
        &p,
        &features,
        &fits,
        Quality::default(),
        DimensionOptions::default(),
    );
    assert!(report
        .findings()
        .iter()
        .any(|f| f.severity == Severity::Quality));
}

// Reference: ISO 286-1:2010 Table 1: IT11 at 10–18 mm = 110 µm, so Ø12 JS11 = ±0.055 mm;
// Gühring technical section "Drill hole qualities" p. 15: HSS drills cut IT12, solid
// carbide IT9 (ranges [11.973, 12.180] and [11.973, 12.043] as `drilled_hole_range`
// gives them); ISO 14253-1:2017 §5.4 with U = 2 µm: the carbide range lies inside
// [11.947, 12.053], the HSS one does not. The drill's material comes from the tool.
#[test]
fn the_drills_own_material_decides_the_drilled_hole() {
    let machine = MachineProfile::generic_fanuc();
    let fits = [FitRequest::parse("Ø12 JS11").unwrap()];
    let hss = without_boring_bars(ToolLibrary::paulimot_12mm_with_drills());
    let mut carbide = hss.clone();
    for t in &mut carbide.tools {
        if let ToolKind::Drill { material, .. } = &mut t.kind {
            *material = DrillMaterial::SolidCarbide;
        }
    }
    let (p, features) = plan_with(&machine, &hss, &fits);
    assert!(p
        .drilled_bores
        .iter()
        .all(|b| b.material == DrillMaterial::Hss));
    assert_eq!(
        bore_check(&p, &features, &fits).decision,
        Decision::Indeterminate
    );
    let (p, features) = plan_with(&machine, &carbide, &fits);
    assert!(p
        .drilled_bores
        .iter()
        .any(|b| (b.diameter_mm - 12.0).abs() < 1e-6 && b.material == DrillMaterial::SolidCarbide));
    let c = bore_check(&p, &features, &fits);
    assert_eq!(c.decision, Decision::Conform, "{c:?}");
    assert!(c.process_note.is_none());
}

// Reference: same as above; the capability applies to drilled-only bores, so a bore a
// boring bar finishes is judged by its simulated size (ISO 14253-1:2017 §5.3).
#[test]
fn bore_finished_by_boring_is_not_affected() {
    let machine = MachineProfile::generic_fanuc();
    let fits = [FitRequest::parse("Ø12 H7").unwrap()];
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let (p, features) = plan_with(&machine, &lib, &fits);
    if p.operations
        .iter()
        .any(|o| o.kind == OperationKind::FinishBoring)
    {
        assert!(p.drilled_bores.is_empty());
        assert!(bore_check(&p, &features, &fits).process_note.is_none());
    }
}

// Reference: DIN ISO 10889-1:2023-09 (tool stations of a turret) and the LinuxCNC tool
// table (a program may only call a tool a pocket holds): a two-station turret cannot
// hold the four tools this plan calls.
#[test]
fn station_mismatch_is_reported_by_the_plan() {
    let mut machine = MachineProfile::generic_fanuc();
    machine.tool_changer = ToolChanger::Turret {
        stations: 2,
        index_axis: IndexAxis::ParallelToZ,
    };
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let (p, _) = plan_with(&machine, &lib, &[]);
    assert!(p
        .warnings
        .iter()
        .any(|f| f.message.contains("fits in no free compatible station")));
    // twelve stations hold them all: no station finding
    let (ok, _) = plan_with(&MachineProfile::generic_fanuc(), &lib, &[]);
    assert!(!ok
        .warnings
        .iter()
        .any(|f| f.message.contains("compatible station")));
}
