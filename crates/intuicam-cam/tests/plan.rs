//! Planning a whole part: mesh → analysis → plan → simulation.
//!
//! The sample is a Ø20 shaft with a 1×45° chamfer, a 3 × 1.5 mm groove, a Ø30 collar
//! and a Ø12 blind bore 10 deep with a 118° drill-point bottom, turned from a tilted
//! mesh. Expected values come from the drawing and from closed forms:
//!
//! * what a rounded corner leaves in a sharp inside corner of angle α:
//!   `A(r, α) = r²·(cot(α/2) − (π − α)/2)` (see `tests/operations.rs`);
//! * the kinematic roughness `Ra = f²/(32 rε)` (Sandvik Coromant turning formulas);
//! * nose radii from the ISO 1832 insert codes (last digits: rε in 1/10 mm).

use std::f64::consts::PI;

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::plan::clamping_check;
use intuicam_cam::shape::ARC_TOLERANCE;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary, WorkholdingSpec};

fn corner_leftover(r: f64, alpha_deg: f64) -> f64 {
    let a = alpha_deg.to_radians();
    r * r * (1.0 / (a / 2.0).tan() - (PI - a) / 2.0)
}

/// The plan's findings apart from the clamping force: the generic chuck holds these parts
/// but gives less than VDI 3106 asks for with its safety factors (#443).
fn findings(p: &Plan) -> Vec<intuicam_cam::Finding> {
    p.warnings
        .iter()
        .filter(|w| w.is_critical() || !w.contains("workholding: VDI 3106 asks for"))
        .cloned()
        .collect()
}

fn sample_plan(quality: Quality) -> Plan {
    plan_of(&intuicam_cam::samples::collar_shaft_mesh(), quality)
}

fn plan_of(mesh: &intuicam_geom::mesh::TriMesh, quality: Quality) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::default_lathe();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality,
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

#[test]
fn sample_part_is_planned_in_shop_order() {
    let p = sample_plan(Quality::default());
    let kinds: Vec<OperationKind> = p.operations.iter().map(|o| o.kind).collect();
    // Reference: operation order of common turning practice (Sandvik Coromant, Metal
    // Cutting Technology, turning): face, drill, rough OD/ID, finish OD/ID, groove, part. Of the orders that rough
    // before they finish, the one with the fewest tool changes (#525): each tool once. The front face carries a
    // roughness too, so finishing starts with it (ISO 14649-12 facing_finish).
    assert_eq!(
        kinds,
        [
            OperationKind::Facing,
            OperationKind::RoughTurning,
            OperationKind::Drilling,
            OperationKind::RoughBoring,
            OperationKind::FinishBoring,
            OperationKind::FinishFacing,
            OperationKind::FinishTurning,
            OperationKind::Grooving,
            OperationKind::PartingOff,
        ]
    );
    let tool = |k| {
        p.operations
            .iter()
            .find(|o| o.kind == k)
            .map(|o| o.tool_id.as_str())
            .unwrap()
    };
    // Ø12 bore: the largest drill leaving ≥ 0.5 mm a side is Ø10, which admits the
    // DCMT 07 bar (min bore Ø10).
    assert_eq!(tool(OperationKind::Drilling), "drill-10");
    assert_eq!(tool(OperationKind::RoughTurning), "od-rough"); // CNMG, εr 80°
    assert_eq!(tool(OperationKind::FinishTurning), "od-finish"); // VBMT, εr 35°
    assert_eq!(tool(OperationKind::Grooving), "od-groove-3"); // 3 mm groove
    assert_eq!(tool(OperationKind::PartingOff), "parting-3");
    assert!(findings(&p).is_empty(), "{:?}", p.warnings);
}

