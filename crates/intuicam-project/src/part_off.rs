//! Parting off as a program of its own (issue #552), so that the part can be scanned while
//! its bar still holds it on the axis it was turned on: turn, scan, part off.
//!
//! The plan is not made again. It is cut in two before its parting operation: the first half
//! ends with the finished part on its bar, the second starts from the material the first
//! leaves. Each half is posted, read back and simulated like any program
//! ([`crate::post_checked`]), so each has its own start (tool, speed, work offset) and passes
//! the release gate on its own.
//!
//! A part made in two setups is not split: it leaves setup 1 unfinished, and stands
//! finished in the jaws after setup 2, where it can be scanned.
//!
//! No standard governs the split; ISO 14649-12 only orders the workingsteps, and parting off
//! stays the last of them.

use geo::MultiPolygon;
use intui_model::Does;
use intuicam_cam::multi_setup::multipolygon_to_rings;
use intuicam_cam::plan::tool_changer_findings;
use intuicam_cam::stations::tool_change_seconds;
use intuicam_cam::{Finding, Operation, OperationKind, Plan};
use intuicam_post::{PostOptions, Program};
use intuicam_tooling::{MachineProfile, ToolLibrary};

use crate::{post_checked, CheckReport, Job, JobError};

/// What the parting program starts from, for its header and the machine screen.
pub const PART_OFF_BLANK: &str = "Blank: the turned part, still on its bar";

/// What the header of the first program says.
const STAYS: &str = "the part stays on its bar: a program of its own parts it off";

/// One program of a setup, with the plan it was posted from.
#[derive(Debug, Clone)]
pub struct StepProgram {
    /// What it does of the setup; `None`: all of it.
    pub does: Option<Does>,
    /// The operations in it.
    pub plan: Plan,
    /// The program.
    pub program: Program,
    /// What reading it back found.
    pub readback: CheckReport,
}

/// `file` (`flange.ngc`) as the file of the parting program (`flange_part_off.ngc`).
#[must_use]
pub fn part_off_file(file: &str) -> String {
    match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}_part_off.{ext}"),
        _ => format!("{file}_part_off"),
    }
}

/// `plan` up to its parting cut, and from there on; `None` when it parts nothing off or
/// does nothing else.
///
/// Critical findings go to both halves: the simulation that found them does not say which
/// operation is at fault.
#[must_use]
pub fn split(plan: &Plan, machine: &MachineProfile, tools: &ToolLibrary) -> Option<(Plan, Plan)> {
    let at = plan
        .operations
        .iter()
        .position(|o| o.kind == OperationKind::PartingOff)
        .filter(|at| *at > 0)?;
    let changer =
        |p: &Plan| tool_changer_findings(&p.operations, &machine.tool_changer, &p.shared_stations);
    let of_cut = |f: &Finding| f.message.starts_with("PARTIAL PARTING");
    let whole = changer(plan);
    let findings = |keep: &dyn Fn(&Finding) -> bool| -> Vec<Finding> {
        let own = |f: &&Finding| keep(f) && !whole.contains(f);
        plan.warnings.iter().filter(own).cloned().collect()
    };
    let half = |operations: &[Operation], warnings: Vec<Finding>| {
        let mut p = plan.clone();
        p.operations = operations.to_vec();
        p.warnings = warnings;
        // a station is shared only between tools of one program
        let used = |n: u32| operations.iter().any(|o| o.tool_number == n);
        let mut shared = plan.shared_stations.clone();
        shared.retain(|a| used(a.tool));
        p.shared_stations.clone_from(&shared);
        p.shared_stations
            .retain(|a| shared.iter().filter(|b| b.pocket == a.pocket).count() > 1);
        p.cycle_time_s = operations.iter().map(|o| o.time_s).sum::<f64>()
            + tool_change_seconds(operations, tools, machine, plan.tool_change.r);
        p
    };

    let (turn, cut) = plan.operations.split_at(at);
    let mut first = half(turn, findings(&|f| !of_cut(f)));
    first.partial_parting = None;
    if let Some(b) = &first.bar_stop {
        first.cycle_time_s += b.seconds(machine);
    }
    first.left_by_setup_before = plan.check_at_start();
    let left: MultiPolygon<f64>;
    (first.verification, left) = first.simulate_material(&first.cuts());
    first.warnings.extend(changer(&first));
    first.warnings.push(Finding::info(STAYS));

    let mut second = half(cut, findings(&|f| of_cut(f) || f.is_critical()));
    // the part still stands where the first program had it
    second.bar_stop = None;
    second.workpiece.initial_stock = Some(multipolygon_to_rings(&left));
    // the first program leaves the other tool of a shared station in it
    second
        .left_by_setup_before
        .clone_from(&plan.shared_stations);
    second
        .left_by_setup_before
        .retain(|a| cut[0].tool_number == a.tool);
    second.verification = second.simulate(&second.cuts());
    second.warnings.extend(changer(&second));
    Some((first, second))
}

impl Job {
    /// The programs of the part made in one setup, in the order they run: turning and
    /// parting off when [`crate::Settings::part_off_separately`] asks for it and the plan
    /// parts off, and [`Job::program`] alone otherwise.
    ///
    /// # Errors
    ///
    /// Those of [`Job::program`], for each program.
    pub fn step_programs(&mut self) -> Result<Vec<StepProgram>, JobError> {
        let plan = self.plan()?.clone();
        let s = &self.settings;
        let halves = s
            .part_off_separately
            .then(|| split(&plan, &s.machine, &s.tools))
            .flatten();
        let Some((turn, cut)) = halves else {
            return Ok(vec![StepProgram {
                does: None,
                plan,
                program: self.program()?.clone(),
                readback: self.readback()?.clone(),
            }]);
        };
        let notes = self.analysis()?.warnings.clone();
        let s = &self.settings;
        let cut_options = PostOptions {
            program_number: s.post.program_number + 1,
            program_name: format!("{}_PART_OFF", s.post.program_name),
            blank: Some(PART_OFF_BLANK.into()),
            ..s.post.clone()
        };
        let post =
            |does, plan: Plan, options: &PostOptions, notes: &[String]| -> Result<_, JobError> {
                let (program, readback) = post_checked(
                    &plan,
                    &s.machine,
                    s.dialect(),
                    options,
                    notes,
                    s.release_unverified,
                )?;
                Ok(StepProgram {
                    does: Some(does),
                    plan,
                    program,
                    readback,
                })
            };
        Ok(vec![
            post(Does::Turning, turn, &s.post, &notes)?,
            post(Does::PartingOff, cut, &cut_options, &[])?,
        ])
    }
}
