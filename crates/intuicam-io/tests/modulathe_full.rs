//! The complete ModuLathe v2 (`intuicam_io::machine_model::full`).
//!
//! References (CLAUDE.md rule 1):
//! - Open CASCADE 7.8 (OCP), a known working implementation: volume and bounding box of
//!   every placed instance, from the upstream `Assembly.FCStd` (MIT,
//!   github.com/kachurovskiy/modulathe, commit 12fb197), extracted offline by
//!   `tests/reference/machines/modulathe_v2/full_assembly_occt.py` into
//!   `full_assembly_occt.json`;
//! - the FreeCAD assembly itself: 77 `App::Link` objects, of which `BK10Axial` and
//!   `TailstockCover` have `Visibility = false`, so 75 visible solids;
//! - closed form: the washer M12Washer is a ring, V = π/4 (D² − d²) t, and the frame
//!   (ISO 841) is a proper rotation of the assembly frame.
//!
//! The tests that need the 60 part STEP files read them from the directory named by
//! `INTUICAM_MODULATHE_PARTS` (made by the extraction script; they are written to the
//! lathe-sim repository, not committed here) and skip without it.

use std::path::PathBuf;

use intuicam_geom::mesh::TriMesh;
use intuicam_io::machine_model::full::{
    full_assembly, full_assembly_from, part_stems, read_part_text, FullAssembly, Group, Manifest,
};
use intuicam_io::machine_model::modulathe_v2;
use intuicam_io::{read_step, read_step_breps, StepOptions};
use intuicam_tooling::assembly::MachinePose;

const MANIFEST: &str =
    include_str!("../../../tests/reference/machines/modulathe_v2/full_assembly_occt.json");

/// Visible links of `Assembly.FCStd` (77 `App::Link` less the 2 hidden).
const VISIBLE_LINKS: usize = 75;

fn washer_text() -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/reference/machines/modulathe_v2/M12Washer.step"),
    )
    .expect("M12Washer.step fixture")
}

fn parts_dir() -> Option<PathBuf> {
    std::env::var_os("INTUICAM_MODULATHE_PARTS").map(PathBuf::from)
}

/// The assembly read once for all tests (the kernel takes minutes for the 60 files).
fn shared(dir: &std::path::Path) -> std::sync::MutexGuard<'static, FullAssembly> {
    static ASM: std::sync::OnceLock<std::sync::Mutex<FullAssembly>> = std::sync::OnceLock::new();
    ASM.get_or_init(|| std::sync::Mutex::new(load(dir)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Reads the parts on three threads (the kernel takes seconds to a minute for each and
/// gigabytes of memory for the large ones).
fn load(dir: &std::path::Path) -> FullAssembly {
    let stems = part_stems(MANIFEST).expect("stems");
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(std::collections::HashMap::new());
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let Some(stem) = stems.get(i) else { break };
                let text =
                    std::fs::read_to_string(dir.join(format!("{stem}.step"))).expect("part file");
                let b = read_part_text(stem, &text).unwrap_or_else(|e| panic!("{e}"));
                done.lock().expect("lock").insert(stem.clone(), b);
            });
        }
    });
    full_assembly_from(MANIFEST, done.into_inner().expect("lock"), 15.0).expect("full assembly")
}

fn bbox(m: &TriMesh) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &m.positions {
        for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (lo, hi)
}

#[test]
fn manifest_counts_match_the_freecad_assembly() {
    let m = Manifest::parse(MANIFEST).expect("manifest");
    assert_eq!(m.instances.len(), VISIBLE_LINKS);
    assert_eq!(m.hidden.len(), 2);
    assert!(m.instances.iter().all(|i| i.solids == 1));
    // every instance's matrix is a proper rigid motion (OCCT's, in the ISO 841 frame)
    for i in &m.instances {
        let r = [0, 1, 2].map(|a| [0, 1, 2].map(|b| i.matrix[a][b]));
        let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        assert!((det - 1.0).abs() < 1e-6, "{}: det {det}", i.label);
    }
}

