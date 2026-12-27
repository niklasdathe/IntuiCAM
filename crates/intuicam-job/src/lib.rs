//! # intuicam-job
//!
//! The job IntuiCAM hands to the machine screen (IntuiGUI): the posted programs and what
//! IntuiCAM's checks found in them, so that the screen can refuse to start a program
//! while a critical finding stands (issue #343; IntuiGUI roadmap 3.3 and 5.5).
//!
//! A [`Manifest`] is written as JSON beside the programs it describes, in a file named
//! `<name>.intuijob` ([`EXTENSION`]). Each [`Setup`] names its program by file name and
//! by the SHA-256 of its bytes (FIPS 180-4), so the findings are tied to the exact text
//! that was checked: a program edited after the check no longer matches
//! ([`Setup::gate`] then refuses it). A front end finds the manifest of a program by
//! reading the `.intuijob` files of the program's folder and asking
//! [`Manifest::setup_for`].
//!
//! The severities are those of IntuiCAM's release gate (`intuicam_cam::finding`, after
//! ISO 12100 risk thinking and the ISO 2859-1 grading): a critical finding means running
//! the program could damage the part, the tool or the machine.
//!
//! The format is IntuiCAM's own; no standard describes the hand-off of a checked CAM job
//! to a machine screen. ISO 14649 (STEP-NC) carries the process but not the verdict of a
//! check. The crate has no I/O and builds for `wasm32-unknown-unknown`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The value of [`Manifest::format`].
pub const FORMAT: &str = "intuicam-job";

/// The manifest version this build writes. A reader accepts this version and older ones,
/// and refuses newer ones ([`ManifestError::Newer`]): a newer writer may have added a
/// reason to block that this reader would not see.
pub const VERSION: u32 = 1;

/// File extension of a manifest (`flange.intuijob`).
pub const EXTENSION: &str = "intuijob";

/// How much a finding weighs, from the least to the most severe; the same classes as
/// IntuiCAM's release gate (`intuicam_cam::Severity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth knowing; the program makes the part as modelled.
    Info,
    /// The part is made, but a tolerance or surface requirement may not be held.
    Quality,
    /// Part of the part is left unmachined.
    Incomplete,
    /// Running the program could damage the part, the tool or the machine.
    Critical,
}

impl Severity {
    /// For people.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "note",
            Self::Quality => "quality",
            Self::Incomplete => "incomplete",
            Self::Critical => "critical",
        }
    }
}

/// Which check reported a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The planner, on the plan the program was posted from.
    Plan,
    /// The program read back by IntuiCAM's own reader and simulated (`intuicam-nc`).
    Readback,
    /// The setups together: clamping, datum transfer between setups.
    Setup,
}

/// When something is to be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// Before the program starts.
    Before,
    /// While it runs, or at a stop of it.
    During,
    /// After it has ended.
    After,
}

/// What the operator is to do about a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    /// When.
    pub when: When,
    /// What, as an instruction for people.
    pub text: String,
}

/// One finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The check that found it.
    pub source: Source,
    /// How much it weighs.
    pub severity: Severity,
    /// What it says, for people.
    pub message: String,
    /// What to do about it, where the operator can do something (issue #701). Not in older
    /// files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
}

/// The program file a setup runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgramFile {
    /// File name, relative to the manifest's folder (`flange.ngc`).
    pub file: String,
    /// SHA-256 of the file's bytes, 64 lower-case hex digits (FIPS 180-4).
    pub sha256: String,
    /// Size in bytes.
    pub bytes: u64,
    /// G-code dialect it was posted in (`linuxcnc`, `fanuc`).
    pub dialect: String,
}

impl ProgramFile {
    /// The entry for `file` with the content `text`.
    #[must_use]
    pub fn new(file: impl Into<String>, text: &[u8], dialect: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            sha256: sha256_hex(text),
            bytes: text.len() as u64,
            dialect: dialect.into(),
        }
    }
}

/// Points `[z, r]` around a region of the lathe's half-plane, in mm, without the first one
/// again: `z` along the spindle, `r` a radius (ISO 841).
pub type Outline = Vec<[f64; 2]>;

/// A tool the program calls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// Tool number (`T` word, ISO 6983-1).
    pub number: u32,
    /// Name (ISO 13399 / ISO 5608 designation where the library has one).
    pub name: String,
    /// Nose (corner) radius `RE`, mm (ISO 13399).
    pub nose_radius_mm: f64,
    /// LinuxCNC lathe tool orientation 0–9 (LinuxCNC's lathe user manual, "Tool
    /// Orientation").
    pub orientation: u8,
    /// What of it cuts, about the programmed point: a screen can draw the tool and take away
    /// what it passes over (issue #715). Empty in older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline_mm: Outline,
}

