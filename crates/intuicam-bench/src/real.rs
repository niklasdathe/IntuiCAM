//! Real turned parts through the whole workflow (issue #184, P5): the files named in
//! `tests/reference/parts/parts.json`, fetched by `scripts/fetch_real_parts.py` and never
//! kept in this repository.
//!
//! What is true of a part comes from another program: Open CASCADE measured the volume,
//! diameter and length of every file (`tests/reference/parts/measure_occt.py`). The section
//! read by our analysis must give those numbers before it is used to judge the plan and
//! the posted program, with the same checks the generated parts get ([`crate::case`]).
//!
//! A real part need not be one the chosen machine and tools can make. Each run therefore
//! ends in one [`Outcome`], and the manifest records the outcome of every part today with
//! the reason: a part that gets worse fails the run, and so does one that got better until
//! the manifest says so.

use std::path::Path;

use intuicam_analysis::exact::ARC_SAGITTA;
use intuicam_analysis::PartAnalysis;
use intuicam_cam::multi_setup::SetupPlan;
use intuicam_cam::Severity;
use intuicam_geom::lathe::{revolved_volume, Zr};
use intuicam_project::{Job, Settings};
use intuicam_tooling::{MachineProfile, ToolLibrary};
use serde::{Deserialize, Serialize};

use crate::case::{
    judge_plan, CaseReport, CaseRun, GOUGE_DEPTH, GOUGE_LIMIT, RAPID_LIMIT, VOLUME_TOLERANCE,
};
use crate::check::{CheckResult, Status};
use crate::generate::{GeneratedPart, TrueFeature};

/// The manifest shipped with the repository.
pub const BUILTIN: &str = include_str!("../../../tests/reference/parts/parts.json");
/// How far diameter and length may be from Open CASCADE's (mm).
const SIZE_TOLERANCE: f64 = 0.01;
/// Share of the surface that must turn about the axis for the part's volume to be that of
/// its section: below it flats, cross holes or slots take material a lathe leaves.
const FULLY_ROUND: f64 = 0.99999;
/// Material (mm²) two setups may leave outside the finished section: corners the nose
/// radius cannot reach. No closed form over both setups, so a regression limit.
const TWO_SETUP_LEFTOVER: f64 = 1.0;
/// Checks that a plan may miss when it says itself that material is left.
const DECLARABLE: [&str; 3] = ["leftover", "removal", "finish"];
/// Checks of how well a part is made, not of whether it is: they are recorded with the
/// part ([`Expected::failing`]) but do not make its outcome worse.
const MERITS: [&str; 1] = ["order-changes"];

/// A check's name without the number of the setup it judges.
fn base(name: &str) -> &str {
    name.strip_suffix("-1")
        .or_else(|| name.strip_suffix("-2"))
        .unwrap_or(name)
}

/// Where files come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// What it is.
    pub title: String,
    /// Git repository.
    pub repository: String,
    /// The commit the files are taken from.
    pub commit: String,
    /// Licence of the files.
    pub licence: String,
    /// Where that licence is stated.
    pub licence_source: String,
}

/// What Open CASCADE measured on a file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    /// Volume (mm³).
    pub volume: f64,
    /// Largest diameter about the axis (mm).
    pub diameter: f64,
    /// Length along the axis (mm).
    pub length: f64,
    /// Share of the surface that turns about the axis (planes across it included).
    pub round: f64,
    /// Faces.
    pub faces: usize,
}

/// How a part fares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Programmed, and every check of the part passes.
    Made,
    /// Programmed and every check passes, but the plan says that something is left.
    Partly,
    /// Refused with a message, no program.
    Refused,
    /// A check fails.
    Failed,
}

impl Outcome {
    /// Every outcome, best first.
    pub const ALL: [Self; 4] = [Self::Made, Self::Partly, Self::Refused, Self::Failed];

    /// Display name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Made => "made",
            Self::Partly => "partly made",
            Self::Refused => "refused",
            Self::Failed => "check failed",
        }
    }
}

