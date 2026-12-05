//! # intuicam-project
//!
//! The job a front end works on, as a slicer works on a print: one part and the
//! settings it is planned with. [`Job`] runs the chain
//!
//! ```text
//! part mesh ──analyze──▶ PartAnalysis ──plan──▶ Plan ──post──▶ Program (G-code)
//! ```
//!
//! lazily, and keeps each stage until something it depends on changes: a new roughness
//! target re-plans without re-analysing, a new dialect re-posts without re-planning.
//!
//! [`Project`] is what is saved: the settings and the part, as JSON. No I/O happens
//! here; front ends read and write the bytes.

use intuicam_analysis::{analyze, AnalysisError, AnalysisOptions, PartAnalysis};
use intuicam_cam::{plan, Finding, Plan, PlanError, PlanRequest};
pub use intuicam_cam::{FitRequest, ThreadRequest};
use intuicam_geom::mesh::TriMesh;
use intuicam_post::{post_with_notes, Dialect, PostOptions, Program};
use intuicam_tooling::{builtin_material, MachineProfile, Material, Quality, ToolLibrary};
use serde::{Deserialize, Serialize};

/// Version of the project file format written by this build.
pub const FORMAT_VERSION: u32 = 1;

/// Everything a part is planned with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Workpiece material.
    pub material: Material,
    /// The lathe.
    pub machine: MachineProfile,
    /// Tools in the turret and the crib.
    pub tools: ToolLibrary,
    /// Surface and tolerance targets.
    pub quality: Quality,
    /// Axis, orientation and stock choices.
    pub analysis: AnalysisOptions,
    /// G-code dialect; `None` uses the machine's own post.
    pub dialect: Option<Dialect>,
    /// Post-processor options.
    pub post: PostOptions,
    /// Metric threads to cut on the part's cylinders (ISO 965-1 designations).
    pub threads: Vec<ThreadRequest>,
    /// ISO 286 tolerance classes on the part's cylinders (`Ø20 h6`).
    pub fits: Vec<FitRequest>,
    /// Write the program even when the simulation found something critical (a gouge, a
    /// rapid through material). Off by default: such a program is not released. When
    /// on, the program still names the problems in its header and stops with `M00`
    /// before its first move.
    pub release_unverified: bool,
}

impl Default for Settings {
    /// C45 steel on the generic Fanuc lathe with the first built-in tool library (the
    /// Paulimot 12 mm set), Ra 1.6 µm and ISO 2768-m.
    fn default() -> Self {
        Self {
            material: builtin_material("c45").expect("built-in material"),
            machine: MachineProfile::generic_fanuc(),
            tools: ToolLibrary::builtin().remove(0),
            quality: Quality::default(),
            analysis: AnalysisOptions::default(),
            dialect: None,
            post: PostOptions::default(),
            threads: Vec::new(),
            fits: Vec::new(),
            release_unverified: false,
        }
    }
}

impl Settings {
    /// The dialect programs are written in.
    #[must_use]
    pub fn dialect(&self) -> Dialect {
        self.dialect
            .or_else(|| Dialect::from_id(&self.machine.post))
            .unwrap_or(Dialect::Fanuc)
    }
}

