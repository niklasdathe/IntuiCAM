//! The real geometry of the machine in the 3D playback, read from exact B-rep (STEP) and
//! tessellated here: the ModuLathe v2 assembly and the owner's VEVOR 125 mm chuck from a
//! checkout of `linuxcnc-lathe-sim` (`machines.json` → `step`), and the Paulimot tools from
//! their SolidCraft models (`assets/tools/solidcraft/step/`, made by SolidCraft's CLI from
//! the caliper measurements).
//!
//! Frames: the machine-part frame of ISO 841 / DIN 66217 (`+Z` towards the tailstock, `+X`
//! towards the cross slide, `−Y` up, `z = 0` on the jaw face), as
//! `intuicam_io::machine_model::full` has it.
//!
//! The web build has no checkout to read: it draws the clearance envelopes and the tools.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};
use intuicam_io::machine_model::full::Group;
use intuicam_io::StepOptions;

/// Chord of the machine and chuck tessellation, mm: fine enough that a Ø125 chuck shows
/// round, coarse enough to draw at frame rate.
pub const MACHINE_CHORD: f64 = 0.3;

/// Chord of the tool tessellation, mm (a 0.4 mm nose radius stays round).
pub const TOOL_CHORD: f64 = 0.02;

/// The SolidCraft model of a library tool, as SolidCraft's CLI writes it.
#[must_use]
pub fn tool_step(id: &str) -> Option<&'static str> {
    Some(match id {
        "ln-12" => include_str!("../../../assets/tools/solidcraft/step/ln-12.step"),
        "lw-1212" => include_str!("../../../assets/tools/solidcraft/step/lw-1212.step"),
        "qa-1212" => include_str!("../../../assets/tools/solidcraft/step/qa-1212.step"),
        "sclcl-1212" => include_str!("../../../assets/tools/solidcraft/step/sclcl-1212.step"),
        "sclcr-1212" => include_str!("../../../assets/tools/solidcraft/step/sclcr-1212.step"),
        "sdjcr-1212" => include_str!("../../../assets/tools/solidcraft/step/sdjcr-1212.step"),
        "sdncn-1212" => include_str!("../../../assets/tools/solidcraft/step/sdncn-1212.step"),
        "ssscr-1215" => include_str!("../../../assets/tools/solidcraft/step/ssscr-1215.step"),
        "swucr-1012" => include_str!("../../../assets/tools/solidcraft/step/swucr-1012.step"),
        _ => return None,
    })
}

/// A tool's solids in the machine frame about its reference point (the origin), as it
/// stands on the machine.
pub struct ToolSolids {
    /// The holder (shank and head).
    pub holder: TriMesh,
    /// The insert.
    pub insert: TriMesh,
    /// How far the plan's insert outline reaches out of the placed insert's plan near
    /// the cutting corner (within 3 mm), mm.
    pub fit_mm: f64,
    /// How far the plan's holder (a clearance envelope) reaches out of the placed
    /// holder's plan, mm.
    pub holder_mm: f64,
}

/// The four ways a SolidCraft model (`x` across the shank, `y` along it with the tip at
/// `y = 0`, `z` up with the cutting edge plane at `z = 0`) can stand in the machine with
/// its top up: proper rotations with `Y = −z` (`−Y` is up), as rows (machine axis in
/// model coordinates).
const STANDS: [[[f64; 3]; 3]; 4] = [
    // external tool, shank along +X
    [[0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]],
    // shank along −X
    [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]],
    // shank along −Z
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    // shank along +Z (boring bar into the bore)
    [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]],
];