/// What a program does of its setup. A setup is one program, or two with the part left on its
/// bar between them, to be scanned there (issue #552).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// All of it.
    #[default]
    Whole,
    /// Everything but parting off; the finished part stays on its bar.
    Turning,
    /// Only parting off, once [`Step::Turning`] of the same setup has run.
    PartingOff,
}

impl Step {
    /// All of the setup.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        *self == Self::Whole
    }
}

/// How the work stands in the chuck when a program starts, in numbers (issue #705): lengths in
/// mm, `z` in the program's coordinates (ISO 841, work zero on the finished front face).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Clamping {
    /// Largest diameter of the work.
    pub diameter_mm: f64,
    /// Bore of a tube, 0 for a solid bar.
    #[serde(default)]
    pub bore_mm: f64,
    /// Length of the work, clamped end included.
    pub length_mm: f64,
    /// How far it has to stand out of the jaws.
    pub stick_out_mm: f64,
    /// `z` of its raw front end.
    pub front_z_mm: f64,
    /// `z` of the jaws' face.
    pub jaw_face_z_mm: f64,
    /// The program begins by bringing in a stop to pull the bar out to: there is no front end
    /// to touch before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
    /// Where the tailstock has to stand, on a machine where that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailstock: Option<Tailstock>,
}

/// The stop the bar is pulled out to.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    /// Its tool number.
    pub tool: u32,
    /// How far the bar may stand out of the jaws at most while the stop comes in.
    pub loose_stick_out_mm: f64,
}

/// Where the tailstock stands.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tailstock {
    /// Reading on its scale.
    pub reading_mm: f64,
    /// How far the quill stands out.
    pub quill_out_mm: f64,
    /// Its centre holds the work: the program stops to bring it there. Else it stands there
    /// from the start.
    pub supports: bool,
}

/// One program and the clamping of the part it runs in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    /// 1 for the first clamping, 2 after the part is turned round.
    pub number: u8,
    /// What the program does of it; not written when that is everything.
    #[serde(default, skip_serializing_if = "Step::is_whole")]
    pub step: Step,
    /// Work offset the program selects (ISO 6983-1 `G54` … `G59`); `None` when it
    /// selects none and runs in the controller's active one.
    pub work_offset: Option<String>,
    /// The program.
    pub program: ProgramFile,
    /// What the setup starts from, for people (`Ø30 × 60 mm bar`, the part of setup 1
    /// turned round).
    pub blank: String,
    /// The same in numbers; not in older files, nor where the program takes over what another
    /// left in the jaws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamping: Option<Clamping>,
    /// The work as the program finds it, in the program's coordinates, the clamped end
    /// included: a bar, a part turned round, or one left on its bar (issue #715). One outline
    /// for each piece. Empty in older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work_mm: Vec<Outline>,
    /// Tools in order of first use.
    pub tools: Vec<Tool>,
    /// Planned cycle time, s.
    pub cycle_time_s: f64,
    /// Posted although it has a critical finding, because the user released it on
    /// purpose in IntuiCAM; the program then stops with `M00` before its first move.
    pub released_unverified: bool,
    /// Every finding of the plan and of the program read back.
    pub findings: Vec<Finding>,
}

/// Why a program may not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// IntuiCAM's checks report critical findings for it (or for the job as a whole).
    Critical(Vec<Finding>),
    /// The file is not the one that was checked: its SHA-256 differs.
    Changed {
        /// SHA-256 in the manifest.
        expected: String,
        /// SHA-256 of the file as it is now.
        found: String,
    },
}

/// Whether a program may start, as far as IntuiCAM's checks go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// No critical finding; the worst one there is, if any.
    Clear(Option<Severity>),
    /// It may not start, for these reasons (a changed file first).
    Blocked(Vec<Block>),
}

impl Gate {
    /// `true` when the program may start.
    #[must_use]
    pub fn is_clear(&self) -> bool {
        matches!(self, Gate::Clear(_))
    }
}

impl Setup {
    /// Whether this setup's program, whose file now holds `program`, may start: not when
    /// the file differs from the one checked, nor while a critical finding stands for it
    /// or, in `job_findings`, for the job as a whole ([`Manifest::findings`]).
    #[must_use]
    pub fn gate(&self, program: &[u8], job_findings: &[Finding]) -> Gate {
        let mut blocks = Vec::new();
        let found = sha256_hex(program);
        if !found.eq_ignore_ascii_case(&self.program.sha256) {
            blocks.push(Block::Changed {
                expected: self.program.sha256.clone(),
                found,
            });
        }
        let critical: Vec<Finding> = job_findings
            .iter()
            .chain(&self.findings)
            .filter(|f| f.severity == Severity::Critical)
            .cloned()
            .collect();
        if !critical.is_empty() {
            blocks.push(Block::Critical(critical));
        }
        if blocks.is_empty() {
            Gate::Clear(
                job_findings
                    .iter()
                    .chain(&self.findings)
                    .map(|f| f.severity)
                    .max(),
            )
        } else {
            Gate::Blocked(blocks)
        }
    }
}

