//! Back turning with a left-hand tool (`OperationKind::BackTurning`): the back face of a
//! collar and the shaft behind it, which right-hand tools reach only with their trailing
//! edge (a shadow wedge) or not at all.
//!
//! The part is `double_ended_shaft_profile` of `multi_setup.rs`: Ø20 × 15 at the front,
//! a Ø36 collar over z ∈ [-35, -15] and a Ø24 shaft behind it, on Ø38 bar.

use geo::{Area, BooleanOps, Coord, MultiPolygon, Rect};
use intuicam_analysis::{recognize_features, TurnProfile};
use intuicam_cam::{plan, MoveKind, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// The shaft with the Ø24 step `rear` mm long behind the collar (the multi-setup test's
/// part has `rear` = 15, L = 50).
fn shaft(rear: f64) -> TurnProfile {
    let p = Zr::new;
    TurnProfile {
        face_recesses: Vec::new(),
        outer: vec![
            p(0.0, 10.0),
            p(-15.0, 10.0),
            p(-15.0, 18.0),
            p(-35.0, 18.0),
            p(-35.0, 12.0),
            p(-35.0 - rear, 12.0),
        ],
        inner: Vec::new(),
        length: 35.0 + rear,
        max_radius: 18.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: Vec::new(),
    }
}

/// Right-hand tools and a parting blade of the generic library, plus the Paulimot
/// SCLCL1212-06 left-hand holder with CCMT060204 (κr 95°, rε 0.4).
fn library_with_left_hand() -> ToolLibrary {
    let mut lib = ToolLibrary::default_lathe();
    let mut left = ToolLibrary::paulimot_12mm()
        .get("sclcl-1212")
        .expect("Paulimot set has the left-hand holder")
        .clone();
    // a free turret position: the generic library already uses 1-9
    left.number = 20;
    lib.tools.push(left);
    lib
}

fn plan_with(rear: f64, lib: &ToolLibrary) -> Plan {
    plan_gripped(rear, lib, 0.0)
}

/// [`plan_with`] with the chuck's jaws `closer` mm nearer the part than stock sizing puts
/// them (less bar between the parting groove and the jaws).
fn plan_gripped(rear: f64, lib: &ToolLibrary, closer: f64) -> Plan {
    plan_profile(&shaft(rear), lib, closer)
}

fn plan_profile(prof: &TurnProfile, lib: &ToolLibrary, closer: f64) -> Plan {
    let feats = recognize_features(prof);
    let machine = MachineProfile::generic_fanuc();
    let mut stock = intuicam_analysis::size_stock(prof, &machine.chuck, &Default::default());
    stock.chuck_face_z += closer;
    let mat = builtin_material("c45").unwrap();
    plan(&PlanRequest {
        profile: prof,
        features: &feats,
        stock: &stock,
        material: &mat,
        machine: &machine,
        tools: lib,
        quality: Quality::default(),
        threads: &[],
        fits: &[],
    })
    .unwrap()
}

/// What stands after the plan, outside the part and the bar meant to stay, within the
/// rear step and the collar's back face: z ∈ [-L, -35].
fn left_behind_the_collar(p: &Plan) -> f64 {
    left_within(p, -p.workpiece.length - 0.01, -34.99, 0.0, 40.0)
}

/// What stands after the plan, outside the part and the bar meant to stay, within
/// `z ∈ [z0, z1]`, `r ∈ [r0, r1]`.
fn left_within(p: &Plan, z0: f64, z1: f64, r0: f64, r1: f64) -> f64 {
    let wp = &p.workpiece;
    let window = MultiPolygon(vec![Rect::new(
        Coord { x: z0, y: r0 },
        Coord { x: z1, y: r1 },
    )
    .to_polygon()]);
    p.remaining_material()
        .difference(&wp.keep_after_turning())
        .intersection(&window)
        .unsigned_area()
}

// Reference: closed form. The rear step behind the collar is an undercut of
// (18 − 12)·15 = 90 mm² on the spec profile, which right-hand tools cannot square off.
// With a left-hand tool (ISO 5608:2012 hand L, feed towards the tailstock) the step and
// the collar's back face are cut to the corner: what a nose radius leaves in a square
// inside corner is r²(1 − π/4) (quarter square less inscribed quarter circle), 0.0343
// mm² for CCMT060204 (rε 0.4, ISO 1832:2017 code 04 = 0.4 mm). The step is 20 mm long
// here: the holder trails 15.55 mm behind the nose centre (caliper-measured,
// SCLCL1212-06, #277) and the bar left for the chuck stands 3.5 mm behind the part
// (the generic library's 3 mm parting blade + 0.5 mm), so a 15 mm step is reached only partly (see
// `short_step_is_reported_not_hidden`).
#[test]
fn back_turning_squares_the_collar_back_face_to_the_nose_corner() {
    let lib = library_with_left_hand();
    let with = plan_with(20.0, &lib);
    let kinds: Vec<_> = with.operations.iter().map(|o| o.kind).collect();
    let back = with
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::BackTurning)
        .unwrap_or_else(|| panic!("no back turning in {kinds:?}"));
    assert_eq!(back.tool_id, "sclcl-1212");
    assert!(!back.holder.is_empty(), "the real holder is swept");
    assert!(!back.internal);
    // after the finish turning, before grooves and parting off
    let fin = kinds
        .iter()
        .position(|&k| k == OperationKind::FinishTurning)
        .unwrap();
    let at = kinds
        .iter()
        .position(|&k| k == OperationKind::BackTurning)
        .unwrap();
    assert_eq!(at, fin + 1, "{kinds:?}");
    assert_eq!(*kinds.last().unwrap(), OperationKind::PartingOff);

    let corner = 0.4_f64.powi(2) * (1.0 - std::f64::consts::FRAC_PI_4);
    let left = left_behind_the_collar(&with);
    assert!(
        left <= corner * 1.05,
        "left behind the collar {left:.4} mm², one square corner is {corner:.4} mm²"
    );
    // without the left-hand tool the same plan leaves a wedge (regression: no outside
    // value for the wedge; its size is the right-hand finishing tool's trailing edge)
    let without = plan_with(20.0, &ToolLibrary::default_lathe());
    let wedge = left_behind_the_collar(&without);
    assert!(wedge > 10.0, "wedge without back turning {wedge:.2} mm²");

    // no collision and no gouge; nothing critical, nothing left unmachined
    let v = &with.verification;
    assert!(v.holder_collision_depth < 1e-3, "{v:?}");
    assert!(v.gouge_depth < 1e-3, "{v:?}");
    assert!(v.fixture_collision_area < 1e-6, "{v:?}");
    assert!(
        with.warnings
            .iter()
            .all(|w| w.severity < Severity::Incomplete),
        "{:?}",
        with.warnings
    );
    println!("left behind the collar: {wedge:.3} mm² without, {left:.4} mm² with back turning");
}