#[test]
fn finishing_feed_meets_the_roughness() {
    let p = sample_plan(Quality::default());
    let fin = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    // Reference: Ra = f²/(32 rε) (Sandvik). VBMT 160404 → rε = 0.4 (ISO 1832); for
    // Ra 1.6 µm the feed may be at most sqrt(1.6 · 32 · 0.4 / 1000) = 0.1431 mm/rev.
    let f_max = (1.6f64 * 32.0 * 0.4 / 1000.0).sqrt();
    assert!(fin.nose_radius == 0.4);
    assert!(fin.cutting.feed_per_rev <= f_max + 1e-12);
    let ra = 1000.0 * fin.cutting.feed_per_rev.powi(2) / (32.0 * 0.4);
    assert!(ra <= 1.6 + 1e-9, "{ra}");
    // no feed move of the finishing pass runs faster, and the plain cylinders run at that
    // feed (it is lower only where a shoulder loads the edge more, #447)
    let feeds: Vec<f64> = fin
        .path
        .moves
        .iter()
        .filter_map(|m| match m.kind {
            intuicam_cam::MoveKind::Feed { feed } => Some(feed),
            _ => None,
        })
        .collect();
    let f = fin.cutting.feed_per_rev;
    assert!(feeds.iter().all(|&x| x > 0.0 && x <= f + 1e-12));
    assert!(feeds.iter().any(|&x| (x - f).abs() < 1e-12));
}

#[test]
fn simulation_leaves_only_the_corner_radii() {
    let p = sample_plan(Quality::default());
    let v = &p.verification;
    assert!(v.gouge_area < 1e-4, "{v:?}");
    assert!(
        v.rapid_collision_area < 1e-6 && v.rapid_collision_depth < 1e-4,
        "{v:?}"
    );
    // inside corners: shoulder (VBMT rε 0.4, 90°), two groove corners (blade rc 0.2,
    // 90°), bore bottom (CCMT 060202 rε 0.2; wall to 118° cone: 180° − 59° = 121°)
    let expected =
        corner_leftover(0.4, 90.0) + 2.0 * corner_leftover(0.2, 90.0) + corner_leftover(0.2, 121.0);
    // the circumscribed tool polygons may cut up to ARC_TOLERANCE deeper along each arc
    let slack =
        ARC_TOLERANCE * (0.4 * PI / 2.0 + 2.0 * 0.2 * PI / 2.0 + 0.2 * 59f64.to_radians()) + 1e-4;
    assert!(
        (v.leftover_area - expected).abs() <= slack,
        "{} vs {expected} ± {slack}",
        v.leftover_area
    );
}

#[test]
fn internal_undercut_is_grooved_from_inside() {
    // the threaded sleeve: a 3 mm undercut to Ø24.5 behind the Ø22.376 bore, between that
    // bore and a Ø16 one; the internal blade (rc 0.2) leaves only its two corners
    let p = plan_of(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        Quality::default(),
    );
    let v = &p.verification;
    assert!(findings(&p).is_empty(), "{:?}", p.warnings);
    assert!(v.gouge_area < 1e-4, "{v:?}");
    assert!(v.rapid_collision_area < 1e-6, "{v:?}");
    let g = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Grooving)
        .expect("grooving");
    assert!(g.internal && g.tool_id == "id-groove-3");
    // it comes in along the bore, inside Ø22.376, and plunges until its corner (rc 0.2,
    // reference at the corner's centre) reaches the bottom at r 12.25
    let plunges: Vec<(f64, f64)> = g
        .path
        .segments()
        .filter(|(a, m)| m.kind.cuts() && a.r != m.to.r)
        .map(|(a, m)| (a.r, m.to.r + 0.2))
        .collect();
    assert!(!plunges.is_empty(), "no plunge");
    for (from, bottom) in &plunges {
        assert!(
            *from < 22.376 / 2.0 && (bottom - 12.25).abs() < 1e-3,
            "{plunges:?}"
        );
    }
    let expected = 2.0 * corner_leftover(0.2, 90.0);
    let slack = ARC_TOLERANCE * 2.0 * 0.2 * PI / 2.0 + 1e-4;
    assert!(
        (v.leftover_area - expected).abs() <= slack,
        "{} vs {expected} ± {slack}",
        v.leftover_area
    );
}

