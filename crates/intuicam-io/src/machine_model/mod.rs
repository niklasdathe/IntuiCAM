//! Machine models as native B-rep solids (solidcore, pure Rust): the default lathe,
//! ModuLathe v2, with its Ø125 three-jaw chuck, built as named solids in the ISO 841 /
//! DIN 66217 machine-part frame, written as a STEP assembly (ISO 10303-21, AP242) and as
//! one STL per component, and tessellated into the [`MachineAssembly`] that the pose and
//! turret-swing clearance checks use.
//!
//! Frame (ISO 841:2001 §5, DIN 66217; the conventions of [`MachineAssembly`]): `Z` along
//! the spindle axis, positive towards the tailstock, `z = 0` on the front face of the chuck
//! jaws; `X` radial, positive towards the cross slide and tool; `Y = Z × X` completes the
//! right-handed system. The spindle axis is the line `x = y = 0`. Millimetres.
//!
//! The solids are clearance envelopes, not detailed models: boxes and revolves that
//! contain the real part (volume at or above Open CASCADE's), with the measured
//! dimensions of the upstream ModuLathe v2 FreeCAD assembly (MIT,
//! `github.com/kachurovskiy/modulathe`, `v2/`) and of the owner's VEVOR 125 mm chuck.
//! Values and sources are in `tests/reference/SOURCE.md`; what is not measured is marked
//! **unverified** below.
//!
//! The upstream assembly's frame is turned into this one by the proper rotation
//! `(x, y, z) ↦ (x, 15 − y, −115.5 − z)` (180° about `X`, then a shift): the assembly has
//! the spindle axis along its `z` through `(x, y) = (0, 15)`, the tailstock towards its
//! `−z` and its bed below (`−y`), so its `y` is this frame's `−Y`; `−115.5` puts the jaw
//! front face (spindle flange front at assembly `z = −32.2`, chuck body 57.3 mm deep, jaws
//! 26.0 mm proud) on `z = 0`.

use std::f64::consts::TAU;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};
use intuicam_tooling::assembly::{AssemblyComponentKind, MachineAssembly, MachinePose};
use intuicam_tooling::{IndexAxis, MachineProfile};
use solidcore_ops::affine;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, make_cylinder, Body, BooleanOp};
use solidcore_step::write::product::{products, ExportBody, ExportProduct, Header};

pub mod exported;
pub mod full;
pub mod paulimot;

use crate::step::{mesh_brep, Brep};
use crate::write::revolve_section;

/// `make` of every item, in their order, on all processors (one after the other in a browser).
fn in_parallel<T: Sync, R: Send>(items: &[T], make: impl Fn(&T) -> R + Sync) -> Vec<R> {
    #[cfg(target_arch = "wasm32")]
    return items.iter().map(make).collect();
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else {
                    return done;
                };
                done.push((i, make(item)));
            }
        };
        let mut all: Vec<(usize, R)> = std::thread::scope(|s| {
            let hands: Vec<_> = (0..threads.min(items.len()))
                .map(|_| s.spawn(work))
                .collect();
            hands
                .into_iter()
                .flat_map(|h| match h.join() {
                    Ok(done) => done,
                    Err(panic) => std::panic::resume_unwind(panic),
                })
                .collect()
        });
        all.sort_unstable_by_key(|r| r.0);
        all.into_iter().map(|r| r.1).collect()
    }
}

/// Why a machine model could not be built, written or meshed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    /// The kernel refused a solid or an operation on it.
    #[error("cannot build '{name}': {reason}")]
    Kernel {
        /// The component.
        name: String,
        /// The kernel's reason.
        reason: String,
    },
    /// The STEP text could not be written.
    #[error("cannot write STEP: {0}")]
    Step(String),
    /// A component could not be meshed.
    #[error("cannot mesh '{name}': {reason}")]
    Mesh {
        /// The component.
        name: String,
        /// The mesher's reason.
        reason: String,
    },
}

