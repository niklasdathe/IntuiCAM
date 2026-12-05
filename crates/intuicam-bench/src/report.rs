//! The report of a bench run: every case, and per check how many passed.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::case::{CaseOptions, CaseReport};
use crate::check::Status;

/// How one check fared over all cases.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSummary {
    /// Cases it passed.
    pub pass: usize,
    /// Cases it failed.
    pub fail: usize,
    /// Cases it did not run on.
    pub skip: usize,
    /// The seeds it failed on (the first 20).
    pub failed_seeds: Vec<u64>,
}

/// A bench run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    /// What it was run with.
    pub options: CaseOptions,
    /// Per check, by name.
    pub summary: BTreeMap<String, CheckSummary>,
    /// Every case.
    pub cases: Vec<CaseReport>,
}

impl BenchReport {
    /// The report of `cases`.
    #[must_use]
    pub fn new(options: CaseOptions, cases: Vec<CaseReport>) -> Self {
        let mut summary: BTreeMap<String, CheckSummary> = BTreeMap::new();
        for c in &cases {
            for k in &c.checks {
                let s = summary.entry(k.name.clone()).or_default();
                match k.status {
                    Status::Pass => s.pass += 1,
                    Status::Fail => {
                        s.fail += 1;
                        if s.failed_seeds.len() < 20 {
                            s.failed_seeds.push(c.seed);
                        }
                    }
                    Status::Skip => s.skip += 1,
                }
            }
        }
        Self {
            options,
            summary,
            cases,
        }
    }

    /// Cases with no failed check.
    #[must_use]
    pub fn passed(&self) -> usize {
        self.cases.iter().filter(|c| c.passed()).count()
    }

    /// A plain-text table: per check, passes and failures, then each failed case.
    #[must_use]
    pub fn text(&self, failures: usize) -> String {
        let mut s = String::new();
        let _ = writeln!(
            s,
            "{} of {} parts passed every check\n",
            self.passed(),
            self.cases.len()
        );
        let _ = writeln!(
            s,
            "{:<18} {:>6} {:>6} {:>6}  failed seeds",
            "check", "pass", "fail", "skip"
        );
        for (name, c) in &self.summary {
            let _ = writeln!(
                s,
                "{name:<18} {:>6} {:>6} {:>6}  {:?}",
                c.pass, c.fail, c.skip, c.failed_seeds
            );
        }
        let failed: Vec<&CaseReport> = self.cases.iter().filter(|c| !c.passed()).collect();
        if !failed.is_empty() && failures > 0 {
            let _ = writeln!(s, "\nfailures:");
        }
        for c in failed.iter().take(failures) {
            let _ = writeln!(
                s,
                "seed {}{}: {}",
                c.seed,
                if c.tilted { " (moved)" } else { "" },
                c.part
            );
            for k in c.checks.iter().filter(|k| k.status == Status::Fail) {
                let measured = match (k.value, k.limit) {
                    (Some(v), Some(l)) => format!(" {v:.3e} > {l:.3e}"),
                    _ => String::new(),
                };
                let _ = writeln!(s, "  {}{measured}: {}", k.name, k.detail);
            }
        }
        s
    }
}
