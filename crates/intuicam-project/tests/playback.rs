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
use intuicam_cam::samples::{
    collar_shaft_mesh, recessed_disc_mesh, thin_pin_mesh, threaded_sleeve_mesh,
};
use intuicam_geom::mesh::TriMesh;
use intuicam_nc::{
    estimate_cycle_time, operation_starts, read, Dialect, MaterialRun, Timeline, ToolTableEntry,
};
use intuicam_project::samples::recessed_disc_settings;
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
    // the ModuLathe's tool block is reloaded by hand while the program stands at `M0`:
    // that handling is in the cycle time but not on the playback clock
    assert!(
        (tl.total_s() + tl.operator_s - est.total_s).abs() < 1e-9 * est.total_s.max(1.0),
        "{name}: timeline {} s + operator {} s vs estimate {} s",
        tl.total_s(),
        tl.operator_s,
        est.total_s
    );
    assert!((tl.operator_s - est.tool_change_s).abs() < 1e-9, "{name}");
    assert!(
        tl.items.iter().all(|it| !matches!(
            it.kind,
            intuicam_nc::ItemKind::Wait {
                kind: intuicam_nc::WaitKind::ToolChange,
                ..
            }
        )),
        "{name}: a hand tool change holds the clock"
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

// Machining playback P5: a LinuxCNC run recorded at 100 % feed (tests/reference/playback,
// see SOURCE.md) played as a timeline cuts the same part as the readback simulation of
// the program it ran.
// Reference: LinuxCNC's own servo-rate positions (output only), its path tolerance
// `G64 P` (LinuxCNC G-code reference, "G64 Path Blending"; √2·P at a corner, measured in
// closed-loop C0) and the readback simulation; the C2 gate (`intuicam-nc/tests/linuxcnc_sim.rs`) holds the trace's cut
// part to the readback within 0.3 µm the same way.
#[test]
fn recorded_run_plays_back_to_the_readback_material() {
    recorded_run("collar_shaft", collar_shaft_mesh(), Settings::default());
}

// Issue #571: the disc whose ring recess is cut with a face grooving tool, as above.
// Reference: LinuxCNC's positions as above, and the drawing (`recessed_disc_section`): the
// recess is Ø20 to Ø30 and 2 mm deep, so the inner corner of the 3 mm blade runs between
// r 10 and r 15 − 3 = 12, and down to z −2.
#[test]
fn recorded_face_groove_plays_back_to_the_readback_material() {
    let trace = recorded_run(
        "recessed_disc",
        recessed_disc_mesh(),
        recessed_disc_settings(),
    );
    let cut: Vec<_> = trace
        .samples
        .iter()
        .filter(|q| q.tool == 10 && q.motion_type == 2)
        .map(|q| (q.x_mm, q.z_mm + 22.0)) // its G54
        .filter(|(_, z)| *z < -0.01)
        .collect();
    assert!(!cut.is_empty(), "the face grooving tool never cut");
    let (low, high) = cut
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), q| (l.min(q.0), h.max(q.0)));
    let floor = cut.iter().map(|q| q.1).fold(f64::MAX, f64::min);
    // the walls read from the mesh are within 2 µm, and LinuxCNC follows within 1.4 µm
    for (is, drawn) in [(low, 10.0), (high, 12.0), (floor, -2.0)] {
        assert!((is - drawn).abs() < 0.004, "{is} for {drawn}");
    }
}

// Issue #578: a thin pin turned in sections, as above.
// Reference: LinuxCNC's positions as above. While it turns the pin down to its Ø3, nothing
// has gone deep into the bar more than two finished diameters (the longest section) and 1.5 mm
// (the rest and the run-out of the last one) further back: thick bar always stands near.
#[test]
fn recorded_thin_pin_is_finished_beside_the_full_bar() {
    let trace = recorded_run("thin_pin", thin_pin_mesh(), Settings::default());
    let turned: Vec<_> = trace
        .samples
        .iter()
        .filter(|q| q.tool != 7 && q.motion_type == 2) // not the parting blade
        .map(|q| (q.x_mm, (q.z_mm + 2.0).min(0.0))) // its G54; in front of the face is air
        .collect();
    let mut deepest = f64::MAX;
    let (mut finished, mut done) = (0, 0.0);
    for (x, z) in turned {
        if x < 4.5 {
            deepest = deepest.min(z);
        }
        // each section runs in over what the one before it has finished, which cuts nothing
        if x < 1.52 && z < done {
            finished += 1;
            done = z;
            assert!(z - deepest < 2.0 * 3.0 + 1.5, "at z {z}, cut to {deepest}");
        }
    }
    assert!(finished > 1000, "{finished}");
}

/// Plays the recorded run `name` of `mesh` and returns its trace.
fn recorded_run(name: &str, mesh: TriMesh, settings: Settings) -> intuicam_nc::MachineTrace {
    use std::io::Read;
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/playback");
    let mut job = Job::new(settings);
    job.set_part(name, mesh);
    let plan = job.plan().unwrap().clone();
    let program = job.program().unwrap().clone();
    let readback = job.readback().unwrap().clone();
    let recorded = std::fs::read_to_string(dir.join(format!("{name}.ngc"))).unwrap();
    assert_eq!(
        recorded, program.text,
        "the posted program changed: record tests/reference/playback again (SOURCE.md)"
    );
    let g54: Vec<f64> = std::fs::read_to_string(dir.join(format!("{name}.g54")))
        .unwrap()
        .split_whitespace()
        .map(|w| w.parse().unwrap())
        .collect();
    let mut csv = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(dir.join(format!("{name}.csv.gz"))).unwrap())
        .read_to_string(&mut csv)
        .unwrap();
    let trace = intuicam_nc::MachineTrace::parse(&csv).unwrap();
    let tl = Timeline::from_trace(&trace, intuicam_geom::Zr::new(g54[0], g54[1]));
    // the run starts at the first programmed line (the trace's labels lead by
    // `label_lead` samples, closed-loop C5)
    let aligned = trace.with_labels_aligned(trace.label_lead());
    let first = aligned.samples.iter().find(|q| q.line > 0).unwrap();
    let run_s = aligned.samples.last().unwrap().t_s - first.t_s;
    assert!((tl.total_s() - run_s).abs() < 1e-9);
    let table: Vec<ToolTableEntry> = program
        .tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect();
    let started = std::time::Instant::now();
    let end = MaterialRun::from_plan(&plan, &table).at(&tl, tl.total_s());
    let reference = readback.material.expect("readback material");
    let (v_end, v_ref) = (pappus(&end), pappus(&reference));
    let xor = end.xor(&reference);
    let depth = intuicam_cam::simulate::depth_into(&xor, &reference);
    eprintln!(
        "recorded run: {} samples -> {} items; V {v_end:.4} vs readback {v_ref:.4} mm³; \
         differ by {:.6} mm², up to {:.6} mm; material in {:.2?}",
        trace.samples.len(),
        tl.items.len(),
        xor.unsigned_area(),
        depth,
        started.elapsed()
    );
    assert!((v_end - v_ref).abs() <= 1e-5 * v_ref, "{v_end} vs {v_ref}");
    // the program runs under `G64 P0.001`: LinuxCNC may leave the path by up to √2·P at a
    // corner (measured in closed-loop C0), and the timeline joins samples within 1 µm of
    // a chord
    let bound = 2.0_f64.sqrt() * 0.001 + 0.001;
    assert!(
        depth <= bound,
        "the run's part differs by {depth} mm (bound {bound})"
    );
    trace
}
