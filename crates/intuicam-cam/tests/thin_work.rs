//! Thin pins in the chuck alone, and bar that already has the finished diameter (issue #556).

use std::f64::consts::PI;

use intuicam_analysis::{analyze, AnalysisOptions, StockOptions};
use intuicam_cam::path::MoveKind;
use intuicam_cam::{plan, Operation, OperationKind, Plan, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Material, Quality, ToolLibrary};

/// Young's modulus of steel (N/mm²), EN 1993-1-1 §3.2.6.
const E: f64 = 210_000.0;

/// A pin of `d` × `length` with a chamfer of `c` × 45° in front.
fn pin(d: f64, length: f64, c: f64, stock: StockOptions) -> (Plan, Material) {
    let r = d / 2.0;
    let mut s: Vec<Zr> = [
        (0.0, 0.0),
        (0.0, r - c),
        (-c, r),
        (-length, r),
        (-length, 0.0),
    ]
    .iter()
    .map(|(z, r)| Zr::new(*z, *r))
    .collect();
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == "intui-lathe")
        .unwrap();
    let opts = AnalysisOptions {
        stock,
        ..AnalysisOptions::default()
    };
    let a = analyze(&mesh, &machine.chuck, &opts).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::builtin_by_id("intui-standard").unwrap();
    let plan = plan(&PlanRequest {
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
    .unwrap();
    (plan, material)
}

fn critical(p: &Plan) -> Vec<&str> {
    p.warnings
        .iter()
        .filter(|w| w.is_critical())
        .map(|w| w.message.as_str())
        .collect()
}

/// Kienzle's force (N) for a cut `ap` deep (mm) at `f` mm/rev, chip thickness `f`.
fn force(m: &Material, ap: f64, f: f64) -> f64 {
    m.kc11 * ap * f.powf(1.0 - m.mc)
}

/// The radii a roughing operation leaves, outermost first.
fn levels(op: &Operation) -> Vec<f64> {
    let mut out: Vec<f64> = op
        .path
        .segments()
        .filter(|(a, m)| {
            matches!(m.kind, MoveKind::Feed { .. })
                && (a.r - m.to.r).abs() < 1e-6
                && m.to.z < a.z - 1.0
                && m.to.z < -1.0 // not the way in to the front face
        })
        .map(|(a, _)| a.r - op.nose_radius)
        .collect();
    out.sort_by(|a, b| b.total_cmp(a));
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    out
}

// Reference: closed form. Stepped cantilever δ = F/(3·E)·(l³/I₁ + (L³ − l³)/I₂),
// I = π·d⁴/64, and bending stress σ = 32·F·L/(π·d³) (Roark 7th ed., Table 8.1), F by
// Kienzle, VDI-Z 94 (1952).
#[test]
fn a_thin_pin_gets_cuts_it_stands() {
    let (d, length) = (4.0, 16.0);
    let (p, material) = pin(d, length, 0.3, StockOptions::default());
    assert!(critical(&p).is_empty(), "{:#?}", critical(&p));
    let out_of_chuck = -p.workpiece.chuck_face;
    let turning = |kind| p.operations.iter().find(|o| o.kind == kind).unwrap();

    let c = turning(OperationKind::FinishTurning).cutting;
    let i = |d: f64| PI * d.powi(4) / 64.0;
    // the bar is turned down as far as the parting groove, and thick behind it
    let (thin, bar) = (-p.workpiece.remnant_start(), 2.0 * p.workpiece.stock_radius);
    let bend = force(&material, c.depth_of_cut, c.feed_per_rev) / (3.0 * E)
        * (thin.powi(3) / i(d) + (out_of_chuck.powi(3) - thin.powi(3)) / i(bar));
    // ISO 2768-1 m, 3 to 6 mm: ±0.1 mm on the diameter
    assert!(2.0 * bend < 0.1, "bends {bend} mm");

    let rough = turning(OperationKind::RoughTurning);
    let mut before = p.workpiece.stock_radius;
    for r in levels(rough) {
        let f = force(&material, before - r, rough.cutting.feed_per_rev);
        // the pass before left the pin this thick, as far as the part is long
        let sigma = 32.0 * f * length / (PI * (2.0 * before).powi(3));
        assert!(
            sigma < material.yield_strength.unwrap(),
            "{sigma} N/mm² at Ø{}",
            2.0 * before
        );
        before = r;
    }
}

// Reference: closed form as above. The lightest chip the planner takes, 0.1 mm at
// 0.05 mm/rev, already bends a Ø2 pin of 30 mm by more than its tolerance, ±0.1 mm
// (ISO 2768-1 m). So it is not turned over its whole length at once, but in sections.
#[test]
fn a_pin_too_thin_for_any_cut_over_its_length_is_turned_in_sections() {
    let (d, length) = (2.0, 30.0);
    let (p, material) = pin(d, length, 0.3, StockOptions::default());
    let least =
        force(&material, 0.1, 0.05) * f64::from(30).powi(3) / (3.0 * E * PI * d.powi(4) / 64.0);
    assert!(2.0 * least > 0.1, "{least}");
    assert!(critical(&p).is_empty(), "{:#?}", critical(&p));
    assert!(p
        .operations
        .iter()
        .filter(|o| o.kind == OperationKind::FinishTurning)
        .all(|o| o.section.is_some()));
}

// Reference: closed form, nothing stands outside the finished diameter when the bar has it
// already; ISO 286 h class bar as EN 10278 sells it (**unverified** against the text).
#[test]
fn a_bar_with_the_finished_diameter_is_only_faced_chamfered_and_cut_off() {
    let finished = StockOptions {
        finished_outside: true,
        ..StockOptions::default()
    };
    let (p, _) = pin(8.0, 20.0, 1.0, finished);
    assert!(critical(&p).is_empty(), "{:#?}", critical(&p));
    assert!((p.workpiece.stock_radius - 4.0).abs() < 1e-3);
    let mut chamfered = false;
    for op in &p.operations {
        if !matches!(
            op.kind,
            OperationKind::RoughTurning | OperationKind::FinishTurning
        ) {
            continue;
        }
        for (a, m) in op.path.segments() {
            if matches!(m.kind, MoveKind::Feed { .. }) {
                // the chamfer ends at z -1; behind it only the way out of the cut
                assert!(
                    m.to.z > -2.5,
                    "{:?} runs along the bar: {a:?} {m:?}",
                    op.kind
                );
                chamfered = true;
            }
        }
    }
    assert!(chamfered);
    assert!(p.verification.leftover_area < 1e-2, "{:?}", p.verification);
    assert!(p
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::PartingOff));
}