// Reference: the cycle time is the sum of the operation times (each t = ∫ ds/(f·n),
// Sandvik) and one tool change per change of tool.
#[test]
fn cycle_time_adds_up() {
    let p = sample_plan(Quality::default());
    let machine = MachineProfile::generic_fanuc();
    let mut tools: Vec<&str> = p.operations.iter().map(|o| o.tool_id.as_str()).collect();
    tools.dedup();
    let sum: f64 = p.operations.iter().map(|o| o.time_s).sum::<f64>()
        + tools.len() as f64 * machine.tool_change_time;
    assert!((p.cycle_time_s - sum).abs() < 1e-9);
    assert!(
        p.cycle_time_s > 30.0 && p.cycle_time_s < 1200.0,
        "{}",
        p.cycle_time_s
    );
}

/// The finishing cuts along a toleranced cylinder leave a surface between two diameters:
/// the valleys, which the nose centre's path less the nose radius gives, and the crests of
/// the feed marks. Both must lie within the `limits` of the drawing, and their middle in
/// the middle of the zone.
///
/// Reference: the limits are those of DIN EN ISO 286-2 named by the caller; the marks'
/// height is the closed form `rε − √(rε² − f²/4)` of a round nose set down once a turn.
fn assert_marks_centred(
    p: &Plan,
    kind: OperationKind,
    z: (f64, f64),
    nose: f64,
    limits: (f64, f64),
) {
    let op = p.operations.iter().find(|o| o.kind == kind).unwrap();
    // material lies outside the path of a bore, inside that of a shaft
    let out = if kind == OperationKind::FinishBoring {
        1.0
    } else {
        -1.0
    };
    let mut seen = 0;
    for (a, m) in op.path.segments() {
        let intuicam_cam::MoveKind::Feed { feed } = m.kind else {
            continue;
        };
        let along = (a.r - m.to.r).abs() < 1e-12 && (a.z - m.to.z).abs() > 1.0;
        // (the boring pass also crosses the bore's floor near the axis)
        if !along || m.to.r.abs() < 5.0 || !(z.0..=z.1).contains(&((a.z + m.to.z) / 2.0)) {
            continue;
        }
        seen += 1;
        let valley = 2.0 * (m.to.r.abs() + out * nose);
        let height = nose - (nose * nose - feed * feed / 4.0).sqrt();
        let crest = valley - out * 2.0 * height;
        // the circumscribed tool polygon stands up to ARC_TOLERANCE off the surface
        let slack = 2.0 * ARC_TOLERANCE + 1e-9;
        for d in [valley, crest] {
            assert!(limits.0 <= d && d <= limits.1, "Ø{d} not in {limits:?}");
        }
        let off = (valley + crest) / 2.0 - (limits.0 + limits.1) / 2.0;
        assert!(off.abs() <= slack, "{off} off the middle of {limits:?}");
    }
    assert!(seen > 0, "no cut along the cylinder");
}