pub(crate) fn kernel<T, E: std::fmt::Debug>(name: &str, r: Result<T, E>) -> Result<T, ModelError> {
    r.map_err(|e| ModelError::Kernel {
        name: name.into(),
        reason: format!("{e:?}"),
    })
}

/// One named solid of a machine model, in the machine-part frame.
pub struct Component {
    /// Unique name, also the STEP product name and the STL file stem.
    pub name: String,
    /// The role in the [`MachineAssembly`].
    pub kind: AssemblyComponentKind,
    /// The B-rep.
    pub body: Body,
}

/// A machine as native B-rep components.
pub struct MachineModel {
    /// The [`MachineProfile::id`] it belongs to.
    pub profile_id: String,
    /// The solids.
    pub components: Vec<Component>,
    /// Pivot of the tool block relative to `(pose.x, 0, pose.z)`, as
    /// [`MachineAssembly::turret_pivot_local`].
    pub pivot_local: DVec3,
    /// The slide pose at which the moving components stand where the model has them.
    pub model_pose: MachinePose,
}

// ---- ModuLathe v2 -------------------------------------------------------------------

/// Assembly `z` of the jaw front face (m = −32.2 − 57.3 − 26.0): see the module comment.
const JAW_FACE_Z_ASM: f64 = -115.5;
/// Assembly `y` of the spindle axis (`Spindle125_50_45` placement, OCCT box centre).
const AXIS_Y_ASM: f64 = 15.0;
/// Spindle front (pilot tip) in the spindle's own file `x = 0` is assembly `z = -35.2`.
const SPINDLE_FRONT_Z_ASM: f64 = -35.2;
/// Depth of the Ø95 pilot (mm) the chuck's recess takes (spindle file, OCCT section).
const SPINDLE_PILOT: f64 = 3.0;

/// A point of the upstream assembly in the machine-part frame.
#[must_use]
pub fn from_assembly(p: [f64; 3]) -> [f64; 3] {
    [p[0], AXIS_Y_ASM - p[1], JAW_FACE_Z_ASM - p[2]]
}

/// The axis-aligned box with corners `lo`, `hi` of the upstream assembly, as a solid in
/// the machine-part frame.
fn assembly_box(name: &str, lo: [f64; 3], hi: [f64; 3]) -> Result<Body, ModelError> {
    let (a, b) = (from_assembly(lo), from_assembly(hi));
    let min = [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])];
    let max = [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])];
    kernel(
        name,
        make_box(min, [max[0] - min[0], max[1] - min[1], max[2] - min[2]]),
    )
}

/// The ModuLathe v2 spindle's section (z, r) in the machine-part frame, closed: from the
/// Open CASCADE section of `Spindle125-50-45` (`tests/reference/machines/modulathe_v2/
/// assembly_occt.json`, file `x` along the axis, front at 0): flange Ø125 × 12.2 with
/// 0.5 chamfers, bodies r 30, 25, 23, 22.5 and 21.5 (0.5 chamfers on the r 30 / 25 / 23
/// shoulders), bore Ø44.4 (MT5 large end, DIN 228-1: 44.399) at the front narrowing
/// linearly to Ø38.5 at `x = -130`, then straight to the rear face at `x = -224.2`.
///
/// The Ø95 × 3 pilot at the front is left out: it sits in the chuck's own recess (Hare &
/// Forbes C202: spigot D1 95, h 4), which the VEVOR model, whose back face is flat, does
/// not have; the solid starts at the flange front face (`x = -3`), where the chuck body's
/// back face rests. The flange's bolt slots (r 49.9 to 58.1) are left filled.
#[must_use]
pub fn modulathe_spindle_section() -> Vec<Zr> {
    // z of a point at file x: front (x = 0) is at -115.5 + 35.2 = -80.3
    let z = |x: f64| JAW_FACE_Z_ASM - SPINDLE_FRONT_Z_ASM + x;
    let bore = |x: f64| 22.2 + (19.25 - 22.2) * (-x / 130.0);
    let p = |x: f64, r: f64| Zr::new(z(x), r);
    vec![
        p(-SPINDLE_PILOT, bore(-SPINDLE_PILOT)),
        p(-SPINDLE_PILOT, 62.0),
        p(-3.5, 62.5),
        p(-14.7, 62.5),
        p(-15.2, 62.0),
        p(-15.2, 30.0),
        p(-34.7, 30.0),
        p(-35.2, 29.5),
        p(-35.2, 25.0),
        p(-69.7, 25.0),
        p(-70.2, 24.5),
        p(-70.2, 23.0),
        p(-114.8, 23.0),
        p(-115.2, 22.6),
        p(-115.2, 22.5),
        p(-209.2, 22.5),
        p(-209.2, 21.5),
        p(-224.2, 21.5),
        p(-224.2, 19.25),
        p(-130.0, 19.25),
    ]
}