/// What a part does today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    /// Its outcome.
    pub outcome: Outcome,
    /// Tools it needs beyond the set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra: Vec<String>,
    /// The checks that fail.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<String>,
    /// Why, for every outcome but [`Outcome::Made`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// One file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealPart {
    /// Short name; the file is fetched as `<id>.step`.
    pub id: String,
    /// What it is.
    pub title: String,
    /// Key of its [`Source`].
    pub source: String,
    /// Path in the source's repository.
    pub path: String,
    /// SHA-256 of the file.
    pub sha256: String,
    /// What Open CASCADE measured.
    pub occt: Measured,
    /// Diameter of the bar (mm) where the plan asks for a thicker one than the smallest that
    /// holds the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<f64>,
    /// What the part does today.
    pub expect: Expected,
}

/// The manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealParts {
    /// Format version.
    pub version: u32,
    /// Machine profile id every part is planned for.
    pub machine: String,
    /// Tool library id.
    pub tools: String,
    /// Where the files come from.
    pub sources: std::collections::BTreeMap<String, Source>,
    /// The files.
    pub parts: Vec<RealPart>,
}

impl RealParts {
    /// The manifest shipped with the repository.
    ///
    /// # Panics
    ///
    /// When the shipped manifest is broken (a test catches that).
    #[must_use]
    pub fn builtin() -> Self {
        serde_json::from_str(BUILTIN).expect("the shipped real-part manifest parses")
    }

    /// The settings every part is run with.
    ///
    /// # Panics
    ///
    /// When the manifest names an unknown machine or library (a test catches that).
    #[must_use]
    pub fn settings(&self) -> Settings {
        Settings {
            machine: MachineProfile::builtin()
                .into_iter()
                .find(|m| m.id == self.machine)
                .expect("a built-in machine"),
            tools: ToolLibrary::builtin_by_id(&self.tools).expect("a built-in library"),
            ..Settings::default()
        }
    }
}

/// A real part's run.
#[derive(Debug, Clone)]
pub struct RealRun {
    /// The part's id.
    pub id: String,
    /// How it ended.
    pub outcome: Outcome,
    /// Tools added to the set because the plan asked for them
    /// ([`intuicam_cam::Plan::missing_tool`]).
    pub extra: Vec<String>,
    /// Why, when it is not [`Outcome::Made`]: the refusal, what is left, or the failed
    /// checks.
    pub notes: Vec<String>,
    /// What the analysis says about the part: details no turning tool makes.
    pub read_notes: Vec<String>,
    /// Setups planned.
    pub setups: usize,
    /// The case: section, plan and checks.
    pub case: CaseRun,
}

impl RealRun {
    /// Names of the failed checks.
    #[must_use]
    pub fn failing(&self) -> Vec<String> {
        self.case
            .report
            .checks
            .iter()
            .filter(|c| c.status == Status::Fail)
            .map(|c| c.name.clone())
            .collect()
    }

    /// What differs from what the manifest expects, if anything.
    #[must_use]
    pub fn surprise(&self, expect: &Expected) -> Option<String> {
        let (now, was) = (self.failing(), &expect.failing);
        let same = self.outcome == expect.outcome && now == *was && self.extra == expect.extra;
        (!same).then(|| {
            format!(
                "{}: {} {now:?} with extra tools {:?}, the manifest says {} {was:?} with {:?}: {}",
                self.id,
                self.outcome.label(),
                self.extra,
                expect.outcome.label(),
                expect.extra,
                self.notes.join("; ")
            )
        })
    }
}

