//! The minimum-wall guard (#209): a tube turned from C45 bar with the generic 25 mm
//! library.
//!
//! No standard gives a minimum wall for turning: the guard's model
//! (`intuicam_tooling::wall`) is built from Roark's and Timoshenko's closed forms, which
//! its unit tests check; this file is a regression test of how the planner applies it
//! (`docs/references.md`, wall guard).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan, Plan, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// A Ø40 × 40 tube with a through bore leaving a wall of `t`.
fn tube_plan(t: f64) -> Plan {
    let (r, l) = (20.0, 40.0);
    let mut section: Vec<Zr> = [(-l, r - t), (-l, r), (0.0, r), (0.0, r - t)]
        .iter()
        .map(|(z, r)| Zr::new(*z, *r))
        .collect();
    section.reverse();
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    let mesh = revolve(&section, 160, &frame);
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::builtin_by_id("generic-25mm").unwrap(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

fn wall_finding(p: &Plan) -> Option<String> {
    p.warnings
        .iter()
        .find(|w| w.message.starts_with("wall "))
        .map(|w| {
            assert_eq!(w.severity, Severity::Critical, "{}", w.message);
            w.message.clone()
        })
}

/// The thinnest wall the finding asks for.
fn asked(message: &str) -> f64 {
    let tail = message.split("at least ").nth(1).expect("a minimum wall");
    tail.split(' ').next().unwrap().parse().unwrap()
}

// Regression (no outside reference): the 0.3 mm wall of #209 is critical, a 2 mm wall
// passes, and the minimum the finding names is the guard's own threshold: 0.05 mm above
// it passes, 0.05 mm below it only with the lighter cuts of #590, which a 2 mm wall is not
// given.
#[test]
fn a_thin_wall_is_refused_and_a_thick_one_is_not() {
    let thin = tube_plan(0.3);
    let m = wall_finding(&thin).expect("a wall finding for 0.3 mm");
    assert!(m.contains("wall 0.30 mm"), "{m}");
    let t_min = asked(&m);
    assert!(t_min > 0.3 && t_min < 2.0, "{m}");
    for (wall, lighter) in [(2.0, false), (t_min + 0.05, false), (t_min - 0.05, true)] {
        let p = tube_plan(wall);
        assert!(wall_finding(&p).is_none(), "{wall}");
        let says = p
            .warnings
            .iter()
            .any(|w| w.message.starts_with("thin wall:"));
        assert_eq!(says, lighter, "{wall}");
    }
}
