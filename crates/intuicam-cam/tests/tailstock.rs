//! Slender work held in a tailstock centre (issue #332).

use geo::Area;
use intuicam_analysis::{recognize_features, size_stock, StockOptions, TurnProfile};
use intuicam_cam::shape::centre_drill_outline;
use intuicam_cam::simulate::sweep;
use intuicam_cam::{
    plan_setup, OperationKind, Plan, PlanRequest, SetupPlanOptions, Severity, ThreadRequest,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::material::builtin_material;
use intuicam_tooling::{
    CentreHole, MachineProfile, MetricThread, Quality, TailstockUse, ToolLibrary,
};

fn shaft(outer: &[(f64, f64)]) -> TurnProfile {
    let outer: Vec<Zr> = outer.iter().map(|&(z, r)| Zr::new(z, r)).collect();
    TurnProfile {
        length: -outer.last().unwrap().z,
        max_radius: outer.iter().map(|p| p.r).fold(0.0, f64::max),
        outer,
        ..TurnProfile::default()
    }
}

fn plain(d: f64, length: f64) -> TurnProfile {
    let r = d / 2.0;
    shaft(&[(0.0, 0.0), (0.0, r), (-length, r), (-length, 0.0)])
}

fn plan_with(
    profile: &TurnProfile,
    tools: &ToolLibrary,
    tailstock: bool,
    threads: &[ThreadRequest],
) -> Plan {
    plan_on(
        &MachineProfile::modulathe_v2(),
        profile,
        tools,
        tailstock,
        threads,
    )
}

fn plan_on(
    machine: &MachineProfile,
    profile: &TurnProfile,
    tools: &ToolLibrary,
    tailstock: bool,
    threads: &[ThreadRequest],
) -> Plan {
    let features = recognize_features(profile);
    let stock = size_stock(profile, &machine.chuck, &StockOptions::default());
    plan_setup(
        &PlanRequest {
            profile,
            features: &features,
            stock: &stock,
            material: &builtin_material("c45").unwrap(),
            machine,
            tools,
            quality: Quality::default(),
            threads,
            fits: &[],
        },
        &SetupPlanOptions {
            tailstock: if tailstock {
                TailstockUse::Auto
            } else {
                TailstockUse::Off
            },
            ..SetupPlanOptions::default()
        },
    )
    .unwrap()
}

fn criticals(p: &Plan) -> Vec<&str> {
    p.warnings
        .iter()
        .filter(|w| w.is_critical())
        .map(|w| w.message.as_str())
        .collect()
}

fn says(p: &Plan, severity: Severity, text: &str) -> bool {
    p.warnings
        .iter()
        .any(|w| w.severity == severity && w.message.contains(text))
}

// Reference: Roark's Formulas for Stress and Strain, 7th ed., Table 8.1. A Ø12 C45 bar
// clamped at one end (case 1a) bends F·L³/(3·E·I); propped at the other end (case 1c) at
// most 0.009 812·F·L³/(E·I), 34 times less, so the ±0.2 mm of ISO 2768-1 class m that the
// chuck alone cannot hold is held. Order of work: US Army TC 9-524, chapter 7 (page
// unverified): the centre goes in after the face and its centre hole, and out before the
// part is cut off.
#[test]
fn a_shaft_too_slender_for_the_chuck_is_turned_in_a_centre() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    for d in [8.0, 12.0, 16.0, 25.0] {
        let part = plain(d, 11.0 * d);
        let free = plan_with(&part, &lib, false, &[]);
        assert!(
            criticals(&free).iter().any(|m| m.contains("slender part"))
                || says(&free, Severity::Quality, "slender part"),
            "Ø{d}"
        );
        let held = plan_with(&part, &lib, true, &[]);
        assert!(criticals(&held).is_empty(), "Ø{d}: {:?}", criticals(&held));
        assert!(says(
            &held,
            Severity::Info,
            "held in the chuck and a tailstock centre"
        ));
        assert!(says(&held, Severity::Quality, "ISO 6411-A2.5/5.3"));

        let kinds: Vec<_> = held.operations.iter().map(|o| o.kind).collect();
        // the face is finished before the centre stands in it (#445); the light cuts a Ø8 bar
        // is faced with leave nothing for a finishing pass (#556)
        let faces = [OperationKind::Facing, OperationKind::FinishFacing];
        let drilled = kinds
            .iter()
            .position(|k| *k == OperationKind::CentreDrilling);
        let drilled = drilled.expect("a centre hole");
        assert_eq!(kinds[..drilled], faces[..if d > 10.0 { 2 } else { 1 }]);
        assert!(!kinds[drilled..].iter().any(|k| faces.contains(k)), "Ø{d}");
        assert_eq!(kinds.last(), Some(&OperationKind::PartingOff));
        for op in &held.operations {
            let turning = matches!(
                op.kind,
                OperationKind::RoughTurning | OperationKind::FinishTurning
            );
            assert_eq!(!op.centre.is_empty(), turning, "Ø{d} {:?}", op.kind);
        }
        let v = &held.verification;
        assert!(
            v.gouge_depth < 1e-3 && v.leftover_area < 1e-3,
            "Ø{d}: {v:?}"
        );
        assert_eq!(held.simulate(&held.cuts()).fixture_collision_area, 0.0);
    }
}

