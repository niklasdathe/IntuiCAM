//! Operation overrides: what the planner does with edits to its choices.
//!
//! Expected values come from the references named at each test: LinuxCNC's G71 on the
//! same stepped shaft, the kinematic roughness `Ra = f²/(32 rε)` (Sandvik Coromant
//! turning formulas), and the tool library's own ids. The simulation of the edited plan
//! must still report what an edit leaves behind.

use intuicam_analysis::{recognize_features, StockSpec, TurnProfile};
use intuicam_cam::{
    plan_setup, MoveKind, OperationKind, OperationOverride, Plan, PlanOverrides, PlanRequest,
    SetupPlanOptions, Severity,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

const CANON: &str = include_str!("../../../tests/reference/linuxcnc/g71_stepped_shaft.canon");

fn shaft_plan_with(tools: &ToolLibrary, quality: Quality, overrides: PlanOverrides) -> Plan {
    // the stepped shaft of tests/reference/linuxcnc/g71_stepped_shaft.ngc: Ø20 × 20 and
    // Ø26 × 20 from a Ø32 bar, as in tests/g71_linuxcnc.rs
    let profile = TurnProfile {
        outer: [
            (0.0, 0.0),
            (0.0, 10.0),
            (-20.0, 10.0),
            (-20.0, 13.0),
            (-40.0, 13.0),
            (-40.0, 0.0),
        ]
        .iter()
        .map(|&(z, r)| Zr::new(z, r))
        .collect(),
        inner: vec![],
        length: 40.0,
        max_radius: 13.0,
        through_bore: false,
        warnings: vec![],
    };
    let stock = StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 32.0,
        length: 77.0,
        front_allowance: 0.0,
        chuck_face_z: -50.0,
        parting_z: -40.0,
        fits_chuck: true,
        reason: String::new(),
    };
    let features = recognize_features(&profile);
    let machine = MachineProfile::generic_fanuc();
    let material = builtin_material("c45").unwrap();
    plan_setup(
        &PlanRequest {
            profile: &profile,
            features: &features,
            stock: &stock,
            material: &material,
            machine: &machine,
            tools,
            quality,
            threads: &[],
            fits: &[],
        },
        &SetupPlanOptions {
            overrides,
            ..SetupPlanOptions::default()
        },
    )
    .expect("plan")
}

fn shaft_plan(overrides: PlanOverrides) -> Plan {
    shaft_plan_with(&ToolLibrary::default_lathe(), Quality::default(), overrides)
}

fn edit(kind: OperationKind) -> OperationOverride {
    OperationOverride {
        kind,
        ..OperationOverride::default()
    }
}

/// Radii of the reference's axial feed moves (constant X, Z changing by more than 1 mm).
fn reference_axial_levels() -> Vec<f64> {
    let mut at: Option<(f64, f64)> = None; // (x, z)
    let mut out: Vec<f64> = Vec::new();
    for line in CANON.lines() {
        let feed = line.starts_with("STRAIGHT_FEED");
        if !(feed || line.starts_with("STRAIGHT_TRAVERSE")) {
            continue;
        }
        let a: Vec<f64> = line
            .split('(')
            .nth(1)
            .unwrap()
            .trim_end_matches(')')
            .split(',')
            .map(|v| v.trim().parse().unwrap())
            .collect();
        let now = (a[0], a[2]);
        if let Some(p) = at {
            if feed && (p.0 - now.0).abs() < 1e-9 && (p.1 - now.1).abs() > 1.0 {
                out.push(now.0);
            }
        }
        at = Some(now);
    }
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    out
}

