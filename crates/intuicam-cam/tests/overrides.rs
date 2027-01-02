//! Operation overrides: what the planner does with edits to its choices.
//!
//! Expected values come from the references named at each test: LinuxCNC's G71 on the
//! same stepped shaft, the kinematic roughness `Ra = f²/(32 rε)` (Sandvik Coromant
//! turning formulas), and the tool library's own ids. The simulation of the edited plan
//! must still report what an edit leaves behind.

use intuicam_analysis::{recognize_features, StockSpec, TurnProfile};
use intuicam_cam::{
    plan_setup, MoveKind, OperationKind, OperationOverride, Plan, PlanOverrides, PlanRequest,
    RoughingStrategy, SetupPlanOptions, Severity,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolKind, ToolLibrary};

const CANON: &str = include_str!("../../../tests/reference/linuxcnc/g71_stepped_shaft.canon");

fn shaft_profile() -> TurnProfile {
    // the stepped shaft of tests/reference/linuxcnc/g71_stepped_shaft.ngc: Ø20 × 20 and
    // Ø26 × 20 from a Ø32 bar, as in tests/g71_linuxcnc.rs
    TurnProfile {
        face_recesses: Vec::new(),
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
        back_inner: Vec::new(),
        warnings: vec![],
    }
}

fn shaft_plan_with(tools: &ToolLibrary, quality: Quality, overrides: PlanOverrides) -> Plan {
    let profile = shaft_profile();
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
        ..PlanOverrides::default()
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

// Reference: LinuxCNC's G72 cycle (tests/reference/linuxcnc/g72_stepped_disc.canon):
// every roughing pass runs along −X at a constant Z, stepping by at most I towards the
// chuck; its geometry against LinuxCNC is checked in tests/g72_linuxcnc.rs. Here: the
// planner runs that pattern when asked, says so, and the finished part is the same
// (the finishing pass, not the roughing, makes the contour), with no gouge.
#[test]
fn transverse_roughing_runs_g72_passes_and_finishes_the_same_part() {
    let base = shaft_plan(PlanOverrides::default());
    // issue #252: the finishing pass grazes the part by 0.13 µm (4.7e-6 mm²), the
    // rounding of the polygon arithmetic, far below the 1 µm model accuracy
    // (COLLISION_DEPTH): no finding, and the app's line reads "no gouge"
    assert!(base.verification.gouge_depth <= intuicam_cam::plan::COLLISION_DEPTH);
    assert!(intuicam_cam::plan::simulation_findings(&base.verification, "plan").is_empty());
    assert_eq!(
        intuicam_cam::plan::gouge_summary(&base.verification),
        "no gouge"
    );
    let ap = 1.5;
    let p = shaft_plan(PlanOverrides {
        operations: vec![OperationOverride {
            depth_of_cut: Some(ap),
            ..edit(OperationKind::RoughTurning)
        }],
        roughing: Some(RoughingStrategy::Transverse),
        ..PlanOverrides::default()
    });
    let rough = |p: &Plan| {
        p.operations
            .iter()
            .find(|o| o.kind == OperationKind::RoughTurning)
            .cloned()
            .expect("roughing")
    };
    let (b, t) = (rough(&base), rough(&p));
    assert_eq!(b.roughing, Some(RoughingStrategy::Longitudinal));
    assert!(!b.edited);
    assert_eq!(t.roughing, Some(RoughingStrategy::Transverse));
    assert!(
        t.edited && t.reason.contains("transverse passes"),
        "{}",
        t.reason
    );

    // long cutting moves: radial (constant z, towards the axis) or axial (constant r)
    let passes = |o: &intuicam_cam::Operation| {
        let (mut radial, mut axial) = (Vec::new(), 0);
        // (a diameter the contour pass follows in two moves, split at a vertex where
        // the obstacle's edges meet a few nanometres apart, counts once)
        let mut last_axial: Option<Zr> = None;
        for (a, m) in o.path.segments() {
            if !matches!(m.kind, MoveKind::Feed { .. }) {
                continue;
            }
            if (a.z - m.to.z).abs() < 1e-12 && a.r - m.to.r > 1.0 {
                radial.push(m.to.z);
            } else if (a.r - m.to.r).abs() < 1e-12 && a.z - m.to.z > 1.0 {
                if last_axial.is_none_or(|e: Zr| e.distance(a) > 1e-5) {
                    axial += 1;
                }
                last_axial = Some(m.to);
            } else if a.distance(m.to) > 1e-5 {
                last_axial = None;
            }
        }
        (radial, axial)
    };
    let (radial, axial) = passes(&t);
    // 40 mm of shaft in steps of ≤ 1.5 mm: at least ⌈40/1.5⌉ = 27 radial passes; the
    // few axial moves left are the contour pass's along the diameters
    assert!(radial.len() >= 27, "{}", radial.len());
    assert!(axial <= 3, "{axial}");
    for w in radial.windows(2) {
        assert!(w[0] > w[1] && w[0] - w[1] <= ap + 1e-9, "{w:?}");
    }
    let (radial_b, axial_b) = passes(&b);
    assert!(radial_b.is_empty() && axial_b >= 3);

    // no worse than the longitudinal plan in any respect the simulation measures (both
    // carry the same sub-µm finishing contact, which roughing does not cause)
    let (vb, vt) = (&base.verification, &p.verification);
    assert!(vt.gouge_depth <= vb.gouge_depth + 1e-9, "{vt:?}");
    assert!(vt.rapid_collision_area < 1e-9, "{vt:?}");
    assert!(
        vt.holder_collision_depth <= vb.holder_collision_depth + 1e-9,
        "{vt:?}"
    );
    assert!(!p.warnings.iter().any(|w| w.severity == Severity::Critical));

    // ISO 14649-12 unidirectional_turning: its fifth attribute, feed_direction, is −x
    // for the transverse roughing and −z for the longitudinal
    let strategy_feed = |plan: &Plan| -> Vec<String> {
        let part = intuicam_cam::StepNcPart {
            profile: &shaft_profile(),
            material: &builtin_material("c45").unwrap(),
            quality: Quality::default(),
            fits: &[],
            tools: &ToolLibrary::default_lathe(),
        };
        let text = intuicam_cam::StepNcProject::from_plan("SHAFT", plan, &part).to_part21();
        let dirs: std::collections::HashMap<String, String> = text
            .lines()
            .filter_map(|l| {
                let (id, rest) = l.split_once("=DIRECTION('FEED_DIRECTION',")?;
                Some((id.to_string(), rest.trim_end_matches(");").to_string()))
            })
            .collect();
        text.lines()
            .filter_map(|l| l.split_once("=UNIDIRECTIONAL_TURNING(").map(|x| x.1))
            .filter_map(|args| dirs.get(args.split(',').nth(4)?).cloned())
            .collect()
    };
    assert_eq!(strategy_feed(&p), ["(-1.000,0.000,0.000)"]);
    assert_eq!(strategy_feed(&base), ["(0.000,0.000,-1.000)"]);
    assert!(
        (p.verification.leftover_area - base.verification.leftover_area).abs() < 1e-3,
        "{} against {}",
        p.verification.leftover_area,
        base.verification.leftover_area
    );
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

// Reference: ISO 3685:1993 clause 7.2, Table 3, maximum feed 0.8 × corner radius
// (fn ≤ 0.8·rε), and ISO 3002-1 for the symbols: a feed above it is reported.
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
        ..PlanOverrides::default()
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
    assert!(p
        .warnings
        .iter()
        .any(|f| f.severity == Severity::Info && f.contains("Finish turning left out")));
    // the simulation of the plan shows what stays: nothing without the edit, the
    // finishing allowance with it, and the plan's findings say so
    assert!(p.verification.leftover_area > base.verification.leftover_area + 1e-3);
    assert!(p.verification.leftover_depth > 0.1, "{:?}", p.verification);
    assert!(p.warnings.iter().any(|f| f.severity == Severity::Incomplete
        && f.starts_with("simulation")
        && f.contains("Finish turning left out")));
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

/// The threaded sleeve (Ø36 × 30, Ø22.376 front bore, Ø16 passage) planned with the
/// Paulimot 12 mm set and its DIN 1897 drills, with `overrides`.
fn sleeve_plan(tools: &ToolLibrary, overrides: PlanOverrides) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    let a = intuicam_analysis::analyze(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        &machine.chuck,
        &intuicam_analysis::AnalysisOptions::default(),
    )
    .expect("analysis");
    plan_setup(
        &PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools,
            quality: Quality::default(),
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

fn sleeve_with(o: OperationOverride) -> Plan {
    sleeve_plan(
        &ToolLibrary::paulimot_12mm_with_drills(),
        PlanOverrides {
            operations: vec![o],
            ..PlanOverrides::default()
        },
    )
}

// Reference: the kinematic roughness Ra = f²/(32·rε) (Sandvik Coromant turning formulas),
// the same closed form as for external finishing; ISO 3685:1993 7.2 Table 3 for the feed
// bound fn ≤ 0.8·rε. A feed on the finishing bar reaches the operation and its Ra.
#[test]
fn boring_finishing_feed_gives_the_kinematic_roughness() {
    let f = 0.06;
    let p = sleeve_with(OperationOverride {
        feed_per_rev: Some(f),
        cutting_speed: Some(150.0),
        ..edit(OperationKind::FinishBoring)
    });
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishBoring)
        .expect("finish boring");
    assert!(op.edited);
    assert!((op.cutting.feed_per_rev - f).abs() < 1e-12);
    assert!((op.cutting.cutting_speed - 150.0).abs() < 1e-12);
    let ra = f * f / (32.0 * op.nose_radius) * 1000.0;
    assert!((op.cutting.expected_ra_um.unwrap() - ra).abs() < 1e-9);
    assert!(f <= 0.8 * op.nose_radius);
    // a feed above 0.8·rε is reported for boring as for turning
    let big = 0.8 * op.nose_radius + 0.1;
    let q = sleeve_with(OperationOverride {
        feed_per_rev: Some(big),
        ..edit(OperationKind::FinishBoring)
    });
    assert!(
        q.warnings
            .iter()
            .any(|w| w.severity == Severity::Quality && w.contains("ISO 3685")),
        "{:?}",
        q.warnings
    );
    // rough boring takes a depth of cut
    let r = sleeve_with(OperationOverride {
        depth_of_cut: Some(0.3),
        ..edit(OperationKind::RoughBoring)
    });
    let rb = r
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::RoughBoring)
        .unwrap();
    assert!((rb.cutting.depth_of_cut - 0.3).abs() < 1e-12 && rb.edited);
}

// Reference: no outside reference (regression test); the bore residual finding is the
// planner's own report of material left. Drilling left out must not hide the bore: no
// drill runs, no bar starts from a hole that was not made, and every bore interval is
// reported as not machined, with the override as the reason.
#[test]
fn disabling_drilling_reports_the_bore_as_not_machined() {
    let p = sleeve_with(OperationOverride {
        enabled: false,
        ..edit(OperationKind::Drilling)
    });
    assert!(p
        .operations
        .iter()
        .all(|o| o.kind != OperationKind::Drilling));
    assert!(p.operations.iter().all(|o| !matches!(
        o.kind,
        OperationKind::RoughBoring | OperationKind::FinishBoring
    )));
    for d in ["Ø22.376", "Ø16.000"] {
        let f = p
            .warnings
            .iter()
            .find(|w| w.message.contains(&format!("bore {d}")))
            .unwrap_or_else(|| panic!("no finding for {d}: {:?}", p.warnings));
        assert_eq!(f.severity, Severity::Incomplete);
        assert!(f.contains("not machined"), "{f}");
        assert!(f.contains("drilling left out"), "{f}");
    }
    assert!(p
        .warnings
        .iter()
        .any(|w| w.severity == Severity::Info && w.contains("left out")));
}

// Reference: no outside reference (regression test): a drill override is cutting data
// for every drill of the stepped bore (vc, fn), and a drill that matches no section is
// not used, with a finding, while the planner's drills are kept.
#[test]
fn drilling_data_applies_to_every_drill_and_an_unusable_tool_falls_back() {
    let base = sleeve_plan(
        &ToolLibrary::paulimot_12mm_with_drills(),
        PlanOverrides::default(),
    );
    let n = base
        .operations
        .iter()
        .filter(|o| o.kind == OperationKind::Drilling)
        .count();
    assert!(n >= 2, "stepped bore: a sequence of drills");
    let p = sleeve_with(OperationOverride {
        feed_per_rev: Some(0.05),
        cutting_speed: Some(20.0),
        ..edit(OperationKind::Drilling)
    });
    let drills: Vec<_> = p
        .operations
        .iter()
        .filter(|o| o.kind == OperationKind::Drilling)
        .collect();
    assert_eq!(drills.len(), n);
    for d in &drills {
        assert!(d.edited);
        assert!((d.cutting.feed_per_rev - 0.05).abs() < 1e-12);
        assert!((d.cutting.cutting_speed - 20.0).abs() < 1e-12);
    }
    assert!(p.warnings.iter().all(|w| !w.contains("not supported yet")));
    // a depth of cut does not apply to a drill
    let q = sleeve_with(OperationOverride {
        depth_of_cut: Some(1.0),
        ..edit(OperationKind::Drilling)
    });
    assert!(q
        .warnings
        .iter()
        .any(|w| w.severity == Severity::Info
            && w.contains("Drilling: depth-of-cut override ignored")));
    // a drill of the library that fits no section (Ø5 leaves no boring allowance and
    // matches nothing): reported, the planner's drills stay
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let small = lib
        .drills()
        .into_iter()
        .find(
            |t| matches!(t.kind, ToolKind::Drill { diameter, .. } if (diameter - 5.0).abs() < 1e-9),
        )
        .expect("a Ø5 drill")
        .id
        .clone();
    let r = sleeve_with(OperationOverride {
        tool_id: Some(small.clone()),
        ..edit(OperationKind::Drilling)
    });
    assert!(r.warnings.iter().any(|w| w.severity == Severity::Incomplete
        && w.contains(&format!("Drilling: tool {small} is not used"))));
    let ids = |p: &Plan| -> Vec<String> {
        p.operations
            .iter()
            .filter(|o| o.kind == OperationKind::Drilling)
            .map(|o| o.tool_id.clone())
            .collect()
    };
    assert_eq!(ids(&r), ids(&base));
}

// Reference: Paulimot article 2285 (SWUCR1012J06), minimum bore Ø17, a hard limit of the
// library. A bar whose minimum bore exceeds the drilled hole cannot be chosen by an
// override: incomplete finding, the planner's bar is kept.
#[test]
fn a_boring_bar_override_below_its_minimum_bore_falls_back() {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    let mut big = lib.get("swucr-1012").unwrap().clone();
    big.id = "bar-min-40".into();
    big.number = 99;
    if let ToolKind::Turning {
        min_bore_diameter, ..
    } = &mut big.kind
    {
        *min_bore_diameter = 40.0;
    }
    lib.tools.push(big);
    for kind in [OperationKind::RoughBoring, OperationKind::FinishBoring] {
        let p = sleeve_plan(
            &lib,
            PlanOverrides {
                operations: vec![OperationOverride {
                    tool_id: Some("bar-min-40".into()),
                    ..edit(kind)
                }],
                ..PlanOverrides::default()
            },
        );
        let op = p
            .operations
            .iter()
            .find(|o| o.kind == kind)
            .unwrap_or_else(|| panic!("{kind:?} planned"));
        assert_eq!(op.tool_id, "swucr-1012", "{kind:?}");
        assert!(
            p.warnings.iter().any(|w| w.severity == Severity::Incomplete
                && w.contains("bar-min-40")
                && w.contains("minimum bore Ø40.0")
                && w.contains("planner's bar is kept")),
            "{kind:?}: {:?}",
            p.warnings
        );
    }
    // an external tool is not an internal turning tool
    let p = sleeve_with(OperationOverride {
        tool_id: Some("swucr-1012".into()),
        ..edit(OperationKind::Drilling)
    });
    assert!(p
        .warnings
        .iter()
        .any(|w| w.severity == Severity::Incomplete && w.contains("not a drill")));
}

// Reference: ISO 841 / DIN 66217 (X radial, positive away from the axis) and the DIN 1897
// 118° point closed form h = (D/2)/tan 59°: the Ø18 drill (stopped short of the Ø16
// shoulder at z = -19) is at full diameter down to z = -18.399, and below its radius
// r0 = 9 it has cleared the bore. The bars bore from there out: no boring point may lie
// below r0 at a depth the Ø18 drill cleared, and none past the axis anywhere. Issue
// #190: the contour ran down the wall at z ≈ -18, through the axis and around the far
// side of the bore (lowest point r = -20.4), with and without an ap override.
#[test]
fn boring_stops_at_the_drilled_hole_and_never_crosses_the_axis() {
    let rough_ap = |ap: f64| OperationOverride {
        depth_of_cut: Some(ap),
        ..edit(OperationKind::RoughBoring)
    };
    let plans = [
        (
            "default",
            sleeve_plan(
                &ToolLibrary::paulimot_12mm_with_drills(),
                PlanOverrides::default(),
            ),
        ),
        ("rough boring ap 0.5", sleeve_with(rough_ap(0.5))),
    ];
    let r0 = 9.0;
    let z_full = -18.399;
    for (name, p) in &plans {
        let bores: Vec<_> = p
            .operations
            .iter()
            .filter(|o| {
                matches!(
                    o.kind,
                    OperationKind::RoughBoring | OperationKind::FinishBoring
                )
            })
            .collect();
        assert_eq!(bores.len(), 2, "{name}: rough and finish boring");
        for o in bores {
            for (_, m) in o.path.segments() {
                assert!(
                    m.to.r >= 0.0,
                    "{name}: {:?} past the axis at {:?}",
                    o.kind,
                    m.to
                );
                if m.kind.cuts() {
                    // the nose edge (centre less rε) stays in the Ø18 drill's full
                    // diameter, never deeper
                    assert!(
                        m.to.z - o.nose_radius >= z_full - 1e-3,
                        "{name}: {:?} feeds past the Ø18 drill's depth at {:?}",
                        o.kind,
                        m.to
                    );
                }
            }
        }
        // finish boring's contour ends where the wall in front of the Ø18 drill's
        // cone meets the drilled hole, at the nose centre's depth z_full + rε
        let fin = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishBoring)
            .unwrap();
        assert!(
            fin.path.segments().any(|(_, m)| m.kind.cuts()
                && (m.to.r - r0).abs() < 1e-3
                && (m.to.z - (z_full + fin.nose_radius)).abs() < 2e-3),
            "{name}: finish boring does not end on the drilled hole at z {}",
            z_full + fin.nose_radius
        );
        assert!(
            p.warnings
                .iter()
                .all(|f| !f.message.contains("spindle axis")),
            "{name}: {:?}",
            p.warnings
        );
    }
}

