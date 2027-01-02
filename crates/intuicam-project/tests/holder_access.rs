//! Holder access on the collar shaft turned round: a collar at the front, the shaft
//! behind it. The roughing tool (SCLCR, κr 95°) trails its holder 17 mm towards the
//! chuck, almost level with its insert, so it cannot reach down behind the collar; the
//! finishing tool (SDJCR, κr 93°, κr' 32°) can.
//!
//! Reference: the finishing tool's depth of cut from its cutting data (Sandvik
//! Coromant's finishing range, as `recommend` returns it): the finishing pass must take
//! no more than that anywhere (its diagonal at a square corner), so what the roughing
//! holder leaves behind the collar has to be roughed by a tool that reaches it.
//! Otherwise a regression test.

use geo::{BooleanOps, Coord, MultiPolygon, Rect};
use intuicam_analysis::analyze;
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::simulate::depth_into;
use intuicam_cam::{plan, OperationKind, PlanRequest};
use intuicam_project::Settings;

#[test]
fn finishing_behind_the_collar_stays_at_its_depth_of_cut() {
    let mut s = Settings::default();
    s.analysis.flip = true;
    let a = analyze(&collar_shaft_mesh(), &s.machine.chuck, &s.analysis).unwrap();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &s.material,
        machine: &s.machine,
        tools: &s.tools,
        quality: s.quality,
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let kinds: Vec<_> = p.operations.iter().map(|o| o.kind).collect();
    let k = kinds
        .iter()
        .position(|&k| k == OperationKind::FinishTurning)
        .unwrap();
    let fin = &p.operations[k];
    // a rest roughing pass by the finishing tool comes first (the face is finished between)
    let rest = kinds[..k]
        .iter()
        .rposition(|&k| k != OperationKind::FinishFacing)
        .unwrap();
    assert_eq!(kinds[rest], OperationKind::RoughTurning, "{kinds:?}");
    assert_eq!(p.operations[rest].tool_id, fin.tool_id);
    assert!(
        p.verification.holder_collision_depth < 1e-3,
        "{:?}",
        p.verification
    );

    // what the finishing pass removes along the part, measured off the surface it leaves
    // (over the groove that is not the part: the groove is cut after it; behind the part
    // the pass runs on over the parting zone)
    let cuts = p.cuts();
    let before = p.simulate_material(&cuts[..k]).1;
    let after = p.simulate_material(&cuts[..=k]).1;
    let wp = &p.workpiece;
    let along = MultiPolygon(vec![Rect::new(
        Coord {
            x: -wp.length,
            y: 0.0,
        },
        Coord { x: 1.0, y: 1e3 },
    )
    .to_polygon()]);
    let removed = before.difference(&after).intersection(&along);
    let thick = depth_into(&removed, &after);
    // at most the depth of cut, or at a square corner, where the allowance stands on
    // both faces, its diagonal (closed form: ap·√2)
    let ap = fin.cutting.depth_of_cut;
    assert!(
        thick <= ap * 2f64.sqrt() + 1e-3,
        "finishing takes {thick:.3} mm, its ap is {ap:.3}"
    );
}