#[test]
fn toleranced_diameters_are_machined_to_the_middle_of_their_zone() {
    // Reference: DIN EN ISO 286-2:2019-09, Table 22: Ø20 h6 = 0/−0.013, Table 6:
    // Ø12 H7 = +0.018/0; the middle of the zones: Ø19.9935 and Ø12.009. Offsetting a
    // cylinder by the nose radius is exact, so the finishing passes run at those
    // radii ± rε (VBMT rε 0.4 outside, DCMT rε 0.2 in the bore), plus at most
    // ARC_TOLERANCE by which the planner's circumscribed tool polygons keep off the part.
    use intuicam_cam::FitRequest;
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::collar_shaft_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let fits = [
        FitRequest::parse("Ø20 h6").unwrap(),
        FitRequest::parse("Ø12 H7").unwrap(),
        FitRequest::parse("Ø25 h7").unwrap(), // no such cylinder
        FitRequest::parse("Ø30 h5").unwrap(), // finer than turning holds
    ];
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::default_lathe(),
        quality: Quality::default(),
        threads: &[],
        fits: &fits,
    })
    .expect("plan");
    let found = findings(&p);
    // Dietrich, Praxis der Zerspantechnik (2016), p. 81: finish turning holds IT7 to IT8, IT6
    // only under the best conditions. The h6 gets a remark, the H7 none.
    assert_eq!(found.len(), 3, "{:?}", p.warnings);
    assert!(found[0].contains("Ø20 h6: finish turning holds IT6 only under the best conditions"));
    assert!(found[1].contains("Ø25 h7: no Ø25.000 cylinder outside"));
    assert!(found[2].contains("Ø30 h5: IT5 is finer"));
    let v = &p.verification;
    // the boring bar's DCMT 07 insert (6.35 mm inscribed circle, ISO 1832 Table A.1)
    // touches the bore along its retract: contact, not a collision
    assert!(
        v.gouge_area < 1e-4 && v.rapid_collision_area < 1e-6,
        "{v:?}"
    );

    // the Ø20 shaft between the chamfer and the groove, the Ø12 bore below its mouth
    assert_marks_centred(
        &p,
        OperationKind::FinishTurning,
        (-21.0, -1.0),
        0.4,
        (19.987, 20.0),
    );
    let fin = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    assert!(
        fin.reason
            .contains("Ø20 h6 (-0.013/+0.000, ISO 286) to Ø19.9913"),
        "{}",
        fin.reason
    );
    assert_marks_centred(
        &p,
        OperationKind::FinishBoring,
        (-9.0, 0.0),
        0.2,
        (12.0, 12.018),
    );
}

#[test]
fn explicit_limits_plan_like_the_class_they_equal() {
    // Reference: DIN EN ISO 286-2:2019-09, Table 22: Ø20 h6 = 0/−0.013, Table 6: Ø12 H7 =
    // +0.018/0. A drawing that writes these limits as numbers (ISO 14405-1 ± tolerancing,
    // as STEP PMI `tolerance_value`) gives the same zone, so the finishing passes must run
    // at the same radii as for the class: the middles Ø19.9935 and Ø12.009 ± rε (VBMT rε
    // 0.4 outside, DCMT rε 0.2 in the bore). ISO 286-1:2019 Table 1 at Ø30 (over 18 up
    // to 30): IT4 = 6 µm, IT5 = 9 µm, so ±0.004 (8 µm) is held only by IT4, finer than
    // finish turning.
    use intuicam_cam::FitRequest;
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::collar_shaft_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let fits = [
        FitRequest::explicit(20.0, -0.013, 0.0).unwrap(),
        FitRequest::explicit(12.0, 0.0, 0.018).unwrap(),
        FitRequest::explicit(30.0, -0.004, 0.004).unwrap(),
    ];
    assert_eq!(fits[2].it_grade(), Some(4));
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::default_lathe(),
        quality: Quality::default(),
        threads: &[],
        fits: &fits,
    })
    .expect("plan");
    let found = findings(&p);
    // 13 µm at Ø20 is IT6, as for the class
    assert_eq!(found.len(), 2, "{:?}", p.warnings);
    assert!(found[0].contains("Ø20 0/-0.013: finish turning holds IT6 only"));
    assert!(
        found[1].contains("Ø30 ±0.004: a 0.0080 mm zone is IT4 at Ø30"),
        "{:?}",
        p.warnings
    );
    assert_marks_centred(
        &p,
        OperationKind::FinishTurning,
        (-21.0, -1.0),
        0.4,
        (19.987, 20.0),
    );
    let fin = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    assert!(
        fin.reason
            .contains("Ø20 0/-0.013 (-0.013/+0.000, drawing limits) to Ø19.9913"),
        "{}",
        fin.reason
    );
    assert_marks_centred(
        &p,
        OperationKind::FinishBoring,
        (-9.0, 0.0),
        0.2,
        (12.0, 12.018),
    );
}

