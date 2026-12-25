//! The complete ModuLathe v2 as a native B-rep assembly: every visible part of the
//! upstream FreeCAD assembly (rails and bearing blocks, ballscrews and nuts, motors,
//! couplers, bearings, brackets, handwheels, covers, cabinet, encoder, belt and pulleys,
//! tailstock, toolpost ...) and the parts it leaves out (the X stepper, the X ball nut in its
//! mount, controller display and ESP32, handwheel encoders, power supplies, cabinet lid, the
//! M12 head-to-bed rods, the spindle belt, tailstock quill, MT2 live centre and handwheel, a
//! turning tool; added by `missing_parts_occt.py`, each with its [`Origin`]), each read from
//! its STEP file by the solidcore reader and placed by the instance matrices of the
//! extraction manifest (`tests/reference/machines/
//! modulathe_v2/full_assembly_occt.json`, written by `full_assembly_occt.py` from
//! `Assembly.FCStd`, MIT, github.com/kachurovskiy/modulathe), plus the native B-rep chuck of
//! [`super::modulathe_v2`] (the upstream has none). The simplified [`super::modulathe_v2`]
//! stays the collision model; this one demonstrates that complex machine geometry and
//! assemblies are carried by the kernel, and is what the lathe simulator displays.
//!
//! Frame: ISO 841 / DIN 66217 as in [`super`] (`Z` towards the tailstock, jaw front face at
//! `z = 0`, `X` radial, spindle axis `x = y = 0`), millimetres. Matrices follow the
//! kernel's row-vector convention (`p' = p·A + t`, rows 0-2 the images of the axes, row 3
//! the translation); the manifest stores the usual column-vector 3×4 rows.
//!
//! Kinematic groups ([`Group`]): the spindle turns about `Z` with `pose.spindle_angle_rad`;
//! the carriage moves in `Z`; the cross slide (and toolpost) moves in `X` and `Z`; the
//! tailstock and everything else stand still.
//!
//! Tool-tip reference point: the point 20 mm outside the toolpost's `-X` face, in its
//! chuck-side (`-Z`) face (`x = x_centre - 50`, `z = z_min` of the placed `Toolpost60`
//! box), where the upstream assembly holds its `ToolParting20` blade (flush with that face;
//! chosen by the owner in issue #234: centred in `Z`, the block reached 30 mm past the tip
//! towards the chuck). The same convention as [`super::modulathe_v2`]'s `model_pose` and
//! [`MachineAssembly`](intuicam_tooling::assembly::MachineAssembly) (pivot 50 mm from the
//! tip in `X` and 30 mm in `Z`). [`FullAssembly::place_at`] with `pose = (0, 0)` puts that point on `X = 0, Z = 0`
//! (the spindle axis at the jaw front face). The upstream `ToolParting20` blade is longer
//! (its cutting end lies at `x = -62.5` in the model pose, 32.5 mm beyond the reference);
//! the reference is the profile's convention, **unverified** against the real tool.

use std::collections::HashMap;

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DMat4;
use intuicam_tooling::assembly::MachinePose;
use serde::Deserialize;
use solidcore_record::brep::Brep;
use solidcore_step::write::product::{products, ExportBody, ExportProduct, Header};

use super::{kernel, modulathe_chuck_body, modulathe_chuck_jaw, ModelError};
use crate::step::{mesh_brep, read_step_breps};

/// A 4 × 4 matrix in the kernel's row-vector convention (`p' = p·A + t`).
pub type Matrix4 = [[f64; 4]; 4];

/// Kinematic group of an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// Stands still (bed, head, rails, motors, covers, cabinet ...).
    Static,
    /// Turns with the spindle: spindle, chuck, jaws, spindle gear and key.
    Spindle,
    /// Z carriage and what is bolted to it.
    CarriageZ,
    /// Cross slide, toolpost and tool: rides on the carriage in `X`.
    CrossSlideX,
    /// Tailstock and its blocks.
    Tailstock,
}

impl Group {
    /// The group's name, as in the manifest and the STL sub-folder.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Group::Static => "static",
            Group::Spindle => "spindle",
            Group::CarriageZ => "carriage_z",
            Group::CrossSlideX => "cross_slide_x",
            Group::Tailstock => "tailstock",
        }
    }
}

