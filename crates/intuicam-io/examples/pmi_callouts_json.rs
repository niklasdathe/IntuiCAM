//! Prints the ISO 286 callouts a STEP file's semantic PMI gives, with the faces they are
//! linked to, as JSON: `cargo run -p intuicam-io --example pmi_callouts_json -- part.step`.
//! With `--faces` it prints `{"callouts": [...], "faces": [...]}`, the exact faces too.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .expect("usage: pmi_callouts_json [--faces] <part.step>");
    let bytes = std::fs::read(path).expect("read");
    let m = intuicam_io::read_model(path, &bytes).expect("step");
    let out = if args.iter().any(|a| a == "--faces") {
        serde_json::json!({ "callouts": m.callouts, "faces": m.faces })
    } else {
        serde_json::to_value(&m.callouts).expect("json")
    };
    println!("{}", serde_json::to_string_pretty(&out).expect("json"));
}
