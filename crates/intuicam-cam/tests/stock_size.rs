//! The bar against the part and the machine (issues #294, #295).

use intuicam_analysis::{analyze, AnalysisOptions, StockForm, StockOptions};
use intuicam_cam::{plan, Plan, PlanError, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// Ø12 × 20 then Ø20 × 20, as in the issues.
fn plan_with(stock: StockOptions) -> Result<Plan, PlanError> {
    let mut s: Vec<Zr> = [
        (0.0, 0.0),
        (0.0, 6.0),
        (-20.0, 6.0),
        (-20.0, 10.0),
        (-40.0, 10.0),
        (-40.0, 0.0),
    ]
    .iter()
    .map(|(z, r)| Zr::new(*z, *r))
    .collect();
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::generic_fanuc();
    let opts = AnalysisOptions {
        stock,
        ..AnalysisOptions::default()
    };
    let a = analyze(&mesh, &machine.chuck, &opts).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::default_lathe();
    plan(&PlanRequest {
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
}

fn critical(p: &Plan, text: &str) -> bool {
    p.warnings
        .iter()
        .any(|w| w.severity == Severity::Critical && w.message.contains(text))
}

#[test]
fn a_bar_smaller_than_the_part_is_critical() {
    // Reference: closed form. A turned diameter never exceeds the round bar's.
    let p = plan_with(StockOptions {
        diameter: Some(15.0),
        ..StockOptions::default()
    })
    .unwrap();
    assert!(
        critical(&p, "smaller than the part's largest diameter Ø20.000"),
        "{:?}",
        p.warnings
    );
}

#[test]
fn hexagon_flats_inside_the_part_are_critical() {
    // Reference: EN 10278, the inscribed circle of a hexagon bar is its width across
    // flats SW: a Ø20 diameter from SW 18 keeps the flats.
    let p = plan_with(StockOptions {
        form: StockForm::HexBar { across_flats: 18.0 },
        ..StockOptions::default()
    })
    .unwrap();
    assert!(critical(&p, "flats lie inside"), "{:?}", p.warnings);
    let ok = plan_with(StockOptions {
        form: StockForm::HexBar { across_flats: 22.0 },
        ..StockOptions::default()
    })
    .unwrap();
    assert!(!critical(&ok, "flats lie inside"), "{:?}", ok.warnings);
}

#[test]
fn a_bar_as_large_as_the_part_is_said_to_leave_its_surface() {
    // Reference: closed form (nothing to turn on the Ø20 when the bar is Ø20).
    let p = plan_with(StockOptions {
        diameter: Some(20.0),
        ..StockOptions::default()
    })
    .unwrap();
    assert!(
        p.warnings.iter().any(|w| w
            .message
            .contains("as large as the part's largest diameter")),
        "{:?}",
        p.warnings
    );
}

#[test]
fn a_bar_larger_than_the_machine_is_refused_at_once() {
    // Reference: the machine profile's own limits (largest turning diameter, the
    // chuck's largest grip). Regression for #295: Ø5000 ran for minutes.
    let m = MachineProfile::generic_fanuc();
    let t = std::time::Instant::now();
    let e = plan_with(StockOptions {
        diameter: Some(5000.0),
        ..StockOptions::default()
    })
    .expect_err("refused");
    assert!(t.elapsed().as_secs_f64() < 5.0);
    let msg = e.to_string();
    assert!(
        msg.contains("largest turning diameter")
            && msg.contains(&format!("{:.2}", m.max_turning_diameter)),
        "{msg}"
    );
}
