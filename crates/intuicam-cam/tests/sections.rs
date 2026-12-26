//! Thin pins turned in sections from the front, beside the full bar (issue #578).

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

/// The plan of the solid of revolution with the outline `(z, r)`, given from the front,
/// out of a bar of Ø`bar`.
fn planned(outline: &[(f64, f64)], bar: f64) -> (Plan, Material) {
    let mut s: Vec<Zr> = outline.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == "intui-lathe")
        .unwrap();
    let opts = AnalysisOptions {
        stock: StockOptions {
            diameter: Some(bar),
            ..StockOptions::default()
        },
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

/// A pin of `d` × `length` with a chamfer of 0.3 × 45° in front.
fn pin(d: f64, length: f64, bar: f64) -> (Plan, Material) {
    let r = d / 2.0;
    let outline = [
        (0.0, 0.0),
        (0.0, r - 0.3),
        (-0.3, r),
        (-length, r),
        (-length, 0.0),
    ];
    planned(&outline, bar)
}

fn critical(p: &Plan) -> Vec<&str> {
    p.warnings
        .iter()
        .filter(|w| w.is_critical())
        .map(|w| w.message.as_str())
        .collect()
}

/// The turning operations with the section each takes.
fn sections(p: &Plan) -> Vec<(&Operation, [f64; 2])> {
    p.operations
        .iter()
        .filter_map(|o| Some((o, o.section?)))
        .collect()
}

/// Kienzle's force (N) for the cut of `op`.
fn force(m: &Material, op: &Operation) -> f64 {
    m.kc11 * op.cutting.depth_of_cut * op.cutting.feed_per_rev.powf(1.0 - m.mc)
}

fn inertia(d: f64) -> f64 {
    PI * d.powi(4) / 64.0
}

// Reference: closed form. A cantilever that is thin over the section being cut and as thick
// as the bar behind it bends δ = F/(3·E)·(s³/I₁ + (L³ − s³)/I₂) under a force at its end,
// I = π·d⁴/64, and carries σ = 32·F·s/(π·d³) at the step (Roark 7th ed., Table 8.1). F by
// Kienzle, VDI-Z 94 (1952). Tolerance ±0.1 mm for Ø0.5 to 6, ISO 2768-1 m, table 1.
#[test]
fn long_thin_pins_are_finished_beside_the_full_bar() {
    // the main shaft of the Curta calculator (part 10003) is Ø3 and 86 mm long
    for (d, length, bar) in [(3.0, 86.0, 13.0), (2.0, 30.0, 10.0)] {
        let (p, material) = pin(d, length, bar);
        assert!(critical(&p).is_empty(), "{:#?}", critical(&p));
        assert!(p.verification.leftover_area < 1e-2, "{:?}", p.verification);
        let cuts = sections(&p);
        assert!(!cuts.is_empty());
        for (op, [front, back]) in cuts {
            if op.kind != OperationKind::FinishTurning {
                continue;
            }
            let f = force(&material, op);
            let (s, l) = (front - back, front - p.workpiece.chuck_face);
            let bend =
                f / (3.0 * E) * (s.powi(3) / inertia(d) + (l.powi(3) - s.powi(3)) / inertia(bar));
            assert!(
                2.0 * bend < 0.1,
                "Ø{d} bends {bend} mm in {front} to {back}"
            );
            let sigma = 32.0 * f * s / (PI * d.powi(3));
            assert!(sigma < material.yield_strength.unwrap(), "{sigma} N/mm²");
            // over the whole length the same cut would bend the pin out of tolerance
            assert!(2.0 * f * length.powi(3) / (3.0 * E * inertia(d)) > 0.1);
        }
    }
}

// Regression test, no outside reference: how far a bar may stand out for light cuts, 8 times
// its diameter, is the planner's own choice. The Ø10 bar stands out 96 mm; 96/8 = 12.
#[test]
fn a_bar_too_thin_for_its_length_is_refused_and_the_plan_names_a_thicker_one() {
    let (p, _) = pin(3.0, 86.0, 10.0);
    assert!(critical(&p).iter().any(|m| m.contains("bends")));
    let out = p.workpiece.stock_front - p.workpiece.chuck_face;
    let hint = format!("from a bar of Ø{:.0} or more", (out / 8.0).ceil());
    assert!(
        p.warnings.iter().any(|w| w.message.contains(&hint)),
        "{hint}: {:#?}",
        p.warnings
    );
}

// Reference: geometry. The sections follow each other without a gap from the front face to
// behind the part, each is roughed before it is finished, and no cut of a section goes
// below the bar behind it (that the bar is whole there is what the closed form above rests on).
#[test]
fn the_sections_cover_the_pin_and_leave_the_bar_behind_them() {
    let length = 86.0;
    let (p, _) = pin(3.0, length, 13.0);
    let cuts = sections(&p);
    let mut at = 0.0;
    for pair in cuts.chunks(2) {
        let [(rough, a), (finish, b)] = pair else {
            panic!("a section without both cuts")
        };
        assert_eq!(rough.kind, OperationKind::RoughTurning);
        assert_eq!(finish.kind, OperationKind::FinishTurning);
        assert_eq!(a, b);
        assert!((a[0] - at).abs() < 1e-9, "gap at z {at}");
        at = a[1];
        for op in [rough, finish] {
            for (from, m) in op.path.segments() {
                if !matches!(m.kind, MoveKind::Feed { .. }) {
                    continue;
                }
                for q in [from, m.to] {
                    // the path is that of the nose centre
                    assert!(
                        q.z - op.nose_radius >= a[1] - 0.01
                            || q.r - op.nose_radius >= p.workpiece.stock_radius - 0.01,
                        "{q:?} cuts behind the section {a:?}"
                    );
                }
            }
        }
    }
    assert!(at < -length, "ends at z {at}");
}

// Reference: closed form σ = 32·F·s/(π·d³) as above. Turned to its shape, the rounded rear
// end of a pin would hold all of it on a point; it keeps a neck that stands the force until
// it is cut off, and the plan says what stays there.
#[test]
fn a_rounded_rear_end_keeps_a_neck_until_it_is_cut_off() {
    let (r, length) = (1.0, 16.0);
    // round at both ends, so that it is the same whichever is turned first
    let mut outline = Vec::new();
    for i in 0..=12 {
        let a = PI / 2.0 * f64::from(i) / 12.0;
        outline.push((-r + r * a.cos(), r * a.sin()));
    }
    for i in 0..=12 {
        let a = PI / 2.0 * f64::from(i) / 12.0;
        outline.push((-length + r - r * a.sin(), r * a.cos()));
    }
    let (p, material) = planned(&outline, 10.0);
    assert!(critical(&p).is_empty(), "{:#?}", critical(&p));
    let mut thinnest = f64::INFINITY;
    let mut last = None;
    for (op, s) in sections(&p) {
        for (from, m) in op.path.segments() {
            for q in [from, m.to] {
                if matches!(m.kind, MoveKind::Feed { .. }) && q.z < -length + r {
                    thinnest = thinnest.min(q.r - op.nose_radius);
                }
            }
        }
        last = Some((op, s));
    }
    let (op, [front, back]) = last.expect("sections");
    let sigma = 32.0 * force(&material, op) * (front - back) / (PI * (2.0 * thinnest).powi(3));
    assert!(
        sigma < material.yield_strength.unwrap(),
        "{sigma} N/mm² at a neck of Ø{}",
        2.0 * thinnest
    );
    assert!(p.verification.leftover_area > 0.0);
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("rear end keeps")),
        "{:#?}",
        p.warnings
    );
}