/// One instance of the extraction manifest: the OCCT reference values it carries are in the
/// manifest's (ISO 841) frame at the model pose.
#[derive(Debug, Clone, Deserialize)]
pub struct ManifestInstance {
    /// The upstream link's label.
    pub label: String,
    /// The part file stem (`parts/<part>.step`).
    pub part: String,
    /// The upstream `file:body`.
    pub source: String,
    /// Part frame to ISO 841, column-vector rows (3 × 4 plus `0 0 0 1`).
    pub matrix: [[f64; 4]; 4],
    /// Kinematic group.
    pub group: Group,
    /// Solids in the instance (Open CASCADE).
    pub solids: usize,
    /// Open CASCADE volume of the placed instance, mm³.
    pub volume: f64,
    /// Open CASCADE bounding box of the placed instance.
    pub min: [f64; 3],
    /// See `min`.
    pub max: [f64; 3],
    /// How the part's STEP file differs from what Open CASCADE holds (the kernel could not
    /// read the plain export): the reference volume then holds to a looser tolerance.
    #[serde(default)]
    pub workaround: Option<String>,
    /// Why the placement is not to be trusted, if upstream left the part unmounted.
    #[serde(default)]
    pub warning: Option<String>,
    /// How the placement was decided, where it is not the upstream link's own.
    #[serde(default)]
    pub placement: Option<String>,
    /// For instances that the upstream assembly does not link (added by
    /// `missing_parts_occt.py`): `kind` (`upstream-body`, `upstream-part` or `generated`),
    /// `what`, `source`, `license` and `placement`. `None` for the upstream links.
    #[serde(default)]
    pub origin: Option<Origin>,
}

/// Where an added instance comes from (see [`ManifestInstance::origin`]).
#[derive(Debug, Clone, Deserialize)]
pub struct Origin {
    /// `upstream-body`: a body of an upstream part file that the assembly does not link;
    /// `upstream-part`: an upstream part placed once more where the upstream documents it;
    /// `generated`: built from a standard or closed form, nothing upstream models it.
    pub kind: String,
    /// What the part is.
    pub what: String,
    /// The upstream file and body, or the standards and data the dimensions come from.
    pub source: String,
    /// The licence of the geometry.
    pub license: String,
    /// How the placement was decided and how sure it is.
    pub placement: String,
}

impl ManifestInstance {
    /// Whether the instance is one of the upstream assembly's own links.
    #[must_use]
    pub fn is_upstream_link(&self) -> bool {
        self.origin.is_none()
    }
}

/// The manifest: the visible instances and the hidden links left out.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    /// Upstream and commit.
    pub upstream: String,
    /// The visible instances.
    pub instances: Vec<ManifestInstance>,
    /// Links the upstream hides (not instanced).
    pub hidden: Vec<serde_json::Value>,
}

impl Manifest {
    /// Parses the manifest JSON.
    ///
    /// # Errors
    ///
    /// [`ModelError::Step`] with the parser's message.
    pub fn parse(json: &str) -> Result<Manifest, ModelError> {
        serde_json::from_str(json).map_err(|e| ModelError::Step(format!("manifest: {e}")))
    }

    /// The pose the manifest's matrices stand at: the tool-tip reference, 20 mm outside the
    /// `Toolpost60`'s `-X` face in its chuck-side face (module docs).
    ///
    /// # Errors
    ///
    /// [`ModelError::Kernel`] when the manifest has no `Toolpost60`.
    pub fn model_pose(&self) -> Result<MachinePose, ModelError> {
        let tp = self
            .instances
            .iter()
            .find(|m| m.label == "Toolpost60")
            .ok_or_else(|| ModelError::Kernel {
                name: "Toolpost60".into(),
                reason: "not in the manifest".into(),
            })?;
        Ok(MachinePose {
            x: 0.5 * (tp.min[0] + tp.max[0]) - 50.0,
            z: tp.min[2],
            ..MachinePose::default()
        })
    }
}

