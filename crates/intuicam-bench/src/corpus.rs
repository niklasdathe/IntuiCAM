//! The corpus: named profiles of seed ranges, read from
//! `tests/reference/bench/corpus.json`, run as a ratchet.
//!
//! The corpus holds no parts, only how to generate them (a generated, seed-deterministic
//! corpus, see `tests/reference/bench/SOURCE.md`). Every case that fails a check and is
//! not listed as a known failure is a regression; every listed known failure that now
//! passes must be removed from the list, so the list only ever shrinks.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::case::{run_case, CaseOptions, CaseReport};
use crate::check::Status;
use crate::generate::GeneratorOptions;
use crate::report::BenchReport;

/// The manifest shipped with the repository.
pub const BUILTIN: &str = include_str!("../../../tests/reference/bench/corpus.json");

/// A check a case is known to fail today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownFailure {
    /// The case's seed.
    pub seed: u64,
    /// The check that fails.
    pub check: String,
    /// Why it fails, honestly.
    pub reason: String,
    /// The roadmap item that fixes it (`docs/roadmap.md`), e.g. `backlog 3a`.
    pub waits_on: String,
}

/// A check many parts of a profile fail today for one reason, a gap of the planner rather
/// than of single parts. It is a ratchet too: it holds every part to the worst result
/// recorded, and must be removed once no part fails the check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnownGap {
    /// The check that fails.
    pub check: String,
    /// The worst result allowed, as a multiple of the check's limit: anything worse is a
    /// new failure.
    pub at_most: f64,
    /// Why it fails, honestly.
    pub reason: String,
    /// The issue or roadmap item that fixes it.
    pub waits_on: String,
}

/// How a [`KnownGap`] fared in a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GapResult {
    /// The gap.
    pub gap: KnownGap,
    /// Parts that fail the check within the gap's bound.
    pub cases: usize,
    /// The worst of them, as a multiple of the limit.
    pub worst: f64,
    /// Its seed.
    pub seed: u64,
    /// What was measured there.
    pub detail: String,
}

/// A named run of seeds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// Name, e.g. `generic-ci`.
    pub name: String,
    /// What the profile is for.
    #[serde(default)]
    pub description: String,
    /// Tool library id.
    pub tools: String,
    /// First seed.
    pub seed_start: u64,
    /// Number of seeds.
    pub count: u64,
    /// Turn and move half of the parts before the analysis.
    #[serde(default = "yes")]
    pub tilt: bool,
    /// Generator options (those not given are the defaults).
    #[serde(default)]
    pub generator: GeneratorOptions,
    /// Run by the CI test (`cargo test`), not only by the `corpus` command.
    #[serde(default)]
    pub ci: bool,
    /// Checks the profile's cases fail today.
    #[serde(default)]
    pub known_failures: Vec<KnownFailure>,
    /// Checks many of its cases fail today for one reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_gaps: Vec<KnownGap>,
}

fn yes() -> bool {
    true
}

impl Profile {
    /// The options its cases are run with.
    #[must_use]
    pub fn case_options(&self) -> CaseOptions {
        CaseOptions {
            generator: self.generator.clone(),
            tools: self.tools.clone(),
            tilt: self.tilt,
            ..CaseOptions::default()
        }
    }
}

/// The manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Corpus {
    /// Format version.
    pub version: u32,
    /// The profiles.
    pub profiles: Vec<Profile>,
}

impl Corpus {
    /// Reads a manifest.
    ///
    /// # Errors
    ///
    /// The parse error.
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("not a corpus manifest: {e}"))
    }

    /// The manifest shipped with the repository.
    ///
    /// # Panics
    ///
    /// When the shipped manifest is broken (a test catches that).
    #[must_use]
    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("the shipped corpus manifest parses")
    }

    /// A profile by name.
    #[must_use]
    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }
}

/// What a profile's run found, set against its known failures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileResult {
    /// The profile's name.
    pub profile: String,
    /// Every case.
    pub report: BenchReport,
    /// Failed checks that are not listed: regressions, `(seed, check, detail)`.
    pub unexpected: Vec<(u64, String, String)>,
    /// Listed failures that still fail, with what the check measured: never hidden,
    /// every report and CI run lists them.
    pub still_failing: Vec<(KnownFailure, String)>,
    /// Listed failures that now pass: remove them from the manifest.
    pub fixed: Vec<KnownFailure>,
    /// Known gaps that parts still fall into.
    #[serde(default)]
    pub gaps: Vec<GapResult>,
    /// Known gaps no part falls into any more: remove them from the manifest.
    #[serde(default)]
    pub closed_gaps: Vec<KnownGap>,
}

