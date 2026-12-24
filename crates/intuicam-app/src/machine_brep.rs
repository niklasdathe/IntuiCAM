//! The real geometry of the machine in the 3D playback, read from exact B-rep (STEP) and
//! tessellated here: the ModuLathe v2 assembly and the owner's VEVOR 125 mm chuck from a
//! checkout of `linuxcnc-lathe-sim` (`machines.json` → `step`). The tools come from
//! [`intuicam_io::tool_model`].
//!
//! Frames: the machine-part frame of ISO 841 / DIN 66217 (`+Z` towards the tailstock, `+X`
//! towards the cross slide, `−Y` up, `z = 0` on the jaw face), as
//! `intuicam_io::machine_model::full` has it.
//!
//! Desktop only: the web build has no checkout to read. It draws the clearance envelopes
//! and the tools, which its kernel worker makes ([`crate::kernel`]).

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};
use intuicam_io::machine_model::exported::ExportedMachine;
use intuicam_io::machine_model::full::Group;
use intuicam_io::StepOptions;

/// Chord of the machine and chuck tessellation, mm: fine enough that a Ø125 chuck shows
/// round, coarse enough to draw at frame rate.
pub const MACHINE_CHORD: f64 = 0.3;

/// What a chuck solid is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChuckPart {
    /// The body.
    Body,
    /// A jaw.
    Jaw,
    /// A jaw screw or other small part.
    Other,
}

/// Machine-part `z` of the VEVOR chuck file's `z = 0` (its body's back): the jaw tops are at
/// file `z = 83.3` (Open CASCADE, `chuck125_vevor_occt.json`) and stand on the machine's
/// jaw face `z = 0`.
pub const VEVOR_JAW_TOP_Z: f64 = 83.3;

/// The VEVOR 125 mm chuck from its STEP text, in the machine frame, with each jaw moved
/// radially so that its innermost face touches `grip_radius` (the bar).
///
/// # Errors
///
/// When the file cannot be read or holds no body and three jaws.
pub fn vevor_chuck(step: &str, grip_radius: f64) -> Result<Vec<(ChuckPart, TriMesh)>, String> {
    let model = intuicam_io::read_step(
        step,
        &StepOptions {
            chord: MACHINE_CHORD,
        },
    )
    .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let to_machine = DMat4::from_translation(DVec3::new(0.0, 0.0, -VEVOR_JAW_TOP_Z));
    // the body is the largest solid; jaws are the three of the next size, each off the axis
    let mut bodies: Vec<TriMesh> = model.bodies.iter().map(|b| b.mesh.clone()).collect();
    bodies.sort_by(|a, b| b.volume().abs().total_cmp(&a.volume().abs()));
    if bodies.len() < 4 {
        return Err(format!(
            "{} solids in the chuck file, expected a body and 3 jaws",
            bodies.len()
        ));
    }
    for (i, mut m) in bodies.into_iter().enumerate() {
        m.transform(&to_machine);
        let kind = match i {
            0 => ChuckPart::Body,
            1..=3 => ChuckPart::Jaw,
            _ => ChuckPart::Other,
        };
        if kind == ChuckPart::Jaw {
            let c = m.positions.iter().fold(DVec3::ZERO, |a, p| a + *p)
                / m.positions.len().max(1) as f64;
            let dir = DVec3::new(c.x, c.y, 0.0).normalize_or_zero();
            let inner = m
                .positions
                .iter()
                .map(|p| p.dot(dir))
                .fold(f64::INFINITY, f64::min);
            m.transform(&DMat4::from_translation(dir * (grip_radius - inner)));
        }
        out.push((kind, m));
    }
    Ok(out)
}

/// The ModuLathe v2 from exact B-rep, in the machine frame at the assembly's model pose.
pub struct BrepMachine {
    /// Each instance: its label, kinematic group and mesh at the model pose.
    pub parts: Vec<(String, Group, TriMesh)>,
    /// The chuck, in the machine frame (turns with the spindle).
    pub chuck: Vec<(ChuckPart, TriMesh)>,
    /// The slides' pose the parts stand at.
    pub model_pose: intuicam_tooling::assembly::MachinePose,
}

