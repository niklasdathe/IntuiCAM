//! # intuicam-plugin
//!
//! IntuiCAM as a SolidCraft exporter plugin (SolidCraft's plugin interface
//! `craft:plugin@0.2.0`, world `exporter-plugin`, `wit/plugin.wit`): **File › Export ›
//! Lathe program** writes a turning program for a body of the open design.
//!
//! The plugin reads the body's mesh with SolidCraft's read-only `model.mesh` command and runs
//! the same pipeline as the IntuiCAM app ([`intuicam_project::Job`]). Everything but the
//! WebAssembly glue (`component`, built only for `wasm32`) is plain Rust, tested natively.

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;
use intuicam_post::Dialect;
use intuicam_project::{FitRequest, Job, Settings, ThreadRequest};
use intuicam_tooling::tolerance::GeneralTolerance;
use intuicam_tooling::{builtin_material, MachineProfile, MetricThread, ToolLibrary};
use serde::Deserialize;

#[cfg(target_arch = "wasm32")]
mod component;

/// The export slots of `plugin.json`, by entry name.
#[must_use]
pub fn slot_dialect(slot: &str) -> Option<Dialect> {
    match slot {
        "fanuc" => Some(Dialect::Fanuc),
        "linuxcnc" => Some(Dialect::LinuxCnc),
        _ => None,
    }
}

/// The options of an export slot's form (`input_schema` in `plugin.json`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// The body to turn; empty: the design's only body (or its first).
    pub body: String,
    /// Material id (`intuicam_tooling::builtin_materials`).
    pub material: String,
    /// Machine id (`MachineProfile::builtin`).
    pub machine: String,
    /// Tool library id (`ToolLibrary::builtin`).
    pub tools: String,
    /// Target roughness Ra in µm (ISO 21920-2).
    pub roughness_ra_um: f64,
    /// ISO 2768-1 general tolerance class: `f`, `m`, `c` or `v`.
    pub tolerance_class: String,
    /// Turn the part end for end in the chuck.
    pub flip: bool,
    /// Bar diameter in mm; 0: the next EN 10060 size.
    pub stock_diameter: f64,
    /// Chord tolerance of the mesh SolidCraft hands over (mm).
    pub mesh_tolerance: f64,
    /// External metric threads to cut, as ISO 965-1 designations separated by commas
    /// (`M20x1.5, M30`); empty: none.
    pub threads: String,
    /// ISO 286 tolerance classes on the part's cylinders, separated by commas
    /// (`Ø20 h6, Ø12 H7`): those cylinders are finished to the middle of their zone;
    /// empty: none.
    pub fits: String,
}

impl Default for Options {
    fn default() -> Self {
        let s = Settings::for_new_part();
        Self {
            body: String::new(),
            material: s.material.id,
            machine: s.machine.id,
            tools: s.tools.id,
            roughness_ra_um: s.quality.roughness_ra_um,
            tolerance_class: "m".into(),
            flip: false,
            stock_diameter: 0.0,
            mesh_tolerance: 0.01,
            threads: String::new(),
            fits: String::new(),
        }
    }
}

/// Why an export failed, in the categories of the WIT's `plugin-error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// Broken input: the field and why.
    Invalid(&'static str, String),
    /// Valid input this plugin does not handle (a part that is not turned).
    Unsupported(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(field, why) => write!(f, "{field}: {why}"),
            Self::Unsupported(why) => f.write_str(why),
        }
    }
}

/// Parses a slot's options (JSON; an empty text is all defaults).
///
/// # Errors
///
/// [`ExportError::Invalid`] for JSON that is not the slot's options.
pub fn parse_options(json: &str) -> Result<Options, ExportError> {
    if json.trim().is_empty() {
        return Ok(Options::default());
    }
    serde_json::from_str(json).map_err(|e| ExportError::Invalid("options", e.to_string()))
}