/// The chuck body's section (z, r): [`MachineProfile::modulathe_chuck_body`] with its
/// inner edge on the Ø30 bore instead of the axis.
#[must_use]
pub fn modulathe_chuck_body_section() -> Vec<Zr> {
    MachineProfile::modulathe_chuck_body()
        .into_iter()
        .map(|p| {
            if p.r == 0.0 {
                Zr::new(p.z, MachineProfile::MODULATHE_CHUCK_BORE_RADIUS)
            } else {
                p
            }
        })
        .collect()
}

fn rotated_about_z(name: &str, body: &Body, angle: f64) -> Result<(), ModelError> {
    let m = kernel(name, affine::rotation([0.0; 3], [0.0, 0.0, 1.0], angle))?;
    kernel(name, body.transform(&m))
}

/// The chuck body: the Ø125 revolve of [`modulathe_chuck_body_section`] with its three
/// jaw slots (width [`MachineProfile::MODULATHE_CHUCK_JAW_WIDTH`], from the bore out,
/// floor at the jaws' back face, open to the front), jaw 1 on `+X`.
///
/// # Errors
///
/// [`ModelError::Kernel`] when the kernel refuses a step.
pub fn modulathe_chuck_body() -> Result<Body, ModelError> {
    chuck_body_of(&modulathe_chuck_body_section())
}

/// `body` without `tool`.
fn cut(name: &str, body: Body, tool: Body) -> Result<Body, ModelError> {
    kernel(
        name,
        solidcore_ops::boolean::boolean(body, tool, BooleanOp::Subtract),
    )?
    .ok_or_else(|| ModelError::Kernel {
        name: name.into(),
        reason: "nothing is left of it".into(),
    })
}

/// The chuck for a picture, its body and three jaws (`chuck_body`, `chuck_jaw_1` to `_3`)
/// gripping at `grip_radius`: the solids of [`modulathe_v2`] with a few details more.
///
/// # Errors
///
/// [`ModelError::Kernel`] when the kernel refuses a step.
pub fn modulathe_chuck_shown(grip_radius: f64) -> Result<Vec<(String, Brep)>, ModelError> {
    let mut parts = vec![("chuck_body".to_string(), chuck_body_shown()?)];
    for k in 0..3 {
        let name = format!("chuck_jaw_{}", k + 1);
        let jaw = chuck_jaw_shown(&name, grip_radius, TAU * f64::from(k) / 3.0)?;
        parts.push((name, jaw));
    }
    parts
        .into_iter()
        .map(|(name, body)| {
            let (record, _) = kernel(&name, body.to_record())?;
            Ok((name, record))
        })
        .collect()
}