/// The instances the playback draws itself or leaves out: the assembly's own chuck
/// envelopes (the VEVOR chuck stands in for them) and the upstream tools in the toolpost
/// (the program's tools are drawn instead).
fn left_out(label: &str) -> bool {
    label.starts_with("chuck_")
        || label.starts_with("ToolParting")
        || label.starts_with("TurningTool")
}

/// Reads the ModuLathe v2 and its chuck from a checkout of `linuxcnc-lathe-sim` at `sim`
/// (`machines.json` → `machines.modulathe-v2.step`), the parts in parallel, with the
/// jaws gripping `grip_radius`.
///
/// # Errors
///
/// When the checkout has no STEP models or one cannot be read.
pub fn load_modulathe(sim: &std::path::Path, grip_radius: f64) -> Result<BrepMachine, String> {
    use intuicam_io::machine_model::full;
    let index: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(sim.join("machines.json"))
            .map_err(|e| format!("{}: {e}", sim.join("machines.json").display()))?,
    )
    .map_err(|e| e.to_string())?;
    let step = &index["machines"]["modulathe-v2"]["step"];
    let path = |k: &str| {
        step[k]
            .as_str()
            .map(|p| sim.join(p))
            .ok_or_else(|| format!("machines.json has no modulathe-v2 step.{k}"))
    };
    let (manifest_path, parts_dir, chuck_path) =
        (path("manifest")?, path("parts")?, path("chuck")?);
    let manifest = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let stems = full::part_stems(&manifest).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let read = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(stem) = stems.get(i) else { break };
                let file = parts_dir.join(format!("{stem}.step"));
                let r = std::fs::read_to_string(&file)
                    .map_err(|e| format!("{}: {e}", file.display()))
                    .and_then(|t| full::read_part_text(stem, &t).map_err(|e| e.to_string()))
                    .map(|b| (stem.clone(), b));
                read.lock().expect("read lock").push(r);
            });
        }
    });
    let breps = read
        .into_inner()
        .expect("read lock")
        .into_iter()
        .collect::<Result<std::collections::HashMap<_, _>, _>>()?;
    let assembly =
        full::full_assembly_from(&manifest, breps, grip_radius).map_err(|e| e.to_string())?;
    let parts = assembly
        .meshes(MACHINE_CHORD)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|(label, _, _)| !left_out(label))
        .collect();
    let chuck_text = std::fs::read_to_string(&chuck_path)
        .map_err(|e| format!("{}: {e}", chuck_path.display()))?;
    Ok(BrepMachine {
        parts,
        chuck: vevor_chuck(&chuck_text, grip_radius)?,
        model_pose: assembly.model_pose,
    })
}

/// The real machine as read in the background.
pub enum RealMachine {
    /// The ModuLathe v2 from exact B-rep.
    Brep(BrepMachine),
    /// A machine exported from its own CAD, with the jaws on the bar: the Intui lathe.
    Exported(ExportedMachine),
}

/// Reads the machine `id` from a checkout of `linuxcnc-lathe-sim` at `sim`, with the jaws
/// gripping `grip_radius`.
///
/// # Errors
///
/// When the checkout does not have the machine or a file cannot be read.
pub fn load(sim: &std::path::Path, id: &str, grip_radius: f64) -> Result<RealMachine, String> {
    if id == "modulathe-v2" {
        return load_modulathe(sim, grip_radius).map(RealMachine::Brep);
    }
    let mut m = ExportedMachine::from_sim(sim, id)?
        .ok_or_else(|| format!("{} has no meshes of {id}", sim.display()))?;
    m.grip(grip_radius);
    Ok(RealMachine::Exported(m))
}

#[cfg(test)]
mod tests {
    use intuicam_io::tool_model::{tool_solids, tool_step};

