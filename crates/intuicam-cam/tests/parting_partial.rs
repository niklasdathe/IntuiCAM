//! Partial parting off: the blade is shorter than the bar's radius, so the cut stops where
//! the blade's reach ends and a web is left for the operator.
//!
//! No standard governs a partial cut; the expected values are closed-form geometry (the
//! web radius is the bar radius minus the blade's catalogue reach, `r_web = R - reach`,
//! reach 9.5 mm measured on the Paulimot QA1212R-03 blade, see
//! `tests/reference/tooling/`). The "not cut off" refusal with the option off is a
//! regression test (no outside reference).

use intuicam_analysis::{StockForm, StockSpec, TurnProfile};
use intuicam_cam::{
    plan_setup, Finding, OperationKind, Plan, PlanRequest, SetupPlanOptions, Severity,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolKind, ToolLibrary};

const REACH: f64 = 9.5;

fn profile(r: f64, bore_r: Option<f64>) -> TurnProfile {
    let inner = bore_r.map_or(vec![], |b| vec![Zr::new(-40.0, b), Zr::new(0.0, b)]);
    TurnProfile {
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
        warnings: vec![],
    }
}

fn plan_for(bar_d: f64, bore_r: Option<f64>, opts: &SetupPlanOptions) -> Plan {
    let lib = if bore_r.is_some() {
        ToolLibrary::paulimot_12mm_with_drills()
    } else {
        ToolLibrary::builtin().remove(0)
    };
    let machine = MachineProfile::generic_fanuc();
    let prof = profile(10.0, bore_r);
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
            tools: &lib,
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        },
        opts,
    )
    .expect("plan")
}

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
}

fn has(p: &Plan, sev: Severity, text: &str) -> bool {
    p.warnings
        .iter()
        .any(|f: &Finding| f.severity == sev && f.message.contains(text))
}

#[test]
fn library_blade_reaches_9_5_mm() {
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

// Reference: closed-form geometry, r_web = R - reach = 15 - 9.5 = 5.5 mm (web Ø11.0).
#[test]
fn big_bar_is_parted_partway_by_default() {
    let p = plan_for(30.0, None, &SetupPlanOptions::default());
    assert!(
        (lowest_r(&p) - (15.0 - REACH)).abs() < 1e-6,
        "{}",
        lowest_r(&p)
    );
    let pp = p.partial_parting.as_ref().expect("partial");
    assert!((pp.web_diameter - 11.0).abs() < 1e-6);
    assert!(pp.inner_diameter.abs() < 1e-9);
    assert!((pp.web_depth() - 5.5).abs() < 1e-6);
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

// Reference: closed-form geometry: a Ø16 bar (R = 8) is within the 9.5 mm reach.
#[test]
fn bar_within_reach_is_parted_fully() {
    let p = plan_for(16.0, None, &SetupPlanOptions::default());
    assert!(p.partial_parting.is_none());
    assert!(!has(&p, Severity::Incomplete, "PARTIAL PARTING"));
    assert!(lowest_r(&p) <= 0.0 + 1e-9);
}

// Reference: closed-form geometry: a drilled through bore Ø16 (r 8) in a Ø40 bar (R 20)
// leaves a wall from r 7.5 (bore wall less the 0.5 mm the cut keeps off it) to 20, i.e.
// 12.5 mm > 9.5; the blade stops at R - reach = 10.5, a ring from Ø15 to Ø21.
#[test]
fn bore_wall_beyond_reach_leaves_a_ring() {
    let p = plan_for(40.0, Some(8.0), &SetupPlanOptions::default());
    let pp = p
        .partial_parting
        .as_ref()
        .unwrap_or_else(|| panic!("no partial parting: {:?}", p.warnings));
    assert!((pp.web_diameter - 21.0).abs() < 1e-6, "{pp:?}");
    assert!((pp.inner_diameter - 15.0).abs() < 1e-6, "{pp:?}");
    assert!((pp.web_depth() - 3.0).abs() < 1e-6);
    assert!((lowest_r(&p) - 10.5).abs() < 1e-6);
    assert!(has(&p, Severity::Incomplete, "a ring from"));
}