/// The chuck body for a picture: [`modulathe_chuck_body`] with 1 mm broken edges and a key
/// socket (8 mm square in a flat Ø18 recess) between every two jaws. These details are
/// **assumed**, they are in no sheet we have; checks use the plain body, which holds them.
fn chuck_body_shown() -> Result<Body, ModelError> {
    const NAME: &str = "chuck_body";
    let section = modulathe_chuck_body_section();
    let far = |of: fn(&Zr) -> f64| section.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
    let (r, front) = (far(|p| p.r), far(|p| p.z));
    let back = -far(|p| -p.z);
    let mut broken = Vec::new();
    for p in &section {
        if p.r < r {
            broken.push(*p);
        } else if p.z == front {
            broken.extend([Zr::new(front, r - 1.0), Zr::new(front - 1.0, r)]);
        } else {
            broken.extend([Zr::new(back + 1.0, r), Zr::new(back, r - 1.0)]);
        }
    }
    let mut body = chuck_body_of(&broken)?;
    // the pinions lie behind the jaws' slots
    let z = back + 22.0;
    for k in 0..3 {
        // made along Z, turned to stand along X
        let recess = kernel(NAME, make_cylinder([-z, 0.0, r - 1.5], 9.0, 10.0))?;
        let along_x = affine::rotation([0.0; 3], [0.0, 1.0, 0.0], TAU / 4.0);
        kernel(NAME, recess.transform(&kernel(NAME, along_x)?))?;
        let square = kernel(NAME, make_box([r - 13.0, -4.0, z - 4.0], [20.0, 8.0, 8.0]))?;
        for tool in [recess, square] {
            rotated_about_z(NAME, &tool, TAU * (f64::from(k) + 0.5) / 3.0)?;
            body = cut(NAME, body, tool)?;
        }
    }
    Ok(body)
}

/// A jaw for a picture: [`modulathe_chuck_jaw`] with the groove on each side that its guide
/// in the body runs in (4 mm wide, 3 mm deep, **assumed**).
fn chuck_jaw_shown(name: &str, grip_radius: f64, angle: f64) -> Result<Body, ModelError> {
    let mut jaw = modulathe_chuck_jaw(name, grip_radius, angle)?;
    let w = MachineProfile::MODULATHE_CHUCK_JAW_WIDTH;
    for y in [w / 2.0 - 3.0, -w / 2.0 - 5.0] {
        let groove = kernel(name, make_box([-10.0, y, -36.0], [200.0, 8.0, 4.0]))?;
        rotated_about_z(name, &groove, angle)?;
        jaw = cut(name, jaw, groove)?;
    }
    Ok(jaw)
}

fn chuck_body_of(section: &[Zr]) -> Result<Body, ModelError> {
    const NAME: &str = "chuck_body";
    let mut body = kernel(NAME, revolve_section(section))?;
    let jaw = MachineProfile::modulathe_chuck_jaw();
    let floor = jaw.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let front = section
        .iter()
        .map(|p| p.z)
        .fold(f64::NEG_INFINITY, f64::max);
    let w = MachineProfile::MODULATHE_CHUCK_JAW_WIDTH;
    let r_out = section.iter().map(|p| p.r).fold(0.0, f64::max);
    for k in 0..3 {
        // overshoots the front face by 1 mm and the outside by 7.5 mm: no coincident faces
        let slot = kernel(
            NAME,
            make_box(
                [0.0, -w / 2.0, floor],
                [r_out + 7.5, w, front - floor + 1.0],
            ),
        )?;
        rotated_about_z(NAME, &slot, TAU * f64::from(k) / 3.0)?;
        body = cut(NAME, body, slot)?;
    }
    Ok(body)
}

/// One jaw: [`MachineProfile::modulathe_chuck_jaw`] with its gripping face at radius
/// `grip_radius`, `MODULATHE_CHUCK_JAW_WIDTH` wide, on `+X`, turned by `angle` about `Z`.
///
/// # Errors
///
/// [`ModelError::Kernel`] when the kernel refuses a step.
pub fn modulathe_chuck_jaw(name: &str, grip_radius: f64, angle: f64) -> Result<Body, ModelError> {
    let w = MachineProfile::MODULATHE_CHUCK_JAW_WIDTH;
    let pts: Vec<[f64; 3]> = MachineProfile::modulathe_chuck_jaw()
        .iter()
        .map(|p| [p.r + grip_radius, -w / 2.0, p.z])
        .collect();
    let curves: Vec<Curve> = (0..pts.len())
        .map(|i| Curve::Line {
            start: pts[i],
            end: pts[(i + 1) % pts.len()],
        })
        .collect();
    let jaw = kernel(
        name,
        extrude(
            &curves,
            [0.0, 1.0, 0.0],
            w,
            0.0,
            DraftCorner::Curvature,
            true,
        ),
    )?;
    if angle != 0.0 {
        rotated_about_z(name, &jaw, angle)?;
    }
    Ok(jaw)
}