// Reference: ISO 5608:2012 (position 5, hand): a left-hand holder feeds towards the
// tailstock, i.e. towards +z (ISO 841 / DIN 66217: +z away from the chuck), and
// ISO 3002-1 (tool cutting edge angle κr measured from the feed direction). Every
// feed move that changes z must therefore go towards +z.
#[test]
fn back_turning_feeds_towards_the_tailstock() {
    let p = plan_with(20.0, &library_with_left_hand());
    let back = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::BackTurning)
        .expect("back turning");
    let mut towards_tailstock = 0.0;
    for (from, m) in back.path.segments() {
        if let MoveKind::Feed { .. } = m.kind {
            let dz = m.to.z - from.z;
            assert!(
                dz > -1e-9,
                "feed towards the chuck: ({:.3}, {:.3}) → ({:.3}, {:.3})",
                from.z,
                from.r,
                m.to.z,
                m.to.r
            );
            towards_tailstock += dz;
        }
    }
    assert!(towards_tailstock > 5.0, "{towards_tailstock}");
    // approach and retract by way of the tool change point, as every operation
    assert_eq!(back.path.start, p.tool_change);
    assert_eq!(back.path.end(), p.tool_change);
    // the passes stay over the residual: nothing is cut in front of the collar
    let z_lowest_feed = back
        .path
        .segments()
        .filter(|(_, m)| m.kind.cuts())
        .map(|(a, m)| a.z.min(m.to.z))
        .fold(f64::INFINITY, f64::min);
    assert!(
        z_lowest_feed > -45.0,
        "feeds start at z {z_lowest_feed:.2}, the wedge ends at -41"
    );
}

// Reference: none outside; regression. Without a left-hand tool in the library no back
// turning is planned and the leftover behind the shoulder (the shadow wedge the
// multi-setup test asserts above 15 mm²) is reported, not hidden: right-hand tools
// cannot reach it. `docs/references.md` has an open item for an outside value.
#[test]
fn without_a_left_hand_tool_the_leftover_is_reported() {
    let p = plan_with(15.0, &ToolLibrary::default_lathe());
    assert!(p
        .operations
        .iter()
        .all(|o| o.kind != OperationKind::BackTurning));
    let finding = p
        .warnings
        .iter()
        .find(|w| w.severity == Severity::Incomplete && w.message.contains("behind a shoulder"))
        .unwrap_or_else(|| panic!("no finding: {:?}", p.warnings));
    assert!(finding.message.contains("left-hand tool"), "{finding:?}");
    assert!(finding.message.contains("second setup"), "{finding:?}");
    // names the area (≥ the 15 mm² wedge) and the z range
    let area: f64 = finding
        .message
        .split("mm²")
        .next()
        .and_then(|s| s.trim_end().rsplit(' ').next())
        .and_then(|s| s.parse().ok())
        .expect("area in the finding");
    assert!(area > 15.0, "{finding:?}");
    assert!(finding.message.contains("z -35.00"), "{finding:?}");
}

