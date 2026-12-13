//! A bore behind a narrow mouth (a "bottle" bore, issue #290): no straight drill or bar
//! reaches the cavity through the mouth, so the cavity is reported as not machined and
//! the rest of the job is planned; no toolpath runs off the part.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan, OperationKind, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

#[test]
fn a_cavity_behind_a_narrow_mouth_is_left_and_the_outside_is_released() {
    // Reference: closed form of the part. Ø24 × 30 with a Ø6 mouth 5 deep, a cone out
    // to a Ø16 cavity from z −8 to −22 and a cone to the axis at −25: a drill wider
    // than Ø6 cannot enter, and no point of the cavity is reachable by a straight tool
    // through the mouth with its full diameter; nothing of a toolpath lies beyond the
    // bar (Ø26) or across the axis (beyond a facing pass over the centre).
    let loop_ = [
        (0.0, 0.0),
        (0.0, 12.0),
        (-30.0, 12.0),
        (-30.0, 3.0),
        (-25.0, 3.0),
        (-22.0, 8.0),
        (-8.0, 8.0),
        (-5.0, 0.0),
    ];
    // the issue's loop (z, r) read from the back: r at z = −30…0 as drawn
    let mut s: Vec<Zr> = loop_.iter().map(|&(z, r)| Zr::new(z, r)).collect();
    let area: f64 = s
        .iter()
        .zip(s.iter().cycle().skip(1))
        .map(|(a, b)| a.z * b.r - b.z * a.r)
        .sum();
    if area < 0.0 {
        s.reverse();
    }
    let mesh = revolve(&s, 128, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::builtin_by_id("generic-25mm").unwrap();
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
    let bar_r = p.workpiece.stock_radius;
    for o in &p.operations {
        for m in &o.path.moves {
            assert!(
                // facing runs past the centre by its nose radius; the boring bar ran to
                // r −16 and r 1000 (#290)
                m.to.r >= -1.0 && m.to.r <= bar_r + 25.0,
                "{:?} runs to r {:.3}",
                o.kind,
                m.to.r
            );
        }
    }
    assert!(
        !p.operations.iter().any(|o| matches!(
            o.kind,
            OperationKind::RoughBoring | OperationKind::FinishBoring
        )),
        "no bar reaches the cavity"
    );
    assert!(
        p.warnings.iter().all(|w| w.severity != Severity::Critical),
        "{:?}",
        p.warnings
    );
    assert!(p
        .warnings
        .iter()
        .any(|w| w.message.contains("Ø16.000") && w.message.contains("not machined")));
}
