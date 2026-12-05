//! Writes the sample parts under `assets/models/`: the sections of
//! `intuicam_cam::samples` (`collar_shaft_section`, `threaded_sleeve_section`) revolved
//! in the solidcore kernel and written as AP242 by solidcore-step.
//!
//! `cargo run -p intuicam-io --example write_sample`

use std::f64::consts::PI;

use intuicam_cam::samples::{collar_shaft_section, threaded_sleeve_section};
use intuicam_geom::lathe::Zr;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_step::write::product::{bodies, ExportBody, Header};

fn main() {
    write(&collar_shaft_section(), "collar_shaft", "collar shaft");
    write(
        &threaded_sleeve_section(),
        "threaded_sleeve",
        "threaded sleeve",
    );
}

fn write(s: &[Zr], file: &str, name: &str) {
    let n = s.len();
    let curves: Vec<Curve> = (0..n)
        .map(|i| (s[i], s[(i + 1) % n]))
        .filter(|(a, b)| a.r > 0.0 || b.r > 0.0)
        .map(|(a, b)| Curve::Line {
            start: [a.r, 0.0, a.z],
            end: [b.r, 0.0, b.z],
        })
        .collect();
    let body = revolve(&curves, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false).expect("revolve");
    let (record, _) = body.to_record().expect("record");
    let text = bodies(
        vec![ExportBody {
            name: name.into(),
            record: &record,
            color: None,
            faces: vec![],
            layer: String::new(),
        }],
        &Header {
            file_name: format!("{file}.step"),
            description: format!("IntuiCAM sample part: {name}"),
            preprocessor_version: "solidcore-step".into(),
            originating_system: "IntuiCAM write_sample".into(),
            ..Header::default()
        },
    )
    .expect("write");
    let path = format!("assets/models/{file}.step");
    std::fs::write(&path, text).unwrap();
    println!("wrote {path}");
}