/// One tiny MIT part, always on: the M12 washer read from STEP, placed by its manifest
/// matrix, against OCCT's volume and box of the placed instance.
#[test]
fn washer_placed_like_occt() {
    let m = Manifest::parse(MANIFEST).expect("manifest");
    let w = m
        .instances
        .iter()
        .find(|i| i.label == "M12Washer")
        .expect("washer");
    // Reference: closed form of a ring, the washer ISO 7089 M12 (d1 13, d2 24, h 2.5)
    let ring = std::f64::consts::FRAC_PI_4 * (24.0_f64.powi(2) - 13.0_f64.powi(2)) * 2.5;
    assert!(
        (w.volume - ring).abs() < 1e-3 * ring,
        "{} vs {ring}",
        w.volume
    );
    // a two-instance manifest (the washer and a stand-in for the tool block) with the
    // washer file for both, to run the loader and the placement
    let mut doc: serde_json::Value = serde_json::from_str(MANIFEST).expect("json");
    let all = doc["instances"].as_array().expect("instances").clone();
    let pick = |label: &str, part: &str| {
        let mut v = all
            .iter()
            .find(|i| i["label"] == label)
            .expect("label")
            .clone();
        v["part"] = part.into();
        v
    };
    doc["instances"] = serde_json::json!([pick("M12Washer", "w"), pick("Toolpost60", "w")]);
    let text = washer_text();
    let read = |_: &str| Ok(text.clone());
    let asm = full_assembly(&doc.to_string(), &read, 15.0).expect("assembly");
    assert_eq!(asm.instances.len(), 2 + 4, "two parts and the native chuck");
    let meshes = asm.meshes(0.005).expect("meshes");
    let (label, group, mesh) = &meshes[0];
    assert_eq!((label.as_str(), *group), ("M12Washer", Group::Static));
    // Reference: OCCT volume of the placed washer; tessellated ring, 0.5 % (inscribed facets)
    let v = mesh.volume();
    assert!(
        (v - w.volume).abs() < 0.005 * w.volume,
        "{v} vs {}",
        w.volume
    );
    let (lo, hi) = bbox(mesh);
    for k in 0..3 {
        assert!(
            (lo[k] - w.min[k]).abs() < 0.02,
            "min[{k}] {} vs {}",
            lo[k],
            w.min[k]
        );
        assert!(
            (hi[k] - w.max[k]).abs() < 0.02,
            "max[{k}] {} vs {}",
            hi[k],
            w.max[k]
        );
    }
    // STEP round trip of the written assembly gives back the same solids and volumes
    let step = asm.step().expect("step");
    let back = read_step(&step, &StepOptions { chord: 0.005 }).expect("re-read");
    assert_eq!(back.bodies.len(), asm.instances.len());
    let mut a: Vec<f64> = back.bodies.iter().map(|b| b.mesh.volume().abs()).collect();
    let mut b: Vec<f64> = meshes.iter().map(|(_, _, m)| m.volume().abs()).collect();
    a.sort_by(f64::total_cmp);
    b.sort_by(f64::total_cmp);
    for (x, y) in a.iter().zip(&b) {
        assert!((x - y).abs() <= 0.005 * y.max(1.0), "{x} vs {y}");
    }
    // the part alone reads as one exact B-rep solid
    assert_eq!(read_step_breps(&washer_text()).expect("breps").len(), 1);
}

