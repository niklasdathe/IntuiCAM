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
    // a rest roughing pass by the finishing tool comes first
    assert_eq!(kinds[k - 1], OperationKind::RoughTurning, "{kinds:?}");
    assert_eq!(p.operations[k - 1].tool_id, fin.tool_id);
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
