//! The real geometry of the machine in the 3D playback, read from exact B-rep (STEP) and
//! tessellated here: the ModuLathe v2 assembly from a checkout of `linuxcnc-lathe-sim`
//! (`machines.json` → `step`), with IntuiCAM's own 125 mm chuck
//! ([`modulathe_chuck_shown`]). The tools come from
//! [`intuicam_io::tool_model`].
//!
//! Frames: the machine-part frame of ISO 841 / DIN 66217 (`+Z` towards the tailstock, `+X`
//! towards the cross slide, `−Y` up, `z = 0` on the jaw face), as
//! `intuicam_io::machine_model::full` has it.
//!
//! Desktop only: the web build has no checkout to read. It draws the clearance envelopes
//! and the tools, which its kernel worker makes ([`crate::kernel`]).

use std::sync::Arc;

use intuicam_geom::{DMat4, SurfaceMesh};
use intuicam_io::machine_model::exported::ExportedMachine;
use intuicam_io::machine_model::full::Group;
use intuicam_io::machine_model::modulathe_chuck_shown;
use intuicam_io::step::{surface_of, Brep};

/// Chord the machine's surfaces are first drawn to, mm. The view asks for finer ones by itself
/// where a part is seen large ([`PartMesh::refined_by`](crate::view3d::PartMesh)).
pub const MACHINE_CHORD: f64 = 0.1;

/// One solid of a machine and where it stands, in the machine frame at the model pose.
#[derive(Clone)]
pub struct Solid {
    brep: Arc<Vec<Brep>>,
    at: DMat4,
}

impl Solid {
    /// What a view shows of it, at most `chord` mm off the exact surfaces.
    ///
    /// # Errors
    ///
    /// When the kernel cannot make a surface drawable.
    pub fn surface(&self, chord: f64) -> Result<SurfaceMesh, String> {
        Ok(surface_of(&self.brep, chord)?.moved(&self.at))
    }
}

/// The ModuLathe v2 from exact B-rep, in the machine frame at the assembly's model pose.
pub struct BrepMachine {
    /// Each instance, the chuck (`chuck_`) included: its label, kinematic group and solid.
    pub parts: Vec<(String, Group, Solid)>,
    /// The slides' pose the parts stand at.
    pub model_pose: intuicam_tooling::assembly::MachinePose,
}

/// Reads the ModuLathe v2 from a checkout of `linuxcnc-lathe-sim` at `sim`, the parts in
/// parallel, with the jaws of its chuck gripping `grip_radius`.
///
/// # Errors
///
/// When the checkout has no STEP models or one cannot be read.
pub fn load_modulathe(sim: &std::path::Path, grip_radius: f64) -> Result<BrepMachine, String> {
    use intuicam_io::machine_model::full;
    let mut assembly = full::from_sim(sim, grip_radius)?;
    for (name, brep) in modulathe_chuck_shown(grip_radius).map_err(|e| e.to_string())? {
        if let Some(part) = assembly.parts.iter_mut().find(|p| p.0 == name) {
            part.1 = brep;
        }
    }
    let shapes: Vec<_> = assembly
        .parts
        .iter()
        .map(|(_, b)| Arc::new(vec![b.clone()]))
        .collect();
    let parts = assembly
        .instances
        .iter()
        .enumerate()
        // the program's tools are drawn instead of the upstream ones in the toolpost
        .filter(|(_, inst)| !full::is_a_tool(&inst.label))
        .map(|(i, inst)| {
            let solid = Solid {
                brep: shapes[inst.part].clone(),
                at: DMat4::from_cols_array_2d(&assembly.matrix(i)),
            };
            (inst.label.clone(), inst.group, solid)
        })
        .collect();
    Ok(BrepMachine {
        parts,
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
        .ok_or_else(|| format!("{} has no model of {id}", sim.display()))?;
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
    use intuicam_geom::DVec3;

    /// Reference: Open CASCADE's bounding boxes of the assembly instances
    /// (`tests/reference/machines/modulathe_v2/full_assembly_occt.json`, copied into the
    /// sim repo as its STEP manifest), and for the chuck Hare & Forbes C202: body Ø125, with
    /// 57.3 mm depth and the jaws 26.0 mm proud (measured, `chuck125_vevor_occt.json`). Needs a `linuxcnc-lathe-sim`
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
        let tris: usize = m
            .parts
            .iter()
            .map(|p| {
                p.2.surface(MACHINE_CHORD)
                    .expect("drawable")
                    .triangles
                    .len()
            })
            .sum();
        eprintln!(
            "{} parts, {tris} triangles in {:?}",
            m.parts.len(),
            t.elapsed()
        );
        // every upstream instance but the two tools, and the chuck with its three jaws
        assert_eq!(m.parts.len(), 107 - 2 + 4);
        let shown = |s: &Solid| s.surface(MACHINE_CHORD).expect("drawable").tri_mesh();
        let chuck = |label: &str| {
            let part = m.parts.iter().find(|p| p.0 == label).expect(label);
            assert_eq!(part.1, Group::Spindle);
            shown(&part.2)
        };
        let b = chuck("chuck_body").bounds();
        let (lo, hi) = (b.min, b.max);
        assert!((hi.x - lo.x - 125.0).abs() < 0.5, "{lo:?} {hi:?}");
        assert!((lo.z + 83.3).abs() < 0.01 && (hi.z + 26.0).abs() < 0.01);
        for j in ["chuck_jaw_1", "chuck_jaw_2", "chuck_jaw_3"] {
            let j = chuck(j);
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
