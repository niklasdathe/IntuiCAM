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
    let prof = shaft(rear);
    let feats = recognize_features(&prof);
    let machine = MachineProfile::generic_fanuc();
    let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
    let mat = builtin_material("c45").unwrap();
    plan(&PlanRequest {
        profile: &prof,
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
    let wp = &p.workpiece;
    let window = MultiPolygon(vec![Rect::new(
        Coord {
            x: -wp.length - 0.01,
            y: 0.0,
        },
        Coord { x: -34.99, y: 40.0 },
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
// here: the holder trails 16.6 mm behind the insert (measured, SCLCL1212-06) and the
// bar left for the chuck stands 3.5 mm behind the part (parting blade 3 mm + 0.5 mm),
// so the insert reaches z' = L − 12.7 from the collar face; a 15 mm step is reached only
// partly (see `short_step_is_reported_not_hidden`).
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

// Reference: none outside; regression of the geometric limit stated above. On the
// multi-setup test's 15 mm step the insert cannot reach the last 12.7 mm to the part's
// end with the bar behind it standing (the measured SCLCL1212-06 holder, 16.6 mm
// behind the insert, would meet it), so back turning cuts what it reaches and the
// plan says what is left; it never claims the step done.
#[test]
fn short_step_is_reported_not_hidden() {
    let lib = library_with_left_hand();
    let with = plan_with(15.0, &lib);
    assert!(with
        .operations
        .iter()
        .any(|o| o.kind == OperationKind::BackTurning));
    let without = plan_with(15.0, &ToolLibrary::default_lathe());
    let (a, b) = (
        left_behind_the_collar(&with),
        left_behind_the_collar(&without),
    );
    assert!(
        a < b,
        "back turning must remove something: {a:.2} vs {b:.2}"
    );
    assert!(a > 1.0, "the unreachable part is left: {a:.2}");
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