// Reference: closed form for what must be finished, none outside for what is left. On
// the multi-setup test's 15 mm step the bar left for the chuck starts at z = -53.5 (L 50
// + blade 3 + 0.5) and the holder trails 15.55 mm behind the nose (caliper-measured,
// SCLCL1212-06, #277), so with the nose on the collar's back face (z = -35) the holder
// ends at -50.55, clear of the bar: the face, from the collar's rim down to the nose corner, is
// reachable and must be finished (#199: the contour used to be dropped whole because its
// far end was blocked). Further back the holder meets the bar, so a strip of the floor
// stays; its size is a regression value, and the plan must say it is left. Here the
// jaws stand 2.5 mm closer than stock sizing puts them (generic chuck: parting 3 +
// clearance 2 + jaw clearance 3 behind the part), which leaves exactly the 2 mm of full
// bar the planner keeps in front of them: no room to turn more of the bar down.
#[test]
fn short_step_without_room_finishes_what_it_reaches() {
    let lib = library_with_left_hand();
    let with = plan_gripped(15.0, &lib, 2.5);
    assert!(
        with.workpiece.back_relief.abs() < 1e-12,
        "no room for a relief"
    );
    assert!(with
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::BackTurning));
    let without = plan_gripped(15.0, &ToolLibrary::default_lathe(), 2.5);
    let (a, b) = (
        left_behind_the_collar(&with),
        left_behind_the_collar(&without),
    );
    assert!(
        a < b,
        "back turning must remove something: {a:.2} vs {b:.2}"
    );
    // the collar's back face above the nose corner (rε 0.4 over the Ø24 floor)
    let face = left_within(&with, -36.0, -34.99, 12.0 + 0.4 + 0.05, 18.0);
    assert!(
        face < 1e-3,
        "the collar's back face is reachable: {face:.4} mm² left"
    );
    // regression: 0.10 mm² of floor with the caliper-measured holder, the contour now
    // leaving at feed until the insert is clear of the stock (#299; 0.12 at rapid, 0.30
    // with the photo's body, 4.37 before #199)
    assert!(
        a > 0.05 && a < 0.5,
        "the unreachable strip of floor is left: {a:.2}"
    );
    assert!(
        with.warnings
            .iter()
            .any(|w| w.severity == Severity::Incomplete && w.message.contains("back turning")),
        "{:?}",
        with.warnings
    );
    let v = &with.verification;
    assert!(v.holder_collision_depth < 1e-3, "{v:?}");
    assert!(v.gouge_depth < 1e-3, "{v:?}");
    assert!(with.warnings.iter().all(|w| !w.is_critical()));
}

// Reference: closed form. With the jaws where stock sizing puts them (4.5 mm behind the
// bar left for the chuck, which starts 3.5 mm behind the part: parting width 3 + 0.5)
// there are 2.5 mm of bar between that bar and the 2 mm of full bar kept in front of the
// jaws, so the planner turns the bar down to the part's back radius over up to 2.5 mm
// more (#199) and the left-hand tool finishes the step: what is left is the nose-corner
// fillet r²(1 − π/4) = 0.0343 mm² (rε 0.4, ISO 1832:2017 code 04) plus at most one
// leftover below the planner's MIN_AREA (0.05 mm²), which it does not report.
// The step is 14 mm: at 15 mm the strip the holder leaves without the relief is within a
// few hundredths of a mm² of MIN_AREA, so whether the planner turns more bar down there
// hangs on nanometres of geometry (it did, at 0.065 mm², until #322 moved the Booleans to
// a fixed grid; 0.047 mm² since); from 16 mm on the holder reaches it all without.
#[test]
fn short_step_is_finished_by_turning_more_bar_down() {
    const REAR: f64 = 14.0;
    let lib = library_with_left_hand();
    let with = plan_with(REAR, &lib);
    let wp = &with.workpiece;
    assert!(
        wp.back_relief > 0.1 && wp.back_relief <= 2.5 + 1e-9,
        "relief {}",
        wp.back_relief
    );
    assert!((wp.remnant_start() - (-(35.0 + REAR) - 3.5 - wp.back_relief)).abs() < 1e-9);
    assert!(wp.remnant_start() >= wp.chuck_face + 2.0 - 1e-9);
    let corner = 0.4_f64.powi(2) * (1.0 - std::f64::consts::FRAC_PI_4);
    let left = left_behind_the_collar(&with);
    assert!(
        left <= corner + intuicam_cam::back::MIN_AREA,
        "left behind the collar {left:.4} mm², one corner is {corner:.4} mm²"
    );
    assert!(
        with.warnings
            .iter()
            .all(|w| !w.message.contains("behind a shoulder")),
        "{:?}",
        with.warnings
    );
    let back = with
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::BackTurning)
        .expect("back turning");
    assert!(back.reason.contains("turned down"), "{}", back.reason);
    let v = &with.verification;
    assert!(v.holder_collision_depth < 1e-3, "{v:?}");
    assert!(v.gouge_depth < 1e-3, "{v:?}");
    assert!(with.warnings.iter().all(|w| !w.is_critical()));
}

