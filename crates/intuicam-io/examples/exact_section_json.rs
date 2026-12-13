//! Prints the exact `(z, r)` section of a one-body STEP file about world z as JSON:
//! `cargo run -p intuicam-io --example exact_section_json -- part.step > section.json`.
use intuicam_geom::exact::{exact_section, PartAxis};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: exact_section_json <part.step>");
    let text = std::fs::read_to_string(&path).expect("read");
    let m = intuicam_io::read_step(&text, &intuicam_io::StepOptions::default()).expect("step");
    let faces: Vec<_> = m.bodies[0]
        .analytic_faces
        .iter()
        .filter_map(intuicam_io::step::AnalyticFace::to_exact)
        .collect();
    let axis = PartAxis {
        origin: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
    };
    let sec = exact_section(&faces, axis);
    println!("{}", serde_json::to_string(&sec).expect("json"));
}