fn stand(m: &[[f64; 3]; 3]) -> DMat4 {
    // rows are the machine axes: the matrix maps model to machine coordinates
    DMat4::from_cols_array_2d(&[
        [m[0][0], m[1][0], m[2][0], 0.0],
        [m[0][1], m[1][1], m[2][1], 0.0],
        [m[0][2], m[1][2], m[2][2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// The cutting corner of an insert's plan: its least `r`, its `z` bounds, and on which of
/// them the corner lies.
struct Corner {
    r: f64,
    z_lo: f64,
    z_hi: f64,
    low_z: bool,
}

impl Corner {
    fn of(pts: impl Iterator<Item = (f64, f64)>) -> Corner {
        let pts: Vec<(f64, f64)> = pts.collect();
        let (mut r, mut zr) = (f64::INFINITY, 0.0);
        let (mut z_lo, mut z_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(z, rr) in &pts {
            if rr < r {
                (r, zr) = (rr, z);
            }
            z_lo = z_lo.min(z);
            z_hi = z_hi.max(z);
        }
        Corner {
            r,
            z_lo,
            z_hi,
            low_z: zr - z_lo < z_hi - zr,
        }
    }
}

/// Convex hull (Andrew's monotone chain), counter-clockwise.
fn convex_hull(mut p: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut h: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 {
            Box::new(p.iter())
        } else {
            Box::new(p.iter().rev())
        };
        for &q in it {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}

/// How far `q` lies outside the convex polygon `hull` (0 inside).
fn outside(hull: &[(f64, f64)], q: (f64, f64)) -> f64 {
    let n = hull.len();
    if n < 3 {
        return f64::INFINITY;
    }
    let mut inside = true;
    let mut d = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (hull[i], hull[(i + 1) % n]);
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        if ex * (q.1 - a.1) - ey * (q.0 - a.0) < 0.0 {
            inside = false;
        }
        let len2 = ex * ex + ey * ey;
        let t = if len2 > 0.0 {
            (((q.0 - a.0) * ex + (q.1 - a.1) * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        d = d.min(((a.0 + t * ex - q.0).powi(2) + (a.1 + t * ey - q.1).powi(2)).sqrt());
    }
    if inside {
        0.0
    } else {
        d
    }
}

/// Reads the SolidCraft model `step` and stands it on the machine so that its insert,
/// seen along `Y`, covers the plan's insert `outline` (about the tool's reference point):
/// of the four upright stands, with the noses (foremost points) on each other, the one
/// whose insert plan holds the outline best.
///
/// # Errors
///
/// When the file cannot be read or holds no holder and insert.
pub fn tool_solids(
    step: &str,
    outline: &[Zr],
    holder_plan: &[Vec<Zr>],
) -> Result<ToolSolids, String> {
    let model = intuicam_io::read_step(step, &StepOptions { chord: TOOL_CHORD })
        .map_err(|e| e.to_string())?;
    let find = |name: &str| {
        model
            .bodies
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(name))
            .map(|b| b.mesh.clone())
            .ok_or_else(|| format!("no {name} in the tool model"))
    };
    let (holder_mesh, insert) = (find("Holder")?, find("Insert")?);
    let holder = holder_plan;
    let want = Corner::of(outline.iter().map(|p| (p.z, p.r)));
    let mut best: Option<(f64, DMat4)> = None;
    let mut fit = (f64::INFINITY, f64::INFINITY);
    for (i, s) in STANDS.iter().enumerate() {
        let rot = stand(s);
        let plan = |m: &TriMesh| -> Vec<(f64, f64)> {
            m.positions
                .iter()
                .map(|p| {
                    let q = rot.transform_point3(*p);
                    (q.z, q.x)
                })
                .collect()
        };
        let pts = plan(&insert);
        let got = Corner::of(pts.iter().copied());
        // the cutting corners on each other: the least r, and the z bound on the
        // nose's side (the plan's outline may stop short of the insert's far end)
        let dr = want.r - got.r;
        let dz = if want.low_z {
            want.z_lo - got.z_lo
        } else {
            want.z_hi - got.z_hi
        };
        let moved = |v: Vec<(f64, f64)>| v.into_iter().map(|(z, r)| (z + dz, r + dr)).collect();
        let hull = convex_hull(moved(pts));
        // the plan's insert outline must lie in the insert's plan at the cutting corner
        // (within 3 mm of it; further out the plan draws the insert's other corners
        // sharp, the model rounds them) ...
        let corner = (if want.low_z { want.z_lo } else { want.z_hi }, want.r);
        let mut err = outline
            .iter()
            .filter(|p| (p.z - corner.0).hypot(p.r - corner.1) <= 3.0)
            .map(|p| outside(&hull, (p.z, p.r)))
            .fold(0.0_f64, f64::max);
        if want.low_z != got.low_z {
            err = err.max(1.0);
        }
        // ... and its holder in the holder's (which tells the shank's direction)
        let holder_hull = convex_hull(moved(plan(&holder_mesh)));
        let held = holder
            .iter()
            .flatten()
            .map(|p| outside(&holder_hull, (p.z, p.r)))
            .fold(0.0_f64, f64::max);
        // the plan's holder is a clearance envelope (its head front runs flush with the
        // tip): it may stand out of the real holder by a fraction of a millimetre, but a
        // wrong stand puts it tens of millimetres out
        // (a tool without a holder plan, a blade, stands as an external tool unless its
        // insert says otherwise)
        let score = err + held + 1e-6 * i as f64;
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((
                score,
                DMat4::from_translation(DVec3::new(dr, 0.0, dz)) * rot,
            ));
            fit = (err, held);
        }
    }
    let (_, place) = best.ok_or("no stand")?;
    let mut holder = holder_mesh;
    let mut insert = insert;
    holder.transform(&place);
    insert.transform(&place);
    Ok(ToolSolids {
        holder,
        insert,
        fit_mm: fit.0,
        holder_mm: fit.1,
    })
}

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
#[cfg(not(target_arch = "wasm32"))]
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

#[cfg(test)]
mod tests {
    use super::*;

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

#[cfg(all(test, not(target_arch = "wasm32")))]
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