/// Half width (mm) of the Ø5-bearing head's bore envelope: the upstream head's smallest
/// cavity radius in the section through its axis (r = 26.0 over `z` 42.2 to 115.3 of the
/// assembly, 38 to 45 elsewhere), so the head solid, filled out to it, holds the real one's
/// material. Only the section `x = 0` was measured: **unverified** elsewhere.
const HEAD_BORE_RADIUS: f64 = 26.0;

/// How far the tool block (`Toolpost60`, with its blade) stands along `+X` from where the
/// upstream assembly leaves it (mm): bolted two holes further out on the TopPlate's M8 grid,
/// so that the tool reaches the chuck within the cross slide's stroke (issue #260; the
/// upstream pose leaves the tip at most 37 mm off the axis). The full assembly applies the
/// same shift (`full_assembly_occt.py`, `TOOLPOST_SHIFT_X`).
pub const MODULATHE_TOOLPOST_SHIFT_X: f64 = 40.0;

/// Builds ModuLathe v2: spindle, head, bed, the three-jaw Ø125 chuck with its jaws gripping
/// at `grip_radius` (mm, the radius of the bar or part; the jaws' gripping faces stand
/// there), the Z carriage (`MiddlePlate`), the cross slide (`TopPlate`), the tool block
/// (`Toolpost60`) and the tailstock (`TailstockPlate`, `Tailstock100`).
///
/// Dimensions are Open CASCADE boxes of the upstream parts placed by `Assembly.FCStd`
/// (`tests/reference/machines/modulathe_v2/assembly_occt.json`; the assembly's solver left
/// 1e-4 mm of noise, dropped here), the tool block moved by [`MODULATHE_TOOLPOST_SHIFT_X`].
/// The carriage, cross slide, tool block, head, bed and
/// tailstock are their bounding boxes (the real parts hold holes and pockets, so volumes
/// are 84 to 99 % of the box's). **Unverified:** the tool's overhang from the block (20 mm,
/// the convention of [`MachineAssembly`]); the tailstock's position (it slides) and quill
/// and live centre (not in the upstream parts); the linear guides (rails and blocks, 30 mm
/// between the bed's top and the carriage) which are left out.
///
/// # Errors
///
/// [`ModelError::Kernel`] when the kernel refuses a solid.
pub fn modulathe_v2(grip_radius: f64) -> Result<MachineModel, ModelError> {
    let mut components = Vec::new();
    let mut add = |name: &str, kind: AssemblyComponentKind, body: Body| {
        components.push(Component {
            name: name.into(),
            kind,
            body,
        });
    };

    // chuck: z = 0 at the jaws' front face
    add(
        "chuck_body",
        AssemblyComponentKind::ChuckBody,
        modulathe_chuck_body()?,
    );
    for k in 0..3 {
        let name = format!("chuck_jaw_{}", k + 1);
        let jaw = modulathe_chuck_jaw(&name, grip_radius, TAU * f64::from(k) / 3.0)?;
        add(&name, AssemblyComponentKind::ChuckJaw, jaw);
    }

    // spindle (headstock role: stationary frame, rotationally symmetric)
    add(
        "spindle",
        AssemblyComponentKind::Headstock,
        kernel("spindle", revolve_section(&modulathe_spindle_section()))?,
    );

    // head: box 160 x 235 x 155 less the bore
    let head_lo = [-80.0, -155.0, 0.0];
    let head_hi = [80.0, 80.0, 155.0];
    let head = assembly_box("head", head_lo, head_hi)?;
    let z_back = from_assembly(head_hi)[2];
    let hole = kernel(
        "head",
        make_cylinder(
            [0.0, 0.0, z_back - 1.0],
            HEAD_BORE_RADIUS,
            (from_assembly(head_lo)[2] - z_back) + 2.0,
        ),
    )?;
    let head = kernel(
        "head",
        solidcore_ops::boolean::boolean(head, hole, BooleanOp::Subtract),
    )?
    .ok_or_else(|| ModelError::Kernel {
        name: "head".into(),
        reason: "bore removed the whole head".into(),
    })?;
    add("head", AssemblyComponentKind::Headstock, head);

    add(
        "bed",
        AssemblyComponentKind::Headstock,
        assembly_box("bed", [-80.0, -235.0, -645.0], [80.0, -155.0, 155.0])?,
    );

    // slides: carriage (MiddlePlate 180 x 160 x 18), cross slide (TopPlate 300 x 160 x 20),
    // tool block (Toolpost60 60 mm cube)
    add(
        "carriage",
        AssemblyComponentKind::Carriage,
        assembly_box("carriage", [-90.0, -125.0, -196.0], [90.0, -107.0, -36.0])?,
    );
    add(
        "cross_slide",
        AssemblyComponentKind::CrossSlide,
        assembly_box(
            "cross_slide",
            [-150.0, -85.0, -196.0],
            [150.0, -65.0, -36.0],
        )?,
    );
    let (tp_lo, tp_hi) = (
        [-10.0 + MODULATHE_TOOLPOST_SHIFT_X, -65.0, -96.0],
        [50.0 + MODULATHE_TOOLPOST_SHIFT_X, -5.0, -36.0],
    );
    add(
        "toolpost",
        AssemblyComponentKind::TurretBody,
        assembly_box("toolpost", tp_lo, tp_hi)?,
    );

    // tailstock: plate 180 x 160 x 40 and body (Tailstock100) 101.0266 x 120 x 128.5
    add(
        "tailstock_plate",
        AssemblyComponentKind::Tailstock,
        assembly_box(
            "tailstock_plate",
            [-90.0, -125.0, -619.5],
            [90.0, -85.0, -459.5],
        )?,
    );
    add(
        "tailstock_body",
        AssemblyComponentKind::Tailstock,
        assembly_box(
            "tailstock_body",
            [-50.5133, -85.0, -580.0],
            [50.5133, 43.5, -460.0],
        )?,
    );

    // The tool block's centre in the model is where the assembly leaves it; the tool tip
    // is 20 mm outside its -X face, in its chuck-side (-Z) face (the convention of
    // `MachineAssembly`: pivot 50 mm from the tip in X and 30 mm in Z, block +-30 about the
    // pivot; issue #234).
    let c = from_assembly([
        0.5 * (tp_lo[0] + tp_hi[0]),
        0.5 * (tp_lo[1] + tp_hi[1]),
        0.5 * (tp_lo[2] + tp_hi[2]),
    ]);
    let pivot_local = DVec3::new(50.0, 0.0, 30.0);
    Ok(MachineModel {
        profile_id: "modulathe-v2".into(),
        components,
        pivot_local,
        model_pose: MachinePose {
            x: c[0] - pivot_local.x,
            z: c[2] - pivot_local.z,
            ..MachinePose::default()
        },
    })
}