// Reference: closed form, nothing stands inside the part's bore when the tube has it
// already, but the 0.2 mm × 45° of the broken edge (ISO 13715 −0.1 / −0.3): 0.02 mm².
#[test]
fn a_tube_with_the_finished_bore_is_only_broken_at_its_edge() {
    let (r, bore, length, c) = (20.0, 15.0, 30.0, 0.2);
    let mut s: Vec<Zr> = [
        (0.0, bore + c),
        (0.0, r),
        (-length, r),
        (-length, bore),
        (-c, bore),
    ]
    .iter()
    .map(|(z, r)| Zr::new(*z, *r))
    .collect();
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::intui_lathe();
    let mut opts = AnalysisOptions::default();
    let probe = analyze(&mesh, &machine.chuck, &opts).expect("analysis");
    let inner_diameter = 2.0 * probe.profile.inner.last().expect("bore").r;
    opts.stock.form = intuicam_analysis::StockForm::Tube { inner_diameter };
    opts.stock.finished_outside = true;
    let a = analyze(&mesh, &machine.chuck, &opts).expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::intui_standard(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let inside: Vec<&Operation> = p.operations.iter().filter(|o| o.internal).collect();
    assert_eq!(inside.len(), 1);
    assert_eq!(inside[0].kind, OperationKind::FinishBoring);
    for (_, m) in inside[0].path.segments() {
        // behind the edge only the way out of the cut
        let feeds = matches!(m.kind, MoveKind::Feed { .. });
        assert!(!feeds || m.to.z > -2.5, "runs along the bore: {m:?}");
    }
    assert!(p.verification.leftover_area < 1e-2, "{:?}", p.verification);
    assert!(p.verification.gouge_area < 1e-4, "{:?}", p.verification);
    assert!(p.warnings.iter().any(|w| w.contains("it stays as bought")));
}

// Reference: closed form. Kienzle's force falls with depth and feed, F = kc1.1 · ap · f^(1 − mc)
// (VDI-Z 94, 1952), so a wall the usual finishing cut bends beyond the 340 N/mm² of C45
// (EN ISO 683-1) stands a lighter one. The shape is that of Curta part 10026: Ø14, 0.75 mm wall
// (issue #590). The guard is the plate-on-shell model of `intuicam_tooling::wall`, unverified.
#[test]
fn a_thin_wall_is_finished_with_lighter_cuts_on_both_sides() {
    let tube = |wall: f64| {
        let (r, bore, length) = (7.0, 7.0 - wall, 4.0);
        let mut s: Vec<Zr> = [(0.0, bore), (0.0, r), (-length, r), (-length, bore)]
            .iter()
            .map(|(z, r)| Zr::new(*z, *r))
            .collect();
        s.reverse();
        let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
        let machine = MachineProfile::intui_lathe();
        let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
        plan(&PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &ToolLibrary::intui_standard(),
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        })
        .unwrap()
    };
    let heaviest = |p: &Plan| {
        let kinds = [OperationKind::FinishTurning, OperationKind::FinishBoring];
        kinds.map(|k| {
            let o = p.operations.iter().find(|o| o.kind == k).expect("finished");
            let c = o.cutting;
            force(
                &builtin_material("c45").unwrap(),
                c.depth_of_cut,
                c.feed_per_rev,
            )
        })
    };
    let (thin, thick) = (tube(0.75), tube(1.0));
    for p in [&thin, &thick] {
        assert!(critical(p).is_empty(), "{:#?}", critical(p));
    }
    let (light, usual) = (heaviest(&thin), heaviest(&thick));
    assert!(
        light[0] < 0.6 * usual[0] && light[1] < 0.6 * usual[1],
        "{light:?} {usual:?}"
    );
    let says = |p: &Plan| {
        p.warnings
            .iter()
            .any(|w| w.message.starts_with("thin wall:"))
    };
    assert!(says(&thin) && !says(&thick));
}