// Reference: closed form, the ratio of the two Roark cases above for a uniform bar:
// (1/3) / 0.009 812 = 33.97. The part is as thick as the bar to within its allowance, and
// the finding rounds to 1 µm.
#[test]
fn the_centre_cuts_the_bend_as_roark_says() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let held = plan_with(&plain(8.0, 120.0), &lib, true, &[]);
    let msg = &held
        .warnings
        .iter()
        .find(|w| w.message.contains("held in the chuck and a tailstock"))
        .unwrap()
        .message;
    let after = |key: &str| -> f64 {
        let rest = &msg[msg.find(key).unwrap() + key.len()..];
        rest.split(' ').next().unwrap().parse().unwrap()
    };
    let (free, held) = (after("instead of "), after("it bends "));
    assert!((free / 33.97 - held).abs() < 0.0005 + 0.01 * held, "{msg}");
}

// Reference: definition of a collision (two bodies share area). The same cuts, with the
// centre 5 mm nearer the chuck than the hole holds it, run into it.
#[test]
fn the_simulation_sees_a_centre_that_stands_too_close() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let held = plan_with(&plain(12.0, 130.0), &lib, true, &[]);
    let mut cuts = held.cuts();
    for part in cuts.iter_mut().flat_map(|c| &mut c.centre) {
        for p in part.iter_mut() {
            p.z -= 5.0;
        }
    }
    assert!(held.simulate(&cuts).fixture_collision_area > 1.0);
}

// Reference: closed form. The thread tool runs in from 3 pitches, 4.5 mm, in front of the
// face (ops), its last pass from 4 mm. A 60° centre in an A2.5/5.3 hole is there
// 5.3/2 + 4·tan 30° = 4.96 mm in radius. The root of M12x1.5 (DIN 13-1: h3 = 0.920) lies at
// 6 − 0.92 = 5.08 mm, outside it; that of M10x1.5 at 4.08 mm, inside.
#[test]
fn a_thread_smaller_than_the_centre_is_cut_with_it_backed_off() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    for (d, free) in [(12.0, false), (10.0, true)] {
        let r = d / 2.0;
        let pin = shaft(&[
            (0.0, 0.0),
            (0.0, r - 0.8),
            (-0.8, r),
            (-60.0, r),
            (-60.0, r + 3.0),
            (-150.0, r + 3.0),
            (-150.0, 0.0),
        ]);
        let thread = ThreadRequest {
            thread: MetricThread::new(d, 1.5, false),
            length: Some(30.0),
        };
        let held = plan_with(&pin, &lib, true, &[thread]);
        assert!(criticals(&held).is_empty(), "M{d}: {:?}", held.warnings);
        let of = |k| held.operations.iter().find(|o| o.kind == k).unwrap();
        assert!(!of(OperationKind::FinishTurning).centre.is_empty());
        assert_eq!(of(OperationKind::Threading).centre.is_empty(), free, "M{d}");
        assert_eq!(
            says(
                &held,
                Severity::Quality,
                "with the tailstock centre backed off"
            ),
            free
        );
        assert_eq!(held.simulate(&held.cuts()).fixture_collision_area, 0.0);
    }
}