// Reference: DIN 228-1 (MK2 chuck) & ISO 15488:2003 (ER16/ER20 collet holders); swept
// holder collision check (`verify_with`) and NC readback (`intuicam_nc::check`).
#[test]
fn drilling_with_mk2_chuck_and_er_collet_sweeps_holders_cleanly() {
    use intuicam_geom::mesh::revolve;
    use intuicam_geom::Frame;
    use intuicam_tooling::ToolLibrary;

    for lib_id in ["generic-25mm", "paulimot-12mm-drills"] {
        let mut job = intuicam_project::Job::new(Settings {
            tools: ToolLibrary::builtin_by_id(lib_id).unwrap(),
            ..Settings::default()
        });
        job.set_part("collar shaft", collar_shaft_mesh());
        let plan = job.plan().unwrap().clone();
        let drill_op = plan
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::Drilling)
            .expect("drilling operation");
        assert!(
            !drill_op.holder.is_empty(),
            "{lib_id}: drill op should carry holder parts"
        );
        assert!(
            plan.warnings.iter().all(|w| !w.is_critical()),
            "{lib_id}: {:?}",
            plan.warnings
        );
        assert!(
            plan.verification.holder_collision_depth < 1e-3,
            "{lib_id}: {:?}",
            plan.verification
        );
        let rb = job.readback().unwrap();
        assert!(
            rb.findings.iter().all(|f| !f.is_critical()),
            "{lib_id} readback: {:?}",
            rb.findings
        );
    }

    // Ø13 plain blind hole selects the Ø13 drill in the ISO 15488 ER20 toolpost holder.
    let apex = -18.0 - 6.5 / 59f64.to_radians().tan();
    let sec = [
        intuicam_geom::lathe::Zr::new(apex, 0.0),
        intuicam_geom::lathe::Zr::new(-18.0, 6.5),
        intuicam_geom::lathe::Zr::new(0.0, 6.5),
        intuicam_geom::lathe::Zr::new(0.0, 16.0),
        intuicam_geom::lathe::Zr::new(-30.0, 16.0),
        intuicam_geom::lathe::Zr::new(-30.0, 0.0),
    ];
    let mesh = revolve(&sec, 96, &Frame::WORLD);
    let mut job = intuicam_project::Job::new(Settings {
        tools: ToolLibrary::builtin_by_id("paulimot-12mm-drills").unwrap(),
        ..Settings::default()
    });
    job.set_part("er20_drilled_hub", mesh);
    let plan = job.plan().unwrap().clone();
    let drill_op = plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Drilling)
        .expect("drilling operation");
    assert_eq!(drill_op.tool_id, "drill-13-er20");
    assert!(drill_op.holder.len() >= 3, "nut + body + toolpost block");
    assert!(plan.warnings.iter().all(|w| !w.is_critical()));
    assert!(job
        .readback()
        .unwrap()
        .findings
        .iter()
        .all(|f| !f.is_critical()));
}

// Reference: closed-form axial holder stop at `z_tip + stickout = 0` when stickout < hole
// depth, and critical `holder_collision_area` / `holder_collision_depth` if a forced plunge
// drives the chuck nose past the front face.
#[test]
fn short_stickout_drill_holder_stops_safely_and_forced_plunge_collides() {
    use intuicam_cam::simulate::{verify_with, Cut};
    use intuicam_cam::Toolpath;
    use intuicam_geom::lathe::Zr;
    use intuicam_tooling::{ToolKind, ToolLibrary};

    let mut tools = ToolLibrary::builtin_by_id("paulimot-12mm-drills").unwrap();
    for t in &mut tools.tools {
        if let ToolKind::Drill {
            diameter,
            holder: Some(dh),
            ..
        } = &mut t.kind
        {
            if (*diameter - 12.0).abs() < 1e-6 {
                dh.stickout = Some(8.0);
            }
        }
    }
    let mut job = intuicam_project::Job::new(Settings {
        tools,
        ..Settings::default()
    });
    job.set_part("collar shaft", collar_shaft_mesh());
    let plan = job.plan().unwrap().clone();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.message.contains("drill holder limits hole depth")),
        "{:?}",
        plan.warnings
    );
    assert!(
        plan.verification.holder_collision_depth < 1e-3,
        "planner stopped safely before chuck hit front face: {:?}",
        plan.verification
    );

    let drill_op = plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Drilling)
        .unwrap();
    assert_eq!(drill_op.tool_id, "drill-12-mk2");
    let min_z = drill_op
        .path
        .moves
        .iter()
        .filter(|m| m.kind.cuts())
        .map(|m| m.to.z)
        .fold(f64::INFINITY, f64::min);
    assert!(
        min_z >= -8.0 - 1e-4,
        "drill tip stopped at z={min_z:.3} so chuck stayed at z >= 0"
    );

    // Forced plunge to z = -14.0 drives the Ø24 chuck nose 6 mm into the faced bar stock.
    let mut forced = Toolpath::new(Zr::new(2.0, 0.0));
    forced.feed(Zr::new(-14.0, 0.0), 0.1);
    forced.rapid(Zr::new(2.0, 0.0));
    let wp = &plan.workpiece;
    let bar = geo::MultiPolygon(vec![intuicam_cam::config::rect(
        wp.stock_back(),
        0.0,
        0.0,
        wp.stock_radius,
    )]);
    let (v, _) = verify_with(
        &bar,
        &wp.part(),
        &wp.keep_after_turning(),
        &wp.fixture(),
        &[Cut {
            outline: drill_op.outline.clone(),
            holder: drill_op.holder.clone(),
            bar: None,
            path: forced,
            centre: Vec::new(),
        }],
    );
    // Remaining bar outside the Ø12 hole spans r ∈ [6, 16]; the Ø24 (r = 12) chuck nose at
    // z = -6 sits 4.0 mm inside the r = 16 outer stock wall.
    assert!(
        v.holder_collision_depth >= 3.9 && v.holder_collision_area > 40.0,
        "forced plunge should collide chuck into stock: {v:?}"
    );

    // On generic-25mm, collar_shaft drills Ø10 pilot + bores Ø12. Limiting the Ø10 pilot
    // drill stickout to 8 mm must stop both drilling and boring safely ahead of the undrilled core.
    let mut limited = ToolLibrary::default_lathe();
    for t in &mut limited.tools {
        if let ToolKind::Drill {
            diameter,
            holder: Some(dh),
            ..
        } = &mut t.kind
        {
            if (*diameter - 10.0).abs() < 1e-6 {
                dh.stickout = Some(8.0);
            }
        }
    }
    let mut job2 = intuicam_project::Job::new(Settings {
        tools: limited,
        ..Settings::default()
    });
    job2.set_part("collar shaft", collar_shaft_mesh());
    let plan2 = job2.plan().unwrap().clone();
    assert!(
        plan2
            .warnings
            .iter()
            .any(|w| w.message.contains("drill holder limits hole depth")),
        "{:?}",
        plan2.warnings
    );
    assert!(
        plan2.verification.rapid_collision_depth < 1e-3
            && plan2.verification.holder_collision_depth < 1e-3
            && plan2.verification.gouge_depth < 1e-3,
        "boring must stop safely ahead of undrilled core: {:?}",
        plan2.verification
    );
}