// Reference: LinuxCNC G71 (`G71 Q100 X16 Z2 D0.2 I2 R0.5`, canon in
// tests/reference/linuxcnc/g71_stepped_shaft.canon): axial roughing passes at X 14, 12
// and 10.2 (the last at the profile plus the 0.2 allowance D; the pass at 16 is in air).
// LinuxCNC steps by I = 2 and ends on the remainder; ours divides the depth evenly into
// passes of at most ap, so the levels may differ by at most ap − remainder = 0.2 mm
// while the pass count, the last level (profile + D) and the bound on the step agree.
#[test]
fn rough_turning_follows_linuxcnc_g71_with_ap_and_allowance_overridden() {
    let reference = reference_axial_levels();
    let mut ref_passes: Vec<f64> = reference.iter().copied().filter(|x| *x < 13.1).collect();
    ref_passes.sort_by(f64::total_cmp);
    ref_passes.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert_eq!(ref_passes, [10.2, 12.0]);
    let ref_roughing: Vec<f64> = reference
        .iter()
        .copied()
        .filter(|x| *x < 16.0 - 1e-9 && *x > 13.5)
        .collect();
    assert_eq!(ref_roughing, [14.0]);
    // roughing passes (14, 12) and the pass at the profile plus D (10.2)
    let ref_levels = [10.2, 12.0, 14.0];

    let ap = 2.0;
    let d = 0.2;
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            depth_of_cut: Some(ap),
            ..edit(OperationKind::RoughTurning)
        }],
        finish_allowance: Some(d),
    });
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::RoughTurning)
        .expect("roughing");
    assert!(
        op.edited && op.reason.ends_with("(edited)"),
        "{}",
        op.reason
    );
    assert!((op.cutting.depth_of_cut - ap).abs() < 1e-12);

    // axial feed passes of the nose centre; the reference programs the imaginary tip,
    // rε below the centre in X (see tests/g71_linuxcnc.rs)
    let mut levels: Vec<f64> = Vec::new();
    for (a, m) in op.path.segments() {
        if matches!(m.kind, MoveKind::Feed { .. })
            && (a.r - m.to.r).abs() < 1e-12
            && (a.z - m.to.z).abs() > 5.0
        {
            levels.push(m.to.r - op.nose_radius);
        }
    }
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    // our levels below the final contour pass's at the shoulder (13.2): 10.2, 12.1, 14.07
    let ours: Vec<f64> = levels.iter().copied().filter(|x| *x < 14.5).collect();
    // the contour pass adds the 13.2 level on the large diameter
    let passes: Vec<f64> = ours
        .iter()
        .copied()
        .filter(|x| (x - 13.0 - d).abs() > 1e-2)
        .collect();
    assert_eq!(passes.len(), ref_levels.len(), "{levels:?}");
    for (o, r) in passes.iter().zip(ref_levels) {
        assert!((o - r).abs() <= 0.2 + 1e-3, "{o} against {r}");
    }
    assert!((passes[0] - 10.2).abs() < 1e-2, "last level is profile + D");
    assert!(passes.windows(2).all(|w| w[1] - w[0] <= ap + 1e-9));
    // and the allowance is what roughing leaves
    assert!(op.reason.contains("0.20 mm left for finishing"));
}

// Reference: kinematic roughness Ra = f²/(32·rε) (Sandvik Coromant turning formulas;
// ISO 21920-2 defines Ra). The expected value is computed here from the closed form.
#[test]
fn finishing_feed_gives_the_kinematic_roughness_and_is_checked_against_the_target() {
    let fn_ = 0.15;
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            feed_per_rev: Some(fn_),
            ..edit(OperationKind::FinishTurning)
        }],
        ..PlanOverrides::default()
    });
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    let re = op.nose_radius;
    let expected = fn_ * fn_ / (32.0 * re) * 1000.0;
    assert!((op.cutting.expected_ra_um.unwrap() - expected).abs() < 1e-9);
    assert!((op.cutting.feed_per_rev - fn_).abs() < 1e-12);
    assert!(op.edited);
    // the default target is Ra 1.6 µm: this feed gives more, so it is reported
    assert!(expected > Quality::default().roughness_ra_um);
    assert!(
        p.warnings
            .iter()
            .any(|f| f.severity == Severity::Quality && f.contains("Ra = f²/(32 rε)")),
        "{:?}",
        p.warnings
    );

    // a feed within the target raises none of these findings
    let ok = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            feed_per_rev: Some(0.1),
            ..edit(OperationKind::FinishTurning)
        }],
        ..PlanOverrides::default()
    });
    assert!(ok.warnings.iter().all(|f| !f.contains("Ra = f²/(32 rε)")));
}

// Reference: insert makers' rule of thumb fn ≤ 0.8·rε (Sandvik Coromant; catalogue page
// unverified, see the doc comment of MAX_FEED_PER_NOSE_RADIUS), and ISO 3002-1 for the
// symbols. A regression test of the rule: a feed above it is reported.
#[test]
fn feed_above_the_nose_radius_rule_is_reported() {
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            feed_per_rev: Some(0.9),
            ..edit(OperationKind::RoughTurning)
        }],
        ..PlanOverrides::default()
    });
    assert!(p
        .warnings
        .iter()
        .any(|f| f.severity == Severity::Quality && f.contains("nose radius")));
}