/// The motion of `group` from the slides at `from` to the slides at `to` (row-vector
/// matrix, applied after a matrix that places a part at `from`): the carriage moves by the
/// `Z` difference, the cross slide by the `X` and `Z` differences, the spindle group turns
/// about the spindle axis (`x = y = 0`) by `to.spindle_angle_rad - from.spindle_angle_rad`,
/// counter-clockwise seen from `+Z`; the static and tailstock groups stand still. ISO 841
/// axes. This is the twin's kinematics; `intuicam-io/tests/vismach_twin.rs` checks it
/// against LinuxCNC's Vismach.
#[must_use]
pub fn group_motion(group: Group, from: &MachinePose, to: &MachinePose) -> Matrix4 {
    let mut m = identity();
    let (dx, dz) = (to.x - from.x, to.z - from.z);
    match group {
        Group::Static | Group::Tailstock => {}
        Group::CarriageZ => m[3][2] = dz,
        Group::CrossSlideX => {
            m[3][0] = dx;
            m[3][2] = dz;
        }
        Group::Spindle => {
            let (s, c) = (to.spindle_angle_rad - from.spindle_angle_rad).sin_cos();
            m[0] = [c, s, 0.0, 0.0];
            m[1] = [-s, c, 0.0, 0.0];
        }
    }
    m
}

/// `p · m` for a row-vector matrix.
#[must_use]
pub fn transform_point(m: &Matrix4, p: [f64; 3]) -> [f64; 3] {
    let mut o = [0.0; 3];
    for (j, oj) in o.iter_mut().enumerate() {
        *oj = p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j];
    }
    o
}

/// An instance of a part in the assembly.
#[derive(Debug, Clone)]
pub struct Instance {
    /// Unique name (STEP occurrence name, STL file stem).
    pub label: String,
    /// Index into [`FullAssembly::parts`].
    pub part: usize,
    /// Kinematic group.
    pub group: Group,
    /// Part frame to machine frame at the model pose (row-vector convention).
    pub base: Matrix4,
    /// The manifest entry (OCCT reference values); `None` for the native chuck.
    pub reference: Option<ManifestInstance>,
}

/// The complete machine.
pub struct FullAssembly {
    /// Unique parts: the product name and the exact B-rep in the part's own frame.
    pub parts: Vec<(String, Brep)>,
    /// Every instance, the native chuck included.
    pub instances: Vec<Instance>,
    /// The pose of the slides the matrices of `instances` stand at: the tool-tip reference
    /// in the model.
    pub model_pose: MachinePose,
    /// The pose the assembly is placed at now.
    pub pose: MachinePose,
}

/// Whether `label` is a tool of the upstream assembly on the toolpost: left out where the
/// program's tools stand for them.
#[must_use]
pub fn is_a_tool(label: &str) -> bool {
    label.starts_with("ToolParting") || label.starts_with("TurningTool")
}

/// Column-vector 3 × 4 rows to the kernel's row-vector matrix.
fn to_kernel(m: &[[f64; 4]; 4]) -> Matrix4 {
    let mut a = [[0.0; 4]; 4];
    for i in 0..3 {
        for j in 0..3 {
            a[i][j] = m[j][i];
        }
        a[3][i] = m[i][3];
    }
    a[3][3] = 1.0;
    a
}