/// The settings the options stand for.
///
/// # Errors
///
/// [`ExportError::Invalid`] for an unknown material, machine, tool library or tolerance class, or a
/// thread or fit that is not a standard designation.
pub fn settings(options: &Options, dialect: Dialect) -> Result<Settings, ExportError> {
    let material = builtin_material(&options.material).ok_or_else(|| {
        ExportError::Invalid("material", format!("no material '{}'", options.material))
    })?;
    let machine = MachineProfile::builtin()
        .into_iter()
        .find(|m| m.id == options.machine)
        .ok_or_else(|| {
            ExportError::Invalid("machine", format!("no machine '{}'", options.machine))
        })?;
    let tools = ToolLibrary::builtin_by_id(&options.tools).ok_or_else(|| {
        ExportError::Invalid("tools", format!("no tool library '{}'", options.tools))
    })?;
    let mut s = Settings {
        material,
        machine,
        tools,
        dialect: Some(dialect),
        ..Settings::default()
    };
    if !(options.roughness_ra_um.is_finite() && options.roughness_ra_um > 0.0) {
        return Err(ExportError::Invalid(
            "roughness_ra_um",
            "must be positive".into(),
        ));
    }
    s.quality.roughness_ra_um = options.roughness_ra_um;
    s.quality.general_tolerance = match options.tolerance_class.as_str() {
        "f" => GeneralTolerance::Fine,
        "m" => GeneralTolerance::Medium,
        "c" => GeneralTolerance::Coarse,
        "v" => GeneralTolerance::VeryCoarse,
        other => {
            return Err(ExportError::Invalid(
                "tolerance_class",
                format!("'{other}' is not an ISO 2768-1 class (f, m, c, v)"),
            ))
        }
    };
    s.analysis.flip = options.flip;
    if options.stock_diameter > 0.0 {
        s.analysis.stock.diameter = Some(options.stock_diameter);
    }
    for t in options
        .threads
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        let thread = MetricThread::parse(t, false)
            .map_err(|e| ExportError::Invalid("threads", e.to_string()))?;
        s.threads.push(ThreadRequest {
            thread,
            length: None,
        });
    }
    for f in options
        .fits
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
    {
        s.fits.push(FitRequest::parse(f).ok_or_else(|| {
            ExportError::Invalid(
                "fits",
                format!("'{f}' is not a diameter and ISO 286 class such as Ø20 h6"),
            )
        })?);
    }
    Ok(s)
}

/// The reply of SolidCraft's `model.mesh` command: the body in its component's coordinates,
/// mm, corners shared.
#[derive(Debug, Clone, Deserialize)]
pub struct MeshReply {
    /// Vertex positions.
    pub positions: Vec<[f64; 3]>,
    /// Triangles, counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
}

impl MeshReply {
    /// As a mesh.
    #[must_use]
    pub fn to_mesh(&self) -> TriMesh {
        let mut m = TriMesh::new();
        m.positions = self
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect();
        m.triangles = self.triangles.clone();
        m
    }
}

/// The body to export from `document.inspect`'s `bodies` (names): the one asked for, else
/// the only (or first) one.
///
/// # Errors
///
/// [`ExportError::Invalid`] for a body the design does not have,
/// [`ExportError::Unsupported`] for a design without bodies.
pub fn choose_body(options: &Options, names: &[String]) -> Result<String, ExportError> {
    if !options.body.is_empty() {
        return names
            .iter()
            .find(|n| **n == options.body)
            .cloned()
            .ok_or_else(|| {
                ExportError::Invalid("body", format!("the design has no body '{}'", options.body))
            });
    }
    names
        .first()
        .cloned()
        .ok_or_else(|| ExportError::Unsupported("the design has no body to turn".into()))
}

/// The program for a body: analysis, plan and post through [`Job`].
///
/// # Errors
///
/// [`ExportError::Unsupported`] when the body is not a turned part or cannot be planned.
pub fn program(name: &str, mesh: TriMesh, settings: Settings) -> Result<String, ExportError> {
    let mut job = Job::new(settings);
    job.settings.post.program_name = name.to_ascii_uppercase();
    job.set_part(name, mesh);
    job.program()
        .map(|p| p.text.clone())
        .map_err(|e| ExportError::Unsupported(format!("{name}: {e}")))
}
