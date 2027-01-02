//! Whether a program of a job may be started, as far as its checks go.
//!
//! IntuiCAM and the screen of the machine ask the same question here, so both apply one rule:
//! the release gate of IntuiCAM, after the risk thinking of ISO 12100. No standard describes
//! it. It helps the operator; it is no safety function.

use crate::{Digest, Does, Finding, Job, Program, Severity};

/// File extension of a job (`flange.intuijob`).
pub const EXTENSION: &str = "intuijob";

/// Whether a program may start.
#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    /// Nothing critical; the worst finding there is, if any.
    Clear(Option<Severity>),
    /// It may not, for these reasons; a changed file first.
    Blocked(Vec<Block>),
}

/// Why a program may not start.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// The file is not the one that was checked.
    Changed { expected: Digest, found: Digest },
    /// What the checks found for the program or for the job as a whole. Also when a person
    /// released it in spite of that: they chose to write the file, not to run it.
    Critical(Vec<Finding>),
}

impl Gate {
    #[must_use]
    pub fn is_clear(&self) -> bool {
        matches!(self, Self::Clear(_))
    }
}

impl Job {
    /// Whether the program in `file`, which now holds `text`, may start. `None` if the job does
    /// not have it.
    #[must_use]
    pub fn gate(&self, file: &str, text: &[u8]) -> Option<Gate> {
        let (_, program) = self.program(file)?;
        let mut blocks = Vec::new();
        let found = Digest::of(text);
        if found != program.sha256 {
            blocks.push(Block::Changed {
                expected: program.sha256.clone(),
                found,
            });
        }
        let all = || self.findings.iter().chain(&program.findings);
        let critical: Vec<Finding> = all()
            .filter(|f| f.severity == Severity::Critical)
            .cloned()
            .collect();
        if !critical.is_empty() {
            blocks.push(Block::Critical(critical));
        }
        Some(if blocks.is_empty() {
            Gate::Clear(all().map(|f| f.severity).max())
        } else {
            Gate::Blocked(blocks)
        })
    }

    /// The program that has to run before the one in `file`: turning, when that one only parts
    /// off.
    #[must_use]
    pub fn runs_after(&self, file: &str) -> Option<&Program> {
        self.beside(file, Does::PartingOff, Does::Turning)
    }

    /// The program that parts off the part the one in `file` turned and left on its bar.
    #[must_use]
    pub fn parted_off_by(&self, file: &str) -> Option<&Program> {
        self.beside(file, Does::Turning, Does::PartingOff)
    }

    /// If the program in `file` does `this`, the one of the same clamping that does `other`.
    fn beside(&self, file: &str, this: Does, other: Does) -> Option<&Program> {
        let (setup, program) = self.program(file)?;
        (program.does == Some(this))
            .then(|| setup.programs.iter().find(|p| p.does == Some(other)))
            .flatten()
    }
}

impl Severity {
    /// For people.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "note",
            Self::Quality => "quality",
            Self::Incomplete => "incomplete",
            Self::Critical => "critical",
        }
    }
}
