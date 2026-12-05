//! Writes the sample parts under `assets/models/`: the sections of
//! `intuicam_cam::samples` (`collar_shaft_section`, `threaded_sleeve_section`) revolved
//! in the solidcore kernel and written as AP242 by solidcore-step.
//!
//! `cargo run -p intuicam-io --example write_sample`

use intuicam_cam::samples::{collar_shaft_section, threaded_sleeve_section};
use intuicam_geom::lathe::Zr;

fn main() {
    write(&collar_shaft_section(), "collar_shaft", "collar shaft");
    write(
        &threaded_sleeve_section(),
        "threaded_sleeve",
        "threaded sleeve",
    );
}

fn write(s: &[Zr], file: &str, name: &str) {
    let text =
        intuicam_io::revolved_section_step(s, name, &format!("IntuiCAM sample part: {name}"))
            .expect("write");
    let path = format!("assets/models/{file}.step");
    std::fs::write(&path, text).unwrap();
    println!("wrote {path}");
}
