//! The job file `.intuijob`, version 3: the checked programs of a part, and what each line
//! cuts. Version 2 is in the crate `intuicam-job` until issue #755.

use std::collections::BTreeMap;
use std::ops::Deref;

use uuid::Uuid;

use crate::words::words;
use crate::{
    Design, Digest, Extensions, Facts, Frame, Id, Material, Problem, Requirement, Shape, Side,
    Surface,
};

/// Checked programs for one part. As long as nobody ran it, it is a result and can be made
/// again; see [`KeptJob`].
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: Id<Job>,
    pub writer: Writer,
    /// Name of the part.
    pub part: String,
    pub origin: JobOrigin,
    /// The record it belongs to.
    pub record: Option<Id<Facts>>,
    /// The design it was made for.
    pub design: Option<Id<Design>>,
    pub machine: Option<String>,
    pub material: Option<Material>,
    /// Copy of what the screen of the machine needs, as it was when the job was made.
    pub surfaces: BTreeMap<Id<Surface>, JobSurface>,
    pub setups: Vec<Setup>,
    pub findings: Vec<Finding>,
    pub extensions: Extensions,
}

/// A job that is a fact: one that was run or that came from elsewhere. It can be read but not
/// changed, and only [`Part::start`](crate::Part::start) and [`KeptJob::foreign`] make one, so
/// that a plan nobody ran is not taken for one.
#[derive(Debug, Clone, PartialEq)]
pub struct KeptJob(Job);

impl KeptJob {
    /// A program that came from elsewhere.
    ///
    /// # Errors
    /// The job back, if IntuiCAM planned it.
    pub fn foreign(job: Job) -> Result<Self, Box<Job>> {
        if job.origin == JobOrigin::Foreign {
            Ok(Self(job))
        } else {
            Err(Box::new(job))
        }
    }

    pub(crate) const fn run(job: Job) -> Self {
        Self(job)
    }
}

impl Deref for KeptJob {
    type Target = Job;
    fn deref(&self) -> &Job {
        &self.0
    }
}

words! {
    JobOrigin {
        Planned = "planned",
        /// The programs came from outside.
        Foreign = "foreign",
    }
}

/// The program that wrote a file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Writer {
    pub name: String,
    pub version: String,
    pub extensions: Extensions,
}

/// A surface as the job was made for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobSurface {
    pub name: Option<String>,
    pub shape: Option<Shape>,
    pub wanted: Vec<WantedThen>,
    /// What the check of the program found it to become.
    pub expected: Vec<Expected>,
    pub extensions: Extensions,
}

/// A requirement as it stood then, with its limits worked out.
#[derive(Debug, Clone, PartialEq)]
pub struct WantedThen {
    pub requirement: Id<Requirement>,
    /// For people: `Ø20 h6`.
    pub text: String,
    pub lower_mm: Option<f64>,
    pub upper_mm: Option<f64>,
    pub extensions: Extensions,
}

/// A calculated size.
#[derive(Debug, Clone, PartialEq)]
pub struct Expected {
    pub characteristic: String,
    pub value_mm: f64,
    pub extensions: Extensions,
}

/// One clamping.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub number: u64,
    pub part_frame: Frame,
    pub programs: Vec<Program>,
    pub holding: Option<Holding>,
    /// Outlines `[z, r]` of the work as the first program finds it, in the program's
    /// coordinates.
    pub work_mm: Vec<Vec<[f64; 2]>>,
    pub tools: Vec<JobTool>,
    pub extensions: Extensions,
}

/// How the work stands in the chuck, z in the coordinates of the program.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Holding {
    pub diameter_mm: Option<f64>,
    pub bore_mm: Option<f64>,
    pub length_mm: Option<f64>,
    pub stick_out_mm: Option<f64>,
    pub front_z_mm: Option<f64>,
    pub jaw_face_z_mm: Option<f64>,
    pub stop: Option<Stop>,
    pub tailstock: Option<Tailstock>,
    pub extensions: Extensions,
}

/// A stop on the turret the bar is pulled against.
#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    pub tool: u64,
    pub loose_stick_out_mm: f64,
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tailstock {
    pub reading_mm: f64,
    pub quill_out_mm: f64,
    /// Whether its centre holds the work.
    pub supports: bool,
    pub extensions: Extensions,
}