// Reference: no outside reference for the handling of bad input (regression test):
// a value that is not a positive number is rejected with an incomplete finding and the
// planner's value stays; an out-of-range allowance is reported and the planner's kept.
#[test]
fn invalid_numbers_keep_the_planners_values() {
    let base = shaft_plan(PlanOverrides::default());
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            feed_per_rev: Some(f64::NAN),
            cutting_speed: Some(-1.0),
            ..edit(OperationKind::FinishTurning)
        }],
        finish_allowance: Some(50.0),
    });
    let get = |p: &Plan| {
        p.operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishTurning)
            .unwrap()
            .cutting
    };
    assert_eq!(get(&p), get(&base));
    assert!(p
        .operations
        .iter()
        .all(|o| !o.edited && !o.reason.contains("(edited)")));
    let n = p
        .warnings
        .iter()
        .filter(|f| f.severity == Severity::Incomplete && f.contains("not a positive number"))
        .count();
    assert_eq!(n, 2);
    assert!(p
        .warnings
        .iter()
        .any(|f| f.severity == Severity::Quality && f.contains("finish allowance")));
}

// Reference: ISO 14649-12 / the plan's own simulation: material an operation would have
// removed stays, and the simulation of the plan reports it (here the finishing cut's
// allowance, which the part's tolerance does not allow to stay). No standard gives the
// wording: a regression test that the omission is reported, not hidden.
#[test]
fn a_disabled_operation_is_left_out_and_its_material_is_reported() {
    let base = shaft_plan(PlanOverrides::default());
    assert!(base
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::FinishTurning));
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            enabled: false,
            ..edit(OperationKind::FinishTurning)
        }],
        ..PlanOverrides::default()
    });
    assert!(p
        .operations
        .iter()
        .all(|o| o.kind != OperationKind::FinishTurning));
    assert!(
        p.warnings
            .iter()
            .any(|f| f.severity == Severity::Info
                && f.contains("Finish turning left out by override"))
    );
    // the simulation of the plan shows what stays: nothing without the edit, the
    // finishing allowance with it, and the plan's findings say so
    assert!(p.verification.leftover_area > base.verification.leftover_area + 1e-3);
    assert!(p.verification.leftover_depth > 0.1, "{:?}", p.verification);
    assert!(p.warnings.iter().any(|f| f.severity == Severity::Incomplete
        && f.starts_with("simulation")
        && f.contains("Finish turning left out by override")));
    assert!(base.warnings.iter().all(|f| !f.contains("left out")));
}

// Reference: the tool library itself (ids of the Paulimot 12 mm set) and ISO 5608
// (holder hand: left-hand holders cut towards the tailstock and are not offered). A
// regression test: the tool asked for is used; an unknown id is reported and the
// planner's pick stays.
#[test]
fn a_tool_override_picks_the_tool_or_falls_back_with_a_finding() {
    let lib = ToolLibrary::builtin().remove(0);
    let quality = Quality::default();
    let base = shaft_plan_with(&lib, quality, PlanOverrides::default());
    let rough = |p: &Plan| {
        p.operations
            .iter()
            .find(|o| o.kind == OperationKind::RoughTurning)
            .unwrap()
            .tool_id
            .clone()
    };
    let planner_pick = rough(&base);
    let other = ["sclcr-1212", "sdjcr-1212", "sdncn-1212", "ssscr-1215"]
        .into_iter()
        .find(|id| *id != planner_pick)
        .unwrap();
    let ov = |id: &str| PlanOverrides {
        operations: vec![OperationOverride {
            tool_id: Some(id.to_string()),
            ..edit(OperationKind::RoughTurning)
        }],
        ..PlanOverrides::default()
    };
    let p = shaft_plan_with(&lib, quality, ov(other));
    assert_eq!(rough(&p), other);
    assert!(p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::RoughTurning && o.edited));

    for bad in ["no-such-tool", "sclcl-1212", "swucr-1012"] {
        let p = shaft_plan_with(&lib, quality, ov(bad));
        assert_eq!(rough(&p), planner_pick, "{bad}");
        assert!(
            p.warnings
                .iter()
                .any(|f| f.severity == Severity::Incomplete && f.contains(bad)),
            "{bad}: {:?}",
            p.warnings
        );
    }
}

// Reference: no outside reference (regression test). Drilling and boring are being
// reworked: their overrides are ignored and said so.
#[test]
fn drilling_and_boring_overrides_are_ignored_with_a_note() {
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            enabled: false,
            ..edit(OperationKind::Drilling)
        }],
        ..PlanOverrides::default()
    });
    assert!(p.warnings.iter().any(|f| f.severity == Severity::Info
        && f.contains("overrides for drilling and boring are not supported yet")));
}
