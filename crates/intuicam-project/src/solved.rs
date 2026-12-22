//! The results of a job's stages, computed in one place and shown in another. A front end
//! must answer while a part is planned, so it has the stages computed off its own thread
//! ([`Job::results`]) and takes the results ([`Job::set_results`]); the web app opens on a
//! sample part solved when the page was built ([`Job::solve`], [`Job::from_solved`]).

use serde::{Deserialize, Serialize};

use crate::{
    Cached, CheckReport, Job, JobError, MultiSetupPlan, PartAnalysis, Plan, Posted, Program,
    Project, Settings,
};

/// A posted program and what reading it back found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolvedProgram {
    /// The program.
    pub program: Program,
    /// What reading it back found, without [`CheckReport::material`] once written: that is
    /// for the comparison with a LinuxCNC run, which plans for itself.
    pub readback: CheckReport,
}

/// What the stages of a job gave for one state of its settings: everything a front end
/// shows, each stage's refusal included.
///
/// Only for the build that wrote it: nothing in it tells whether another version of the
/// planner would give the same, so it is never saved with a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Results {
    /// [`Job::analysis`].
    pub analysis: Result<PartAnalysis, JobError>,
    /// [`Job::setups`]; `None` without an analysis.
    pub setups: Option<Result<MultiSetupPlan, JobError>>,
    /// [`Job::setup_program`] and [`Job::setup_readback`] of each setup of a part made in
    /// two.
    pub setup_programs: Vec<Result<SolvedProgram, JobError>>,
    /// [`Job::plan`] of a part that is not made in two setups.
    pub plan: Option<Result<Plan, JobError>>,
    /// [`Job::program`] and [`Job::readback`] of that plan.
    pub program: Option<Result<SolvedProgram, JobError>>,
}

impl Results {
    /// Every stage refused for the same reason.
    #[must_use]
    pub fn refused(why: JobError) -> Self {
        Self {
            analysis: Err(why),
            setups: None,
            setup_programs: Vec::new(),
            plan: None,
            program: None,
        }
    }

    /// The first stage's refusal, if any.
    #[must_use]
    pub fn error(&self) -> Option<&JobError> {
        fn err<T>(r: &Result<T, JobError>) -> Option<&JobError> {
            r.as_ref().err()
        }
        err(&self.analysis)
            .or_else(|| self.setups.as_ref().and_then(err))
            .or_else(|| self.setup_programs.iter().find_map(err))
            .or_else(|| self.plan.as_ref().and_then(err))
            .or_else(|| self.program.as_ref().and_then(err))
    }
}

/// A job and the results of its stages, made with the front end that reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolvedJob {
    /// The part and its settings.
    pub project: Project,
    /// What its stages gave.
    pub results: Results,
}

fn solved(posted: Result<&Posted, JobError>) -> Result<SolvedProgram, JobError> {
    posted.map(|p| SolvedProgram {
        program: p.program.clone(),
        readback: p.readback.clone(),
    })
}

fn posted(solved: Result<SolvedProgram, JobError>) -> Result<Posted, JobError> {
    solved.map(|p| Posted {
        program: p.program,
        readback: p.readback,
    })
}

impl Job {
    /// Runs the stages a front end shows, those whose inputs changed since the last time,
    /// and returns what they gave: for a part made in two setups the setups and their
    /// programs, otherwise the plan and its program.
    pub fn results(&mut self) -> Results {
        let analysis = match self.analysis() {
            Ok(a) => a.clone(),
            Err(e) => return Results::refused(e),
        };
        let setups = self.setups().cloned();
        let mut results = Results {
            analysis: Ok(analysis),
            setup_programs: Vec::new(),
            plan: None,
            program: None,
            setups: None,
        };
        if setups.as_ref().is_ok_and(|m| m.op2.is_some()) {
            results.setup_programs = [1, 2].map(|n| solved(self.setup_posted(n))).into();
        } else {
            let plan = self.plan().cloned();
            results.program = plan.is_ok().then(|| solved(self.posted()));
            results.plan = Some(plan);
        }
        results.setups = Some(setups);
        results
    }

    /// Takes `results` as what this job's part gives with `settings`: no stage runs until
    /// a setting changes. They must come from [`Job::results`] of a job with the same part.
    pub fn set_results(&mut self, settings: Settings, results: Results) {
        self.settings = settings;
        let setups_key = self.setups_key();
        let post_key = self.post_key();
        self.analysis = Some(Cached {
            key: self.analysis_key(),
            value: results.analysis,
        });
        self.setup_programs = (!results.setup_programs.is_empty()).then(|| Cached {
            key: (setups_key.clone(), post_key.clone()),
            value: Ok(results.setup_programs.into_iter().map(posted).collect()),
        });
        self.setups = results.setups.map(|value| Cached {
            key: setups_key,
            value,
        });
        self.plan = results.plan.map(|value| Cached {
            key: self.plan_key(),
            value,
        });
        self.program = results.program.map(|p| Cached {
            key: post_key,
            value: posted(p),
        });
    }

    /// Marks the job as being computed elsewhere: until [`Job::set_results`], or a change
    /// of the settings, every stage answers [`JobError::Pending`] and none runs.
    pub fn set_pending(&mut self) {
        self.set_results(self.settings.clone(), Results::refused(JobError::Pending));
    }

    /// Whether the job waits for its first results ([`Job::set_pending`]).
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.analysis
            .as_ref()
            .is_some_and(|c| c.value == Err(JobError::Pending))
    }

    /// Runs every stage and returns the job with its results.
    ///
    /// # Errors
    ///
    /// The first stage's refusal.
    pub fn solve(&mut self) -> Result<SolvedJob, JobError> {
        let results = self.results();
        match results.error() {
            Some(e) => Err(e.clone()),
            None => Ok(SolvedJob {
                project: self.to_project(),
                results,
            }),
        }
    }

    /// A job that has these results: no stage runs until a setting changes.
    #[must_use]
    pub fn from_solved(solved: SolvedJob) -> Self {
        let mut job = Self::from_project(solved.project);
        job.set_results(job.settings.clone(), solved.results);
        job
    }
}