/// Why a stage could not run.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum JobError {
    /// No part loaded.
    #[error("no part loaded")]
    NoPart,
    /// The part could not be analysed.
    #[error(transparent)]
    Analysis(#[from] AnalysisError),
    /// The part could not be planned.
    #[error(transparent)]
    Plan(#[from] PlanError),
    /// The program is not released: the simulation found what the findings say.
    #[error("the program is not released, the simulation found: {}", list(.0))]
    NotReleased(Vec<Finding>),
}

/// Whether `plan` may be posted: not when it has a critical finding, unless
/// `release_unverified` says to write it anyway (it then stops with `M00` first).
///
/// # Errors
///
/// [`JobError::NotReleased`] with the critical findings.
pub fn release(plan: &Plan, release_unverified: bool) -> Result<(), JobError> {
    let critical: Vec<Finding> = plan
        .warnings
        .iter()
        .filter(|f| f.is_critical())
        .cloned()
        .collect();
    if critical.is_empty() || release_unverified {
        Ok(())
    } else {
        Err(JobError::NotReleased(critical))
    }
}

fn list(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|f| f.message.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

/// A stage result and the inputs it was computed from.
#[derive(Debug, Clone)]
struct Cached<K, V> {
    key: K,
    value: Result<V, JobError>,
}

type AnalysisKey = (AnalysisOptions, intuicam_tooling::machine::Chuck);
type PlanKey = (
    Material,
    MachineProfile,
    ToolLibrary,
    Quality,
    Vec<ThreadRequest>,
    Vec<FitRequest>,
);
type PostKey = (Dialect, PostOptions, MachineProfile, bool);

/// How many times each stage ran (for front ends that show progress, and for tests).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Runs {
    /// Analyses run.
    pub analysis: u32,
    /// Plans run.
    pub plan: u32,
    /// Programs posted.
    pub post: u32,
}

/// A part with its settings and the stages computed from them.
#[derive(Debug, Clone, Default)]
pub struct Job {
    /// The settings; change them freely, stages recompute when next asked for.
    pub settings: Settings,
    part_name: String,
    part: Option<TriMesh>,
    analysis: Option<Cached<AnalysisKey, PartAnalysis>>,
    plan: Option<Cached<PlanKey, Plan>>,
    program: Option<Cached<PostKey, Program>>,
    runs: Runs,
}

impl Job {
    /// A job with these settings and no part.
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    /// Loads a part (world coordinates, mm); every stage starts over.
    pub fn set_part(&mut self, name: impl Into<String>, mesh: TriMesh) {
        self.part_name = name.into();
        self.part = Some(mesh);
        self.analysis = None;
        self.plan = None;
        self.program = None;
    }

    /// The part's name.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// The part's mesh.
    #[must_use]
    pub fn part(&self) -> Option<&TriMesh> {
        self.part.as_ref()
    }

    /// How often each stage ran.
    #[must_use]
    pub fn runs(&self) -> Runs {
        self.runs
    }

    /// The part's analysis, recomputed if the part, the analysis options or the chuck
    /// changed.
    ///
    /// # Errors
    ///
    /// [`JobError::NoPart`] or the analysis's error.
    pub fn analysis(&mut self) -> Result<&PartAnalysis, JobError> {
        let key = (
            self.settings.analysis.clone(),
            self.settings.machine.chuck.clone(),
        );
        if self.analysis.as_ref().is_none_or(|c| c.key != key) {
            let part = self.part.as_ref().ok_or(JobError::NoPart)?;
            self.runs.analysis += 1;
            let value = analyze(part, &key.1, &key.0).map_err(JobError::from);
            self.analysis = Some(Cached { key, value });
            self.plan = None;
        }
        self.analysis
            .as_ref()
            .expect("set above")
            .value
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The plan, recomputed if the analysis or material, machine, tools, quality,
    /// threads or fits changed.
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`] and of the planner.
    pub fn plan(&mut self) -> Result<&Plan, JobError> {
        self.analysis()?;
        let s = &self.settings;
        let key = (
            s.material.clone(),
            s.machine.clone(),
            s.tools.clone(),
            s.quality,
            s.threads.clone(),
            s.fits.clone(),
        );
        if self.plan.as_ref().is_none_or(|c| c.key != key) {
            let a = self
                .analysis
                .as_ref()
                .and_then(|c| c.value.as_ref().ok())
                .expect("analysed above");
            self.runs.plan += 1;
            let value = plan(&PlanRequest {
                profile: &a.profile,
                features: &a.features,
                stock: &a.stock,
                material: &key.0,
                machine: &key.1,
                tools: &key.2,
                quality: key.3,
                fits: &key.5,
                threads: &key.4,
            })
            .map_err(JobError::from);
            self.plan = Some(Cached { key, value });
            self.program = None;
        }
        self.plan
            .as_ref()
            .expect("set above")
            .value
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The G-code program, re-posted if the plan, the dialect or the post options
    /// changed.
    ///
    /// # Errors
    ///
    /// Those of [`Job::plan`], and [`JobError::NotReleased`] when the simulation found
    /// something critical and [`Settings::release_unverified`] is off.
    pub fn program(&mut self) -> Result<&Program, JobError> {
        self.plan()?;
        let key = (
            self.settings.dialect(),
            self.settings.post.clone(),
            self.settings.machine.clone(),
            self.settings.release_unverified,
        );
        if self.program.as_ref().is_none_or(|c| c.key != key) {
            let p = self
                .plan
                .as_ref()
                .and_then(|c| c.value.as_ref().ok())
                .expect("planned above");
            let notes = self
                .analysis
                .as_ref()
                .and_then(|c| c.value.as_ref().ok())
                .map(|a| a.warnings.clone())
                .unwrap_or_default();
            self.runs.post += 1;
            let value =
                release(p, key.3).map(|()| post_with_notes(p, &key.2, key.0, &key.1, &notes));
            self.program = Some(Cached { key, value });
        }
        self.program
            .as_ref()
            .expect("set above")
            .value
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The job as a project to save.
    #[must_use]
    pub fn to_project(&self) -> Project {
        Project {
            format: FORMAT_VERSION,
            part_name: self.part_name.clone(),
            part: self.part.clone(),
            settings: self.settings.clone(),
        }
    }

    /// A job from a saved project.
    #[must_use]
    pub fn from_project(p: Project) -> Self {
        let mut job = Self::new(p.settings);
        if let Some(m) = p.part {
            job.set_part(p.part_name, m);
        }
        job
    }
}

/// A saved job: the settings and the part's mesh (so a project opens without the CAD
/// file it was made from).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// File format version ([`FORMAT_VERSION`]).
    pub format: u32,
    /// The part's name (its file name, usually).
    #[serde(default)]
    pub part_name: String,
    /// The part, in its model coordinates (mm).
    #[serde(default)]
    pub part: Option<TriMesh>,
    /// The settings.
    #[serde(default)]
    pub settings: Settings,
}

/// Why a project could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// Not a project file.
    #[error("not an IntuiCAM project: {0}")]
    Json(#[from] serde_json::Error),
    /// Written by a newer IntuiCAM.
    #[error("the project was written by a newer IntuiCAM (format {0}, this build reads up to {FORMAT_VERSION})")]
    TooNew(u32),
}

impl Project {
    /// The project as JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("project serialises")
    }

    /// A project from JSON.
    ///
    /// # Errors
    ///
    /// [`ProjectError`].
    pub fn from_json(text: &str) -> Result<Self, ProjectError> {
        let p: Self = serde_json::from_str(text)?;
        if p.format > FORMAT_VERSION {
            return Err(ProjectError::TooNew(p.format));
        }
        Ok(p)
    }
}