// No outside reference: what the planner says when it cannot use a centre. The part is
// then planned, and refused, as without one.
#[test]
fn without_room_or_a_drill_for_the_hole_the_plan_says_why() {
    let full = ToolLibrary::paulimot_12mm_with_drills();
    let none = plan_with(
        &plain(12.0, 130.0),
        &ToolLibrary::paulimot_12mm(),
        true,
        &[],
    );
    assert!(says(&none, Severity::Incomplete, "no centre drill"));
    let point = shaft(&[
        (0.0, 0.0),
        (0.0, 1.5),
        (-8.0, 6.0),
        (-130.0, 6.0),
        (-130.0, 0.0),
    ]);
    let small = plan_with(&point, &full, true, &[]);
    assert!(says(
        &small,
        Severity::Incomplete,
        "too small for the centre hole"
    ));
    let mut bored = plain(16.0, 180.0);
    bored.outer[0].r = 4.25;
    bored.inner = vec![
        Zr::new(0.0, 4.25),
        Zr::new(-20.0, 4.25),
        Zr::new(-20.0, 0.0),
    ];
    let bored = plan_with(&bored, &full, true, &[]);
    assert!(says(
        &bored,
        Severity::Incomplete,
        "a bore opens in the front face"
    ));
    for p in [&none, &small, &bored] {
        assert!(p.operations.iter().all(|o| o.centre.is_empty()));
        assert!(p.workpiece.centre_hole.is_none());
    }
    // a part that needs none gets none
    let short = plan_with(&plain(30.0, 40.0), &full, true, &[]);
    assert!(short.workpiece.centre_hole.is_none());
}

// Reference: closed form. A centre drill fed to depth t sweeps, below the face, the hole
// it is named after: both sides of the axis, twice the area of its wall over the axis
// (trapezium of the 60° cone, rectangle of the pilot, triangle of its point).
#[test]
fn a_centre_drill_cuts_its_own_hole() {
    let hole = CentreHole::sizes()[3];
    let outline = centre_drill_outline(&hole, 6.3, 20.0);
    let swept = sweep(&outline, Zr::new(30.0, 0.0), Zr::new(-hole.depth, 0.0));
    let below: f64 = {
        use geo::BooleanOps;
        let face = geo::Rect::new((-100.0, -50.0), (0.0, 50.0)).to_polygon();
        swept.intersection(&face).unsigned_area()
    };
    let (r, big) = (hole.pilot_diameter / 2.0, hole.diameter / 2.0);
    let (cone, point) = (hole.cone_depth(), hole.point_height());
    let half = (r + big) / 2.0 * cone + r * (hole.depth - cone - point) + r * point / 2.0;
    assert!(
        (below - 2.0 * half).abs() < 1e-6,
        "{below} vs {}",
        2.0 * half
    );
}

// Reference: closed form (#456, the pin of #332). At the 45° chamfer's run-in the nose
// starts 0.9 mm in front of the face at r = 3.2 − 0.9 = 2.3 mm. The centre there is
// 5.3/2 + 0.9·tan 30° = 3.17 mm in radius in an A2.5 hole and 3.35/2 + 0.52 = 2.19 mm in an
// A1.6 hole: only the smaller one leaves room.
#[test]
fn a_small_end_gets_the_smaller_centre_hole() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let pin = shaft(&[
        (0.0, 0.0),
        (0.0, 3.2),
        (-0.8, 4.0),
        (-60.0, 4.0),
        (-60.0, 8.0),
        (-140.0, 8.0),
        (-140.0, 0.0),
    ]);
    let held = plan_with(&pin, &lib, true, &[]);
    assert!(criticals(&held).is_empty(), "{:?}", held.warnings);
    assert_eq!(held.workpiece.centre_hole.unwrap().pilot_diameter, 1.6);
}

// Reference: Hoffmann Group article 111000 (HSS, DIN 333 A) in steel under 750 N/mm²:
// 30 m/min, and f 0.03 mm/rev at size 2.5, 0.02 at size 1.6. Article 113150 (HSS-E stub
// drill, DIN 1897) size 13: 30 m/min and f 0.16 mm/rev (#462).
#[test]
fn steel_drills_run_at_the_makers_speed_and_feed() {
    use intuicam_tooling::cutting::{recommend, CuttingRequest, OperationClass};
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let steel = builtin_material("c45").unwrap();
    for (id, f) in [
        ("centre-drill-a2.5", 0.03),
        ("centre-drill-a1.6", 0.02),
        ("drill-13-er20", 0.16),
    ] {
        let tool = lib.tools.iter().find(|t| t.id == id).unwrap();
        let data = recommend(&CuttingRequest {
            material: &steel,
            tool,
            class: OperationClass::Drilling,
            quality: Quality::default(),
            // strong enough for the full feed
            machine: &MachineProfile::generic_fanuc(),
            diameter: 5.3,
        });
        assert!((data.feed_per_rev / f - 1.0).abs() < 0.05, "{id}: {data:?}");
        assert!(
            (data.cutting_speed / 30.0 - 1.0).abs() < 0.15,
            "{id}: {data:?}"
        );
    }
}

