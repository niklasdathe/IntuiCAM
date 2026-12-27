//! The job handed to the machine screen (IntuiGUI): an [`intuicam_job::Manifest`] built
//! from the plans, the posted programs and what reading them back found (issue #343).
//!
//! Every finding of the plan and of the program read back goes into the manifest with
//! its severity, so the screen applies the same rule as [`crate::release`]: a critical
//! finding blocks the start. A program released on purpose with critical findings
//! ([`crate::Settings::release_unverified`]) is marked so, and the screen still blocks
//! it: releasing unverified is a CAM-side choice to write the file, not to run it
//! unattended.

use intuicam_cam::{Finding, Plan, Severity};
use intuicam_geom::Zr;
use intuicam_job::{
    Action, Clamping, Manifest, Outline, ProgramFile, Setup, Source, Step, Stop, Tailstock, Tool,
    When,
};
use intuicam_nc::playback::MaterialRun;
use intuicam_nc::CheckReport;
use intuicam_post::{Dialect, Program};

use crate::part_off::{part_off_file, StepProgram, PART_OFF_BLANK};
use crate::verify::tool_table;
use crate::{Job, JobError, MultiSetupPlan};

/// The `generator` this build writes.
pub const GENERATOR: &str = concat!("IntuiCAM ", env!("CARGO_PKG_VERSION"));

/// The manifest's severity for IntuiCAM's (the same four classes; a new class in
/// `intuicam_cam` must be added here, which the exhaustive match enforces).
#[must_use]
pub fn severity(s: Severity) -> intuicam_job::Severity {
    match s {
        Severity::Info => intuicam_job::Severity::Info,
        Severity::Quality => intuicam_job::Severity::Quality,
        Severity::Incomplete => intuicam_job::Severity::Incomplete,
        Severity::Critical => intuicam_job::Severity::Critical,
    }
}

fn findings(source: Source, fs: &[Finding]) -> impl Iterator<Item = intuicam_job::Finding> + '_ {
    fs.iter().map(move |f| intuicam_job::Finding {
        source,
        severity: severity(f.severity),
        message: f.message.clone(),
        action: action(&f.message),
    })
}

/// What the operator is to do about the finding that says `message`, and when; `None` where
/// that is for the person at the CAM, or nothing is to be done.
#[must_use]
pub fn action(message: &str) -> Option<Action> {
    let says = |part: &str| message.contains(part);
    let (when, text) = if message.starts_with("not made: ") || says("is left uncut") {
        (When::After, "Make by hand what was left out")
    } else if says("PARTIAL PARTING") {
        (
            When::After,
            "Saw the part off the bar where the web is left",
        )
    } else if says("the part is not cut off") {
        (When::After, "Saw the part off the bar")
    } else if says("left as parted off") {
        (
            When::After,
            "Break the sharp edges of the back face by hand",
        )
    } else if says("no drill in the library opens") {
        (When::After, "Make the bore on another machine")
    } else if says("the drills leave")
        || says("take it off by hand")
        || says("is to be taken off by hand")
    {
        (When::After, "Take off by hand what is left")
    } else if says("break it by hand") {
        (When::After, "Break the edge by hand")
    } else if says("only under the best conditions") || says("take a spring pass and measure") {
        (
            When::After,
            "Measure the diameter and correct the tool wear",
        )
    } else if says("cut again at the same setting") {
        (
            When::After,
            "Measure it and cut it again at the same setting if it is too large",
        )
    } else if says("finer than finish turning holds") {
        (When::After, "Grind the diameter to size")
    } else if says("jaw grip length") {
        (
            When::Before,
            "Let more of the bar into the jaws if there is room",
        )
    } else if says("workholding: VDI 3106 asks for") {
        (
            When::Before,
            "Clamp the bar firmly and stand clear at the first cuts",
        )
    } else if says("for the operator to change tools") {
        (When::During, "Change the tool at each stop of the program")
    } else if says("the program stops before operation") {
        (
            When::During,
            "Change the tool of the shared station at the stop",
        )
    } else if says("the program begins with pulling the bar out to the stop") {
        (
            When::During,
            "Pull the bar out to the stop at the first stop of the program",
        )
    } else if says("the tailstock is worked by hand") {
        (
            When::During,
            "Bring the tailstock in and back at the stops of the program",
        )
    } else {
        return None;
    };
    Some(Action {
        when,
        text: text.into(),
    })
}

