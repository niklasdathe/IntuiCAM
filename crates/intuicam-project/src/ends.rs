//! Which end of the part is turned first: the automatic choice of the analysis looks at the
//! part only, so a bore that is wide at the back and narrow in front cannot be reached.
//! Here the part is planned both ways, and the end that leaves less open is taken.

use intuicam_cam::{Plan, Severity};
use intuicam_geom::lathe::revolved_volume;

use crate::Job;

/// What a job leaves open, least first.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
struct Open {
    /// Critical findings: the program is not released.
    refused: bool,
    /// Findings that say the part is not made completely.
    points: usize,
    /// Setups it takes.
    setups: usize,
}

impl Open {
    fn of(job: &mut Job) -> Self {
        let two = job.has_second_setup();
        let plans: Vec<Plan> = if two {
            let m = job.setups().expect("it has a second setup");
            std::iter::once(&m.op1.plan)
                .chain(m.op2.as_ref().map(|s| &s.plan))
                .cloned()
                .collect()
        } else {
            job.plan().ok().cloned().into_iter().collect()
        };
        let count = |s: Severity| {
            plans
                .iter()
                .flat_map(|p| &p.warnings)
                .filter(|w| w.severity == s)
                .count()
        };
        Self {
            refused: plans.is_empty() || count(Severity::Critical) > 0,
            points: count(Severity::Incomplete),
            setups: plans.len(),
        }
    }
}

impl Job {
    /// Whether this job, `other` turned round, does not show a recess or bore that `other`
    /// makes: what the outline does not have cannot be named as left either.
    fn hides(&mut self, other: &mut Self) -> bool {
        let one_setup = !self.has_second_setup();
        let of = |job: &mut Self| {
            let p = &job.analysis().expect("analysed before").profile;
            let v = revolved_volume(&p.finished_section());
            (v, one_setup && !p.back_inner.is_empty())
        };
        let (ours, behind) = of(self);
        behind || ours > of(other).0 * (1.0 + 1e-3)
    }

    /// Turns the part end for end ([`intuicam_analysis::AnalysisOptions::flip`]) when it is
    /// made with less left open that way, and returns whether it did. The end the analysis
    /// chose stays where both do as well.
    ///
    /// For a new part: chamfers, rounds, threads and edits belong to one end, so a job
    /// that has any is left alone.
    pub fn turn_to_better_end(&mut self) -> bool {
        let s = &self.settings;
        if !s.edges.chamfers.is_empty()
            || !s.edges.rounds.is_empty()
            || !s.threads.is_empty()
            || !s.overrides.is_empty()
            || !s.op2_overrides.is_empty()
            || self.analysis().is_err()
        {
            return false;
        }
        let as_is = Open::of(self);
        if !as_is.refused && as_is.points == 0 && as_is.setups == 1 {
            return false;
        }
        let mut turned = self.clone();
        turned.settings.analysis.flip ^= true;
        if turned.analysis().is_err() || Open::of(&mut turned) >= as_is || turned.hides(self) {
            return false;
        }
        *self = turned;
        true
    }
}
