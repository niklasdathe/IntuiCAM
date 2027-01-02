//! Model import for IntuiCAM.
//!
//! - STEP (ISO 10303-21 exchange structure, ISO 10303-42 B-rep) through the
//!   solidcore kernel ([`step`]),
//! - STL, ASCII and binary ([`stl`]),
//! - ISO 286 classes on sizes from a STEP file's semantic PMI ([`pmi`]),
//! - turned parts written as STEP from their section ([`write`]),
//! - machine models as native B-rep solids, written as STEP and STL ([`machine_model`]),
//! - the Paulimot tools as solids standing on the machine ([`tool_model`]).
//!
//! Everything here works on bytes in memory, so the crate builds for the browser too;
//! reading files is the front end's job.

#[cfg(not(target_arch = "wasm32"))]
pub mod cache;
mod closed_faces;
pub mod machine_model;
pub mod pmi;
pub mod step;
pub mod stl;
pub mod tessellated;
pub mod tool_model;
pub mod write;

use intuicam_geom::mesh::TriMesh;
use intuicam_tooling::StatedMaterial;
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
pub use cache::{load_step_breps, load_step_solids};
pub use pmi::{
    geometric_specification, tolerance_callouts, GeometricSpecification, ToleranceCallout,
};
pub use step::{mesh_brep, read_step, read_step_breps, AnalyticFace, Body, StepModel, StepOptions};
pub use stl::{read_stl, write_stl};
pub use write::{revolved_section_step, WriteError};

/// Why a model could not be imported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    /// The data is not in the format it claims.
    #[error("cannot parse the file: {0}")]
    Parse(String),
    /// The file was read but holds no body that could be meshed.
    #[error("no body could be read: {0}")]
    NoBody(String),
    /// The file name's extension names no format we read.
    #[error("unknown model format '{0}' (STEP .stp/.step or STL .stl)")]
    UnknownFormat(String),
}

/// Model formats we read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// ISO 10303-21.
    Step,
    /// Stereolithography.
    Stl,
}

impl Format {
    /// The format a file name's extension names.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let ext = name.rsplit('.').next()?.to_ascii_lowercase();
        match ext.as_str() {
            "stp" | "step" | "p21" => Some(Self::Step),
            "stl" => Some(Self::Stl),
            _ => None,
        }
    }

    /// The format the content shows: ISO 10303-21 §5 requires the first token to be
    /// `ISO-10303-21;`.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Self {
        let head = &bytes[..bytes.len().min(64)];
        let text = String::from_utf8_lossy(head);
        if text.trim_start().starts_with("ISO-10303-21") {
            Self::Step
        } else {
            Self::Stl
        }
    }
}

/// An imported model: one mesh per body, in millimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    /// Bodies with their names.
    pub bodies: Vec<(String, TriMesh)>,
    /// What could not be read, and notes.
    pub warnings: Vec<String>,
    /// ISO 286 classes the file gives its sizes (STEP semantic PMI; none for STL).
    pub callouts: Vec<ToleranceCallout>,
    /// The geometrical tolerances and datums the file gives (as `callouts`).
    pub gdt: GeometricSpecification,
    /// The materials the file states for its parts, each once (none for STL).
    pub materials: Vec<StatedMaterial>,
    /// Exact analytic faces of all bodies ([`step::exact_faces`]: numbered across the
    /// file, each with its body), in the file's world frame; empty for STL. Freeform faces
    /// other than surfaces of revolution of a line or B-spline are left out.
    pub faces: Vec<intuicam_geom::exact::ExactFace>,
    /// Name, UUIDs and free side of every face, by the same numbers; empty for STL.
    pub labels: Vec<intuicam_geom::exact::FaceLabel>,
}

impl Model {
    /// All bodies in one mesh.
    #[must_use]
    pub fn merged(&self) -> TriMesh {
        let mut m = TriMesh::new();
        for (_, b) in &self.bodies {
            m.append(b);
        }
        m
    }
}

/// Reads a model from its bytes, by the file name's extension or, failing that, by
/// its content.
///
/// # Errors
///
/// See [`ImportError`].
pub fn read_model(name: &str, bytes: &[u8]) -> Result<Model, ImportError> {
    let format = Format::from_name(name).unwrap_or_else(|| Format::sniff(bytes));
    match format {
        Format::Step => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| ImportError::Parse("STEP text is not UTF-8".into()))?;
            let m = read_step(text, &StepOptions::default())?;
            let mut warnings = m.failures;
            for b in &m.bodies {
                warnings.extend(b.left_out_faces.iter().map(|f| format!("{}: {f}", b.name)));
            }
            let faces = step::exact_faces(&m.bodies);
            Ok(Model {
                bodies: m.bodies.into_iter().map(|b| (b.name, b.mesh)).collect(),
                warnings,
                callouts: m.callouts,
                gdt: m.gdt,
                materials: m.materials,
                faces,
                labels: m.labels,
            })
        }
        Format::Stl => Ok(Model {
            bodies: vec![(stem(name).to_string(), read_stl(bytes)?)],
            warnings: vec![],
            callouts: vec![],
            gdt: GeometricSpecification::default(),
            materials: vec![],
            faces: vec![],
            labels: vec![],
        }),
    }
}

fn stem(name: &str) -> &str {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.rsplit_once('.').map_or(base, |(s, _)| s)
}
