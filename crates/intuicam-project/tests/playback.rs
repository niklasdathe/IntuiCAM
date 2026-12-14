//! Machining playback (docs/plans/machining-playback.md, P0 and P2): the timeline and the
//! material it leaves, on whole posted jobs.
//!
//! References:
//! - The cycle-time estimate (`intuicam_nc::estimate_cycle_time`, verified against live
//!   LinuxCNC in `intuicam-nc/tests/linuxcnc_sim.rs`): the timeline's length equals it.
//! - The readback simulation (`intuicam_nc::check`, which sweeps the same program and
//!   whose removal is checked against Pappus and LinuxCNC traces in the closed-loop
//!   tests): the material at the end of playback equals the material it leaves.
//! - Pappus–Guldinus: the revolved volume of the material, `V = 2π·∫∫ r dA`, so the two
//!   regions are compared in the measure that matters for the part, not only in area.

use geo::{Area, BooleanOps, Centroid};
use intuicam_cam::samples::{collar_shaft_mesh, threaded_sleeve_mesh};
use intuicam_geom::mesh::TriMesh;
use intuicam_nc::{
    estimate_cycle_time, operation_starts, read, Dialect, MaterialRun, Timeline, ToolTableEntry,
};
use intuicam_project::{Job, Settings};

fn pappus(region: &geo::MultiPolygon<f64>) -> f64 {
    region
        .0
        .iter()
        .map(|p| {
            let a = p.unsigned_area();
            let c = p.centroid().map_or(0.0, |c| c.y());
            2.0 * std::f64::consts::PI * c * a
        })
        .sum()
}

fn run(name: &str, mesh: TriMesh) {
    let mut job = Job::new(Settings::default());
    job.set_part(name, mesh);
    let plan = job.plan().unwrap().clone();
    let program = job.program().unwrap().clone();
    let readback = job.readback().unwrap().clone();
    let machine = Settings::default().machine;
    let prog = read(&program.text, Dialect::LinuxCnc).unwrap();
    let tl = Timeline::from_program(&prog, &machine);
    let est = estimate_cycle_time(&prog, &machine);
    assert!(
        (tl.total_s() - est.total_s).abs() < 1e-9 * est.total_s.max(1.0),
        "{name}: timeline {} s vs estimate {} s",
        tl.total_s(),
        est.total_s
    );

    // one (OPn) per operation, in order
    let ops = operation_starts(&program.text);
    assert_eq!(ops.len(), plan.operations.len(), "{name}");
    assert!(ops
        .windows(2)
        .all(|w| w[0].0 < w[1].0 && w[1].1 == w[0].1 + 1));

    let table: Vec<ToolTableEntry> = program
        .tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect();
    let mut mat = MaterialRun::from_plan(&plan, &table);
    let end = mat.at(&tl, tl.total_s());
    let reference = readback.material.expect("readback material");
    let v_end = pappus(&end);
    let v_ref = pappus(&reference);
    let xor = end.xor(&reference).unsigned_area();
    eprintln!(
        "{name}: {:.1} s, {} items, V end {v_end:.3} mm³, readback {v_ref:.3} mm³, xor area {xor:.6} mm²",
        tl.total_s(),
        tl.items.len()
    );
    assert!(
        (v_end - v_ref).abs() <= 1e-6 * v_ref,
        "{name}: playback leaves {v_end} mm³, the readback {v_ref} mm³"
    );
    assert!(xor < 1e-3, "{name}: regions differ by {xor} mm²");

    // playing forward in frames and seeking back give the same material
    let mut forward = MaterialRun::from_plan(&plan, &table);
    let mut last = pappus(forward.stock());
    let steps = 60;
    for i in 1..=steps {
        let t = tl.total_s() * f64::from(i) / f64::from(steps);
        let v = pappus(&forward.at(&tl, t));
        assert!(v <= last + 1e-6, "{name}: material grows at {t} s");
        last = v;
    }
    let mid = 0.5 * tl.total_s();
    let a = pappus(&forward.at(&tl, mid));
    let b = pappus(&MaterialRun::from_plan(&plan, &table).at(&tl, mid));
    assert!((a - b).abs() < 1e-6 * b, "{name}: seek {a} vs fresh {b}");
}

#[test]
fn collar_shaft_plays_back_to_the_readback_material() {
    run("collar shaft", collar_shaft_mesh());
}

#[test]
fn threaded_sleeve_plays_back_to_the_readback_material() {
    run("threaded sleeve", threaded_sleeve_mesh());
}