/// How the work of `plan` stands in the chuck when its program starts.
#[must_use]
pub fn clamping(plan: &Plan) -> Clamping {
    let wp = &plan.workpiece;
    // work an earlier program cut is no longer as thick or as long as its bar was
    let (radius, front, length) = match &wp.initial_stock {
        None => (wp.stock_radius, wp.stock_front, wp.bar_length()),
        Some(rings) => {
            let points = || rings.iter().flatten();
            let front = points().fold(f64::MIN, |z, p| z.max(p.z));
            let back = points().fold(f64::MAX, |z, p| z.min(p.z));
            let radius = points().fold(0.0, |r: f64, p| r.max(p.r));
            (radius, front, front - back)
        }
    };
    Clamping {
        diameter_mm: 2.0 * radius,
        bore_mm: 2.0 * wp.stock_inner_radius,
        length_mm: length,
        stick_out_mm: front - wp.chuck_face,
        front_z_mm: front,
        jaw_face_z_mm: wp.chuck_face,
        stop: plan.bar_stop.as_ref().map(|b| Stop {
            tool: b.stop.tool,
            loose_stick_out_mm: b.loose_stick_out(),
        }),
        tailstock: plan.tailstock.map(|t| Tailstock {
            reading_mm: t.reading,
            quill_out_mm: t.quill_out,
            supports: t.supports,
        }),
    }
}

/// `points` for the job file, to a tenth of a micrometre.
fn outline(points: impl IntoIterator<Item = Zr>) -> Outline {
    let round = |v: f64| (v * 1e4).round() / 1e4;
    let mut out: Outline = points
        .into_iter()
        .map(|p| [round(p.z), round(p.r)])
        .collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// The work of `plan` as its program finds it.
#[must_use]
pub fn work(plan: &Plan) -> Vec<Outline> {
    if let Some(rings) = &plan.workpiece.initial_stock {
        return rings.iter().map(|r| outline(r.iter().copied())).collect();
    }
    let stock = plan.workpiece.stock();
    let points = |p: &geo::Polygon<f64>| outline(p.exterior().coords().map(|c| Zr::new(c.x, c.y)));
    stock.iter().map(points).collect()
}

/// One setup's entry: `program` as written to `file`, the plan it was posted from and
/// what reading it back found.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn setup(
    number: u8,
    work_offset: Option<&str>,
    file: &str,
    plan: &Plan,
    program: &Program,
    readback: &CheckReport,
    blank: String,
    release_unverified: bool,
) -> Setup {
    let all: Vec<intuicam_job::Finding> = findings(Source::Plan, &plan.warnings)
        .chain(findings(Source::Readback, &readback.findings))
        .collect();
    let critical = all
        .iter()
        .any(|f| f.severity == intuicam_job::Severity::Critical);
    let shapes = MaterialRun::from_plan(plan, &tool_table(program));
    let cuts = |number: u32| {
        let shape = shapes.tools().iter().find(|t| t.number == number);
        shape.map_or_else(Outline::new, |t| {
            // about the programmed point, where the plan has it about its reference point
            outline(t.outline.iter().map(|p| *p + t.offset))
        })
    };
    Setup {
        number,
        step: Step::Whole,
        work_offset: work_offset.map(str::to_string),
        program: ProgramFile::new(
            file,
            program.text.as_bytes(),
            match program.dialect {
                Dialect::LinuxCnc => "linuxcnc",
                Dialect::Fanuc => "fanuc",
            },
        ),
        blank,
        clamping: clamping(plan),
        work_mm: work(plan),
        tools: program
            .tools
            .iter()
            .map(|t| Tool {
                number: t.number,
                name: t.name.clone(),
                nose_radius_mm: t.nose_radius,
                orientation: t.orientation,
                outline_mm: cuts(t.number),
            })
            .collect(),
        cycle_time_s: plan.cycle_time_s,
        released_unverified: release_unverified && critical,
        findings: all,
    }
}

/// What a plan starts from, for people: the bar and the part's length.
#[must_use]
pub fn bar_blank(plan: &Plan) -> String {
    format!(
        "Ø{:.1} mm bar, part {:.1} mm long",
        2.0 * plan.workpiece.stock_radius,
        plan.workpiece.length
    )
}

impl Job {
    fn manifest_head(&self) -> Manifest {
        Manifest::new(
            GENERATOR,
            self.part_name(),
            self.settings.machine.name.clone(),
            self.settings.material.name.clone(),
        )
    }

    /// The manifest of the single-setup job, its program written to `file` (a file name
    /// beside the manifest), and the one that parts it off to [`part_off_file`] when that is
    /// a program of its own ([`Job::step_programs`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::program`]: a program that is not released is not handed on.
    pub fn manifest(&mut self, file: &str) -> Result<Manifest, JobError> {
        let programs = self.step_programs()?;
        Ok(self.steps_manifest(file, &programs))
    }