#[test]
fn cutting_data_outside_its_usable_range_keeps_the_planners_values() {
    // Reference: none for the bounds (regression values, see `overrides::AP_RANGE`):
    // #306, where ap 1e-7 ran the planner out of memory and fn 1e-9 posted G1 with F0.
    // The planner's own values are those of the plan without edits.
    let base = shaft_plan(PlanOverrides::default());
    let data = |p: &Plan, k| {
        p.operations
            .iter()
            .find(|o| o.kind == k)
            .map(|o| o.cutting)
            .unwrap()
    };
    for (kind, o) in [
        (
            OperationKind::RoughTurning,
            OperationOverride {
                depth_of_cut: Some(1e-7),
                ..edit(OperationKind::RoughTurning)
            },
        ),
        (
            OperationKind::FinishTurning,
            OperationOverride {
                feed_per_rev: Some(1e-9),
                ..edit(OperationKind::FinishTurning)
            },
        ),
        (
            OperationKind::RoughTurning,
            OperationOverride {
                cutting_speed: Some(1e9),
                ..edit(OperationKind::RoughTurning)
            },
        ),
    ] {
        let t = std::time::Instant::now();
        let p = shaft_plan(PlanOverrides {
            operations: vec![o],
            ..PlanOverrides::default()
        });
        assert!(
            t.elapsed().as_secs_f64() < 10.0,
            "{kind:?} took {:?}",
            t.elapsed()
        );
        let (a, b) = (data(&p, kind), data(&base, kind));
        assert_eq!(a.depth_of_cut, b.depth_of_cut, "{kind:?}");
        assert_eq!(a.feed_per_rev, b.feed_per_rev, "{kind:?}");
        assert_eq!(a.cutting_speed, b.cutting_speed, "{kind:?}");
        assert!(
            p.warnings
                .iter()
                .any(|w| w.severity == Severity::Incomplete
                    && w.message.contains("outside the usable")),
            "{kind:?}: {:?}",
            p.warnings
        );
    }
}