/// The ModuLathe v2 start pose in the part frame (z = 0 on the jaws' front face): tool tip `(z, r)` = ([`MachineProfile::MODULATHE_START_Z`],
/// [`MachineProfile::MODULATHE_START_X`]); **unverified**, see there), the tool block clear
/// of the chuck and jaws.
#[must_use]
pub fn modulathe_start_pose() -> MachinePose {
    MachinePose {
        x: MachineProfile::MODULATHE_START_X,
        z: MachineProfile::MODULATHE_START_Z,
        ..MachinePose::default()
    }
}

/// The collision and render assembly of `profile`: the B-rep model's tessellation for
/// ModuLathe v2 (the default lathe; jaws at `bar_radius`, chords at most `chord` mm off,
/// slides in the local frames [`MachineAssembly`] expects), the parametric
/// [`MachineAssembly::from_profile`] for every other machine. The B-rep model carries its
/// own tailstock, so `tailstock` only applies to the parametric machines.
///
/// ModuLathe models are cached per `(bar radius, chord)`: building the solids and
/// tessellating them takes seconds.
///
/// # Errors
///
/// [`ModelError`] when the ModuLathe model cannot be built or meshed.
pub fn assembly_for(
    profile: &MachineProfile,
    bar_radius: f64,
    tailstock: Option<intuicam_tooling::assembly::TailstockConfig>,
    chord: f64,
) -> Result<MachineAssembly, ModelError> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    if profile.id != "modulathe-v2" {
        return Ok(MachineAssembly::from_profile(
            profile, bar_radius, tailstock,
        ));
    }
    static CACHE: OnceLock<Mutex<HashMap<(u64, u64), MachineAssembly>>> = OnceLock::new();
    let key = (bar_radius.to_bits(), chord.to_bits());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(a) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Ok(a);
    }
    let a = modulathe_v2(bar_radius.max(0.5))?.assembly(chord)?;
    if let Ok(mut c) = cache.lock() {
        c.insert(key, a.clone());
    }
    Ok(a)
}