/// The part as our analysis reads it, in the form the checks of generated parts take.
fn as_read(a: &PartAnalysis, volume: f64) -> GeneratedPart {
    let p = &a.profile;
    GeneratedPart {
        seed: 0,
        outer: p.outer.clone(),
        inner: p.inner.clone(),
        through_bore: p.through_bore,
        length: p.length,
        max_diameter: 2.0 * p.max_radius,
        section: p.finished_section(),
        volume,
        features: a
            .features
            .iter()
            .map(|f| TrueFeature {
                kind: f.kind,
                side: f.side,
                z_front: f.z_front,
                z_back: f.z_back,
                d_min: f.d_front.min(f.d_back),
                d_max: f.d_front.max(f.d_back),
                size: f.depth,
            })
            .collect(),
        thread: None,
        unmakeable: None,
    }
}

/// How far the volume of `section` may be from a true volume of `volume` mm³: the bench's
/// relative limit, or on small parts what drawing arcs as chords can change. A chord lies
/// up to [`ARC_SAGITTA`] inside its arc, so the solid changes by less than that depth over
/// its whole surface (Pappus: `2π·r̄·s` for a segment of length `s`).
fn volume_limit(section: &[Zr], volume: f64) -> f64 {
    let surface: f64 = section
        .iter()
        .zip(section.iter().cycle().skip(1))
        .map(|(a, b)| std::f64::consts::PI * (a.r + b.r) * a.distance(*b))
        .sum();
    (VOLUME_TOLERANCE * volume).max(ARC_SAGITTA * surface)
}

