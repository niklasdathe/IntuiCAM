//! Writes `assets/models/collar_shaft.step`: the collar shaft of
//! `intuicam_cam::samples::collar_shaft_section` revolved in the solidcore kernel and
//! written as AP242 by solidcore-step.
//!
//! `cargo run -p intuicam-io --example write_sample`

use std::f64::consts::PI;

use intuicam_cam::samples::collar_shaft_section;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_step::write::product::{bodies, ExportBody, Header};

fn main() {
    let s = collar_shaft_section();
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
            name: "collar shaft".into(),
            record: &record,
            color: None,
            faces: vec![],
            layer: String::new(),
        }],
        &Header {
            file_name: "collar_shaft.step".into(),
            description: "IntuiCAM sample part: collar shaft".into(),
            preprocessor_version: "solidcore-step".into(),
            originating_system: "IntuiCAM write_sample".into(),
            ..Header::default()
        },
    )
    .expect("write");
    std::fs::write("assets/models/collar_shaft.step", text).unwrap();
    println!("wrote assets/models/collar_shaft.step");
}