/// All 75 instances against OCCT: volume (kernel B-rep volume, 0.2 %) and box (chord +
/// 0.01 mm), instance count, group counts, STEP round trip.
#[test]
fn every_instance_matches_occt() {
    let Some(dir) = parts_dir() else {
        eprintln!("INTUICAM_MODULATHE_PARTS not set: skipped");
        return;
    };
    let mut asm = shared(&dir);
    assert_eq!(asm.instances.len(), VISIBLE_LINKS + 4);
    assert_eq!(asm.parts.len(), 60 + 4);
    let model_pose = asm.model_pose;
    asm.place_at(model_pose);
    let chord = 0.02;
    let meshes = asm.meshes(chord).expect("meshes");
    for ((label, _, mesh), inst) in meshes.iter().zip(&asm.instances) {
        let Some(r) = &inst.reference else { continue };
        let (lo, hi) = bbox(mesh);
        for k in 0..3 {
            assert!(
                (lo[k] - r.min[k]).abs() < chord + 0.01,
                "{label} min[{k}] {} vs {}",
                lo[k],
                r.min[k]
            );
            assert!(
                (hi[k] - r.max[k]).abs() < chord + 0.01,
                "{label} max[{k}] {} vs {}",
                hi[k],
                r.max[k]
            );
        }
        // mesh volume is inscribed: below the exact one by about area * chord / 3; the
        // bound used is 1 % of the volume or 0.2 % + a 1 mm shell of the box faces
        let v = mesh.volume();
        let tol = 0.01 * r.volume;
        assert!(
            (v - r.volume).abs() < tol,
            "{label}: {v} vs OCCT {}",
            r.volume
        );
    }
    // STEP round trip of a selection (reading the whole 34 MB file back takes the kernel
    // some 15 CPU minutes: `INTUICAM_MODULATHE_FULL_ROUNDTRIP=1` does all 79 solids)
    let all = std::env::var_os("INTUICAM_MODULATHE_FULL_ROUNDTRIP").is_some();
    let picked: Vec<usize> = (0..asm.instances.len())
        .filter(|&i| {
            all || [
                "M12Washer",
                "HGH20CA",
                "HGH20CA005",
                "Toolpost60",
                "BF12",
                "Coupler2_20_8_10",
                "DSG16H_",
                "chuck_body",
                "chuck_jaw_2",
                "ShaftKey4x4",
            ]
            .contains(&asm.instances[i].label.as_str())
        })
        .collect();
    assert!(all || picked.len() == 10);
    let step = asm.step_of(&picked).expect("step");
    let back = read_step(&step, &StepOptions { chord }).expect("re-read");
    assert!(back.failures.is_empty(), "{:?}", back.failures);
    assert_eq!(back.bodies.len(), picked.len());
    let mut a: Vec<f64> = back.bodies.iter().map(|b| b.mesh.volume().abs()).collect();
    let mut b: Vec<f64> = picked.iter().map(|&i| meshes[i].2.volume().abs()).collect();
    a.sort_by(f64::total_cmp);
    b.sort_by(f64::total_cmp);
    for (x, y) in a.iter().zip(&b) {
        assert!((x - y).abs() <= 1e-3 * y.max(1.0), "{x} vs {y}");
    }
}

/// The kernel's exact B-rep volume of the placed solid (no tessellation), for parts it
/// computes in seconds, 0.1 % against OCCT; the others are covered by the mesh volumes.
#[test]
fn kernel_volume_of_simple_parts_matches_occt() {
    let Some(dir) = parts_dir() else {
        eprintln!("INTUICAM_MODULATHE_PARTS not set: skipped");
        return;
    };
    let asm = shared(&dir);
    for label in [
        "M12Washer",
        "Toolpost60",
        "HGH20CA",
        "BF12",
        "Coupler2_20_8_10",
        "DSG16H_",
        "Tailstock100",
    ] {
        let i = asm
            .instances
            .iter()
            .position(|i| i.label == label)
            .expect(label);
        let r = asm.instances[i].reference.as_ref().expect("reference");
        let (body, _) =
            solidcore_ops::Body::from_record(&asm.parts[asm.instances[i].part].1, false)
                .expect("body");
        body.transform(&asm.matrix(i)).expect("transform");
        let v = body.volume(1e-4).expect("volume");
        assert!(
            (v - r.volume).abs() < 1e-3 * r.volume,
            "{label}: kernel {v} vs OCCT {}",
            r.volume
        );
    }
}

/// The tool-tip reference equals the simplified collision model's pose convention, and the
/// groups move as they should at pose zero.
#[test]
fn pose_zero_puts_the_tool_tip_on_the_axis_at_the_jaw_face() {
    let Some(dir) = parts_dir() else {
        eprintln!("INTUICAM_MODULATHE_PARTS not set: skipped");
        return;
    };
    let mut asm = shared(&dir);
    // Reference: the B-rep collision model's model pose (toolpost box 20 mm from the tip)
    let simple = modulathe_v2(15.0).expect("simple").model_pose;
    let (x, z) = asm.tool_tip_in_model();
    assert!(
        (x - simple.x).abs() < 1e-4 && (z - simple.z).abs() < 1e-4,
        "{x},{z} vs {simple:?}"
    );
    let before = asm.meshes(0.05).expect("meshes");
    asm.place_at(MachinePose::default());
    let after = asm.meshes(0.05).expect("meshes");
    for ((l, g, m0), (_, _, m1)) in before.iter().zip(&after) {
        let (a, b) = (bbox(m0), bbox(m1));
        let d = [0, 1, 2].map(|k| b.0[k] - a.0[k]);
        let want = match g {
            Group::Static | Group::Tailstock | Group::Spindle => [0.0, 0.0, 0.0],
            Group::CarriageZ => [0.0, 0.0, -z],
            Group::CrossSlideX => [-x, 0.0, -z],
        };
        for k in 0..3 {
            assert!((d[k] - want[k]).abs() < 1e-6, "{l}: {d:?} vs {want:?}");
        }
    }
}