// Reference: geometry. A rear edge that falls off by 0.06 mm over 1 mm of radius (86.6° to the
// axis) is steeper than a trailing cutting edge can follow; the triangle on it has
// 0.06·1/2 = 0.03 mm². Without a finding the plan would claim a finished part.
#[test]
fn a_sliver_on_a_steep_rear_edge_is_named() {
    let p = Zr::new;
    let prof = TurnProfile {
        outer: vec![p(0.0, 10.0), p(0.06 - 20.0, 10.0), p(-20.0, 9.0)],
        length: 20.0,
        max_radius: 10.0,
        ..shaft(15.0)
    };
    let plan = plan_profile(&prof, &ToolLibrary::default_lathe(), 0.0);
    let left = plan.verification.leftover_area;
    assert!(left > 0.01 && left < 0.06 / 2.0 + 0.002, "{left}");
    assert!(
        plan.warnings.iter().any(|w| {
            w.severity == Severity::Incomplete && w.message.contains("a little material stays")
        }),
        "{:#?}",
        plan.warnings
    );
}

// Reference: geometry. What a parting blade leaves of a rear chamfer c × 45° is c²/2 at most,
// 0.004 mm² for the 0.09 mm of a clockwork pin (part 10008 of the bench's real parts).
#[test]
fn a_tiny_rear_chamfer_left_uncut_is_named() {
    let p = Zr::new;
    let c = 0.09;
    let prof = TurnProfile {
        outer: vec![p(0.0, 10.0), p(c - 20.0, 10.0), p(-20.0, 10.0 - c)],
        length: 20.0,
        max_radius: 10.0,
        ..shaft(15.0)
    };
    let plan = plan_profile(&prof, &ToolLibrary::default_lathe(), 0.0);
    let left = plan.verification.leftover_area;
    assert!(left > 0.001 && left < c * c / 2.0 + 0.001, "{left}");
    let named = plan.warnings.iter().find(|w| {
        w.severity == Severity::Incomplete && w.message.contains("a little material stays")
    });
    assert!(named.is_some(), "{:#?}", plan.warnings);
}

// Reference: geometry. A boring bar enters from the front, so the chamfer c × 45° that a through
// bore ends with at the back stays: c²/2 = 0.045 mm² for 0.3 mm (part 10099 of the bench's real
// parts). A bore without it leaves nothing to name.
#[test]
fn a_chamfer_at_the_back_of_a_bore_is_named() {
    let p = Zr::new;
    let named = |c: f64| {
        let mut inner = vec![p(0.0, 11.0), p(c - 20.0, 11.0)];
        if c > 0.0 {
            inner.push(p(-20.0, 11.0 + c));
        }
        let prof = TurnProfile {
            outer: vec![p(0.0, 16.0), p(-20.0, 16.0)],
            inner,
            length: 20.0,
            max_radius: 16.0,
            through_bore: true,
            ..shaft(15.0)
        };
        let plan = plan_profile(&prof, &ToolLibrary::default_lathe(), 0.0);
        let said: Vec<String> = plan
            .warnings
            .iter()
            .filter(|w| w.contains("stays in the bore"))
            .map(|w| w.message.clone())
            .collect();
        (said, plan.verification.leftover_depth)
    };
    let (said, thick) = named(0.3);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("0.30 × 0.30 mm at z -19.70…-20.00"),
        "{said:?}"
    );
    // no thicker than the whole triangle, c/(1 + √2)
    assert!(
        thick > 0.01 && thick < 0.3 / (1.0 + 2f64.sqrt()) + 1e-6,
        "{thick}"
    );
    assert!(named(0.0).0.is_empty());
}
