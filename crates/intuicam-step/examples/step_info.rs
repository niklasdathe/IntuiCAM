//! Prints a summary of a STEP file: `cargo run -p intuicam-step --example step_info -- file.step`.

fn main() {
    let path = std::env::args().nth(1).expect("usage: step_info <file.step>");
    let data = std::fs::read(&path).expect("cannot read file");
    let t = std::time::Instant::now();
    match intuicam_step::read_step(&data) {
        Ok(m) => {
            println!("{} bodies in {:?}", m.bodies.len(), t.elapsed());
            for b in &m.bodies {
                let bb = b.vertex_bounds();
                let mut kinds = std::collections::BTreeMap::new();
                for s in &b.shells {
                    for f in &s.faces {
                        *kinds.entry(f.surface.kind()).or_insert(0) += 1;
                    }
                }
                println!("  {:40} faces {:4} size {:.1?} {:?}", b.name, b.face_count(), bb.size().to_array(), kinds);
            }
            for w in m.warnings.iter().take(10) {
                println!("  warning: {w}");
            }
        }
        Err(e) => println!("error: {e}"),
    }
}
