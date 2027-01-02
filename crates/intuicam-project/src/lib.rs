//! # intuicam-project
//!
//! The job a front end works on, as a slicer works on a print: one part and the
//! settings it is planned with. [`Job`] runs the chain
//!
//! ```text
//! part mesh ──analyze──▶ PartAnalysis ──edges──▶ finished profile ──plan──▶ Plan ──post──▶ Program (G-code)
//! ```
//!
//! lazily, and keeps each stage until something it depends on changes: a new roughness
//! target re-plans without re-analysing, a new dialect re-posts without re-planning.
//!
//! The `edges` step applies the chamfers and roundovers asked for and the ISO 13715 edge break
//! ([`intuicam_analysis::edges`]) to the analysed profile; the planner plans that.
//!
//! [`Project`] is what is saved: the settings and the part, as JSON. No I/O happens
//! here; front ends read and write the bytes.

mod ends;
pub mod gdt;
pub mod handoff;
pub mod hollow;
pub mod part_off;
pub mod record;
pub mod rework;
pub mod samples;
pub mod scan;
pub mod scan_part;
pub mod scan_stops;
mod solved;
pub mod tool_setting;
pub mod touch_setter;
mod unrecorded;
pub mod verdict;
pub mod verify;

pub use intuicam_analysis::edges::{ChamferRequest, EdgeFinish, FinishedProfile, RoundRequest};
use intuicam_analysis::{
    analyze_with_faces, finish_edges, finish_outer_edges, recognize_features, AnalysisError,
    AnalysisOptions, PartAnalysis, BACK_BORE_WARNING,
};
use intuicam_cam::{
    plan_multi_setup_finished, plan_setup, verify_plan_dimensions, Finding, Plan, PlanError,
    PlanRequest, SetupPlanOptions,
};
pub use intuicam_cam::{
    AxialDatum, Characteristic, DatumTransfer, Decision, DimensionCheck, DimensionKind,
    DimensionOptions, DimensionalReport, FitRequest, MultiSetupOptions, MultiSetupPlan,
    OperationOverride, PlanOverrides, SetupPlan, SetupStrategy, StepNcPart, StepNcProject,
    ThreadRequest, ToleranceSource, ToleranceZone, WorkOffset,
};
use intuicam_geom::exact::{ExactFace, GeometricSpecification, ToleranceCallout};
use intuicam_geom::mesh::TriMesh;
pub use intuicam_nc::CheckReport;
use intuicam_nc::ToolTableEntry;
use intuicam_post::{post_with_notes, Dialect, PostOptions, Program};
use intuicam_tooling::{
    builtin_material, MachineProfile, Material, Quality, TailstockUse, ToolLibrary,
};
use serde::{Deserialize, Serialize};
pub use solved::{Results, SolvedJob, SolvedProgram};
use std::sync::Arc;

/// Version of the project file format this build writes, and the only one it reads.
pub const FORMAT_VERSION: u32 = 3;

/// Everything a part is planned with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// Chamfers on single edges, and the edge break on every other sharp edge
    /// (ISO 13715); on by default.
    pub edges: EdgeFinish,
    /// Edits of the planner's choices: operations left out, other tools, other cutting
    /// data.
    pub overrides: PlanOverrides,
    /// Edits of the second setup's operations (`G55`, part flipped) in
    /// [`Job::multi_setup_plan`]; [`Settings::overrides`] applies to the first.
    pub op2_overrides: PlanOverrides,
    /// Write the program even when the simulation found something critical (a gouge, a
    /// rapid through material). Off by default: such a program is not released. When
    /// on, the program still names the problems in its header and stops with `M00`
    /// before its first move.
    pub release_unverified: bool,
    /// When no parting blade reaches the centre (or the drilled bore wall), plunge with
    /// the longest-reaching blade only as deep as it reaches and leave a web to be cut
    /// off by hand (the plan carries an incomplete finding). On by default.
    pub partial_parting: bool,
    /// Write the parting cut of a part made in one setup as a program of its own, so that
    /// the part can be scanned while its bar still holds it ([`part_off`]). Off by
    /// default. [`Job::plan`] and [`Job::program`] stay the whole job;
    /// [`Job::step_programs`], [`Job::manifest`] and [`Job::machine_files`] follow it.
    pub part_off_separately: bool,
    /// Whether the job plans one setup (using back turning behind shoulders) or two
    /// setups (`G54` + flipped `G55`). [`SetupStrategy::Auto`] (the default) uses two
    /// setups when a rear shoulder blocks right-hand turning.
    pub setup_strategy: SetupStrategy,
    /// Hold a part too slender for the chuck alone in a tailstock centre as well, which
    /// drills a centre hole into its front face ([`SetupPlanOptions::tailstock`]). Off by
    /// default. On a machine whose tailstock is known it can also name the
    /// place it stands at.
    pub tailstock: TailstockUse,
    /// Begin the program with the turret bringing the machine's bar stop to where the bar's
    /// front has to be, so that the operator pulls the bar out against it
    /// ([`Plan::pull_bar_to_stop`]). For the first setup, on a machine that has a stop
    /// ([`MachineProfile::bar_stop`]). Off by default.
    pub bar_stop: bool,
}