/// A tool the programs of a setup call.
#[derive(Debug, Clone, PartialEq)]
pub struct JobTool {
    pub number: u64,
    pub name: String,
    pub nose_radius_mm: f64,
    /// From the middle of the nose to the programmed point, `[z, x]` in nose radii.
    pub programmed_point: Option<[i64; 2]>,
    pub outline_mm: Vec<[f64; 2]>,
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// In the folder of the job.
    pub file: String,
    pub sha256: Digest,
    pub bytes: u64,
    pub dialect: String,
    /// Where a clamping has two programs.
    pub does: Option<Does>,
    /// In the words of the dialect.
    pub work_offset: Option<String>,
    pub steps: Vec<Step>,
    /// In the order of the file, none twice.
    pub lines: Vec<Lines>,
    pub cycle_time_s: Option<f64>,
    pub released_unverified: bool,
    pub findings: Vec<Finding>,
    pub extensions: Extensions,
}

impl Program {
    /// What is wrong with `text` as this program: another one than was checked, or lines that it
    /// does not have.
    #[must_use]
    pub fn problems(&self, text: &[u8]) -> Vec<Problem> {
        let mut bad = Vec::new();
        if Digest::of(text) != self.sha256 || text.len() as u64 != self.bytes {
            bad.push(Problem(format!(
                "{}: not the program that was checked",
                self.file
            )));
        }
        let breaks = text.iter().filter(|&&b| b == b'\n').count();
        let end = breaks + usize::from(text.last().is_some_and(|&b| b != b'\n'));
        if let Some(l) = self.lines.iter().find(|l| l.last > end as u64) {
            bad.push(Problem(format!("{}: has no line {}", self.file, l.last)));
        }
        bad
    }
}

words! {
    Does { Turning = "turning", PartingOff = "parting_off", }
}

/// One workingstep.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: Id<Step>,
    pub operation: Operation,
    pub side: Option<Side>,
    /// Number of a tool of the setup.
    pub tool: Option<u64>,
    /// Every fact it was made from, with its fingerprint then
    /// ([`View::made_from`](crate::View::made_from)). Empty: nobody can say whether it is out of
    /// date.
    pub made_from: BTreeMap<Input, Digest>,
    pub time_s: Option<f64>,
    pub extensions: Extensions,
}

/// A fact that a step is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Input {
    Material,
    Stock,
    Machine,
    /// A surface, requirement or choice. Its kind is the record's to say: a job is also read
    /// without one.
    Fact(Uuid),
}

/// Lines of a program, counted from 1 as LinuxCNC's `motion_line` does.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lines {
    pub first: u64,
    pub last: u64,
    pub step: Option<Id<Step>>,
    /// Surfaces that have their final shape where these lines cut.
    pub finishes: Vec<Id<Surface>>,
    /// Surfaces these lines only come near.
    pub roughs: Vec<Id<Surface>>,
    pub extensions: Extensions,
}

/// Something a check found.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub source: FoundBy,
    pub severity: Severity,
    pub message: String,
    pub action: Option<Action>,
    pub surfaces: Vec<Id<Surface>>,
    pub steps: Vec<Id<Step>>,
    pub extensions: Extensions,
}

words! {
    FoundBy { Plan = "plan", Readback = "readback", Setup = "setup", }
}

words! {
    /// From the least to the most severe.
    Severity {
        Info = "info", Quality = "quality", Incomplete = "incomplete", Critical = "critical",
    }
}

/// What a person has to do about a finding.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub when: When,
    pub text: String,
    pub extensions: Extensions,
}

words! {
    When { Before = "before", During = "during", After = "after", }
}

words! {
    /// Operations named as the entities of ISO 14649-12 and -11.
    TurningOperation {
        FacingRough = "facing_rough", FacingFinish = "facing_finish",
        ContouringRough = "contouring_rough", ContouringFinish = "contouring_finish",
        GroovingRough = "grooving_rough", GroovingFinish = "grooving_finish",
        ThreadingRough = "threading_rough", ThreadingFinish = "threading_finish",
        CuttingIn = "cutting_in", CenterDrilling = "center_drilling", Drilling = "drilling",
        Boring = "boring", Reaming = "reaming", Tapping = "tapping", Knurling = "knurling",
    }
}

/// What a step does.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Operation {
    Turning(TurningOperation),
    /// Of an extension: `milling:plane_finish`.
    Other(String),
}

impl Operation {
    /// As the saved form writes it.
    #[must_use]
    pub fn word(&self) -> &str {
        match self {
            Self::Turning(o) => o.word(),
            Self::Other(o) => o,
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Self {
        TurningOperation::from_word(word)
            .map_or_else(|| Self::Other(word.to_owned()), Self::Turning)
    }
}

impl From<TurningOperation> for Operation {
    fn from(o: TurningOperation) -> Self {
        Self::Turning(o)
    }
}
