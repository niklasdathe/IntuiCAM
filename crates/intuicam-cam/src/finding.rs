//! What planning, simulation and the check of the posted program report, and how much
//! each report weighs.
//!
//! The classes follow the risk thinking of ISO 12100 (safety of machinery: a hazard is
//! dealt with before anything else) and the nonconformity grading of ISO 2859-1
//! (critical, major, minor): a program with a *critical* finding is not released as a
//! verified program. No standard names the classes of a CAM report; these names are
//! IntuiCAM's own.

use serde::{Deserialize, Serialize};

/// How much a finding weighs, from the least to the most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Severity {
    /// Worth knowing; the program makes the part as modelled.
    Info,
    /// The part is made, but a tolerance or surface requirement may not be held.
    Quality,
    /// Part of the part is left unmachined (a bore, a groove, a thread, the cut-off).
    Incomplete,
    /// Running the program could damage the part, the tool or the machine: a gouge, a
    /// rapid through material, a move outside the machine's travel, a feed with the
    /// spindle stopped, a program that does not read back as planned. Such a program
    /// is not released as verified.
    Critical,
}

impl Severity {
    /// Upper-case label written into program headers.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "NOTE",
            Self::Quality => "QUALITY",
            Self::Incomplete => "INCOMPLETE",
            Self::Critical => "CRITICAL",
        }
    }
}

/// One report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// How much it weighs.
    pub severity: Severity,
    /// What it says, for people.
    pub message: String,
}

impl Finding {
    /// A finding of this severity.
    #[must_use]
    pub fn new(severity: Severity, message: impl Into<String>) -> Self {
        Self {
            severity,
            message: message.into(),
        }
    }

    /// [`Severity::Info`].
    #[must_use]
    pub fn info(message: impl Into<String>) -> Self {
        Self::new(Severity::Info, message)
    }

    /// [`Severity::Quality`].
    #[must_use]
    pub fn quality(message: impl Into<String>) -> Self {
        Self::new(Severity::Quality, message)
    }

    /// [`Severity::Incomplete`].
    #[must_use]
    pub fn incomplete(message: impl Into<String>) -> Self {
        Self::new(Severity::Incomplete, message)
    }

    /// [`Severity::Critical`].
    #[must_use]
    pub fn critical(message: impl Into<String>) -> Self {
        Self::new(Severity::Critical, message)
    }

    /// `true` for [`Severity::Critical`].
    #[must_use]
    pub fn is_critical(&self) -> bool {
        self.severity == Severity::Critical
    }
}

impl std::ops::Deref for Finding {
    type Target = str;
    fn deref(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: ISO 2859-1 grades nonconformities critical above major above minor;
    // the order here must keep critical on top so that `max` finds what blocks release.
    #[test]
    fn critical_outranks_everything() {
        let all = [
            Severity::Info,
            Severity::Quality,
            Severity::Incomplete,
            Severity::Critical,
        ];
        assert_eq!(all.iter().max(), Some(&Severity::Critical));
        assert!(Severity::Incomplete > Severity::Quality);
        assert!(Finding::critical("x").is_critical());
        assert!(Finding::incomplete("x").contains('x'));
    }
}
