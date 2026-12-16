//! The committed B-rep tool models (`assets/tools/solidcraft/step/`, drawn by the app's 3D
//! playback) against SolidCraft's own output for the same scripts and measurements.
//!
//! Reference: SolidCraft's CLI (`solidcraft-cli run <tool>.json --params-file
//! measurements/<tool>.json --out <tool>.step`, the version pinned in CI), whose STEP files
//! the CI job writes to `SOLIDCRAFT_OUT`. Skipped without it. The files are compared as
//! solids, not bytes: the CLI's last float digits may differ between machines.

use std::path::{Path, PathBuf};

use intuicam_io::{read_step, StepOptions};

#[test]
fn committed_tool_models_are_solidcrafts_output() {
    let Some(out) = std::env::var_os("SOLIDCRAFT_OUT").map(PathBuf::from) else {
        eprintln!("SOLIDCRAFT_OUT not set: skipped");
        return;
    };
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tools/solidcraft");
    let mut checked = 0;
    for entry in std::fs::read_dir(&assets).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let id = path.file_stem().unwrap().to_string_lossy().into_owned();
        let read = |p: &Path| {
            let text =
                std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            let m = read_step(&text, &StepOptions { chord: 0.01 }).expect("STEP");
            let mut v: Vec<(String, f64, [f64; 6])> = m
                .bodies
                .iter()
                .map(|b| {
                    let bb = b.mesh.bounds();
                    (
                        b.name.clone(),
                        b.mesh.volume(),
                        [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z],
                    )
                })
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        };
        let mine = read(&assets.join("step").join(format!("{id}.step")));
        let theirs = read(&out.join(format!("{id}.step")));
        assert_eq!(mine.len(), theirs.len(), "{id}: solids");
        for (a, b) in mine.iter().zip(&theirs) {
            assert_eq!(a.0, b.0, "{id}");
            assert!(
                (a.1 - b.1).abs() <= 1e-6 * b.1.abs().max(1.0),
                "{id} {}: volume {} vs SolidCraft {}: assets/tools/solidcraft/step/{id}.step is stale",
                a.0,
                a.1,
                b.1
            );
            for k in 0..6 {
                assert!(
                    (a.2[k] - b.2[k]).abs() < 1e-6,
                    "{id} {}: box {:?} vs {:?}",
                    a.0,
                    a.2,
                    b.2
                );
            }
        }
        checked += 1;
    }
    let expected = intuicam_tooling::ToolLibrary::paulimot_12mm().tools.len()
        - intuicam_tooling::solidcraft::OWNER_MODELS.len();
    assert!(
        checked >= expected,
        "{checked} models (expected {expected})"
    );
}
