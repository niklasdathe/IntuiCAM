//! Writes every tip's drawing as SVG, one file per tip, with the default material,
//! machine and tools.
//!
//! `cargo run -p intuicam-tips --example gallery -- <out-dir>`

use std::time::Instant;

use intuicam_tips::{illustrate, svg, Context, TipId};

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "tips".into()));
    std::fs::create_dir_all(&out).expect("output directory");
    let t = Instant::now();
    let ctx = Context::default();
    println!("example part analysed in {:?}", t.elapsed());
    for id in TipId::ALL {
        let t = Instant::now();
        let ill = illustrate(id, &ctx);
        let took = t.elapsed();
        let file = out.join(format!("{}.svg", id.slug()));
        std::fs::write(&file, svg::render(&ill, 260.0, 150.0, svg::light)).expect("write");
        println!("{} ({} panels, {took:?})", file.display(), ill.panels.len());
    }
}