    /// [`Job::manifest`] of `programs`, from [`Job::step_programs`].
    #[must_use]
    pub fn steps_manifest(&self, file: &str, programs: &[StepProgram]) -> Manifest {
        let mut m = self.manifest_head();
        for p in programs {
            let (file, blank) = match p.step {
                Step::PartingOff => (part_off_file(file), PART_OFF_BLANK.to_string()),
                Step::Whole | Step::Turning => (file.to_string(), bar_blank(&p.plan)),
            };
            m.setups.push(Setup {
                step: p.step,
                ..setup(
                    1,
                    self.settings.post.work_offset.map(|w| w.g_code()),
                    &file,
                    &p.plan,
                    &p.program,
                    &p.readback,
                    blank,
                    self.settings.release_unverified,
                )
            });
        }
        m
    }

    /// The manifest of a multi-setup job: `programs` holds, per setup of `multi` in order,
    /// the file name it was written to, the program and its read-back (as
    /// [`crate::post_setup`] returns them). Findings of [`MultiSetupPlan::warnings`] that
    /// no setup's plan holds concern the job as a whole.
    #[must_use]
    pub fn multi_setup_manifest(
        &self,
        multi: &MultiSetupPlan,
        programs: &[(String, Program, CheckReport)],
    ) -> Manifest {
        let mut m = self.manifest_head();
        // `warnings` repeats each setup's plan findings; keep only what is not in a setup
        let in_setup = |f: &&Finding| {
            std::iter::once(&multi.op1)
                .chain(multi.op2.as_ref())
                .any(|s| s.plan.warnings.contains(f))
        };
        let job_wide: Vec<Finding> = multi
            .warnings
            .iter()
            .filter(|f| !in_setup(f))
            .cloned()
            .collect();
        m.findings = findings(Source::Setup, &job_wide).collect();
        let setups = std::iter::once(&multi.op1).chain(multi.op2.as_ref());
        for (s, (file, program, readback)) in setups.zip(programs) {
            let blank = if s.setup_number == 1 {
                bar_blank(&s.plan)
            } else {
                crate::setup2_blank(multi)
            };
            m.setups.push(setup(
                s.setup_number,
                Some(s.work_offset.g_code()),
                file,
                &s.plan,
                program,
                readback,
                blank,
                self.settings.release_unverified,
            ));
        }
        m
    }

    /// Everything the machine needs, named after `stem`: the program of each setup the
    /// part is made in (`<stem>.ngc`, and `<stem>_op2.ngc` for a second setup; `.nc`
    /// for Fanuc), `<stem>_part_off.ngc` when parting off is a program of its own
    /// ([`crate::Settings::part_off_separately`]), and the job manifest `<stem>.intuijob` naming them (issue #353). The
    /// files are meant to be written into one folder, as the manifest names its
    /// programs by file name.
    ///
    /// These are the files the CLI writes with `plan --output <stem>.ngc --job
    /// <stem>.intuijob`, with `--multi-setup auto` when [`Job::has_second_setup`] and
    /// `off` otherwise.
    ///
    /// # Errors
    ///
    /// Those of [`Job::program`] or [`Job::setup_program`]: a program that is not
    /// released is not handed on.
    pub fn machine_files(&mut self, stem: &str) -> Result<Vec<(String, String)>, JobError> {
        let ext = match self.settings.dialect() {
            Dialect::Fanuc => "nc",
            Dialect::LinuxCnc => "ngc",
        };
        let first = format!("{stem}.{ext}");
        let (programs, manifest) = if self.has_second_setup() {
            let mut posted = Vec::new();
            for (n, file) in [(1u8, first), (2, format!("{stem}_op2.{ext}"))] {
                let program = self.setup_program(n)?.clone();
                let readback = self.setup_readback(n)?.clone();
                posted.push((file, program, readback));
            }
            let multi = self.setups()?.clone();
            let m = self.multi_setup_manifest(&multi, &posted);
            (
                posted
                    .into_iter()
                    .map(|(f, p, _)| (f, p.text))
                    .collect::<Vec<_>>(),
                m,
            )
        } else {
            let steps = self.step_programs()?;
            let m = self.steps_manifest(&first, &steps);
            let files = m.setups.iter().map(|s| s.program.file.clone());
            let texts = steps.into_iter().map(|s| s.program.text);
            (files.zip(texts).collect(), m)
        };
        let mut files = programs;
        files.push((format!("{stem}.intuijob"), manifest.to_json()));
        Ok(files)
    }
}