// Reference: ISO 15488:2003 — ER16 collets clamp shanks up to Ø10.0 mm only; placing an
// Ø11.0 mm drill in an ER16 holder must fail validation critically and block release.
#[test]
fn undersized_er_collet_blocks_release() {
    use intuicam_geom::mesh::revolve;
    use intuicam_geom::Frame;
    use intuicam_tooling::{DrillHolder, ErColletSize, Tool, ToolKind, ToolLibrary};

    let apex = -12.0 - 5.5 / 59f64.to_radians().tan();
    let sec = [
        intuicam_geom::lathe::Zr::new(apex, 0.0),
        intuicam_geom::lathe::Zr::new(-12.0, 5.5),
        intuicam_geom::lathe::Zr::new(0.0, 5.5),
        intuicam_geom::lathe::Zr::new(0.0, 15.0),
        intuicam_geom::lathe::Zr::new(-25.0, 15.0),
        intuicam_geom::lathe::Zr::new(-25.0, 0.0),
    ];
    let mesh = revolve(&sec, 72, &Frame::WORLD);
    let mut tools = ToolLibrary::paulimot_12mm();
    tools.tools.push(Tool {
        id: "bad-er16-drill".into(),
        name: "Ø11 drill in ER16".into(),
        number: 10,
        kind: ToolKind::Drill {
            material: intuicam_tooling::DrillMaterial::Hss,
            diameter: 11.0,
            point_angle_deg: 118.0,
            flute_length: 55.0,
            holder: Some(DrillHolder::er_collet_turret(ErColletSize::Er16)),
        },
    });
    let mut job = intuicam_project::Job::new(Settings {
        tools,
        ..Settings::default()
    });
    job.set_part("er16_mismatch", mesh);
    let plan = job.plan().unwrap().clone();
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.is_critical() && w.message.contains("does not fit its holder")),
        "{:?}",
        plan.warnings
    );
    assert!(matches!(
        job.program(),
        Err(intuicam_project::JobError::NotReleased(_))
    ));
}