impl MachineModel {
    /// Moves the slides (carriage, cross slide, tool block) to `pose`, so the solids, the
    /// STEP and STL written from them, and [`Self::assembly`] stand there: the carriage
    /// follows `pose.z`, the cross slide and tool block `pose.x` and `pose.z`, relative to
    /// [`Self::model_pose`].
    ///
    /// # Errors
    ///
    /// [`ModelError::Kernel`] when the kernel refuses a transform.
    pub fn place_at(&mut self, pose: MachinePose) -> Result<(), ModelError> {
        let (dx, dz) = (pose.x - self.model_pose.x, pose.z - self.model_pose.z);
        for c in &self.components {
            let by = match c.kind {
                AssemblyComponentKind::Carriage => [0.0, 0.0, dz],
                AssemblyComponentKind::CrossSlide | AssemblyComponentKind::TurretBody => {
                    [dx, 0.0, dz]
                }
                _ => continue,
            };
            let m = kernel(&c.name, affine::translation(by))?;
            kernel(&c.name, c.body.transform(&m))?;
        }
        self.model_pose = MachinePose {
            x: pose.x,
            z: pose.z,
            ..self.model_pose
        };
        Ok(())
    }

    /// The component called `name`.
    #[must_use]
    pub fn component(&self, name: &str) -> Option<&Component> {
        self.components.iter().find(|c| c.name == name)
    }

