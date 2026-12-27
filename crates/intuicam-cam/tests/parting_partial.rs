//! Partial parting off: the blade is shorter than the bar's radius, so the cut stops where
//! the blade's reach ends and a web is left for the operator.
//!
//! No standard governs a partial cut; the expected values are closed-form geometry (the
//! web radius is the bar radius minus the blade's catalogue reach, `r_web = R - reach`,
//! reach 10.8 mm caliper-measured by the owner on the Paulimot QA1212R-03 blade: its
//! 2.5 mm neck keeps its width to 10.8 mm behind the tip, see
//! `assets/tools/solidcraft/measurements/qa-1212.json`). That closed form holds for a
//! blade whose holder body is unknown: its reach counts from the raw bar. With the
//! measured body, the reach counts from the bar as turning left it (#394), checked at
//! the end of this file. The "not cut off" refusal with the option off is a
//! regression test (no outside reference).

use intuicam_analysis::{StockForm, StockSpec, TurnProfile};
use intuicam_cam::{
    plan_setup, Finding, OperationKind, OperationOverride, Plan, PlanOverrides, PlanRequest,
    SetupPlanOptions, Severity,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolKind, ToolLibrary};

const REACH: f64 = 10.8;

/// The built-in Paulimot set with the parting blades' holder bodies removed: a blade
/// without a known holder counts its reach from the raw bar, `r_web = R - reach`.
fn bodiless(mut lib: ToolLibrary) -> ToolLibrary {
    for t in &mut lib.tools {
        if let ToolKind::Parting { body, .. } = &mut t.kind {
            *body = None;
        }
    }
    lib
}

fn profile(r: f64, bore_r: Option<f64>) -> TurnProfile {
    let inner = bore_r.map_or(vec![], |b| vec![Zr::new(-40.0, b), Zr::new(0.0, b)]);
    TurnProfile {
        face_recesses: Vec::new(),
        outer: vec![
            Zr::new(0.0, bore_r.unwrap_or(0.0)),
            Zr::new(0.0, r),
            Zr::new(-40.0, r),
            Zr::new(-40.0, bore_r.unwrap_or(0.0)),
        ],
        inner,
        length: 40.0,
        max_radius: r,
        through_bore: bore_r.is_some(),
        back_inner: Vec::new(),
        warnings: vec![],
    }
}

fn plan_for(bar_d: f64, bore_r: Option<f64>, opts: &SetupPlanOptions) -> Plan {
    let lib = bodiless(if bore_r.is_some() {
        ToolLibrary::paulimot_12mm_with_drills()
    } else {
        ToolLibrary::builtin().remove(0)
    });
    plan_part(10.0, bar_d, bore_r, &lib, opts)
}

fn plan_part(
    part_r: f64,
    bar_d: f64,
    bore_r: Option<f64>,
    lib: &ToolLibrary,
    opts: &SetupPlanOptions,
) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    let prof = profile(part_r, bore_r);
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: bar_d,
        length: 77.0,
        front_allowance: 1.0,
        chuck_face_z: -50.0,
        parting_z: -40.0,
        fits_chuck: true,
        reason: String::new(),
    };
    plan_setup(
        &PlanRequest {
            profile: &prof,
            features: &[],
            stock: &stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: lib,
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        },
        opts,
    )
    .expect("plan")
}

/// Corner radius of the parting blade outline (`shape::tool_outline`); the path is the
/// corner's centre, so the tip is this much below it.
const RC: f64 = 0.1;

/// Lowest radius the blade's tip reaches in the parting operation.
fn lowest_r(p: &Plan) -> f64 {
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::PartingOff)
        .expect("parting off");
    op.path
        .segments()
        .map(|(a, m)| a.r.min(m.to.r))
        .fold(f64::INFINITY, f64::min)
        - RC
}

fn has(p: &Plan, sev: Severity, text: &str) -> bool {
    p.warnings
        .iter()
        .any(|f: &Finding| f.severity == sev && f.message.contains(text))
}

#[test]
fn library_blade_reaches_10_8_mm() {
    let lib = ToolLibrary::builtin().remove(0);
    let max = lib
        .tools
        .iter()
        .filter_map(|t| match t.kind {
            ToolKind::Parting { max_depth, .. } => Some(max_depth),
            _ => None,
        })
        .fold(0.0, f64::max);
    assert!((max - REACH).abs() < 1e-9, "{max}");
}