fn identity() -> Matrix4 {
    to_kernel(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// `a` then `b` (row-vector convention).
fn then(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    let mut o = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            o[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

/// Reads the B-rep of every unique part the manifest names with `read_part(stem)` (the text
/// of `parts/<stem>.step`), one after the other; a front end with threads can read them in
/// parallel with [`part_stems`] and [`read_step_breps`] and call [`full_assembly_from`].
///
/// # Errors
///
/// [`ModelError`] when the manifest cannot be parsed or a part cannot be read.
pub fn full_assembly(
    manifest: &str,
    read_part: &dyn Fn(&str) -> Result<String, String>,
    grip_radius: f64,
) -> Result<FullAssembly, ModelError> {
    let mut parts = HashMap::new();
    for stem in part_stems(manifest)? {
        let text = read_part(&stem).map_err(|e| ModelError::Kernel {
            name: stem.clone(),
            reason: e,
        })?;
        parts.insert(stem.clone(), read_part_text(&stem, &text)?);
    }
    full_assembly_from(manifest, parts, grip_radius)
}

/// The unique part file stems of the manifest, in first-use order.
///
/// # Errors
///
/// [`ModelError::Step`] when the manifest cannot be parsed.
pub fn part_stems(manifest: &str) -> Result<Vec<String>, ModelError> {
    let m = Manifest::parse(manifest)?;
    let mut seen = std::collections::HashSet::new();
    Ok(m.instances
        .iter()
        .filter(|i| seen.insert(i.part.clone()))
        .map(|i| i.part.clone())
        .collect())
}

/// Reads the B-reps of the parts `stems` from `<dir>/<stem>.step`, several at a time.
///
/// # Errors
///
/// When a file is missing or cannot be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_parts(
    dir: &std::path::Path,
    stems: &[String],
) -> Result<HashMap<String, Brep>, String> {
    super::in_parallel(stems, |stem| {
        let p = dir.join(format!("{stem}.step"));
        let solids = crate::load_step_breps(&p)?;
        let brep = one_solid(stem, solids).map_err(|e| e.to_string())?;
        Ok((stem.clone(), brep))
    })
    .into_iter()
    .collect()
}

/// The assembly from a checkout of `linuxcnc-lathe-sim` at `sim` (`machines.json` →
/// `modulathe-v2` → `step`), with the native chuck whose jaws grip `grip_radius`.
///
/// # Errors
///
/// When the checkout has no STEP model or a file cannot be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn from_sim(sim: &std::path::Path, grip_radius: f64) -> Result<FullAssembly, String> {
    let text = |p: &std::path::Path| {
        std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
    };
    let index: serde_json::Value = serde_json::from_str(&text(&sim.join("machines.json"))?)
        .map_err(|e| format!("machines.json: {e}"))?;
    let path = |k: &str| {
        index["machines"]["modulathe-v2"]["step"][k]
            .as_str()
            .map(|p| sim.join(p))
            .ok_or_else(|| format!("machines.json has no modulathe-v2 step.{k}"))
    };
    let manifest = text(&path("manifest")?)?;
    let stems = part_stems(&manifest).map_err(|e| e.to_string())?;
    let parts = read_parts(&path("parts")?, &stems)?;
    full_assembly_from(&manifest, parts, grip_radius).map_err(|e| e.to_string())
}

/// The B-rep of the one solid in a part file's text.
///
/// # Errors
///
/// [`ModelError::Kernel`] when the file cannot be read or holds not exactly one solid.
pub fn read_part_text(stem: &str, text: &str) -> Result<Brep, ModelError> {
    let solids = read_step_breps(text).map_err(|e| ModelError::Kernel {
        name: stem.into(),
        reason: e.to_string(),
    })?;
    one_solid(stem, solids)
}

fn one_solid(stem: &str, mut solids: Vec<(String, Brep)>) -> Result<Brep, ModelError> {
    if solids.len() != 1 {
        return Err(ModelError::Kernel {
            name: stem.into(),
            reason: format!("{} solids read, expected 1", solids.len()),
        });
    }
    Ok(solids.remove(0).1)
}

/// Builds the assembly from the manifest JSON and the B-rep of each part (by stem, as
/// [`read_part_text`] returns), with the native chuck whose jaws grip `grip_radius`.
///
/// # Errors
///
/// [`ModelError`] when the manifest cannot be parsed, a part is missing or the chuck cannot
/// be built.
pub fn full_assembly_from(
    manifest: &str,
    mut brep: HashMap<String, Brep>,
    grip_radius: f64,
) -> Result<FullAssembly, ModelError> {
    let manifest = Manifest::parse(manifest)?;
    let mut parts: Vec<(String, Brep)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut instances = Vec::new();
    for m in &manifest.instances {
        let part = if let Some(&i) = index.get(&m.part) {
            i
        } else {
            let b = brep.remove(&m.part).ok_or_else(|| ModelError::Kernel {
                name: m.part.clone(),
                reason: "part not read".into(),
            })?;
            parts.push((m.part.clone(), b));
            index.insert(m.part.clone(), parts.len() - 1);
            parts.len() - 1
        };
        instances.push(Instance {
            label: m.label.clone(),
            part,
            group: m.group,
            base: to_kernel(&m.matrix),
            reference: Some(m.clone()),
        });
    }
    let model_pose = manifest.model_pose()?;
    // the native chuck, in the machine frame
    let mut native = vec![("chuck_body".to_string(), modulathe_chuck_body()?)];
    for k in 0..3 {
        let name = format!("chuck_jaw_{}", k + 1);
        let angle = std::f64::consts::TAU * f64::from(k) / 3.0;
        native.push((
            name.clone(),
            modulathe_chuck_jaw(&name, grip_radius, angle)?,
        ));
    }
    for (name, body) in native {
        let (record, _) = kernel(&name, body.to_record())?;
        parts.push((name.clone(), record));
        instances.push(Instance {
            label: name,
            part: parts.len() - 1,
            group: Group::Spindle,
            base: identity(),
            reference: None,
        });
    }
    Ok(FullAssembly {
        parts,
        instances,
        model_pose,
        pose: model_pose,
    })
}

impl FullAssembly {
    /// The model's tool-tip reference (`X`, `Z`) at the model pose.
    #[must_use]
    pub fn tool_tip_in_model(&self) -> (f64, f64) {
        (self.model_pose.x, self.model_pose.z)
    }

    /// Moves the slides to `pose` (the tool-tip reference to `(pose.x, pose.z)`) and turns the
    /// spindle group by `pose.spindle_angle_rad`. Absolute, not cumulative.
    pub fn place_at(&mut self, pose: MachinePose) {
        self.pose = pose;
    }

    /// With the tool-tip reference at `X` 0, `Z` 0, as LinuxCNC's Vismach takes it.
    #[must_use]
    pub fn at_pose_zero(mut self) -> Self {
        self.place_at(MachinePose::default());
        self
    }

    /// The matrix (part frame to machine frame, row-vector convention) of instance `i` at
    /// the current pose.
    #[must_use]
    pub fn matrix(&self, i: usize) -> Matrix4 {
        let inst = &self.instances[i];
        then(
            &inst.base,
            &group_motion(inst.group, &self.model_pose, &self.pose),
        )
    }

    /// The assembly as STEP (ISO 10303-21, AP242): the product `modulathe-v2` holding one
    /// occurrence per instance (named by its label), each placed by its current matrix, of
    /// one product per unique part, with its exact B-rep in the part's frame.
    ///
    /// # Errors
    ///
    /// [`ModelError::Step`] when a record cannot be written.
    pub fn step(&self) -> Result<String, ModelError> {
        self.step_of(&(0..self.instances.len()).collect::<Vec<_>>())
    }

    /// [`Self::step`] of the instances `which` (indices into [`Self::instances`]) only.
    ///
    /// # Errors
    ///
    /// [`ModelError::Step`] when a record cannot be written.
    pub fn step_of(&self, which: &[usize]) -> Result<String, ModelError> {
        let mut list = vec![ExportProduct {
            name: "modulathe-v2".into(),
            part_number: String::new(),
            revision: String::new(),
            bodies: vec![],
            children: which
                .iter()
                .copied()
                .map(|i| {
                    (
                        1 + self.instances[i].part,
                        self.matrix(i),
                        self.instances[i].label.clone(),
                    )
                })
                .collect(),
        }];
        for (name, record) in &self.parts {
            list.push(ExportProduct {
                name: name.clone(),
                part_number: String::new(),
                revision: String::new(),
                bodies: vec![ExportBody {
                    name: name.clone(),
                    record,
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
                file_name: "modulathe-v2-full.step".into(),
                description: "Complete ModuLathe v2 as native B-rep, ISO 841 machine-part \
                              frame (Z towards the tailstock, z = 0 at the chuck jaw front \
                              face), mm; parts and placements after \
                              github.com/kachurovskiy/modulathe (MIT)"
                    .into(),
                preprocessor_version: "solidcore-step".into(),
                originating_system: "IntuiCAM".into(),
                ..Header::default()
            },
        )
        .map_err(|e| ModelError::Step(format!("{e:?}")))
    }

    /// The mesh of every unique part, chords at most `chord` mm off, outward oriented, in
    /// the part's frame.
    ///
    /// # Errors
    ///
    /// [`ModelError::Mesh`] for a part that cannot be meshed.
    pub fn part_meshes(&self, chord: f64) -> Result<Vec<TriMesh>, ModelError> {
        self.parts
            .iter()
            .map(|(name, record)| {
                let mut m = mesh_brep(record, chord).map_err(|reason| ModelError::Mesh {
                    name: name.clone(),
                    reason,
                })?;
                if m.volume() < 0.0 {
                    m.flip();
                }
                Ok(m)
            })
            .collect()
    }

    /// Each instance's mesh in the machine frame at the current pose: label, group, mesh.
    ///
    /// # Errors
    ///
    /// [`ModelError::Mesh`] for a part that cannot be meshed.
    pub fn meshes(&self, chord: f64) -> Result<Vec<(String, Group, TriMesh)>, ModelError> {
        let parts = self.part_meshes(chord)?;
        Ok(self
            .instances
            .iter()
            .enumerate()
            .map(|(i, inst)| {
                let mut m = parts[inst.part].clone();
                // glam columns: the images of the axes and the translation, i.e. the rows
                m.transform(&DMat4::from_cols_array_2d(&self.matrix(i)));
                (inst.label.clone(), inst.group, m)
            })
            .collect())
    }
}
