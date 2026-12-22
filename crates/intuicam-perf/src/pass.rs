//! One pass of the pipeline, as `intuicam plan` runs it for one setup: the input in
//! memory to the checked program, on a fresh [`Job`] so no cache of an earlier pass
//! is used.

use std::time::Instant;

use intuicam_cam::FitRequest;
use intuicam_project::{Job, Settings};

use crate::corpus::Input;

/// Deterministic counts of what a pass made: the same on every run of a case, so a
/// changed count means the work changed, not the machine.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Outcome {
    /// Triangles of the part's mesh.
    pub triangles: usize,
    /// Points of the analysed outer profile.
    pub profile_points: usize,
    /// Operations planned.
    pub operations: usize,
    /// Lines of the program, 0 when none was posted.
    pub program_lines: usize,
    /// The error that stopped the pass, if any.
    pub error: Option<String>,
}

/// Runs one pass and returns its wall time (s) and what it made. Programs are posted
/// even when the simulation finds something critical (`release_unverified`), so that
/// every stage runs on every case.
#[must_use]
pub fn run(name: &str, input: &Input) -> (f64, Outcome) {
    let start = Instant::now();
    let outcome = run_inner(name, input);
    (start.elapsed().as_secs_f64(), outcome)
}

/// The program one pass posts for this input (the text a later version must
/// reproduce byte for byte when it only claims to be faster).
///
/// # Errors
///
/// What stopped the pass.
pub fn program(name: &str, input: &Input) -> Result<String, String> {
    let mut job = job_for(name, input)?;
    job.program()
        .map(|p| p.text.clone())
        .map_err(|e| e.to_string())
}

fn job_for(name: &str, input: &Input) -> Result<Job, String> {
    let mut job = Job::new(Settings {
        release_unverified: true,
        ..Settings::default()
    });
    match input {
        Input::Mesh(mesh) => job.set_part(name, mesh.clone()),
        Input::Step(text) => {
            let model = intuicam_io::read_model(&format!("{name}.step"), text.as_bytes())
                .map_err(|e| e.to_string())?;
            let (fits, _, _) = FitRequest::from_linked_callouts(&model.callouts, &model.faces);
            job.settings.fits = fits;
            job.set_part_with_faces(name, model.merged(), model.faces.clone());
            job.set_callouts(model.callouts.clone());
            job.set_gdt(model.gdt.clone());
        }
    }
    Ok(job)
}

fn run_inner(name: &str, input: &Input) -> Outcome {
    let mut out = Outcome::default();
    let mut job = match job_for(name, input) {
        Ok(j) => j,
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    out.triangles = job.part().map_or(0, |m| m.triangles.len());
    match job.analysis() {
        Ok(a) => out.profile_points = a.profile.outer.len(),
        Err(e) => {
            out.error = Some(e.to_string());
            return out;
        }
    }
    match job.plan() {
        Ok(p) => out.operations = p.operations.len(),
        Err(e) => {
            out.error = Some(e.to_string());
            return out;
        }
    }
    match job.program() {
        Ok(p) => out.program_lines = p.text.lines().count(),
        Err(e) => out.error = Some(e.to_string()),
    }
    out
}