/// A deliberate interference: after the plan, a square tool of side `w` feeds `l` along
/// the Ø20 shaft `d` below its surface.
// Reference: closed form. A square translated along z sweeps the rectangle
// (l + w) × w, so the part it cuts from a cylinder of radius R is the band
// (l + w) × d, d deep; the simulation must find that area and depth, and the plan's
// findings must call it critical (ISO 12100: a hazard to the part and the machine).
#[test]
fn a_cut_into_the_part_is_critical() {
    use intuicam_cam::plan::simulation_findings;
    use intuicam_cam::{Severity, Toolpath};
    use intuicam_geom::lathe::Zr;

    let p = sample_plan(Quality::default());
    assert!(
        p.warnings.iter().all(|f| !f.is_critical()),
        "{:?}",
        p.warnings
    );
    // the longest stretch of the section on the Ø20 cylinder
    let s = &p.workpiece.section;
    let (a, b) = s
        .iter()
        .zip(s.iter().cycle().skip(1))
        .filter(|(a, b)| (a.r - 10.0).abs() < 1e-3 && (b.r - 10.0).abs() < 1e-3)
        .max_by(|x, y| (x.0.z - x.1.z).abs().total_cmp(&(y.0.z - y.1.z).abs()))
        .expect("a Ø20 cylinder");
    let (z_hi, z_lo) = (a.z.max(b.z), a.z.min(b.z));
    let (w, d) = (1.0, 0.2);
    let l = (z_hi - z_lo) - 2.0 * w - 2.0;
    assert!(l > 3.0, "cylinder too short: {z_lo}..{z_hi}");
    let square = vec![
        Zr::new(0.0, 0.0),
        Zr::new(w, 0.0),
        Zr::new(w, w),
        Zr::new(0.0, w),
    ];
    // the square's lower edge is the reference: start above the bar, plunge, feed
    let z0 = z_hi - 1.0 - w;
    let r = 10.0 - d;
    let mut path = Toolpath::new(Zr::new(z0, 30.0));
    path.rapid(Zr::new(z0, 12.0));
    path.feed(Zr::new(z0, r), 0.1);
    path.feed(Zr::new(z0 - l, r), 0.1);
    path.feed(Zr::new(z0 - l, 12.0), 0.1);
    let mut cuts = p.cuts();
    cuts.push(intuicam_cam::simulate::Cut {
        outline: square,
        holder: Vec::new(),
        bar: None,
        path,
        centre: Vec::new(),
    });
    let v = p.simulate(&cuts);
    let want = (l + w) * d;
    assert!(
        (v.gouge_area - want).abs() < 1e-3 * want,
        "{} vs {want}",
        v.gouge_area
    );
    assert!((v.gouge_depth - d).abs() < 1e-6, "{}", v.gouge_depth);
    let f = simulation_findings(&v, "test");
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].severity, Severity::Critical);
    // the plan's own cuts, simulated again, are clean
    let own: Vec<_> = cuts[..cuts.len() - 1].to_vec();
    assert!(simulation_findings(&p.simulate(&own), "test").is_empty());
}

