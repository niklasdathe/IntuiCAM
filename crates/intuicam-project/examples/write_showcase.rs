//! Writes the two showcase sample parts of the app (`assets/models/`).
//!
//! 1. `cargo run -p intuicam-project --example write_showcase -- step <dir>` writes the
//!    sections of `intuicam_cam::samples` (`showcase_shaft_section`,
//!    `showcase_sleeve_section`) revolved in the solidcore kernel as AP242 STEP into
//!    `<dir>`.
//! 2. `scripts/samples/build_samples.sh` adds their ISO 286 classes as semantic PMI with
//!    Open CASCADE's writer (`tests/reference/step/write_fits.py`, offline) and writes
//!    `assets/models/showcase_*.step`.
//! 3. `cargo run -p intuicam-project --example write_showcase -- project` reads those
//!    STEP files as the app reads a part (exact faces and PMI included) and saves each as
//!    an `.intui` file with what a user would set up on it: threads, single-edge
//!    chamfers and roundovers, and edits of the planner's operations.

use intuicam_cam::samples::{showcase_shaft_section, showcase_sleeve_section};
use intuicam_project::record::Model;
use intuicam_project::samples::{showcase_shaft_settings, showcase_sleeve_settings};
use intuicam_project::{FitRequest, Job, Settings};
use intuicam_tooling::MachineProfile;

const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/models");

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("step") => {
            let dir = args.get(2).expect("output directory");
            std::fs::create_dir_all(dir).unwrap();
            for (s, file, name) in [
                (showcase_shaft_section(), "showcase_shaft", "showcase shaft"),
                (
                    showcase_sleeve_section(),
                    "showcase_sleeve",
                    "showcase sleeve",
                ),
            ] {
                let text = intuicam_io::revolved_section_step(
                    &s,
                    name,
                    &format!("IntuiCAM sample part: {name}"),
                )
                .expect("write");
                let path = format!("{dir}/{file}.step");
                std::fs::write(&path, text).unwrap();
                println!("wrote {path}");
            }
        }
        Some("project") => {
            for (file, settings) in [
                ("showcase_shaft", showcase_shaft_settings()),
                ("showcase_sleeve", showcase_sleeve_settings()),
            ] {
                // the project files stay on the machine LinuxCNC's recorded runs of them are of
                let settings = Settings {
                    machine: MachineProfile::modulathe_v2(),
                    ..settings
                };
                let path = format!("{MODELS}/{file}.intui");
                std::fs::write(&path, project(file, settings)).unwrap();
                println!("wrote {path}");
            }
        }
        _ => eprintln!("usage: write_showcase step <dir> | project"),
    }
}

/// The part read from its STEP file as the app reads it (exact faces, PMI fits), planned
/// with `settings`, as an `.intui` file.
fn project(file: &str, mut settings: Settings) -> Vec<u8> {
    let name = format!("{file}.step");
    let bytes = std::fs::read(format!("{MODELS}/{name}")).expect("run build_samples.sh first");
    let m = intuicam_io::read_model(&name, &bytes).expect("read STEP");
    let (fits, left_out, notes) = FitRequest::from_linked_callouts(&m.callouts, &m.faces);
    assert!(
        left_out.is_empty() && notes.is_empty(),
        "{left_out:?} {notes:?}"
    );
    assert!(!fits.is_empty(), "{name}: no PMI fit read");
    settings.fits = fits;
    let mut job = Job::new(settings);
    let model = Model {
        mesh: m.merged(),
        faces: m.faces,
        labels: m.labels,
        callouts: m.callouts,
        gdt: m.gdt,
    };
    job.set_model(file, model);
    job.set_drawing(name, bytes);
    let saved = job.save().expect("save");
    assert!(saved.notes.is_empty(), "{:?}", saved.notes);
    saved.bytes
}