/// The job: what IntuiCAM writes beside the programs for the machine screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    /// [`VERSION`] when written by this build.
    pub version: u32,
    /// The program that wrote it (`IntuiCAM 0.1.0`).
    pub generator: String,
    /// Part name.
    pub part: String,
    /// Machine it was planned for (IntuiCAM machine profile name).
    pub machine: String,
    /// Workpiece material.
    pub material: String,
    /// Findings that concern the job as a whole (clamping, the turn-round between
    /// setups); they gate every setup.
    #[serde(default)]
    pub findings: Vec<Finding>,
    /// The programs in the order they run, each with its setup.
    pub setups: Vec<Setup>,
}

/// A manifest that cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    /// Not JSON, or not shaped like a manifest.
    #[error("not a readable job file: {0}")]
    Json(#[from] serde_json::Error),
    /// The `format` field names something else.
    #[error("not an IntuiCAM job file (format \"{0}\")")]
    Format(String),
    /// Written by a newer IntuiCAM than this reader knows.
    #[error("job file version {found} is newer than this program reads ({max}); update it")]
    Newer {
        /// The file's version.
        found: u32,
        /// The newest this build reads.
        max: u32,
    },
}

impl Manifest {
    /// An empty manifest of this build's format and version.
    #[must_use]
    pub fn new(
        generator: impl Into<String>,
        part: impl Into<String>,
        machine: impl Into<String>,
        material: impl Into<String>,
    ) -> Self {
        Self {
            format: FORMAT.to_string(),
            version: VERSION,
            generator: generator.into(),
            part: part.into(),
            machine: machine.into(),
            material: material.into(),
            findings: Vec::new(),
            setups: Vec::new(),
        }
    }

    /// Pretty JSON, ending with a newline.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).unwrap_or_default();
        s.push('\n');
        s
    }

    /// Reads a manifest, refusing another format and newer versions.
    ///
    /// # Errors
    ///
    /// [`ManifestError`] when the text is not a manifest this build can use.
    pub fn from_json(text: &str) -> Result<Self, ManifestError> {
        // format and version first, so that a newer file is named as such rather than
        // failing on a field this build does not know
        #[derive(Deserialize)]
        struct Head {
            format: String,
            version: u32,
        }
        let head: Head = serde_json::from_str(text)?;
        if head.format != FORMAT {
            return Err(ManifestError::Format(head.format));
        }
        if head.version > VERSION {
            return Err(ManifestError::Newer {
                found: head.version,
                max: VERSION,
            });
        }
        Ok(serde_json::from_str(text)?)
    }

    /// The setup whose program file is `file` (compared by file name).
    #[must_use]
    pub fn setup_for(&self, file: &str) -> Option<&Setup> {
        self.setups.iter().find(|s| s.program.file == file)
    }

    /// The program that has to run before the one in `file`: turning, when that one only
    /// parts off.
    #[must_use]
    pub fn runs_after(&self, file: &str) -> Option<&Setup> {
        let s = self.setup_for(file)?;
        (s.step == Step::PartingOff)
            .then(|| {
                self.setups
                    .iter()
                    .find(|o| o.number == s.number && o.step == Step::Turning)
            })
            .flatten()
    }

    /// The program that parts off the part the one in `file` turned and left on its bar.
    #[must_use]
    pub fn parted_off_by(&self, file: &str) -> Option<&Setup> {
        let s = self.setup_for(file)?;
        (s.step == Step::Turning)
            .then(|| {
                self.setups
                    .iter()
                    .find(|o| o.number == s.number && o.step == Step::PartingOff)
            })
            .flatten()
    }

    /// [`Setup::gate`] for the setup that runs `file`, or `None` when this manifest does
    /// not describe that file.
    #[must_use]
    pub fn gate(&self, file: &str, program: &[u8]) -> Option<Gate> {
        self.setup_for(file)
            .map(|s| s.gate(program, &self.findings))
    }
}

/// SHA-256 of `bytes` as 64 lower-case hex digits (FIPS 180-4 §6.2).
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        s.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
        s.push(char::from_digit(u32::from(b & 0xf), 16).unwrap_or('0'));
    }
    s
}