/// No outside reference: a regression test of the tool-changer findings, counted by
/// hand from the plan's own operations.
#[test]
fn the_tool_changer_limits_the_plan() {
    use intuicam_cam::plan::tool_changer_findings;
    use intuicam_cam::Severity;
    use intuicam_tooling::ToolChanger;

    let p = sample_plan(Quality::default());
    let mut tools: Vec<u32> = p.operations.iter().map(|o| o.tool_number).collect();
    tools.sort_unstable();
    tools.dedup();
    let n = u32::try_from(tools.len()).unwrap();
    let max = *tools.last().unwrap();
    let roomy = ToolChanger::Turret {
        stations: max.max(n),
        index_axis: intuicam_tooling::IndexAxis::Perpendicular,
    };
    assert!(tool_changer_findings(&p.operations, &roomy, &[]).is_empty());
    let small = ToolChanger::Turret {
        stations: n - 1,
        index_axis: intuicam_tooling::IndexAxis::Perpendicular,
    };
    let f = tool_changer_findings(&p.operations, &small, &[]);
    assert!(
        f.iter()
            .any(|f| f.severity == Severity::Incomplete && f.contains(&format!("uses {n} tools"))),
        "{f:?}"
    );
    let changes = 1 + p
        .operations
        .windows(2)
        .filter(|w| w[0].tool_number != w[1].tool_number)
        .count();
    let f = tool_changer_findings(&p.operations, &ToolChanger::Toolpost { positions: 1 }, &[]);
    assert!(
        f.iter()
            .any(|f| f.severity == Severity::Info && f.contains(&format!("{changes} times"))),
        "{f:?}"
    );
    // a toolpost changed by hand gets every tool at those stops: more tools than its
    // positions is no shortfall (it was reported incomplete on every ModuLathe plan)
    assert!(
        f.iter().all(|f| f.severity == Severity::Info),
        "manual toolpost: {f:?}"
    );
}

/// The Haas chuck placed on a bar: its jaws grip the bar's radius and reach 10.06 mm
/// above it over their front 4.8 mm, 18 mm to 9.8 mm back, and 25.01 mm (their base) to
/// 25.56 mm back; its body reaches Ø66.55 from 14 to 37 mm back.
/// Reference: closed form of the placement (z shifted to the jaw face, r shifted to the
/// bar's radius); the outline itself is the radial projection of Haas's model
/// (`tests/reference/SOURCE.md`).
#[test]
fn the_chuck_grips_the_bar() {
    use geo::{Contains, Point};
    use intuicam_tooling::MachineProfile;

    let mut wp = sample_plan(Quality::default()).workpiece;
    wp.place_chuck(&MachineProfile::haas_desktop_lathe().chuck);
    let (z0, r0) = (wp.chuck_face, wp.stock_radius);
    let kept = wp.protected(0.0);
    let inside = |z: f64, r: f64| kept.contains(&Point::new(z, r));
    assert!(inside(z0 - 8.0, r0 + 17.9));
    assert!(!inside(z0 - 8.0, r0 + 18.1));
    assert!(inside(z0 - 2.0, r0 + 10.0));
    assert!(!inside(z0 - 2.0, r0 + 10.2));
    assert!(!inside(z0 + 0.1, r0 + 5.0));
    // the jaw's base, ahead of the body's face (14 mm behind the jaw tips)
    assert!(inside(z0 - 12.0, r0 + 24.9));
    assert!(!inside(z0 - 12.0, r0 + 25.1));
    // the body, behind the jaws (which end 25.56 mm back)
    assert!(inside(z0 - 30.0, 33.2));
    assert!(!inside(z0 - 30.0, 33.35));
}

