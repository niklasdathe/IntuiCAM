//! Opens the saved sample parts (`assets/models/*.intui`) as the front ends do.

use intuicam_project::record::{Model, Opened, Reopened};
use intuicam_project::Job;

/// What the reader of drawings found, as [`Opened::into_job`] takes it.
pub fn model(name: &str, bytes: &[u8]) -> Model {
    let m = intuicam_io::read_model(name, bytes).expect("a drawing");
    Model {
        mesh: m.merged(),
        faces: m.faces,
        labels: m.labels,
        callouts: m.callouts,
        gdt: m.gdt,
    }
}

/// The job of an `.intui` file and what the user is told.
pub fn open(bytes: &[u8]) -> Reopened {
    let opened = Opened::read(bytes).expect("an .intui file");
    let (name, drawing) = opened.drawing();
    let model = model(name, drawing);
    opened.into_job(model).expect("a part")
}

/// The saved sample part `name`.
#[allow(dead_code)] // not every test opens one
pub fn sample(name: &str) -> Job {
    let models = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/models");
    open(&std::fs::read(format!("{models}/{name}.intui")).expect("a saved sample")).job
}
