//! Plans and posts the collar shaft sample.
//!
//! `cargo run -p intuicam-post --example collar_shaft -- <out-dir>` writes
//! `collar_shaft_fanuc.nc`, `collar_shaft_linuxcnc.ngc` and `tool.tbl`.

use std::path::PathBuf;

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::{plan, PlanRequest};
use intuicam_post::{post, Dialect, PostOptions};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    std::fs::create_dir_all(&out).expect("output directory");
    for (machine, dialect, file) in [
        (
            MachineProfile::generic_fanuc(),
            Dialect::Fanuc,
            "collar_shaft_fanuc.nc",
        ),
        (
            MachineProfile::bench_linuxcnc(),
            Dialect::LinuxCnc,
            "collar_shaft_linuxcnc.ngc",
        ),
    ] {
        let a = analyze(
            &collar_shaft_mesh(),
            &machine.chuck,
            &AnalysisOptions::default(),
        )
        .expect("analysis");
        let p = plan(&PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &builtin_material("c45").expect("material"),
            machine: &machine,
            tools: &ToolLibrary::default_lathe(),
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        })
        .expect("plan");
        let opts = PostOptions {
            program_name: "Collar shaft".into(),
            ..PostOptions::default()
        };
        let prog = post(&p, &machine, dialect, &opts);
        std::fs::write(out.join(file), &prog.text).expect("write program");
        println!(
            "wrote {} ({} lines)",
            out.join(file).display(),
            prog.text.lines().count()
        );
        if dialect == Dialect::LinuxCnc {
            std::fs::write(out.join("tool.tbl"), prog.linuxcnc_tool_table()).expect("write table");
        }
    }
}