// Reference: the tool's catalogue reach. Manufacturers state the parting depth of a blade
// as the radial distance from its cutting edge to where the head widens (Sandvik
// Coromant, CoroCut QD/QA blade "max cutting depth"; the Paulimot QA1212R-03 head
// widens from 9.5 mm, measured on the photo). The edge must not go below
// stock radius − reach, or the wider head runs into the bar beside the slot.
#[test]
fn parting_edge_stays_within_the_blades_reach() {
    use intuicam_tooling::ToolKind;
    let mesh = intuicam_cam::samples::collar_shaft_mesh();
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let mut tools = ToolLibrary::default_lathe();
    let r_stock = a.stock.radius();
    let reach = r_stock + 0.1;
    for t in &mut tools.tools {
        if let ToolKind::Parting { max_depth, .. } = &mut t.kind {
            *max_depth = reach;
        }
    }
    let p = plan(&PlanRequest {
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
    .expect("plan");
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::PartingOff)
        .expect("parting off");
    let lowest = op
        .path
        .segments()
        .map(|(a, m)| a.r.min(m.to.r))
        .fold(f64::INFINITY, f64::min)
        // the path is the centre of the blade's 0.1 mm corner (shape::tool_outline); the
        // edge is that much below it
        - 0.1;
    assert!(lowest >= r_stock - reach - 1e-9, "{lowest}");
    assert!((lowest - (r_stock - reach)).abs() < 1e-9, "{lowest}");
}

#[test]
fn a_roughness_no_feed_reaches_is_reported_and_one_that_is_not_a_roughness_refused() {
    // Reference: kinematic roughness Ra = f²/(32 rε) (Sandvik Coromant turning
    // formulas): at the finishing feed's floor f 0.030 mm/rev with the finishing tool's
    // rε 0.4 (ISO 1832 code 04) Ra = 0.03²/(32·0.4) mm = 0.0703 µm; ISO 21920-2: Ra is a
    // positive quantity. Regression for #296.
    let q = Quality {
        roughness_ra_um: 0.0001,
        ..Quality::default()
    };
    let p = plan_of(&intuicam_cam::samples::collar_shaft_mesh(), q);
    let finish = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    let ra = finish.cutting.feed_per_rev.powi(2) / (32.0 * finish.nose_radius) * 1000.0;
    assert!((finish.cutting.feed_per_rev - 0.03).abs() < 1e-9);
    assert!((ra - 0.0703).abs() < 1e-3, "{ra}");
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("Ra 0.0001 µm asked, Ra 0.07 µm")),
        "{:?}",
        p.warnings
    );

    for bad in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
        let machine = MachineProfile::generic_fanuc();
        let mesh = intuicam_cam::samples::collar_shaft_mesh();
        let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
        let material = builtin_material("c45").unwrap();
        let tools = ToolLibrary::default_lathe();
        let r = plan(&PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &material,
            machine: &machine,
            tools: &tools,
            quality: Quality {
                roughness_ra_um: bad,
                ..Quality::default()
            },
            fits: &[],
            threads: &[],
        });
        assert!(
            matches!(&r, Err(e) if e.to_string().contains("positive roughness")),
            "{bad}"
        );
    }
}

// Reference: closed form of the drawing and Kienzle's law `Fc = kc1.1·b·h^(1−mc)`. The
// collar's shoulder runs from Ø20 to Ø30, so an edge at κr 93° cuts the allowance on it
// over b = 5/cos 3° mm at once, `h = f·cos 3°`, with its middle at r 12.5. The corner radii
// and the chamfer leave that within 10 %. The clamping check asks for the force of that cut,
// not for that of the 0.4 mm cut along the shaft.
#[test]
fn the_clamping_check_sees_the_finishing_cut_at_the_shoulder() {
    let p = sample_plan(Quality::default());
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    let material = builtin_material("c45").unwrap();
    let cos = 3.0_f64.to_radians().cos();
    let force =
        |b: f64| material.kc11 * b / cos * (op.cutting.feed_per_rev * cos).powf(1.0 - material.mc);
    let cut = op
        .peak_cuts
        .iter()
        .max_by(|a, b| a.force_n.total_cmp(&b.force_n))
        .expect("a peak at the shoulder");
    assert!(
        (cut.force_n - force(5.0)).abs() < 0.1 * force(5.0),
        "{cut:?}, closed form {}",
        force(5.0)
    );
    assert!((cut.at.r - 12.5).abs() < 0.3, "{cut:?}");
    let check = clamping_check(
        &p.workpiece,
        &material,
        &MachineProfile::generic_fanuc(),
        &ToolLibrary::default_lathe(),
        &WorkholdingSpec::default(),
        std::slice::from_ref(op),
        32.0,
    );
    let asked = check.guideline.0.cutting_force_tangential_n;
    assert!((asked - force(5.0)).abs() < 0.1 * force(5.0), "{asked}");
}