    /// The model as a STEP assembly (ISO 10303-21, AP242): the product `root` holding one
    /// product per component, each with its solid in the machine-part frame (identity
    /// placements), millimetres.
    ///
    /// # Errors
    ///
    /// [`ModelError`] when a record cannot be made or written.
    pub fn step(&self) -> Result<String, ModelError> {
        let records = self
            .components
            .iter()
            .map(|c| {
                c.body
                    .to_record()
                    .map(|(r, _)| r)
                    .map_err(|e| ModelError::Kernel {
                        name: c.name.clone(),
                        reason: format!("{e:?}"),
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut list = vec![ExportProduct {
            name: self.profile_id.clone(),
            part_number: String::new(),
            revision: String::new(),
            bodies: vec![],
            children: self
                .components
                .iter()
                .enumerate()
                .map(|(i, c)| (i + 1, identity, c.name.clone()))
                .collect(),
        }];
        for (c, r) in self.components.iter().zip(&records) {
            list.push(ExportProduct {
                name: c.name.clone(),
                part_number: String::new(),
                revision: String::new(),
                bodies: vec![ExportBody {
                    name: c.name.clone(),
                    record: r,
                    color: None,
                    faces: vec![],
                    layer: String::new(),
                    material: None,
                }],
                children: vec![],
            });
        }
        products(
            &list,
            0,
            &Header {
                file_name: format!("{}.step", self.profile_id),
                description: "Native B-rep machine model, ISO 841 machine-part frame (Z \
                              towards the tailstock, z = 0 at the chuck jaw front face), \
                              mm; dimensions after github.com/kachurovskiy/modulathe (MIT)"
                    .into(),
                preprocessor_version: "solidcore-step".into(),
                originating_system: "IntuiCAM".into(),
                ..Header::default()
            },
        )
        .map_err(|e| ModelError::Step(format!("{e:?}")))
    }

    /// Each component's triangle mesh, chords at most `chord` mm off the surfaces.
    ///
    /// # Errors
    ///
    /// [`ModelError::Mesh`] for a component that cannot be meshed.
    pub fn meshes(&self, chord: f64) -> Result<Vec<(String, TriMesh)>, ModelError> {
        self.components
            .iter()
            .map(|c| {
                let (record, _) = kernel(&c.name, c.body.to_record())?;
                let mut m = mesh_brep(&record, chord).map_err(|reason| ModelError::Mesh {
                    name: c.name.clone(),
                    reason,
                })?;
                if m.volume() < 0.0 {
                    m.flip();
                }
                Ok((c.name.clone(), m))
            })
            .collect()
    }

    /// The tessellated [`MachineAssembly`] of this model, for the collision and turret
    /// swing checks. Fixed solids are in the machine-part frame; the carriage, cross slide
    /// and tool block are in the local frames [`MachineAssembly`] expects, so that
    /// [`Self::model_pose`] puts them where the model has them.
    ///
    /// # Errors
    ///
    /// [`ModelError::Mesh`] for a component that cannot be meshed.
    pub fn assembly(&self, chord: f64) -> Result<MachineAssembly, ModelError> {
        let meshes = self.meshes(chord)?;
        let kinds = |k: AssemblyComponentKind| -> Vec<&TriMesh> {
            self.components
                .iter()
                .zip(&meshes)
                .filter(|(c, _)| c.kind == k)
                .map(|(_, (_, m))| m)
                .collect()
        };
        let merged = |k| {
            let mut m = TriMesh::new();
            for part in kinds(k) {
                m.append(part);
            }
            m
        };
        let moved = |m: TriMesh, by: DVec3| {
            let mut m = m;
            m.transform(&DMat4::from_translation(-by));
            m
        };
        let p = self.model_pose;
        let tailstock = merged(AssemblyComponentKind::Tailstock);
        Ok(MachineAssembly {
            profile_id: self.profile_id.clone(),
            headstock: merged(AssemblyComponentKind::Headstock),
            chuck_body: merged(AssemblyComponentKind::ChuckBody),
            chuck_jaws: kinds(AssemblyComponentKind::ChuckJaw)
                .into_iter()
                .cloned()
                .collect(),
            tailstock: (!tailstock.is_empty()).then_some(tailstock),
            // the carriage moves in Z only, the cross slide in X and Z, the tool block
            // about its pivot (tool tip + pivot_local)
            carriage: moved(
                merged(AssemblyComponentKind::Carriage),
                DVec3::new(0.0, 0.0, p.z),
            ),
            cross_slide: moved(
                merged(AssemblyComponentKind::CrossSlide),
                DVec3::new(p.x, 0.0, p.z),
            ),
            turret_pivot_local: self.pivot_local,
            turret_index_axis: IndexAxis::Perpendicular,
            turret_body: moved(
                merged(AssemblyComponentKind::TurretBody),
                DVec3::new(p.x, 0.0, p.z) + self.pivot_local,
            ),
            turret_stations: Vec::new(),
        })
    }
}