impl ProfileResult {
    /// `true` when nothing unexpected failed and no listed failure or gap was fixed.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.unexpected.is_empty() && self.fixed.is_empty() && self.closed_gaps.is_empty()
    }

    /// Cases whose every check passed.
    #[must_use]
    pub fn passed(&self) -> usize {
        self.report.passed()
    }

    /// A plain-text account.
    #[must_use]
    pub fn text(&self, failures: usize) -> String {
        use std::fmt::Write as _;
        let mut s = format!(
            "profile {}: {} of {} cases pass every check; {} NEW failures, {} KNOWN failures still failing, {} known failures now fixed\n",
            self.profile,
            self.passed(),
            self.report.cases.len(),
            self.unexpected.len(),
            self.still_failing.len(),
            self.fixed.len()
        );
        for (k, detail) in &self.still_failing {
            let _ = writeln!(
                s,
                "  KNOWN FAILURE seed {} {}: {detail} (why: {}; waits on {})",
                k.seed, k.check, k.reason, k.waits_on
            );
        }
        for g in &self.gaps {
            let _ = writeln!(
                s,
                "  KNOWN GAP {}: {} parts, worst {:.3} times the limit (up to {} allowed), seed {}: {} (why: {}; waits on {})",
                g.gap.check, g.cases, g.worst, g.gap.at_most, g.seed, g.detail, g.gap.reason, g.gap.waits_on
            );
        }
        for g in &self.closed_gaps {
            let _ = writeln!(
                s,
                "  CLOSED GAP {}: no part fails it any more: remove it from the known gaps of the corpus manifest (waited on {})",
                g.check, g.waits_on
            );
        }
        for (seed, check, detail) in &self.unexpected {
            let _ = writeln!(s, "  NEW FAILURE seed {seed} {check}: {detail}");
        }
        for k in &self.fixed {
            let _ = writeln!(
                s,
                "  FIXED seed {} {} now passes: remove it from the known failures of the corpus manifest (was: {}; waited on {})",
                k.seed, k.check, k.reason, k.waits_on
            );
        }
        if failures > 0 {
            s.push_str(&self.report.text(failures));
        }
        s
    }

    /// GitHub Actions workflow commands: an error per new failure and per known failure
    /// now fixed, a warning per known failure still failing, so none is hidden in a
    /// green run.
    #[must_use]
    pub fn github_annotations(&self) -> String {
        use std::fmt::Write as _;
        let esc = |t: &str| {
            t.replace('%', "%25")
                .replace('\r', "%0D")
                .replace('\n', "%0A")
        };
        let mut s = String::new();
        for (seed, check, detail) in &self.unexpected {
            let _ = writeln!(
                s,
                "::error title=bench {} seed {seed}: new failure of {check}::{}",
                self.profile,
                esc(detail)
            );
        }
        for k in &self.fixed {
            let _ = writeln!(
                s,
                "::error title=bench {} seed {}: known failure of {} now passes::remove it from tests/reference/bench/corpus.json",
                self.profile, k.seed, k.check
            );
        }
        for g in &self.closed_gaps {
            let _ = writeln!(
                s,
                "::error title=bench {}: known gap of {} is closed::remove it from tests/reference/bench/corpus.json",
                self.profile, g.check
            );
        }
        for g in &self.gaps {
            let _ = writeln!(
                s,
                "::warning title=bench {}: known gap of {} on {} parts::worst seed {}: {} (why: {}; waits on {})",
                self.profile,
                g.gap.check,
                g.cases,
                g.seed,
                esc(&g.detail),
                esc(&g.gap.reason),
                esc(&g.gap.waits_on)
            );
        }
        for (k, detail) in &self.still_failing {
            let _ = writeln!(
                s,
                "::warning title=bench {} seed {}: known failure of {}::{} (why: {}; waits on {})",
                self.profile,
                k.seed,
                k.check,
                esc(detail),
                esc(&k.reason),
                esc(&k.waits_on)
            );
        }
        s
    }

    /// A Markdown table of every failing check, new and known, for a CI job summary.
    #[must_use]
    pub fn markdown(&self) -> String {
        use std::fmt::Write as _;
        let cell = |t: &str| t.replace('|', "\\|").replace('\n', " ");
        let mut s = format!(
            "### {}: {} of {} cases pass every check\n\n",
            self.profile,
            self.passed(),
            self.report.cases.len()
        );
        if self.ok() && self.still_failing.is_empty() && self.gaps.is_empty() {
            s.push_str("No failing check.\n\n");
            return s;
        }
        s.push_str(
            "| status | seed | check | measured | why | waits on |\n|---|---|---|---|---|---|\n",
        );
        for (seed, check, detail) in &self.unexpected {
            let _ = writeln!(s, "| :x: NEW | {seed} | {check} | {} | | |", cell(detail));
        }
        for k in &self.fixed {
            let _ = writeln!(
                s,
                "| :x: FIXED, remove from list | {} | {} | passes | {} | {} |",
                k.seed,
                k.check,
                cell(&k.reason),
                cell(&k.waits_on)
            );
        }
        for g in &self.closed_gaps {
            let _ = writeln!(
                s,
                "| :x: CLOSED GAP, remove from list | | {} | passes | {} | {} |",
                g.check,
                cell(&g.reason),
                cell(&g.waits_on)
            );
        }
        for g in &self.gaps {
            let _ = writeln!(
                s,
                "| :warning: KNOWN GAP, {} parts | {} (worst) | {} | {} | {} | {} |",
                g.cases,
                g.seed,
                g.gap.check,
                cell(&g.detail),
                cell(&g.gap.reason),
                cell(&g.gap.waits_on)
            );
        }
        for (k, detail) in &self.still_failing {
            let _ = writeln!(
                s,
                "| :warning: KNOWN | {} | {} | {} | {} | {} |",
                k.seed,
                k.check,
                cell(detail),
                cell(&k.reason),
                cell(&k.waits_on)
            );
        }
        s.push('\n');
        s
    }
}

