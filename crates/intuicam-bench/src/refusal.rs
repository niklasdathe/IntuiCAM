//! The case of a deliberately unmakeable part (see [`crate::unmakeable`]): the workflow
//! must refuse it with a message, and no program may be released.

use intuicam_geom::{DMat4, TriMesh};
use intuicam_project::{Job, Settings};
use intuicam_tooling::ToolLibrary;

use crate::case::{part_summary, random_motion, CaseOptions, CaseReport, CaseRun};
use crate::check::CheckResult;
use crate::generate::GeneratedPart;

/// How the workflow ended on an unmakeable part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A stage refused, with this message.
    Refused {
        /// The stage that refused (`analysis`, `plan`, `program`).
        stage: &'static str,
        /// What it said.
        message: String,
    },
    /// A program was released, with what the plan warned of.
    Released(Vec<String>),
}

/// Runs `job` as far as it goes and says how it ended.
pub fn outcome(job: &mut Job) -> Outcome {
    if let Err(e) = job.analysis() {
        return Outcome::Refused {
            stage: "analysis",
            message: e.to_string(),
        };
    }
    let warnings: Vec<String> = match job.plan() {
        Ok(p) => p
            .warnings
            .iter()
            .map(|w| format!("{:?}: {}", w.severity, w.message))
            .collect(),
        Err(e) => {
            return Outcome::Refused {
                stage: "plan",
                message: e.to_string(),
            }
        }
    };
    match job.program() {
        Ok(_) => Outcome::Released(warnings),
        Err(e) => Outcome::Refused {
            stage: "program",
            message: e.to_string(),
        },
    }
}

/// The case of the unmakeable `part` made from `seed`.
#[must_use]
pub fn run(seed: u64, opts: &CaseOptions, part: GeneratedPart) -> CaseRun {
    let kind = part.unmakeable.map_or("unmakeable", |k| k.name());
    let mut report = CaseReport {
        seed,
        part: format!("{kind}: {}", part_summary(&part)),
        tilted: opts.tilt && seed % 2 == 1,
        operations: Vec::new(),
        cycle_time_s: None,
        checks: Vec::new(),
    };
    let mut run = CaseRun {
        part: part.clone(),
        step: None,
        analysis: None,
        plan: None,
        readbacks: Vec::new(),
        report: report.clone(),
    };
    let finish = |mut run: CaseRun, report: CaseReport| {
        run.report = report;
        run
    };
    let name = format!("bench-{seed}");
    let step = match intuicam_io::revolved_section_step(&part.section, &name, &part_summary(&part))
    {
        Ok(s) => s,
        Err(e) => {
            report.checks.push(CheckResult::outcome(
                "step-write",
                "solidcore kernel",
                false,
                e.to_string(),
            ));
            return finish(run, report);
        }
    };
    run.step = Some(step.clone());
    let model = match intuicam_io::read_model(&format!("{name}.step"), step.as_bytes()) {
        Ok(m) => m,
        Err(e) => {
            report.checks.push(CheckResult::outcome(
                "step-read",
                "ISO 10303-21 file written by solidcore-step",
                false,
                e.to_string(),
            ));
            return finish(run, report);
        }
    };
    let mut mesh: TriMesh = model.merged();
    mesh.transform(&if report.tilted {
        random_motion(seed)
    } else {
        DMat4::IDENTITY
    });
    // The bench is pinned to the generic Fanuc lathe, so that a change of the app's
    // default machine does not move every case.
    let mut settings = Settings {
        machine: intuicam_tooling::MachineProfile::generic_fanuc(),
        ..Settings::default()
    };
    match ToolLibrary::builtin_by_id(&opts.tools) {
        Some(lib) => settings.tools = lib,
        None => {
            report.checks.push(CheckResult::outcome(
                "tools",
                "",
                false,
                format!("unknown tool library {}", opts.tools),
            ));
            return finish(run, report);
        }
    }
    let mut job = Job::new(settings);
    job.set_part(name, mesh);
    let result = match outcome(&mut job) {
        Outcome::Refused { stage, message } => CheckResult::outcome(
            "refusal",
            REFERENCE,
            !message.trim().is_empty(),
            format!("refused at {stage}: {message}"),
        ),
        Outcome::Released(w) => CheckResult::outcome(
            "refusal",
            REFERENCE,
            false,
            format!(
                "a program was released for the {kind} part; plan findings: {}",
                if w.is_empty() {
                    "none".to_string()
                } else {
                    w.join(" | ")
                }
            ),
        ),
    };
    report.checks.push(result);
    run.plan = job.plan().ok().cloned();
    finish(run, report)
}

/// What a refusal is held to.
const REFERENCE: &str = "construction: the part breaks a limit of the machine profile (chuck range, swing, travel) or of the tool library (narrowest blade) or a shop rule (wall, slenderness); a job must refuse it with a message and release no program";
