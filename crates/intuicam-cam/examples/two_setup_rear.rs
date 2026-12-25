//! Renders what setup 1 of the double-ended shaft (Ø20 × 15, Ø36 collar, Ø24 rear step)
//! leaves behind the collar for setup 2 to turn (#272), and the part after both setups.
//!
//! `cargo run -p intuicam-cam --example two_setup_rear -- <out-dir>`

use std::path::PathBuf;

use geo::{Area, BooleanOps};
use intuicam_analysis::{recognize_features, TurnProfile};
use intuicam_cam::render::Scene;
use intuicam_cam::{plan_multi_setup, MultiSetupOptions, OperationKind, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    std::fs::create_dir_all(&out).unwrap();
    let p = Zr::new;
    let prof = TurnProfile {
        face_recesses: Vec::new(),
        outer: vec![
            p(0.0, 10.0),
            p(-15.0, 10.0),
            p(-15.0, 18.0),
            p(-35.0, 18.0),
            p(-35.0, 12.0),
            p(-50.0, 12.0),
        ],
        inner: Vec::new(),
        length: 50.0,
        max_radius: 18.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: Vec::new(),
    };
    let feats = recognize_features(&prof);
    let machine = MachineProfile::generic_fanuc();
    let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
    let mat = builtin_material("c45").unwrap();
    let lib = ToolLibrary::paulimot_12mm();
    let multi = plan_multi_setup(
        &PlanRequest {
            profile: &prof,
            features: &feats,
            stock: &stock,
            material: &mat,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        },
        &MultiSetupOptions::default(),
    )
    .unwrap();
    let op1 = &multi.op1.plan;
    let wp = &op1.workpiece;
    let cuts = op1.cuts();
    let k = op1
        .operations
        .iter()
        .position(|o| o.kind == OperationKind::PartingOff)
        .unwrap_or(cuts.len());
    let left = op1
        .simulate_material(&cuts[..k])
        .1
        .difference(&wp.keep_after_turning());
    let datum = multi.datum_transfer.as_ref().unwrap();
    let jaws = -(datum.op2_grip_length_mm + datum.op2_chuck.jaw_clearance);
    let ops: Vec<&str> = op1.operations.iter().map(|o| o.kind.label()).collect();
    let mut s = Scene::new(&format!(
        "setup 1: {}; {:.2} mm² left for setup 2; after setup 2: {:.3} mm² left",
        ops.join(", "),
        left.unsigned_area(),
        multi.final_leftover_area
    ))
    .view(-wp.length - 8.0, 4.0, 0.0, 24.0);
    s.region(&wp.part(), "#4a6fa5", "#2c3e50", 0.9, false);
    s.region(&left, "#d35400", "#d35400", 0.9, false);
    s.line(
        &[Zr::new(jaws, 0.0), Zr::new(jaws, 22.0)],
        "#7f8c8d",
        0.3,
        true,
    );
    s.legend("#4a6fa5", "part");
    s.legend("#d35400", "material setup 1 leaves before parting off");
    s.legend("#7f8c8d", "end of setup 2's soft jaws (+ clearance)");
    std::fs::write(out.join("two_setup_rear.svg"), s.to_svg(1100.0)).unwrap();
    for w in &op1.warnings {
        println!("{:?} {}", w.severity, w.message);
    }
}