/// Runs the file `step` of `part`.
#[must_use]
pub fn run(part: &RealPart, step: &[u8], settings: &Settings) -> RealRun {
    const OCCT: &str = "Open CASCADE's measure of the same file (tests/reference/parts/)";
    let mut report = CaseReport {
        seed: 0,
        part: format!(
            "{}: Ø{:.1} × {:.1}, {} faces",
            part.title, part.occt.diameter, part.occt.length, part.occt.faces
        ),
        tilted: false,
        operations: Vec::new(),
        cycle_time_s: None,
        process: None,
        checks: Vec::new(),
    };
    let empty = GeneratedPart {
        seed: 0,
        outer: Vec::new(),
        inner: Vec::new(),
        through_bore: false,
        length: part.occt.length,
        max_diameter: part.occt.diameter,
        section: Vec::new(),
        volume: part.occt.volume,
        features: Vec::new(),
        thread: None,
        unmakeable: None,
    };
    let case = |truth: &GeneratedPart, report: &CaseReport| CaseRun {
        part: truth.clone(),
        step: None,
        analysis: None,
        plan: None,
        readbacks: Vec::new(),
        report: report.clone(),
    };
    let extra = std::cell::RefCell::new(Vec::new());
    let ended = |outcome, notes, setups, case: CaseRun| RealRun {
        id: part.id.clone(),
        outcome,
        extra: extra.borrow().clone(),
        notes,
        read_notes: case
            .analysis
            .as_ref()
            .map(|a| a.warnings.clone())
            .unwrap_or_default(),
        setups,
        case,
    };

    // 1. the file
    let model = match intuicam_io::read_model(&format!("{}.step", part.id), step) {
        Ok(m) => m,
        Err(e) => {
            return ended(
                Outcome::Refused,
                vec![format!("file: {e}")],
                0,
                case(&empty, &report),
            )
        }
    };
    report.checks.push(CheckResult::outcome(
        "step-read",
        OCCT,
        model.bodies.len() == 1 && model.warnings.is_empty(),
        format!("{} bodies, {:?}", model.bodies.len(), model.warnings),
    ));

    // 2. the section
    let mut settings = settings.clone();
    settings.analysis.stock.diameter = part.bar.or(settings.analysis.stock.diameter);
    let mut job = Job::new(settings);
    job.set_part_with_faces(part.id.clone(), model.merged(), model.faces.clone());
    // the end that leaves less open, as a new part is opened with it
    job.turn_to_better_end();
    let analysis = match job.analysis() {
        Ok(a) => a.clone(),
        Err(e) => {
            return ended(
                Outcome::Refused,
                vec![format!("analysis: {e}")],
                0,
                case(&empty, &report),
            )
        }
    };
    let truth = as_read(&analysis, part.occt.volume);
    report.checks.push(CheckResult::measured(
        "size",
        OCCT,
        (truth.length - part.occt.length)
            .abs()
            .max((truth.max_diameter - part.occt.diameter).abs()),
        SIZE_TOLERANCE,
        format!(
            "Ø{:.3} × {:.3} against Ø{:.3} × {:.3}",
            truth.max_diameter, truth.length, part.occt.diameter, part.occt.length
        ),
    ));
    let v = revolved_volume(&truth.section);
    let v_limit = volume_limit(&truth.section, part.occt.volume);
    report.checks.push(if part.occt.round >= FULLY_ROUND {
        CheckResult::measured(
            "volume",
            OCCT,
            (v - part.occt.volume).abs(),
            v_limit,
            format!("{v:.4} mm³ against {:.4} mm³", part.occt.volume),
        )
    } else {
        // flats and cross holes are left to a mill: the turned part holds them
        CheckResult::outcome(
            "volume",
            OCCT,
            v >= part.occt.volume - v_limit,
            format!(
                "turned blank {v:.4} mm³ around a part of {:.4} mm³",
                part.occt.volume
            ),
        )
    });
    let mut run = case(&truth, &report);
    run.analysis = Some(analysis);

    // a hole the set has no tool for: with the tool the plan asks for
    while let Some(t) = job.plan().ok().and_then(|p| p.missing_tool) {
        let tools = job.settings.tools.with_missing(t);
        if tools == job.settings.tools {
            break;
        }
        job.settings.tools = tools;
        extra.borrow_mut().push(t.to_string());
    }

    // 3. plan, program and process
    let two = job.has_second_setup();
    let (mut run, warnings, setups) = if two {
        judge_setups(&mut job, run, report)
    } else {
        if let Err(e) = job.plan() {
            return ended(Outcome::Refused, vec![format!("plan: {e}")], 0, run);
        }
        let run = judge_plan(&mut job, truth, run, report, false);
        let w = run
            .plan
            .as_ref()
            .map(|p| p.warnings.clone())
            .unwrap_or_default();
        (run, w, 1)
    };
    let of = |s: Severity| -> Vec<String> {
        let mut said: Vec<String> = Vec::new();
        for w in warnings.iter().filter(|w| w.severity == s) {
            if !said.contains(&w.message) {
                said.push(w.message.clone());
            }
        }
        said
    };
    let (critical, left) = (of(Severity::Critical), of(Severity::Incomplete));
    if !left.is_empty() {
        // material the plan says it leaves is a limit of the tools, not a wrong program
        for c in &mut run.report.checks {
            if c.status == Status::Fail && DECLARABLE.contains(&base(&c.name)) {
                c.status = Status::Skip;
                c.detail = format!("left as the plan says ({})", c.detail);
            }
        }
    }
    let failed: Vec<String> = run
        .report
        .checks
        .iter()
        .filter(|c| c.status == Status::Fail && !MERITS.contains(&base(&c.name)))
        .map(|c| format!("{}: {}", c.name, c.detail))
        .collect();
    if !critical.is_empty() {
        // no program is released: a refusal, whatever the unreleased plan would do
        run.report
            .checks
            .retain(|c| matches!(c.name.as_str(), "step-read" | "size" | "volume"));
        let ok = run.report.passed();
        return if ok {
            ended(Outcome::Refused, critical, setups, run)
        } else {
            let mut notes: Vec<String> = failed
                .into_iter()
                .filter(|f| f.starts_with("s") || f.starts_with("volume"))
                .collect();
            notes.extend(critical);
            ended(Outcome::Failed, notes, setups, run)
        };
    }
    if !failed.is_empty() {
        let mut notes = failed;
        notes.extend(left.into_iter().map(|l| format!("(the plan says) {l}")));
        ended(Outcome::Failed, notes, setups, run)
    } else if !left.is_empty() {
        ended(Outcome::Partly, left, setups, run)
    } else {
        ended(Outcome::Made, Vec::new(), setups, run)
    }
}