// Reference: closed-form geometry, r_web = R - reach = 15 - 10.8 = 4.2 mm (web Ø8.4).
#[test]
fn big_bar_is_parted_partway_by_default() {
    let p = plan_for(30.0, None, &SetupPlanOptions::default());
    assert!(
        (lowest_r(&p) - (15.0 - REACH)).abs() < 1e-6,
        "{}",
        lowest_r(&p)
    );
    let pp = p.partial_parting.as_ref().expect("partial");
    assert!((pp.web_diameter - 8.4).abs() < 1e-6);
    assert!(pp.inner_diameter.abs() < 1e-9);
    assert!((pp.web_depth() - 4.2).abs() < 1e-6);
    assert!((pp.reach - REACH).abs() < 1e-9 && (pp.needed - 15.0).abs() < 1e-6);
    assert!((pp.cut_z - (-40.0)).abs() < 5.0, "{}", pp.cut_z);
    assert!(has(&p, Severity::Incomplete, "PARTIAL PARTING"));
    assert!(!p
        .warnings
        .iter()
        .any(|f| f.severity == Severity::Critical && f.message.contains("parting")));
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::PartingOff)
        .unwrap();
    assert!(op.reason.contains("web left"), "{}", op.reason);
}

// Regression (no outside reference): with the option off the old refusal stays.
#[test]
fn option_off_keeps_the_refusal() {
    let p = plan_for(
        30.0,
        None,
        &SetupPlanOptions {
            partial_parting: false,
            ..SetupPlanOptions::default()
        },
    );
    assert!(!p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::PartingOff));
    assert!(has(&p, Severity::Incomplete, "the part is not cut off"));
    assert!(p.partial_parting.is_none());
}

// Reference: closed-form geometry: a Ø16 bar (R = 8) is within the 10.8 mm reach.
#[test]
fn bar_within_reach_is_parted_fully() {
    let p = plan_for(16.0, None, &SetupPlanOptions::default());
    assert!(p.partial_parting.is_none());
    assert!(!has(&p, Severity::Incomplete, "PARTIAL PARTING"));
    assert!(lowest_r(&p) <= 0.0 + 1e-9);
}

// Reference: closed-form geometry: a drilled through bore Ø16 (r 8) in a Ø40 bar (R 20)
// leaves a wall from r 7.5 (bore wall less the 0.5 mm the cut keeps off it) to 20, i.e.
// 12.5 mm > 10.8; the blade stops at R - reach = 9.2, a ring from Ø15 to Ø18.4.
#[test]
fn bore_wall_beyond_reach_leaves_a_ring() {
    let p = plan_for(40.0, Some(8.0), &SetupPlanOptions::default());
    let pp = p
        .partial_parting
        .as_ref()
        .unwrap_or_else(|| panic!("no partial parting: {:?}", p.warnings));
    assert!((pp.web_diameter - 18.4).abs() < 1e-6, "{pp:?}");
    assert!((pp.inner_diameter - 15.0).abs() < 1e-6, "{pp:?}");
    assert!((pp.web_depth() - 1.7).abs() < 1e-6);
    assert!((lowest_r(&p) - 9.2).abs() < 1e-6);
    assert!(has(&p, Severity::Incomplete, "a ring from"));
}

// Reference: closed-form geometry: a bore turned to Ø22 (r 11) in a Ø40 bar. The blade's tip
// stops at R - reach = 9.2, inside the bore's wall, so the part comes free; the ring that
// the drill leaves below r 9.2 stands behind the cut and belongs to the bar.
#[test]
fn bored_wall_within_reach_is_parted_fully() {
    let lib = bodiless(ToolLibrary::paulimot_12mm_with_drills());
    let p = plan_part(15.0, 40.0, Some(11.0), &lib, &SetupPlanOptions::default());
    assert!((lowest_r(&p) - 9.2).abs() < 1e-6, "{}", lowest_r(&p));
    assert!(p.partial_parting.is_none(), "{:?}", p.partial_parting);
    assert!(!has(&p, Severity::Incomplete, "PARTIAL PARTING"));
}

