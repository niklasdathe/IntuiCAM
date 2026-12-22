//! A job with its stages already computed, to hand to a front end that should not spend
//! the time: the web app opens on a sample part solved when the page was built.

use serde::{Deserialize, Serialize};

use crate::{
    Cached, CheckReport, Job, JobError, MultiSetupPlan, PartAnalysis, Posted, Program, Project,
};

/// A posted program of a [`SolvedJob`] and what reading it back found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolvedProgram {
    /// The program.
    pub program: Program,
    /// What reading it back found, without [`CheckReport::material`] once written: that is
    /// for the comparison with a LinuxCNC run, which plans for itself.
    pub readback: CheckReport,
}

/// A job and the results of its stages. Only for the build that wrote it: nothing in it
/// tells whether another version of the planner would give the same, so it is made with
/// the front end that reads it and never saved as a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolvedJob {
    /// The part and its settings.
    pub project: Project,
    /// [`Job::analysis`].
    pub analysis: PartAnalysis,
    /// [`Job::setups`].
    pub setups: MultiSetupPlan,
    /// [`Job::setup_program`] and [`Job::setup_readback`] of each setup.
    pub programs: Vec<SolvedProgram>,
}

impl Job {
    /// Runs every stage of the part in its setups and returns the results.
    ///
    /// # Errors
    ///
    /// Those of [`Job::setups`] and [`Job::setup_program`].
    pub fn solve(&mut self) -> Result<SolvedJob, JobError> {
        let analysis = self.analysis()?.clone();
        let setups = self.setups()?.clone();
        let numbers = if setups.op2.is_some() { 1..=2 } else { 1..=1 };
        let programs = numbers
            .map(|n| {
                Ok(SolvedProgram {
                    program: self.setup_program(n)?.clone(),
                    readback: self.setup_readback(n)?.clone(),
                })
            })
            .collect::<Result<_, JobError>>()?;
        Ok(SolvedJob {
            project: self.to_project(),
            analysis,
            setups,
            programs,
        })
    }

    /// A job that has these results: no stage runs until a setting changes.
    #[must_use]
    pub fn from_solved(solved: SolvedJob) -> Self {
        let mut job = Self::from_project(solved.project);
        job.analysis = Some(Cached {
            key: job.analysis_key(),
            value: Ok(solved.analysis),
        });
        job.setups = Some(Cached {
            key: job.setups_key(),
            value: Ok(solved.setups),
        });
        let programs = solved.programs.into_iter().map(|p| {
            Ok(Posted {
                program: p.program,
                readback: p.readback,
            })
        });
        job.setup_programs = Some(Cached {
            key: (job.setups_key(), job.post_key()),
            value: Ok(programs.collect()),
        });
        job
    }
}
