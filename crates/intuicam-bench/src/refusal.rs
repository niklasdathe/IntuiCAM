//! The case of a deliberately unmakeable part (see [`crate::unmakeable`]): the workflow
//! must refuse it with a message, and no program may be released.

use intuicam_geom::{DMat4, TriMesh};
use intuicam_project::{Job, Settings};
use intuicam_tooling::ToolLibrary;

use crate::case::{part_summary, random_motion, CaseOptions, CaseReport, CaseRun};
use crate::check::CheckResult;
use crate::generate::GeneratedPart;
use crate::unmakeable::Unmakeable;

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
    /// A program was released, with what the plan warned of and the program's text.
    Released(Vec<String>, String),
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
        Ok(p) => Outcome::Released(warnings, p.text.clone()),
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
        process: None,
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
    let result =
        match outcome(&mut job) {
            Outcome::Refused { stage, message } => CheckResult::outcome(
                "refusal",
                REFERENCE,
                !message.trim().is_empty(),
                format!("refused at {stage}: {message}"),
            ),
            // Decided on #208: a groove no blade in the library fits is released with the
            // groove left uncut and an Incomplete finding naming it, in the plan and in the
            // program's header, so the operator sees it before the first move.
            Outcome::Released(w, text) if part.unmakeable == Some(Unmakeable::NarrowGroove) => {
                let finding = w
                    .iter()
                    .find(|f| f.starts_with("Incomplete:") && f.contains("grooving blade fits"));
                // the header's comments, unwrapped: the post wraps them and the Fanuc
                // dialect writes them in capitals
                let words = |t: &str| {
                    t.split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_ascii_uppercase()
                };
                let header = words(
                    &text
                        .lines()
                        .filter_map(|l| l.trim().strip_prefix('(')?.strip_suffix(')'))
                        .collect::<Vec<_>>()
                        .join(" "),
                );
                let in_header = finding.is_some_and(|f| {
                    let message = words(f.trim_start_matches("Incomplete: "));
                    header.contains(&format!("INCOMPLETE: {message}"))
                });
                CheckResult::outcome(
                    "incomplete-release",
                    INCOMPLETE_REFERENCE,
                    in_header,
                    match finding {
                        Some(f) if in_header => {
                            format!("released, marked in the plan and the program header: {f}")
                        }
                        Some(f) => format!("the plan says \"{f}\" but the program header does not"),
                        None => format!(
                        "released without an Incomplete finding for the groove; plan findings: {}",
                        if w.is_empty() { "none".to_string() } else { w.join(" | ") }
                    ),
                    },
                )
            }
            Outcome::Released(w, _) => CheckResult::outcome(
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

/// What the release of a groove no blade fits is held to (#208).
const INCOMPLETE_REFERENCE: &str = "owner's decision on #208: a groove no blade in the library fits is released, left uncut, with an Incomplete finding naming it in the plan and as a comment in the program header (ISO 6983-1 comment)";

/// What a refusal is held to.
const REFERENCE: &str = "construction: the part breaks a limit of the machine profile (chuck range, swing, travel) or of the tool library (narrowest blade) or a shop rule (wall, slenderness); a job must refuse it with a message and release no program";