// Reference: closed form (#457). The Haas drum (R 49.8, turning about an axis 65 mm behind
// the tool tip) reaches to 65 − 49.8 = 15.2 mm from the tip and stands 4 to 48 mm behind
// it, beside the live centre's head (Ø43, from 29 mm in front of the face). Turning at
// radius r leaves r + 15.2 − 21.5 mm: 1.7 mm at Ø16, less than nothing at Ø12.
#[test]
fn a_drum_turret_that_would_meet_the_centre_is_seen() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let haas = MachineProfile::haas_desktop_lathe();
    let small = plan_on(&haas, &plain(12.0, 90.0), &lib, true, &[]);
    assert!(
        says(
            &small,
            Severity::Incomplete,
            "the tool block would run into it"
        ),
        "{:?}",
        small.warnings
    );
    let large = plan_on(&haas, &plain(16.0, 90.0), &lib, true, &[]);
    assert!(
        large.workpiece.centre_hole.is_some(),
        "{:?}",
        large.warnings
    );
}

/// Reference: DIN 333, the centre hole a 60° point needs. The default tools hold a pin
/// Ø16 × 40 in front of Ø20 (140 mm long, 7:1) in one, as the Paulimot set with drills does
/// (#697).
#[test]
fn the_default_lathe_tools_can_hold_work_in_a_centre() {
    let pin = shaft(&[
        (0.0, 0.0),
        (0.0, 8.0),
        (-40.0, 8.0),
        (-40.0, 10.0),
        (-140.0, 10.0),
        (-140.0, 0.0),
    ]);
    let tools = ToolLibrary::default_lathe();
    assert!(tools.drills_centres());
    let p = plan_on(&MachineProfile::generic_fanuc(), &pin, &tools, true, &[]);
    let kinds: Vec<OperationKind> = p.operations.iter().map(|o| o.kind).collect();
    assert!(
        kinds.contains(&OperationKind::CentreDrilling),
        "{:?}",
        p.warnings
    );
    assert_eq!(criticals(&p), Vec::<&str>::new());
}

/// Reference: closed form of a stepped cantilever under a load F at its tip (Castigliano):
/// δ = F/(3E)·[a³/I₁ + (L³ − a³)/I₂], with the thinner front a long. The diameter grows by
/// 2δ, which the plan sets against the thread's pitch diameter tolerance (ISO 965-1, M10x1.5
/// 6g: Td2 132 µm) (#634).
#[test]
fn a_thread_without_the_centre_says_how_far_the_part_gives_way() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let pin = shaft(&[
        (0.0, 0.0),
        (0.0, 4.2),
        (-0.8, 5.0),
        (-60.0, 5.0),
        (-60.0, 8.0),
        (-150.0, 8.0),
        (-150.0, 0.0),
    ]);
    let thread = ThreadRequest {
        thread: MetricThread::new(10.0, 1.5, false),
        length: Some(30.0),
    };
    let held = plan_with(&pin, &lib, true, &[thread]);
    let said = (held.warnings.iter())
        .find(|w| w.message.contains("centre backed off"))
        .expect("it is cut without the centre");
    let number = |before: &str| -> f64 {
        let rest = said.message.split(before).nth(1).expect(before);
        rest.split(' ').next().unwrap().parse().unwrap()
    };
    let (push, larger) = (number("pushed with "), number("comes out up to "));
    let (e, _) = intuicam_tooling::slenderness::youngs_modulus(&builtin_material("c45").unwrap());
    let i = |d: f64| intuicam_tooling::slenderness::second_moment(d, 0.0);
    let l = -held.workpiece.chuck_face;
    // the bar behind the part is thicker, which shortens nothing worth a tenth
    let bend =
        push / (3.0 * e) * (60.0_f64.powi(3) / i(10.0) + (l.powi(3) - 60.0_f64.powi(3)) / i(16.0));
    assert!(
        (larger - 2.0 * bend).abs() < 0.06 * larger,
        "{larger} mm against {} mm: {said}",
        2.0 * bend
    );
    assert!((number("tolerance of ") - 0.132).abs() < 5e-4, "{said}");
    assert_eq!(said.severity, Severity::Quality);
}
