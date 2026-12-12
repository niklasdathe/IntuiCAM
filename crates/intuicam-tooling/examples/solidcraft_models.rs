//! Writes the SolidCraft models of the built-in Paulimot set:
//! `cargo run -p intuicam-tooling --example solidcraft_models -- assets/tools/solidcraft`.
//! For each tool, `<id>.json` (the command script) and `measurements/<id>.json` (its
//! measured dimensions, for `solidcraft-cli run --params-file`).

use intuicam_tooling::solidcraft::library_models;
use intuicam_tooling::ToolLibrary;
use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "assets/tools/solidcraft".into()),
    );
    std::fs::create_dir_all(dir.join("measurements"))?;
    for m in library_models(&ToolLibrary::paulimot_12mm()) {
        std::fs::write(dir.join(format!("{}.json", m.id)), m.script())?;
        let sheet = dir.join("measurements").join(format!("{}.json", m.id));
        // a measurement file the owner has filled in is kept
        if !sheet.exists() {
            std::fs::write(sheet, m.measurements())?;
        }
        println!("{}", m.id);
    }
    Ok(())
}
