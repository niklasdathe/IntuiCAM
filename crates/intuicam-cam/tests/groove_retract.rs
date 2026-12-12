//! A grooving blade leaving a groove behind a larger diameter (issue #297): the blade
//! ends at the groove's rim, below the diameter in front of it, and must rise clear of
//! the bar before it runs out along z. The simulation must measure such a rapid by how
//! deep the tool stands in the material, not by the corners of the swept band.

use geo::{BooleanOps, LineString};
use geo::{MultiPolygon, Polygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::simulate::{depth_into, move_depth, sweep};
use intuicam_cam::{plan, OperationKind, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// Ø24 × 20, then Ø18 to z −40 with a 3 mm groove to Ø14 at z −28…−31, then a Ø30
/// collar to z −50: the groove's rims (r 9) lie 3 mm below the Ø24 in front of it.
fn section() -> Vec<Zr> {
    let pts = [
        (0.0, 0.0),
        (0.0, 12.0),
        (-20.0, 12.0),
        (-20.0, 9.0),
        (-28.0, 9.0),
        (-28.0, 7.0),
        (-31.0, 7.0),
        (-31.0, 9.0),
        (-40.0, 9.0),
        (-40.0, 15.0),
        (-50.0, 15.0),
        (-50.0, 0.0),
    ];
    let mut s: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    s.reverse(); // counter-clockwise
    s
}

#[test]
fn groove_retract_clears_the_diameter_in_front() {
    // Reference: closed form of the part. Any point of the blade at r < 12 between
    // z −20 and 0 is inside the Ø24 section, so the retract must not run along z
    // below r 12; the simulation's rapid collision is then exactly zero.
    let mesh = revolve(
        &section(),
        160,
        &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X),
    );
    let machine = MachineProfile::bench_linuxcnc();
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
    let g = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Grooving)
        .expect("the groove is cut");
    // after the last plunge, every rapid along z in front of the groove runs above r 12
    let mut past_groove = false;
    for (from, m) in g.path.segments() {
        if from.z <= -28.0 {
            past_groove = true;
        }
        if past_groove && m.to.z > from.z + 1e-9 && m.to.z > -20.0 {
            assert!(
                from.r.min(m.to.r) >= 12.0,
                "rapid along z at r {:.3}",
                from.r
            );
        }
    }
    let v = &p.verification;
    assert!(
        v.rapid_collision_area < 1e-6,
        "rapid collision {} mm², {} mm deep",
        v.rapid_collision_area,
        v.rapid_collision_depth
    );
}

fn rect(z0: f64, z1: f64, r0: f64, r1: f64) -> Polygon<f64> {
    Polygon::new(
        LineString::from(vec![(z0, r0), (z1, r0), (z1, r1), (z0, r1), (z0, r0)]),
        vec![],
    )
}

#[test]
fn rapid_along_z_below_a_surface_is_as_deep_as_it_runs() {
    // Reference: closed form. Material z ∈ [−50, 0], r ∈ [0, 12]; a 3 × 5 mm blade
    // whose lowest edge is at r 9 runs from z −60 (behind the material) to z 3.6 (in
    // front of it). Midway its lowest edge stands 3 mm below the surface r 12, and
    // farther than that from every other face: the depth is 3.0 mm. Every corner of
    // the swept band where it meets the material lies on the material's boundary, so
    // measuring the band's corners (as before #297) gives ~0.
    let material = MultiPolygon(vec![rect(-50.0, 0.0, 0.0, 12.0)]);
    let blade = [
        Zr::new(0.0, 0.0),
        Zr::new(3.0, 0.0),
        Zr::new(3.0, 5.0),
        Zr::new(0.0, 5.0),
    ];
    let (from, to) = (Zr::new(-60.0, 9.0), Zr::new(3.6, 9.0));
    let s = sweep(&blade, from, to);
    let hit = MultiPolygon(vec![s]).intersection(&material);
    assert!(depth_into(&hit, &material) < 1e-6);
    let d = move_depth(&blade, from, to, &material, &hit);
    assert!((d - 3.0).abs() <= 0.05, "depth {d}");
}
