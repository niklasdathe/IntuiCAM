//! Writes the SolidCraft models of the built-in Paulimot set:
//! `cargo run -p intuicam-tooling --example solidcraft_models -- assets/tools/solidcraft`.
//! For each tool, `<id>.json` (the command script, its defaults the measured values) and,
//! when missing, `measurements/<id>.json` (the dimensions to measure, for
//! `solidcraft-cli run --params-file`). Existing measurement files are read, not
//! overwritten.

use intuicam_tooling::solidcraft::{owner_model, parse_measurements, tool_model_measured};
use intuicam_tooling::ToolLibrary;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "assets/tools/solidcraft".into()),
    );
    std::fs::create_dir_all(dir.join("measurements"))?;
    for tool in ToolLibrary::paulimot_12mm().tools {
        if let Some(rel) = owner_model(&tool.id) {
            eprintln!("skipping {} (owner model: {rel})", tool.id);
            continue;
        }
        let sheet = dir.join("measurements").join(format!("{}.json", tool.id));
        let measured = match std::fs::read_to_string(&sheet) {
            Ok(t) => parse_measurements(&t).map_err(|e| format!("{}: {e}", sheet.display()))?,
            Err(_) => BTreeMap::new(),
        };
        let Ok(m) = tool_model_measured(&tool, &measured) else {
            continue;
        };
        std::fs::write(dir.join(format!("{}.json", m.id)), m.script())?;
        if !sheet.exists() {
            std::fs::write(&sheet, m.measurements())?;
        }
        println!("{}", m.id);
    }
    Ok(())
}