/// Judges the two setups of `job`: the checks of a single plan that hold for each setup on
/// its own (`…-1`, `…-2`), and the material left after both.
fn judge_setups(
    job: &mut Job,
    mut run: CaseRun,
    mut report: CaseReport,
) -> (CaseRun, Vec<intuicam_cam::Finding>, usize) {
    let multi = job.setups().expect("asked for above").clone();
    let mut warnings = multi.warnings.clone();
    let plans: Vec<(u8, &SetupPlan)> = std::iter::once((1, &multi.op1))
        .chain(multi.op2.as_ref().map(|p| (2, p)))
        .collect();
    let facts = crate::order::PartFacts::of(&run.part.outer, &run.part.inner);
    for &(n, setup) in &plans {
        let plan = &setup.plan;
        warnings.extend(plan.warnings.iter().cloned());
        report.operations.extend(
            plan.operations
                .iter()
                .map(|o| format!("{n}: {:?} T{}", o.kind, o.tool_number)),
        );
        let v = &plan.verification;
        report.checks.push(CheckResult::outcome(
            &format!("gouge-{n}"),
            "the section Open CASCADE's volume confirms: no feed move may cut into it",
            v.gouge_area <= GOUGE_LIMIT || v.gouge_depth <= GOUGE_DEPTH,
            format!("{:.2e} mm², {:.4} mm deep", v.gouge_area, v.gouge_depth),
        ));
        report.checks.push(CheckResult::outcome(
            &format!("rapid-collision-{n}"),
            "the material standing at each rapid move",
            v.rapid_collision_area <= RAPID_LIMIT || v.rapid_collision_depth <= GOUGE_DEPTH,
            format!(
                "{:.2e} mm², {:.4} mm deep",
                v.rapid_collision_area, v.rapid_collision_depth
            ),
        ));
        let mut settings = job.settings.clone();
        if let (2, Some(dt)) = (n, &multi.datum_transfer) {
            settings.machine.chuck = dt.op2_chuck.clone();
        }
        let back = crate::readback::read_back_dialect(plan, &settings, &[], job.settings.dialect());
        let posted = back.program.as_ref().map(|(nc, _)| nc);
        for mut c in back
            .checks()
            .into_iter()
            .chain(crate::order::checks(plan, posted, &facts))
        {
            // the second setup starts from a part already drilled and cut to length
            c.name = format!("{}-{n}", c.name);
            report.checks.push(c);
        }
    }
    report.cycle_time_s = Some(multi.total_cycle_time_s);
    report.checks.push(CheckResult::measured(
        "leftover",
        "no closed form over two setups: regression limit",
        multi.final_leftover_area,
        TWO_SETUP_LEFTOVER,
        "after both setups".into(),
    ));
    run.plan = Some(multi.op1.plan.clone());
    run.report = report;
    let n = plans.len();
    (run, warnings, n)
}

/// Runs every part whose file lies in `dir`, four at a time, in the manifest's order.
///
/// # Errors
///
/// The first file that is missing or is not the one the manifest names.
pub fn run_all(
    parts: &[RealPart],
    dir: &Path,
    settings: &Settings,
) -> Result<Vec<RealRun>, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let files: Vec<Vec<u8>> = parts
        .iter()
        .map(|p| {
            let path = dir.join(format!("{}.step", p.id));
            std::fs::read(&path).map_err(|e| {
                format!(
                    "{}: {e} (fetch the parts with scripts/fetch_real_parts.py)",
                    path.display()
                )
            })
        })
        .collect::<Result<_, _>>()?;
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(parts.len().max(1));
    let mut done: Vec<(usize, RealRun)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = parts.get(i) else { break };
                        local.push((i, run(p, &files[i], settings)));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("bench worker panicked"))
            .collect()
    });
    done.sort_by_key(|(i, _)| *i);
    Ok(done.into_iter().map(|(_, r)| r).collect())
}