/// Runs the cases of `seeds` in parallel, in seed order.
#[must_use]
pub fn run_cases(opts: &CaseOptions, seeds: std::ops::Range<u64>) -> Vec<CaseReport> {
    let seeds: Vec<u64> = seeds.collect();
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(seeds.len().max(1));
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, CaseReport)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&seed) = seeds.get(i) else { break };
                        local.push((i, run_case(seed, opts).report));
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
    done.into_iter().map(|(_, r)| r).collect()
}

/// Runs `profile` and sets the result against its known failures.
#[must_use]
pub fn run_profile(profile: &Profile) -> ProfileResult {
    let opts = profile.case_options();
    let cases = run_cases(
        &opts,
        profile.seed_start..profile.seed_start + profile.count,
    );
    let failing: BTreeSet<(u64, String)> = cases
        .iter()
        .flat_map(|c| {
            c.checks
                .iter()
                .filter(|k| k.status == Status::Fail)
                .map(|k| (c.seed, k.name.clone()))
        })
        .collect();
    let known: BTreeSet<(u64, String)> = profile
        .known_failures
        .iter()
        .map(|k| (k.seed, k.check.clone()))
        .collect();
    let mut unexpected = Vec::new();
    let mut gaps: Vec<GapResult> = Vec::new();
    for (c, k) in cases
        .iter()
        .flat_map(|c| c.checks.iter().map(move |k| (c, k)))
        .filter(|(c, k)| k.status == Status::Fail && !known.contains(&(c.seed, k.name.clone())))
    {
        let share = match (k.value, k.limit) {
            (Some(v), Some(l)) if l > 0.0 => v / l,
            _ => f64::INFINITY,
        };
        let gap = profile
            .known_gaps
            .iter()
            .find(|g| g.check == k.name && share <= g.at_most);
        let Some(gap) = gap else {
            unexpected.push((c.seed, k.name.clone(), k.detail.clone()));
            continue;
        };
        let i = gaps
            .iter()
            .position(|g| g.gap.check == gap.check)
            .unwrap_or_else(|| {
                gaps.push(GapResult {
                    gap: gap.clone(),
                    cases: 0,
                    worst: 0.0,
                    seed: c.seed,
                    detail: String::new(),
                });
                gaps.len() - 1
            });
        let g = &mut gaps[i];
        g.cases += 1;
        if share > g.worst {
            (g.worst, g.seed, g.detail) = (share, c.seed, k.detail.clone());
        }
    }
    let closed_gaps = profile
        .known_gaps
        .iter()
        .filter(|g| !failing.iter().any(|(_, check)| *check == g.check))
        .cloned()
        .collect();
    let fixed = profile
        .known_failures
        .iter()
        .filter(|k| !failing.contains(&(k.seed, k.check.clone())))
        .cloned()
        .collect();
    let still_failing = profile
        .known_failures
        .iter()
        .filter_map(|k| {
            let c = cases.iter().find(|c| c.seed == k.seed)?;
            let r = c
                .checks
                .iter()
                .find(|r| r.name == k.check && r.status == Status::Fail)?;
            Some((k.clone(), r.detail.clone()))
        })
        .collect();
    ProfileResult {
        profile: profile.name.clone(),
        report: BenchReport::new(opts, cases),
        unexpected,
        still_failing,
        fixed,
        gaps,
        closed_gaps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: the manifest's own contract (SOURCE.md): it parses, profile names are
    // unique, every tool library id exists, and each known failure lies in its profile's
    // seed range and carries a reason and a roadmap item.
    #[test]
    fn the_shipped_manifest_is_well_formed() {
        let c = Corpus::builtin();
        let names: BTreeSet<_> = c.profiles.iter().map(|p| &p.name).collect();
        assert_eq!(names.len(), c.profiles.len());
        for p in &c.profiles {
            assert!(
                intuicam_tooling::ToolLibrary::builtin_by_id(&p.tools).is_some(),
                "{}",
                p.name
            );
            for k in &p.known_failures {
                assert!(
                    (p.seed_start..p.seed_start + p.count).contains(&k.seed),
                    "{}: seed {}",
                    p.name,
                    k.seed
                );
                assert!(!k.reason.is_empty() && !k.waits_on.is_empty());
            }
            for g in &p.known_gaps {
                assert!(g.at_most > 1.0 && !g.reason.is_empty() && !g.waits_on.is_empty());
            }
        }
    }
}
