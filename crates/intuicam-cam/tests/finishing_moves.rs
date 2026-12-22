//! The moves that make finished surfaces: the face cut by the finishing tool (#445), the
//! dwell at the bottom of a blind hole (#450) and the feed marks of a fit (#448). The
//! groove floor (#446) is in `operations.rs`, the load at shoulders (#447) in `load.rs`.
//!
//! References: `Ra = f²/(32·rε)` (Sandvik Coromant, turning formulas); the closed form
//! `rε − √(rε² − f²/4)` for the height of feed marks; DIN EN ISO 286-2:2019-09 Table 22
//! (Ø20 h6 = 0/−0.013 mm); a feed per turn leaves a spiral that one whole turn without
//! feed closes.

use intuicam_analysis::{analyze, AnalysisOptions, PartAnalysis};
use intuicam_cam::config::{rect, union_all, ConfigSpace};
use intuicam_cam::ops::drill;
use intuicam_cam::shape::tool_outline;
use intuicam_cam::{
    plan_setup, verify_plan_dimensions, Decision, DimensionKind, DimensionOptions, FitRequest,
    MoveKind, OperationKind, OperationOverride, Plan, PlanOverrides, PlanRequest, SetupPlanOptions,
};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn shaft() -> PartAnalysis {
    analyze(
        &intuicam_cam::samples::collar_shaft_mesh(),
        &MachineProfile::generic_fanuc().chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis")
}

fn planned(a: &PartAnalysis, fits: &[FitRequest], overrides: PlanOverrides) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    plan_setup(
        &PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &ToolLibrary::default_lathe(),
            quality: Quality::default(),
            fits,
            threads: &[],
        },
        &SetupPlanOptions {
            overrides,
            ..SetupPlanOptions::default()
        },
    )
    .expect("plan")
}

/// Lowest z any cutting move of the first `kind` leaves, with its nose radius and feed:
/// the tip of a round nose stands `rε` in front of its centre.
fn face_cut(p: &Plan, kind: OperationKind) -> (f64, f64, f64) {
    let op = p.operations.iter().find(|o| o.kind == kind).unwrap();
    let z = op
        .path
        .moves
        .iter()
        .filter(|m| m.kind.cuts())
        .map(|m| m.to.z - op.nose_radius)
        .fold(f64::INFINITY, f64::min);
    let feed = op
        .path
        .moves
        .iter()
        .filter_map(|m| m.kind.per_rev())
        .fold(0.0, f64::max);
    (z, op.nose_radius, feed)
}

#[test]
fn the_front_face_is_finished_to_the_roughness_asked_for() {
    let a = shaft();
    let p = planned(&a, &[], PlanOverrides::default());
    // roughing leaves an allowance in front of the face (z 0), finishing takes it
    let (rough, _, _) = face_cut(&p, OperationKind::Facing);
    assert!(rough > 0.05, "{rough}");
    let (z, nose, feed) = face_cut(&p, OperationKind::FinishFacing);
    assert!(z.abs() < 2e-3, "{z}");
    let ra = 1000.0 * feed * feed / (32.0 * nose);
    assert!(
        ra <= Quality::default().roughness_ra_um + 1e-9,
        "Ra {ra} µm"
    );
    // before the outside is finished, so that the pass along it starts on a clean face
    let at = |k| p.operations.iter().position(|o| o.kind == k).unwrap();
    assert!(at(OperationKind::RoughTurning) < at(OperationKind::FinishFacing));
    assert!(at(OperationKind::FinishFacing) < at(OperationKind::FinishTurning));
}

#[test]
fn without_the_finishing_cut_the_roughing_tool_faces_to_size() {
    // Reference: the drawing, whose front face is z 0.
    let a = shaft();
    let p = planned(
        &a,
        &[],
        PlanOverrides {
            operations: vec![OperationOverride {
                kind: OperationKind::FinishFacing,
                enabled: false,
                ..OperationOverride::default()
            }],
            ..PlanOverrides::default()
        },
    );
    assert!(p
        .operations
        .iter()
        .all(|o| o.kind != OperationKind::FinishFacing));
    let (z, _, _) = face_cut(&p, OperationKind::Facing);
    assert!(z.abs() < 2e-3, "{z}");
}

#[test]
fn a_drill_stands_a_whole_turn_at_the_bottom_of_a_blind_hole() {
    let lib = ToolLibrary::default_lathe();
    let k = tool_outline(lib.get("drill-10").unwrap()).unwrap();
    // nothing to protect near the hole: a shell of the part far outside the drill
    let part = union_all(vec![rect(-60.0, 0.0, 14.0, 15.0)]);
    let cs = ConfigSpace::new(&part, &k);
    let revs = |dwell| -> Vec<f64> {
        drill(&cs, 0.0, -40.0, -20.0, 15.0, 0.15, dwell)
            .moves
            .iter()
            .filter_map(|m| match m.kind {
                MoveKind::Dwell { revs } => Some(revs),
                _ => None,
            })
            .collect()
    };
    // 20 mm in pecks of 15: two pecks, a dwell only at the bottom
    let blind = revs(true);
    assert!(blind.len() == 1 && blind[0] >= 1.0, "{blind:?}");
    assert!(revs(false).is_empty());
}

#[test]
fn a_fit_is_judged_with_its_feed_marks() {
    let a = shaft();
    let fits = [FitRequest::parse("Ø20 h6").unwrap()];
    let p = planned(&a, &fits, PlanOverrides::default());
    let report = verify_plan_dimensions(
        &p,
        &a.features,
        &fits,
        Quality::default(),
        DimensionOptions::default(),
    );
    let (lower, upper) = (20.0 - 0.013, 20.0);
    let mut seen = 0;
    for c in report.checks.iter().filter(|c| {
        c.kind == DimensionKind::OuterDiameter
            && c.measured_mean_mm.is_some_and(|d| (d - 20.0).abs() < 0.02)
    }) {
        seen += 1;
        let (lo, hi) = (c.measured_min_mm.unwrap(), c.measured_max_mm.unwrap());
        assert!(lower < lo && hi < upper, "{lo}…{hi}");
        // the marks are really in the range, and stand in the middle of the zone
        let op = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishTurning)
            .unwrap();
        let slowest = op
            .path
            .moves
            .iter()
            .filter_map(|m| m.kind.per_rev())
            .fold(f64::INFINITY, f64::min);
        let least = op.nose_radius - (op.nose_radius.powi(2) - slowest * slowest / 4.0).sqrt();
        assert!(hi - lo >= 2.0 * least - 1e-9, "{lo}…{hi}, marks {least}");
        assert!(((lo + hi) / 2.0 - 19.9935).abs() < 1e-3, "{lo}…{hi}");
        assert_eq!(c.decision, Decision::Conform, "{c:?}");
    }
    assert!(seen > 0, "no Ø20 check");
}
