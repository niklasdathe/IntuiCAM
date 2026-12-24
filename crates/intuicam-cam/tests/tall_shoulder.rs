//! Turning into a tall shoulder within the spindle's power (issue #536), and boring a
//! shallow recess without leaving the part (issue #526).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::load::{Load, STEP};
use intuicam_cam::path::MoveKind;
use intuicam_cam::shape::cutting_outline;
use intuicam_cam::simulate::remove;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn intui_lathe() -> MachineProfile {
    MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == "intui-lathe")
        .unwrap()
}

/// The plan of the section `(z, r)`, given clockwise from the axis at the back.
fn planned(section: &[(f64, f64)]) -> (Plan, geo::MultiPolygon<f64>) {
    let mut s: Vec<Zr> = section.iter().map(|&(z, r)| Zr::new(z, r)).collect();
    s.reverse();
    let mesh = revolve(&s, 160, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = intui_lathe();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::builtin_by_id("intui-standard").unwrap(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    let stock = p.workpiece.stock();
    (p, stock)
}

/// The highest share of the spindle's net power any turning or boring move needs.
fn power_share(p: &Plan, stock: &geo::MultiPolygon<f64>) -> f64 {
    let machine = intui_lathe();
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::builtin_by_id("intui-standard").unwrap();
    let mut standing = stock.clone();
    let mut worst = 0.0_f64;
    for op in &p.operations {
        let turns = matches!(
            op.kind,
            OperationKind::RoughTurning
                | OperationKind::FinishTurning
                | OperationKind::RoughBoring
                | OperationKind::FinishBoring
        );
        if turns {
            let g = tools.get(&op.tool_id).unwrap().geometry().unwrap();
            let mut edges = cutting_outline(&g);
            if op.internal {
                edges = edges.iter().rev().map(|q| Zr::new(q.z, -q.r)).collect();
            }
            let load = Load {
                edges: &edges,
                material: &material,
                machine: &machine,
                spindle: op.spindle,
                held: &|_, _| true,
                lips: 1.0,
            };
            for (from, m) in op.path.segments() {
                if let MoveKind::Feed { feed } = m.kind {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let n = (from.distance(m.to) / STEP).ceil().max(1.0) as usize;
                    for (k, kw) in load
                        .powers_kw(from, m.to, feed, n, &standing)
                        .iter()
                        .enumerate()
                    {
                        #[allow(clippy::cast_precision_loss)]
                        let at = from.lerp(m.to, k as f64 / n as f64);
                        let rpm = op.spindle.rpm_at(at.r).min(machine.effective_max_rpm());
                        worst = worst.max(kw / machine.available_power_kw(rpm));
                    }
                }
                standing = remove(
                    &standing,
                    &[(
                        op.outline.clone(),
                        intuicam_cam::Toolpath {
                            start: from,
                            moves: vec![*m],
                        },
                    )],
                );
            }
        } else {
            standing = remove(&standing, &[(op.outline.clone(), op.path.clone())]);
        }
    }
    worst
}

fn uncut(p: &Plan) {
    assert!(p.verification.gouge_area < 1e-4);
    let critical: Vec<_> = p
        .warnings
        .iter()
        .filter(|w| w.severity == Severity::Critical)
        .collect();
    assert!(critical.is_empty(), "{critical:?}");
}

// Reference: O. Kienzle, VDI-Z 94 (1952), Fc = kc1.1·b·h^(1−mc), and P = 2π·n·M against the
// net power of the machine's spindle. An edge at κr 93° stands 3° off the shoulder, so the
// 0.39 mm allowance on it meets 0.39/sin 3° = 7.5 mm of edge at once, the whole shoulder:
// at the lowest feed of 0.03 mm/rev that is 1.44 of 1.28 kW.
#[test]
fn a_tall_outside_shoulder_stays_within_the_spindles_power() {
    let (p, stock) = planned(&[
        (-30.0, 0.0),
        (-30.0, 10.0),
        (-28.0, 10.0),
        (-28.0, 4.45),
        (0.0, 4.45),
        (0.0, 0.0),
    ]);
    uncut(&p);
    let share = power_share(&p, &stock);
    assert!(share <= 1.0, "{share}");
}

// Reference: as above for the bottom of a recess, which a boring bar meets the same way; and
// the drawing for #526: nothing of a Ø45 recess lies beyond r 22.5, so no boring move does.
#[test]
fn a_wide_shallow_recess_is_bored_inside_itself_and_within_the_spindles_power() {
    let (p, stock) = planned(&[
        (-2.0, 0.0),
        (-2.0, 24.1),
        (0.0, 24.1),
        (0.0, 22.5),
        (-0.6, 22.5),
        (-0.6, 0.0),
    ]);
    uncut(&p);
    let bored: Vec<_> = p.operations.iter().filter(|o| o.internal).collect();
    assert_eq!(
        bored.iter().map(|o| o.kind).collect::<Vec<_>>(),
        [OperationKind::RoughBoring, OperationKind::FinishBoring]
    );
    for o in bored {
        let feeds = || {
            o.path
                .moves
                .iter()
                .filter(|m| matches!(m.kind, MoveKind::Feed { .. }))
        };
        let far = feeds()
            .filter(|m| m.to.z < 0.0)
            .map(|m| m.to.r)
            .fold(0.0_f64, f64::max);
        assert!(far <= 22.5, "{:?} r {far}", o.kind);
        // in front of the face the contour comes in from beside the mouth, over the face
        assert!(feeds().all(|m| m.to.r < 24.1));
    }
    let share = power_share(&p, &stock);
    assert!(share <= 1.0, "{share}");
}
