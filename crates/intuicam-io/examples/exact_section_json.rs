//! Prints the exact `(z, r)` section of a STEP file's bodies about world z as JSON:
//! `cargo run -p intuicam-io --example exact_section_json -- part.step > section.json`.
use intuicam_geom::exact::{exact_section, PartAxis};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: exact_section_json <part.step>");
    let bytes = std::fs::read(&path).expect("read");
    let faces = intuicam_io::read_model(&path, &bytes).expect("step").faces;
    let axis = PartAxis {
        origin: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
    };
    let sec = exact_section(&faces, axis);
    println!("{}", serde_json::to_string(&sec).expect("json"));
}