    /// Reference: the plan's insert outline is built from the insert's ISO 1832 code and the
    /// holder's ISO 5608 style; the SolidCraft model writes the same standards into its
    /// insert (`assets/tools/solidcraft/README.md`). So the model of every tool the sample
    /// plans use, stood on the machine, covers the plan's insert outline at the cutting
    /// corner to 0.05 mm, and the plan's holder envelope to 1 mm.
    #[test]
    fn every_tool_model_stands_on_its_insert_outline() {
        let mut checked = 0;
        for (name, mesh) in [
            ("collar_shaft", intuicam_cam::samples::collar_shaft_mesh()),
            (
                "threaded_sleeve",
                intuicam_cam::samples::threaded_sleeve_mesh(),
            ),
        ] {
            let mut job = intuicam_project::Job::new(intuicam_project::Settings::default());
            job.set_part(name, mesh);
            let plan = job.plan().expect("plan").clone();
            for op in &plan.operations {
                let Some(step) = tool_step(&op.tool_id) else {
                    continue;
                };
                let s = tool_solids(step, &op.outline, &op.holder).expect("tool model");
                eprintln!(
                    "{name} {}: insert fit {:.4} mm, plan holder out by {:.3} mm",
                    op.tool_id, s.fit_mm, s.holder_mm
                );
                assert!(s.holder_mm < 1.0, "{name} {}: {}", op.tool_id, s.holder_mm);
                assert!(
                    s.fit_mm < 0.05,
                    "{name} {}: the model's insert is {:.3} mm off the outline",
                    op.tool_id,
                    s.fit_mm
                );
                assert!(s.holder.volume().abs() > 1000.0, "{}", op.tool_id);
                checked += 1;
            }
        }
        assert!(checked >= 4, "{checked} tools checked");
    }
}

#[cfg(test)]
mod sim_tests {
    use super::*;

    /// Reference: Open CASCADE's bounding boxes of the assembly instances
    /// (`tests/reference/machines/modulathe_v2/full_assembly_occt.json`, copied into the
    /// sim repo as its STEP manifest) and of the VEVOR chuck's solids
    /// (`chuck125_vevor_occt.json`: body Ø125 × 57.3). Needs a `linuxcnc-lathe-sim`
    /// checkout with its STEP models (`LINUXCNC_LATHE_SIM_DIR`) and a release build;
    /// skipped otherwise.
    #[test]
    fn modulathe_reads_from_the_sim_checkout() {
        let Some(sim) = std::env::var_os("LINUXCNC_LATHE_SIM_DIR").map(std::path::PathBuf::from)
        else {
            eprintln!("LINUXCNC_LATHE_SIM_DIR not set: skipped");
            return;
        };
        if cfg!(debug_assertions) {
            // the B-rep kernel is built unoptimised in the dev profile (Cargo.toml): minutes
            eprintln!("debug build: run with --release");
            return;
        }
        if !sim.join("models/step").exists() {
            eprintln!("{}: no STEP models: skipped", sim.display());
            return;
        }
        let t = std::time::Instant::now();
        let m = load_modulathe(&sim, 15.0).expect("ModuLathe from STEP");
        let tris: usize = m.parts.iter().map(|p| p.2.triangles.len()).sum();
        eprintln!(
            "{} parts, {tris} triangles in {:?}",
            m.parts.len(),
            t.elapsed()
        );
        // every upstream instance but the two tools; the chuck replaces the envelopes
        assert_eq!(m.parts.len(), 107 - 2);
        let body = &m.chuck.iter().find(|c| c.0 == ChuckPart::Body).unwrap().1;
        let b = body.bounds();
        let (lo, hi) = (b.min, b.max);
        assert!((hi.x - lo.x - 125.0).abs() < 0.5, "{lo:?} {hi:?}");
        assert!(
            (lo.z + VEVOR_JAW_TOP_Z).abs() < 0.01 && (hi.z - (57.3 - VEVOR_JAW_TOP_Z)).abs() < 0.01
        );
        let jaws: Vec<_> = m.chuck.iter().filter(|c| c.0 == ChuckPart::Jaw).collect();
        assert_eq!(jaws.len(), 3);
        for (_, j) in jaws {
            // the jaw's gripping face is flat: its nearest approach to the axis, along
            // the jaw's own radial direction
            let c = j.positions.iter().fold(DVec3::ZERO, |a, p| a + *p) / j.positions.len() as f64;
            let dir = DVec3::new(c.x, c.y, 0.0).normalize();
            let inner = j
                .positions
                .iter()
                .map(|p| p.dot(dir))
                .fold(f64::INFINITY, f64::min);
            assert!((inner - 15.0).abs() < 1e-6, "jaw grips at r {inner}");
        }
    }
}
