//! Sample sheets as SVG: `cargo run -p intuicam-drawing --example sheets -- OUT_DIR`.

use std::error::Error;
use std::path::PathBuf;

use intuicam_drawing::sheet::SheetSize;
use intuicam_drawing::title_block::{Notes, TitleBlock};
use intuicam_drawing::view::{Representation, Thread, ThreadSide, ViewOptions};
use intuicam_geom::exact::{exact_section, ExactFace, ExactSection, PartAxis};
use intuicam_io::{read_step, StepOptions};

const REFERENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/reference");

fn section(file: &str) -> Result<ExactSection, Box<dyn Error>> {
    let text = std::fs::read_to_string(format!("{REFERENCE}/{file}"))?;
    let model = read_step(&text, &StepOptions::default())?;
    let body = model.bodies.first().ok_or("no body")?;
    let faces: Vec<ExactFace> = body
        .analytic_faces
        .iter()
        .filter_map(|f| f.to_exact())
        .collect();
    let axis = PartAxis {
        origin: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
    };
    Ok(exact_section(&faces, axis))
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(std::env::args().nth(1).ok_or("usage: sheets OUT_DIR")?);
    std::fs::create_dir_all(&out)?;
    let shaft = "step/collar_shaft_fits_occt.step";
    let sleeve = "drawing/grooved_sleeve_occt.step";
    // M20 × 1.5 on the Ø20 of the shaft, up to its groove
    let thread = Thread {
        side: ThreadSide::External,
        major: 20.0,
        minor: 20.0 - 1.25 * 0.75_f64.sqrt() * 1.5,
        z: [0.0, -21.0],
    };
    let samples = [
        (
            "collar-shaft-a4",
            shaft,
            "Collar shaft",
            SheetSize::A4,
            Representation::Auto,
            vec![],
        ),
        (
            "threaded-shaft-a3",
            shaft,
            "Threaded collar shaft",
            SheetSize::A3,
            Representation::Auto,
            vec![thread],
        ),
        (
            "grooved-sleeve-a3",
            sleeve,
            "Grooved sleeve",
            SheetSize::A3,
            Representation::Auto,
            vec![],
        ),
        (
            "grooved-sleeve-hidden-a3",
            sleeve,
            "Grooved sleeve",
            SheetSize::A3,
            Representation::OutsideWithHidden,
            vec![],
        ),
    ];
    for (i, (name, file, title, sheet, representation, threads)) in samples.into_iter().enumerate()
    {
        let options = ViewOptions {
            representation,
            threads,
            ..ViewOptions::default()
        };
        let mut drawing = sheet.blank();
        let view = drawing.main_view(&section(file)?, &options)?;
        let block = TitleBlock {
            owner: "Intui".into(),
            number: format!("SAMPLE-{:03}", i + 1),
            issued: "2026-12-26".into(),
            sheet: "1".into(),
            sheets: "1".into(),
            language: "en".into(),
            title: title.into(),
            supplementary: ["Sample, not for making".into(), String::new()],
            document_type: "Part drawing".into(),
            status: "Sample".into(),
            ..TitleBlock::default()
        };
        let notes = Notes {
            material: "11SMn30+C (1.0715)".into(),
            general_tolerances: "ISO 2768-m".into(),
            edges: "ISO 13715".into(),
        };
        drawing.title_block(&block, &notes, view.scale);
        std::fs::write(out.join(format!("{name}.svg")), drawing.to_svg(title))?;
        for issue in block.issues() {
            println!("{name}: {issue}");
        }
    }
    Ok(())
}