impl Settings {
    /// What the app, the command line and the SolidCraft plugin start a new part with: the
    /// default settings on the owner's machine, the Intui lathe with its 1.5 kW spindle and
    /// its standard tools.
    #[must_use]
    pub fn for_new_part() -> Self {
        let machine = MachineProfile::intui_lathe();
        Self {
            tools: ToolLibrary::for_machine(&machine),
            machine,
            ..Self::default()
        }
    }

    /// [`Self::for_new_part`] for someone at a screen: a machine with a scanner measures the
    /// part before it is cut off (#678). A command line writes one program unless asked for two.
    #[must_use]
    pub fn for_new_part_on_screen() -> Self {
        let s = Self::for_new_part();
        Self {
            part_off_separately: s.machine.scanner,
            ..s
        }
    }

    /// Changes the machine, and with it the tools to those it comes with, unless they are the
    /// user's own (#673).
    pub fn choose_machine(&mut self, machine: MachineProfile) {
        if machine.id != self.machine.id && self.tools.is_builtin() {
            self.tools = ToolLibrary::for_machine(&machine);
        }
        self.machine = machine;
    }
}

impl Default for Settings {
    /// C45 steel on the ModuLathe v2 with the first built-in tool library (the
    /// Paulimot 12 mm set), Ra 1.6 µm and ISO 2768-m.
    fn default() -> Self {
        Self {
            material: builtin_material("c45").expect("built-in material"),
            machine: MachineProfile::modulathe_v2(),
            tools: ToolLibrary::builtin().remove(0),
            quality: Quality::default(),
            analysis: AnalysisOptions::default(),
            dialect: None,
            post: PostOptions::default(),
            threads: Vec::new(),
            fits: Vec::new(),
            edges: EdgeFinish::default(),
            overrides: PlanOverrides::default(),
            op2_overrides: PlanOverrides::default(),
            release_unverified: false,
            partial_parting: true,
            part_off_separately: false,
            setup_strategy: SetupStrategy::Auto,
            tailstock: TailstockUse::Off,
            bar_stop: false,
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
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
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
    /// The program is not released: the simulation of the plan, or of the program read
    /// back, found what the findings say.
    #[error("the program is not released, the simulation found: {}", list(.0))]
    NotReleased(Vec<Finding>),
    /// The part has no such setup (a second one is planned only when the part needs it).
    #[error("the part has no setup {0}")]
    NoSetup(u8),
    /// No stops for the scan ([`Job::scan_stops`]).
    #[error(transparent)]
    ScanStops(#[from] scan_stops::StopError),
    /// The job file does not hold together.
    #[error("the job file: {0}")]
    JobFile(String),
    /// The stages are being computed elsewhere ([`Job::set_pending`]).
    #[error("the part is being planned")]
    Pending,
    /// What computed the stages elsewhere stopped without a result.
    #[error("the planner stopped: {0}")]
    Stopped(String),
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

/// Posts `plan`, reads the program back and simulates it, and releases it only when
/// neither the plan nor the program read back has a critical finding, unless
/// `release_unverified` says to write it anyway. A program released that way names
/// every finding in its header and stops with `M00` before its first move.
///
/// # Errors
///
/// [`JobError::NotReleased`] with the critical findings of the plan or, when the plan
/// is clean, of the program read back.
pub fn post_checked(
    plan: &Plan,
    machine: &MachineProfile,
    dialect: Dialect,
    opts: &PostOptions,
    notes: &[String],
    release_unverified: bool,
) -> Result<(Program, CheckReport), JobError> {
    release(plan, release_unverified)?;
    let program = tracing::info_span!("post")
        .in_scope(|| post_with_notes(plan, machine, dialect, opts, notes));
    let readback = tracing::info_span!("readback")
        .in_scope(|| read_back(plan, &program, machine, opts.deviation()));
    if !readback.findings.iter().any(Finding::is_critical) {
        return Ok((program, readback));
    }
    // The program as written is unsafe though the plan was not: refuse it, or post it
    // again with the findings so that its header names them and it stops first.
    let mut flagged = plan.clone();
    flagged.warnings.extend(readback.findings.iter().cloned());
    release(&flagged, release_unverified)?;
    let program = tracing::info_span!("post")
        .in_scope(|| post_with_notes(&flagged, machine, dialect, opts, notes));
    Ok((program, readback))
}

/// Posts setup `number` (1 = `G54`, 2 = `G55`) of `multi` with [`post_checked`], or
/// `None` when it has no such setup. Setup 1 keeps the program number and name of
/// [`Settings::post`]; setup 2 takes the next number and the name with `_OP2`, and is
/// checked against the chuck of the datum transfer (the bored soft jaws). Each setup
/// names its own work offset (ISO 6983-1 `G54` / `G55`).
///
/// # Errors
///
/// Those of [`post_checked`] for that setup.
pub fn post_setup(
    multi: &MultiSetupPlan,
    number: u8,
    settings: &Settings,
    notes: &[String],
) -> Option<Result<(Program, CheckReport), JobError>> {
    let (setup, machine, opts) = match number {
        1 => (
            &multi.op1,
            settings.machine.clone(),
            PostOptions {
                work_offset: Some(multi.op1.work_offset),
                ..settings.post.clone()
            },
        ),
        2 => {
            let op2 = multi.op2.as_ref()?;
            let mut machine = settings.machine.clone();
            if let Some(dt) = &multi.datum_transfer {
                machine.chuck = dt.op2_chuck.clone();
            }
            (
                op2,
                machine,
                PostOptions {
                    program_number: settings.post.program_number + 1,
                    program_name: format!("{}_OP2", settings.post.program_name),
                    work_offset: Some(op2.work_offset),
                    blank: Some(setup2_blank(multi)),
                    ..settings.post.clone()
                },
            )
        }
        _ => return None,
    };
    let notes = setup_notes(multi, notes);
    Some(post_checked(
        &setup.plan,
        &machine,
        settings.dialect(),
        &opts,
        &notes,
        settings.release_unverified,
    ))
}

/// The analysis's `warnings` that still stand for the setups planned: with a second setup
/// the bore that opens at the back is made, so [`BACK_BORE_WARNING`] is dropped (#436).
#[must_use]
pub fn setup_notes(multi: &MultiSetupPlan, warnings: &[String]) -> Vec<String> {
    warnings
        .iter()
        .filter(|w| multi.op2.is_none() || *w != BACK_BORE_WARNING)
        .cloned()
        .collect()
}

/// What setup 2 starts from, as its program header and the app name it: the part of
/// setup 1 turned end for end, gripped as the datum transfer says (issue #273).
#[must_use]
pub fn setup2_blank(multi: &MultiSetupPlan) -> String {
    match &multi.datum_transfer {
        Some(dt) => format!(
            "Blank: setup 1 part flipped, gripped D{:.2} x {:.1} in {}",
            dt.radial_datum_diameter_mm,
            dt.op2_grip_length_mm,
            match dt.jaw_type {
                intuicam_tooling::workholding::JawType::SoftBored { .. } => "bored soft jaws",
                _ => "the jaws",
            }
        ),
        None => "Blank: setup 1 part flipped".to_string(),
    }
}

/// Reads `program` back with the independent reader and simulates what it read
/// against the plan's stock and part.
#[must_use]
/// `deviation` is how far the post may stand off the plan by design
/// ([`PostOptions::deviation`]).
pub fn read_back(
    plan: &Plan,
    program: &Program,
    machine: &MachineProfile,
    deviation: f64,
) -> CheckReport {
    let dialect = match program.dialect {
        Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
        Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
    };
    let table: Vec<ToolTableEntry> = program
        .tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect();
    let mut report = intuicam_nc::check(plan, &program.text, dialect, machine, &table, deviation);
    if let Ok(nc) = intuicam_nc::read(&program.text, dialect) {
        let limits = intuicam_nc::check_limits(&nc, machine, None);
        for f in limits.findings {
            // Avoid duplicating a stroke finding already emitted by `intuicam_nc::check`.
            let dup_stroke = f.message.contains("the slide strokes")
                && report
                    .findings
                    .iter()
                    .any(|g| g.message.contains("the slide strokes"));
            if !dup_stroke && !report.findings.contains(&f) {
                report.findings.push(f);
            }
        }
    }
    report
}

/// One line on what the edge finish did, for the plan's findings and the program's
/// header: `edges: 4 broken 0.2 × 45° (ISO 13715 −0.1 / −0.3); chamfer 0.5 × 45° on Ø20; roundover R1 on Ø30`.
fn edge_summary(f: &FinishedProfile, finish: &EdgeFinish) -> Option<String> {
    use intuicam_analysis::edges::EdgeAction;
    let broken = f
        .changes
        .iter()
        .filter(|c| c.action == EdgeAction::Broken)
        .count();
    let mut parts = Vec::new();
    if broken > 0 {
        parts.push(format!(
            "{broken} sharp edge(s) broken {} × 45° (ISO 13715 {})",
            finish.break_size,
            finish.edge_note()
        ));
    }
    for c in f
        .changes
        .iter()
        .filter(|c| c.action == EdgeAction::Chamfered)
    {
        parts.push(format!(
            "chamfer {:.2} × 45° on the Ø{:.3} edge at z {:.3}",
            c.size,
            c.corner.diameter(),
            c.corner.z
        ));
    }
    for c in f.changes.iter().filter(|c| c.action == EdgeAction::Rounded) {
        parts.push(format!(
            "roundover R{:.2} on the Ø{:.3} edge at z {:.3}",
            c.radius,
            c.corner.diameter(),
            c.corner.z
        ));
    }
    (!parts.is_empty()).then(|| format!("edges: {}", parts.join("; ")))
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
    EdgeFinish,
    PlanOverrides,
    bool,
    TailstockUse,
    bool,
);
/// The plan's inputs, the setup strategy, the second setup's edits and the stock form.
type SetupsKey = (
    PlanKey,
    SetupStrategy,
    PlanOverrides,
    intuicam_tooling::workholding::StockForm,
);
type PostKey = (Dialect, PostOptions, MachineProfile, bool);
/// Each setup's posted program, setup 1 first.
type SetupPrograms = Vec<Result<Posted, JobError>>;

/// A posted program and what reading it back found.
#[derive(Debug, Clone)]
struct Posted {
    program: Program,
    readback: CheckReport,
}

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
    exact_faces: Vec<ExactFace>,
    callouts: Vec<ToleranceCallout>,
    gdt: GeometricSpecification,
    /// The file the part was read from.
    original: Option<Arc<record::Original>>,
    /// The part as it was opened or last saved, with what other programs wrote into it.
    package: Option<Arc<intui_package::Package>>,
    analysis: Option<Cached<AnalysisKey, PartAnalysis>>,
    plan: Option<Cached<PlanKey, Plan>>,
    setups: Option<Cached<SetupsKey, MultiSetupPlan>>,
    program: Option<Cached<PostKey, Posted>>,
    setup_programs: Option<Cached<(SetupsKey, PostKey), SetupPrograms>>,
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
        self.exact_faces.clear();
        // it names faces of the part before
        self.gdt = GeometricSpecification::default();
        self.original = None;
        self.package = None;
        self.analysis = None;
        self.plan = None;
        self.setups = None;
        self.setup_programs = None;
        self.program = None;
    }

    /// Loads a part with the exact analytic faces of its B-rep (same frame as the mesh);
    /// the analysis builds the turning profile from them where they give a complete
    /// section ([`intuicam_analysis::analyze_with_faces`]).
    pub fn set_part_with_faces(
        &mut self,
        name: impl Into<String>,
        mesh: TriMesh,
        faces: Vec<ExactFace>,
    ) {
        self.set_part(name, mesh);
        self.exact_faces = faces;
    }

    /// Sets the ISO 286 callouts read from the model's PMI (kept in the project file;
    /// they do not change any stage by themselves).
    pub fn set_callouts(&mut self, callouts: Vec<ToleranceCallout>) {
        self.callouts = callouts;
    }

    /// Sets the geometrical tolerances and datums read from the model's PMI (kept in the
    /// project file); [`Job::compare_scan`] judges them.
    pub fn set_gdt(&mut self, gdt: GeometricSpecification) {
        self.gdt = gdt;
    }

    /// The model's geometrical tolerances and datums.
    #[must_use]
    pub fn gdt(&self) -> &GeometricSpecification {
        &self.gdt
    }

    /// The part's exact faces, empty for a mesh-only part.
    #[must_use]
    pub fn exact_faces(&self) -> &[ExactFace] {
        &self.exact_faces
    }

    /// The model's tolerance callouts.
    #[must_use]
    pub fn callouts(&self) -> &[ToleranceCallout] {
        &self.callouts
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
        let key = self.analysis_key();
        if self.analysis.as_ref().is_none_or(|c| c.key != key) {
            let part = self.part.as_ref().ok_or(JobError::NoPart)?;
            self.runs.analysis += 1;
            let value = tracing::info_span!("analysis")
                .in_scope(|| analyze_with_faces(part, &self.exact_faces, &key.1, &key.0))
                .map_err(JobError::from);
            self.analysis = Some(Cached { key, value });
            self.plan = None;
            self.setups = None;
            self.setup_programs = None;
        }
        self.analysis
            .as_ref()
            .expect("set above")
            .value
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The analysed profile with its edges finished as [`Settings::edges`] asks: what
    /// is planned. Once a plan for these edges found that no drill opens the bore, the
    /// bore is left as modelled ([`finish_outer_edges`]), as that plan was made.
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`].
    pub fn finished(&mut self) -> Result<FinishedProfile, JobError> {
        let edges = self.settings.edges.clone();
        let bore_unmade = self
            .plan
            .as_ref()
            .is_some_and(|c| c.key.6 == edges && c.value.as_ref().is_ok_and(|p| p.bore_unmade));
        let profile = &self.analysis()?.profile;
        Ok(if bore_unmade {
            finish_outer_edges(profile, &edges)
        } else {
            finish_edges(profile, &edges)
        })
    }

    /// The plan, recomputed if the analysis or material, machine, tools, quality,
    /// threads, fits or edge finish changed. It is made for the profile with its edges
    /// finished ([`Job::finished`]); what the finish could not do as asked is reported
    /// among the plan's findings.
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`] and of the planner.
    pub fn plan(&mut self) -> Result<&Plan, JobError> {
        self.analysis()?;
        let key = self.plan_key();
        if self.plan.as_ref().is_none_or(|c| c.key != key) {
            let a = self
                .analysis
                .as_ref()
                .and_then(|c| c.value.as_ref().ok())
                .expect("analysed above");
            self.runs.plan += 1;
            let _span = tracing::info_span!("plan").entered();
            let fits = resolve_fits(&key.5, a);
            let plan_for = |finished: &FinishedProfile| {
                let features = recognize_features(&finished.profile);
                plan_setup(
                    &PlanRequest {
                        profile: &finished.profile,
                        features: &features,
                        stock: &a.stock,
                        material: &key.0,
                        machine: &key.1,
                        tools: &key.2,
                        quality: key.3,
                        fits: &fits,
                        threads: &key.4,
                    },
                    &SetupPlanOptions {
                        stock_form: self.settings.analysis.stock.form,
                        overrides: key.7.clone(),
                        partial_parting: key.8,
                        tailstock: key.9,
                        ..SetupPlanOptions::default()
                    },
                )
            };
            let mut finished = finish_edges(&a.profile, &key.6);
            let mut value = plan_for(&finished);
            // no drill opens the bore: its mouth's edges are not made, so they are not
            // broken either (issue #213); planned again with the bore as modelled
            if value.as_ref().is_ok_and(|p| p.bore_unmade)
                && finished.profile.inner != a.profile.inner
            {
                finished = finish_outer_edges(&a.profile, &key.6);
                value = plan_for(&finished);
            }
            let value = value
                .map(|mut p| {
                    if let Some(summary) = edge_summary(&finished, &key.6) {
                        p.warnings.push(Finding::info(summary));
                    }
                    p.warnings
                        .extend(finished.notes.iter().map(|n| Finding::quality(n.clone())));
                    if key.10 {
                        p.pull_bar_to_stop(&key.1, &key.2);
                    }
                    p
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

    /// Plans one or two setups (`G54` -> flipped `G55`) with carried in-process stock,
    /// bored soft jaws, and EN 1550 / VDI 3106 workholding evaluation.
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`] and of [`plan_multi_setup_finished`].
    pub fn multi_setup_plan(
        &mut self,
        options: MultiSetupOptions,
    ) -> Result<MultiSetupPlan, JobError> {
        self.analysis()?;
        let a = self
            .analysis
            .as_ref()
            .and_then(|c| c.value.as_ref().ok())
            .expect("analysed above");
        let s = &self.settings;
        let opts = MultiSetupOptions {
            stock_form: if matches!(
                options.stock_form,
                intuicam_tooling::workholding::StockForm::RoundBar
            ) {
                s.analysis.stock.form
            } else {
                options.stock_form
            },
            partial_parting: options.partial_parting && s.partial_parting,
            tailstock: if options.tailstock.wanted() {
                options.tailstock
            } else {
                s.tailstock
            },
            ..options
        };
        let fits = resolve_fits(&s.fits, a);
        // the profile with its edges finished, as Job::plan plans it; the second setup
        // finishes the back face's edges, which the first leaves to parting off
        let plan_for = |finished: &FinishedProfile| {
            let features = recognize_features(&finished.profile);
            plan_multi_setup_finished(
                &PlanRequest {
                    profile: &finished.profile,
                    features: &features,
                    stock: &a.stock,
                    material: &s.material,
                    machine: &s.machine,
                    tools: &s.tools,
                    quality: s.quality,
                    fits: &fits,
                    threads: &s.threads,
                },
                &opts,
                &s.overrides,
                &s.op2_overrides,
                Some(&s.edges),
            )
        };
        let mut finished = finish_edges(&a.profile, &s.edges);
        let mut value = plan_for(&finished);
        // no drill opens the bore: its mouth is planned as modelled, as in Job::plan
        if value.as_ref().is_ok_and(|m| m.op1.plan.bore_unmade)
            && finished.profile.inner != a.profile.inner
        {
            finished = finish_outer_edges(&a.profile, &s.edges);
            value = plan_for(&finished);
        }
        value
            .map(|mut m| {
                let p = &mut m.op1.plan;
                if let Some(summary) = edge_summary(&finished, &s.edges) {
                    p.warnings.push(Finding::info(summary));
                }
                // the back face's edges are setup 2's when there is one
                let two = m.op2.is_some();
                p.warnings.extend(
                    finished
                        .notes
                        .iter()
                        // the edges of the back face and its bore, broken or asked for,
                        // are setup 2's
                        .filter(|n| !(two && n.contains("in a second setup")))
                        .map(|n| Finding::quality(n.clone())),
                );
                if s.bar_stop {
                    p.pull_bar_to_stop(&s.machine, &s.tools);
                }
                m
            })
            .map_err(JobError::from)
    }

    /// [`Job::multi_setup_plan`] with [`Settings::setup_strategy`], kept until the plan's
    /// inputs, the setup strategy, the second setup's edits ([`Settings::op2_overrides`])
    /// or the stock form change, so that a front end can ask for it on every frame.
    ///
    /// # Errors
    ///
    /// Those of [`Job::multi_setup_plan`].
    pub fn setups(&mut self) -> Result<&MultiSetupPlan, JobError> {
        self.analysis()?;
        let key = self.setups_key();
        if self.setups.as_ref().is_none_or(|c| c.key != key) {
            let value = self.multi_setup_plan(MultiSetupOptions {
                strategy: self.settings.setup_strategy,
                ..MultiSetupOptions::default()
            });
            self.setups = Some(Cached { key, value });
            self.setup_programs = None;
        }
        self.setups
            .as_ref()
            .expect("set above")
            .value
            .as_ref()
            .map_err(Clone::clone)
    }

    fn analysis_key(&self) -> AnalysisKey {
        (
            self.settings.analysis.clone(),
            self.settings.machine.chuck.clone(),
        )
    }

    fn plan_key(&self) -> PlanKey {
        let s = &self.settings;
        (
            s.material.clone(),
            s.machine.clone(),
            s.tools.clone(),
            s.quality,
            s.threads.clone(),
            s.fits.clone(),
            s.edges.clone(),
            s.overrides.clone(),
            s.partial_parting,
            s.tailstock,
            s.bar_stop,
        )
    }

    fn setups_key(&self) -> SetupsKey {
        let s = &self.settings;
        (
            self.plan_key(),
            s.setup_strategy,
            s.op2_overrides.clone(),
            s.analysis.stock.form,
        )
    }

    fn post_key(&self) -> PostKey {
        (
            self.settings.dialect(),
            self.settings.post.clone(),
            self.settings.machine.clone(),
            self.settings.release_unverified,
        )
    }

    /// Whether the part is made in two setups ([`Job::setups`] has a second one): then
    /// the programs to run are [`Job::setup_program`] 1 and 2, and [`Job::plan`] /
    /// [`Job::program`] are the part made in one setup only.
    #[must_use]
    pub fn has_second_setup(&mut self) -> bool {
        self.setups().is_ok_and(|m| m.op2.is_some())
    }

    /// The program of setup `number` (1 = `G54`, 2 = `G55`) of [`Job::setups`], posted
    /// as [`post_setup`] posts it (the CLI's `--multi-setup` does the same) and
    /// re-posted if the setups or the post settings changed. Each program is read back
    /// and simulated ([`post_checked`]) and released on its own.
    ///
    /// # Errors
    ///
    /// Those of [`Job::setups`], [`JobError::NoSetup`] for a setup that is not
    /// planned, and [`JobError::NotReleased`] as for [`Job::program`].
    pub fn setup_program(&mut self, number: u8) -> Result<&Program, JobError> {
        self.setup_posted(number).map(|p| &p.program)
    }

    /// What reading [`Job::setup_program`] back and simulating it found.
    ///
    /// # Errors
    ///
    /// Those of [`Job::setup_program`].
    pub fn setup_readback(&mut self, number: u8) -> Result<&CheckReport, JobError> {
        self.setup_posted(number).map(|p| &p.readback)
    }

    fn setup_posted(&mut self, number: u8) -> Result<&Posted, JobError> {
        self.setups()?;
        let key = (self.setups_key(), self.post_key());
        if self.setup_programs.as_ref().is_none_or(|c| c.key != key) {
            let multi = self
                .setups
                .as_ref()
                .and_then(|c| c.value.as_ref().ok())
                .expect("planned above");
            let notes = self
                .analysis
                .as_ref()
                .and_then(|c| c.value.as_ref().ok())
                .map(|a| a.warnings.clone())
                .unwrap_or_default();
            let value = [1, 2]
                .into_iter()
                .filter_map(|n| {
                    post_setup(multi, n, &self.settings, &notes)
                        .map(|r| r.map(|(program, readback)| Posted { program, readback }))
                })
                .collect::<Vec<_>>();
            self.runs.post += u32::try_from(value.len()).unwrap_or(0);
            self.setup_programs = Some(Cached {
                key,
                value: Ok(value),
            });
        }
        self.setup_programs
            .as_ref()
            .expect("set above")
            .value
            .as_ref()
            .expect("posted above")
            .get(usize::from(number).wrapping_sub(1))
            .ok_or(JobError::NoSetup(number))?
            .as_ref()
            .map_err(Clone::clone)
    }

    /// Exports the job's workingsteps as ISO 14649-12:2005(E) / -121:2005(E) STEP-NC
    /// ([`StepNcProject`]) for single-setup (`None`) or multi-setup (`Some(options)`).
    ///
    /// # Errors
    ///
    /// Those of [`Job::plan`] or [`Job::multi_setup_plan`].
    pub fn step_nc(
        &mut self,
        options: Option<MultiSetupOptions>,
    ) -> Result<StepNcProject, JobError> {
        match options {
            Some(opts) => {
                let multi = self.multi_setup_plan(opts)?;
                self.step_nc_of(&multi)
            }
            None => {
                let plan = self.plan()?.clone();
                self.with_step_nc_part(|name, part| StepNcProject::from_plan(name, &plan, part))
            }
        }
    }

    /// As [`Job::step_nc`], for a plan this job has already made
    /// ([`Job::multi_setup_plan`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`].
    pub fn step_nc_of(&mut self, multi: &MultiSetupPlan) -> Result<StepNcProject, JobError> {
        self.with_step_nc_part(|name, part| StepNcProject::from_multi_setup(name, multi, part))
    }

    fn with_step_nc_part(
        &mut self,
        make: impl FnOnce(&str, &StepNcPart<'_>) -> StepNcProject,
    ) -> Result<StepNcProject, JobError> {
        let a = self.analysis()?.clone();
        let s = &self.settings;
        let name = if self.part_name.is_empty() {
            "INTUICAM_PART"
        } else {
            self.part_name.as_str()
        };
        Ok(make(
            name,
            &StepNcPart {
                profile: &a.profile,
                material: &s.material,
                quality: s.quality,
                fits: &resolve_fits(&s.fits, &a),
                tools: &s.tools,
            },
        ))
    }

    /// The G-code program, re-posted if the plan, the dialect or the post options
    /// changed. Every program is read back by an independent reader and simulated
    /// before it is returned ([`post_checked`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::plan`], and [`JobError::NotReleased`] when the simulation of the
    /// plan or of the program read back found something critical and
    /// [`Settings::release_unverified`] is off.
    pub fn program(&mut self) -> Result<&Program, JobError> {
        self.posted().map(|p| &p.program)
    }

    /// What reading the posted program back and simulating it found: the program as
    /// written, not the plan it came from (see [`intuicam_nc::check`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::program`].
    pub fn readback(&mut self) -> Result<&CheckReport, JobError> {
        self.posted().map(|p| &p.readback)
    }

    /// Checks every smooth diameter, groove, shoulder position, and overall length on the
    /// simulated finished part against ISO 286 / ISO 2768 limits using ISO 14253-1
    /// decision rules ([`verify_plan_dimensions`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::plan`].
    pub fn dimensions(&mut self, options: DimensionOptions) -> Result<DimensionalReport, JobError> {
        self.plan()?;
        let a = self
            .analysis
            .as_ref()
            .and_then(|c| c.value.as_ref().ok())
            .expect("analysed above");
        let p = self
            .plan
            .as_ref()
            .and_then(|c| c.value.as_ref().ok())
            .expect("planned above");
        let fits = resolve_fits(&self.settings.fits, a);
        Ok(verify_plan_dimensions(
            p,
            &a.all_features(),
            &fits,
            self.settings.quality,
            options,
        ))
    }

    /// Compares a measured profile of the finished part (IntuiSCAN, [`scan`]) with the
    /// planned one: the outer contour with its edges finished ([`Job::finished`]), in the
    /// setup frame of [`Job::plan`] (work zero on the finished front face, ISO 841 `z`),
    /// and each outside diameter with its tolerance, and the model's geometrical tolerances
    /// ([`gdt`]).
    ///
    /// Only reports: nothing here changes an offset, the plan or the program.
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`].
    pub fn compare_scan(
        &mut self,
        measured: &scan::MeasuredProfile,
    ) -> Result<scan::ScanReport, JobError> {
        let thread_zones: Vec<_> = self.thread_zones()?.into_iter().flatten().collect();
        let planned = self.finished()?.profile;
        let a = self.analysis()?.clone();
        let fits = resolve_fits(&self.settings.fits, &a);
        let mut report = scan::compare(
            measured,
            &planned,
            &a.all_features(),
            &fits,
            &thread_zones,
            self.settings.quality,
        );
        report.datums = gdt::datums(&self.gdt, a.exact.as_ref(), &planned);
        report.geometry = gdt::evaluate(
            &self.gdt,
            a.exact.as_ref(),
            &planned,
            &report.stations,
            measured.guideway_known(),
        );
        Ok(report)
    }

    /// Where the scanner's carriage has to stop so that [`Job::compare_scan`] can judge the
    /// model's form and run-out tolerances ([`scan_stops`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`], and [`JobError::ScanStops`] for a spindle speed that
    /// cannot show the form.
    pub fn scan_stops(
        &mut self,
        options: scan_stops::StopOptions,
    ) -> Result<scan_stops::ScanStops, JobError> {
        let thread_zones: Vec<_> = self.thread_zones()?.into_iter().flatten().collect();
        let planned = self.finished()?.profile;
        let exact = self.analysis()?.exact.clone();
        Ok(scan_stops::plan(
            &self.gdt,
            exact.as_ref(),
            &planned,
            &thread_zones,
            options,
        )?)
    }

    /// Where each of the requested threads is on the finished part, as `[z_back, z_front,
    /// r_min, r_max]`; `None` when the part has no cylinder for it. Unlike
    /// [`Plan::thread_zones`] it does not depend on whether the thread could be planned: a
    /// drawing's thread stays one when no tool cuts it.
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`].
    pub fn thread_zones(&mut self) -> Result<Vec<Option<[f64; 4]>>, JobError> {
        let threads = self.settings.threads.clone();
        let features = self.analysis()?.all_features();
        Ok(threads
            .iter()
            .map(|t| {
                let p = intuicam_cam::thread::place(t, &features).ok()?;
                let (crest, root) = t.thread.cut_diameters();
                let r = [0.5 * crest, 0.5 * root, p.model_radius];
                let back = t.length.map_or(p.back, |l| p.back.max(p.front - l));
                Some([
                    back,
                    p.front,
                    r.into_iter().fold(f64::INFINITY, f64::min),
                    r.into_iter().fold(0.0, f64::max),
                ])
            })
            .collect())
    }

    /// The part's sizes with their limits: what an inspection of the
    /// finished part has to look at ([`intuicam_cam::dimension_characteristics`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::analysis`].
    pub fn characteristics(&mut self) -> Result<Vec<Characteristic>, JobError> {
        let thread_zones: Vec<_> = self.thread_zones()?.into_iter().flatten().collect();
        let a = self.analysis()?.clone();
        let fits = resolve_fits(&self.settings.fits, &a);
        Ok(intuicam_cam::dimension_characteristics(
            &a.all_features(),
            a.profile.length,
            &fits,
            &thread_zones,
            self.settings.quality,
        ))
    }

    fn posted(&mut self) -> Result<&Posted, JobError> {
        self.plan()?;
        let key = self.post_key();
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
            let value = post_checked(p, &key.2, key.0, &key.1, &notes, key.3)
                .map(|(program, readback)| Posted { program, readback });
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
            exact_faces: self.exact_faces.clone(),
            callouts: self.callouts.clone(),
            gdt: self.gdt.clone(),
        }
    }

    /// A job from a saved project.
    #[must_use]
    pub fn from_project(p: Project) -> Self {
        let mut job = Self::new(p.settings);
        if let Some(m) = p.part {
            job.set_part_with_faces(p.part_name, m, p.exact_faces);
        }
        job.callouts = p.callouts;
        job.gdt = p.gdt;
        job
    }
}

/// A saved job: the settings and the part's mesh (so a project opens without the CAD
/// file it was made from).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// File format version ([`FORMAT_VERSION`]).
    pub format: u32,
    /// The part's name (its file name, usually).
    pub part_name: String,
    /// The part, in its model coordinates (mm).
    pub part: Option<TriMesh>,
    /// The settings.
    pub settings: Settings,
    /// The part's exact analytic faces.
    pub exact_faces: Vec<ExactFace>,
    /// ISO 286 callouts from the model's PMI. Not yet
    /// linked to faces.
    pub callouts: Vec<ToleranceCallout>,
    /// Geometrical tolerances and datums from the model's PMI.
    pub gdt: GeometricSpecification,
}

/// Why a project could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// Not a project file.
    #[error("not an IntuiCAM project: {0}")]
    Json(#[from] serde_json::Error),
    /// Written in another format than [`FORMAT_VERSION`].
    #[error("the project was written by another version of IntuiCAM (format {0}, this one reads format {FORMAT_VERSION}): make it again from the CAD file")]
    Format(u32),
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
        // the format first: another one may have other fields
        #[derive(Deserialize)]
        struct Head {
            format: u32,
        }
        let head: Head = serde_json::from_str(text)?;
        if head.format != FORMAT_VERSION {
            return Err(ProjectError::Format(head.format));
        }
        Ok(serde_json::from_str(text)?)
    }
}

/// The fits with the axial ranges of the faces their PMI callouts name, from the exact
/// section of the analysis (see [`FitRequest::resolved`]).
fn resolve_fits(fits: &[FitRequest], a: &intuicam_analysis::PartAnalysis) -> Vec<FitRequest> {
    fits.iter().map(|f| f.resolved(a.exact.as_ref())).collect()
}