// Reference: geometry. On an edge that falls off towards the back at an angle a, the centre
// of a nose of radius r stands r·sin a behind the point it touches, and the nose reaches a
// further r back: the last section has to end that far behind the part. A trailing edge that
// follows 30° makes a fall of 0.15 in 0.5 (17°) whole, but not a chamfer of 45°, and then
// the plan says what stays.
#[test]
fn the_last_section_reaches_past_a_falling_rear_edge() {
    let (r, length) = (1.5, 40.0);
    for (along, drop, whole) in [(0.5, 0.15, true), (0.3, 0.3, false)] {
        let outline = [
            (0.0, 0.0),
            (0.0, r - drop),
            (-along, r),
            (along - length, r),
            (-length, r - drop),
            (-length, 0.0),
        ];
        let (p, _) = planned(&outline, 13.0);
        assert!(critical(&p).is_empty(), "{:#?}", critical(&p));
        let (op, [_, back]) = *sections(&p).last().expect("sections");
        let sin = drop / f64::hypot(along, drop);
        assert!(back <= -length - op.nose_radius * (1.0 + sin), "{back}");
        let stays = p.warnings.iter().any(|w| w.message.contains("stays"));
        assert_eq!(stays, !whole, "{:#?}", p.warnings);
        assert_eq!(p.verification.leftover_area < 1e-2, whole);
    }
}