/// The Paulimot set plus a second, shorter parting blade (reach 6 mm), for overrides.
fn lib_with_short_blade() -> ToolLibrary {
    let mut lib = bodiless(ToolLibrary::builtin().remove(0));
    let mut short = lib.get("qa-1212").unwrap().clone();
    short.id = "short-blade".into();
    short.number = 10;
    if let ToolKind::Parting {
        max_depth, body, ..
    } = &mut short.kind
    {
        *max_depth = 6.0;
        *body = None;
    }
    lib.tools.push(short);
    lib
}

fn plan_with_lib(bar_d: f64, lib: &ToolLibrary, opts: &SetupPlanOptions) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    let prof = profile(10.0, None);
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: bar_d,
        length: 77.0,
        front_allowance: 1.0,
        chuck_face_z: -50.0,
        parting_z: -40.0,
        fits_chuck: true,
        reason: String::new(),
    };
    plan_setup(
        &PlanRequest {
            profile: &prof,
            features: &[],
            stock: &stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: lib,
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        },
        opts,
    )
    .expect("plan")
}

fn parting_override(id: &str) -> PlanOverrides {
    PlanOverrides {
        operations: vec![OperationOverride {
            kind: OperationKind::PartingOff,
            tool_id: Some(id.into()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

// Reference: closed-form geometry, r_web = R - reach = 15 - 6 = 9 mm (web Ø18). Regression
// otherwise (no outside reference): no blade reaches fully, so a parting-tool override
// that reaches less is accepted as a partial cut with the web it implies.
#[test]
fn short_parting_override_is_accepted_as_partial() {
    let lib = lib_with_short_blade();
    // planner alone: the longest blade, reach 10.8
    let base = plan_with_lib(30.0, &lib, &SetupPlanOptions::default());
    assert!((base.partial_parting.as_ref().unwrap().reach - REACH).abs() < 1e-9);
    let p = plan_with_lib(
        30.0,
        &lib,
        &SetupPlanOptions {
            overrides: parting_override("short-blade"),
            ..SetupPlanOptions::default()
        },
    );
    let pp = p.partial_parting.as_ref().expect("partial");
    assert_eq!(pp.tool_id, "short-blade");
    assert!((pp.reach - 6.0).abs() < 1e-9 && (pp.web_diameter - 18.0).abs() < 1e-6);
    assert!((lowest_r(&p) - 9.0).abs() < 1e-6);
    assert!(has(&p, Severity::Incomplete, "PARTIAL PARTING"));
    assert!(!has(
        &p,
        Severity::Incomplete,
        "the planner's choice is kept"
    ));
}

// Regression (no outside reference): with partial parting off the short override is not
// taken; the planner's choice stays and the refusal is reported.
#[test]
fn short_parting_override_is_refused_when_partial_is_off() {
    let p = plan_with_lib(
        30.0,
        &lib_with_short_blade(),
        &SetupPlanOptions {
            overrides: parting_override("short-blade"),
            partial_parting: false,
            ..SetupPlanOptions::default()
        },
    );
    assert!(p.partial_parting.is_none());
    assert!(!p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::PartingOff));
}

// Two setups, Op1 partial. Regression (no outside reference; geometry is closed form).
// Op1 parts a Ø30 bar with the 10.8 mm blade and leaves a Ø8.4 web at z -41 (1 mm
// back-face allowance); the web is sawn by hand before the flip, so Op2's blank is the
// part with its allowance, and what the saw leaves behind is only the web's sliver
// behind the allowance, r < 4.2 mm, which Op2's facing removes. Op2 must plan cleanly:
// no partial parting of its own, no critical finding, no gouge, nothing left over.
#[test]
fn op1_partial_then_op2_flip() {
    use intuicam_cam::{plan_multi_setup, MultiSetupOptions, SetupStrategy};
    let lib = bodiless(ToolLibrary::builtin().remove(0));
    let machine = MachineProfile::generic_fanuc();
    let prof = profile(10.0, None);
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: 30.0,
        length: 77.0,
        front_allowance: 1.0,
        chuck_face_z: -50.0,
        parting_z: -40.0,
        fits_chuck: true,
        reason: String::new(),
    };
    let req = PlanRequest {
        profile: &prof,
        features: &[],
        stock: &stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    };
    let m = plan_multi_setup(
        &req,
        &MultiSetupOptions {
            strategy: SetupStrategy::TwoSetup,
            ..Default::default()
        },
    )
    .expect("two setups");
    let pp = m.op1.plan.partial_parting.as_ref().expect("Op1 partial");
    assert!((pp.web_diameter - 8.4).abs() < 1e-6);
    let op2 = m.op2.as_ref().expect("Op2");
    assert!(op2.plan.partial_parting.is_none());
    assert!((pp.cut_z - (-41.0)).abs() < 1e-6, "{}", pp.cut_z);
    assert!(!m.warnings.iter().any(|f| f.severity == Severity::Critical));
    // nothing left over beyond the polygon booleans' rounding (a few 1e-6 mm² with the
    // 3.5 mm blade)
    assert!(
        m.final_gouge_area < 1e-3 && m.final_leftover_area < 1e-5,
        "gouge {} leftover {}",
        m.final_gouge_area,
        m.final_leftover_area
    );
    let kinds: Vec<_> = op2.plan.operations.iter().map(|o| o.kind).collect();
    assert!(kinds.contains(&OperationKind::Facing), "{kinds:?}");
    assert!(!kinds.contains(&OperationKind::PartingOff));
    // the carried blank: anything behind the 1 mm allowance is web stub, r <= 4.2 plus the
    // blade corner's RC fillet at the web's root, thin
    let behind: Vec<_> = m
        .carried_stock_op2
        .iter()
        .flatten()
        .filter(|q| q.z > 1.0 + 1e-3)
        .collect();
    assert!(
        behind.iter().all(|q| q.r <= 4.2 + RC + 1e-6 && q.z < 1.5),
        "{behind:?}"
    );
}

// Reference: the owner's caliper values of the Paulimot QA1212R-03
// (assets/tools/solidcraft/measurements/qa-1212.json): the blade keeps its width for
// 10.8 mm behind the tip and its head widens towards the part, away from the bar left
// for the chuck. Turning leaves the bar beside the slot at the part's radius (10 mm), so
// the head stays clear above it while the tip reaches the axis: a Ø20 part from a Ø30
// bar is parted off fully, where the raw bar (R 15 > 10.8) would leave a web (#394).
#[test]
fn turned_down_bar_is_parted_fully_with_the_measured_holder() {
    let lib = ToolLibrary::builtin().remove(0);
    let p = plan_part(10.0, 30.0, None, &lib, &SetupPlanOptions::default());
    assert!(p.partial_parting.is_none(), "{:?}", p.partial_parting);
    assert!(!has(&p, Severity::Incomplete, "PARTIAL PARTING"));
    assert!(lowest_r(&p) <= 0.0 + 1e-9, "{}", lowest_r(&p));
    assert!(!p.warnings.iter().any(|f| f.severity == Severity::Critical));
    assert!(
        p.verification.gouge_area < 1e-3 && p.verification.holder_collision_area < 1e-6,
        "{:?}",
        p.verification
    );
}

// Reference: the same caliper values. A Ø28 part from a Ø30 bar is wider than the reach
// (14 > 10.8): the cut stays partial, at least as deep as the raw-bar closed form
// R - reach = 4.2 mm allows (the head is only checked against the material really
// there), with the holder clear of the part. The exact depth follows the measured
// head's outline (regression, no closed form).
#[test]
fn wide_part_is_parted_partway_no_shallower_than_from_the_raw_bar() {
    let lib = ToolLibrary::builtin().remove(0);
    let p = plan_part(14.0, 30.0, None, &lib, &SetupPlanOptions::default());
    let pp = p.partial_parting.as_ref().expect("partial");
    assert!(pp.web_diameter / 2.0 <= 15.0 - REACH + 1e-6, "{pp:?}");
    assert!(pp.web_diameter > 0.0, "{pp:?}");
    assert!((lowest_r(&p) - pp.web_diameter / 2.0).abs() < 1e-6);
    assert!(!p.warnings.iter().any(|f| f.severity == Severity::Critical));
    assert!(
        p.verification.gouge_area < 1e-3 && p.verification.holder_collision_area < 1e-6,
        "{:?}",
        p.verification
    );
}
