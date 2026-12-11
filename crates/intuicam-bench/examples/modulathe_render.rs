//! Renders for checking the ModuLathe v2 default setup by eye: the ISO 841 half-section
//! (chuck, collar-shaft stock and part, planned toolpaths, chuck dimensions) as SVG, and
//! the 3D `MachineAssembly` as JSON triangles for `modulathe_render.mjs`.
//!
//! `cargo run -p intuicam-bench --example modulathe_render -- out_dir`
//! then `node crates/intuicam-bench/examples/modulathe_render.mjs out_dir`.

use geo::{Coord, LineString, MultiPolygon, Polygon};
use intuicam_cam::render::Scene;
use intuicam_geom::lathe::Zr;
use intuicam_geom::{DVec3, TriMesh};
use intuicam_project::{Job, Settings};
use intuicam_tooling::assembly::MachinePose;
use intuicam_tooling::MachineProfile;

fn region(pts: &[Zr]) -> MultiPolygon<f64> {
    let ring = LineString::new(pts.iter().map(|p| Coord { x: p.z, y: p.r }).collect());
    MultiPolygon(vec![Polygon::new(ring, vec![])])
}

fn mesh_json(m: &TriMesh, tf: impl Fn(DVec3) -> DVec3) -> serde_json::Value {
    let tris: Vec<[[f64; 3]; 3]> = m
        .triangles
        .iter()
        .map(|t| t.map(|i| tf(m.positions[i as usize]).to_array()))
        .collect();
    serde_json::json!(tris)
}

fn main() {
    let out = std::env::args().nth(1).expect("out_dir");
    let settings = Settings::default();
    let machine = settings.machine.clone();
    let mut job = Job::new(settings);
    job.set_part("collar_shaft", intuicam_cam::samples::collar_shaft_mesh());
    let plan = job.plan().expect("plan").clone();
    let w = &plan.workpiece;
    let zc = w.chuck_face; // plan z of the jaw front face (assembly z = plan z - zc)
    let zb = w.stock_back();
    eprintln!("chuck_face {zc}, stock z {zb}..{}", w.stock_front);

    let mut s = Scene::new(
        "ModuLathe v2 default setup, ISO 841 half-section (Z right, X up, equal scale): collar shaft in C45",
    );
    s.region(&w.stock(), "#e8d9a8", "#a08a40", 0.5, true);
    for (i, c) in w.chuck.iter().enumerate() {
        let fill = if i == 0 { "#8896a8" } else { "#c0392b" };
        s.region(&region(c), fill, "#222", 0.8, true);
    }
    s.region(&w.part(), "#4a6fa5", "#1d3557", 0.85, true);
    for op in &plan.operations {
        s.toolpath(&op.path, "#2a9d4a", "#e67e22");
    }
    let r = 62.5;
    let dim = |s: &mut Scene, a: Zr, b: Zr, t: &str| {
        s.line(&[a, b], "#c00", 1.2, false);
        s.label(
            Zr::new((a.z + b.z) / 2.0, (a.r + b.r) / 2.0 + 2.0),
            t,
            "#c00",
        );
    };
    dim(
        &mut s,
        Zr::new(zc + (-84.0), r + 6.0),
        Zr::new(zc + (-26.0), r + 6.0),
        "58 body (z -84..-26 from jaw face)",
    );
    dim(
        &mut s,
        Zr::new(zc + (-26.0), r + 6.0),
        Zr::new(zc + (0.0), r + 6.0),
        "26 jaws proud",
    );
    dim(
        &mut s,
        Zr::new(zc + (-90.0), 0.0),
        Zr::new(zc + (-90.0), r),
        "R62.5 (Ø125)",
    );
    s.label(
        Zr::new(zb, w.stock_radius + 3.0),
        &format!("bar R{:.1}, z back {zb:.1}", w.stock_radius),
        "#555",
    );
    s.label(
        Zr::new(zc + (0.0), -25.0),
        "z=0 jaw front face (plan z = chuck_face)",
        "#555",
    );
    s.legend("#8896a8", "chuck body");
    s.legend("#c0392b", "jaw (placed at bar radius)");
    s.legend("#4a6fa5", "finished part");
    s.legend("#2a9d4a", "feed");
    s.legend("#e67e22", "rapid");
    let (zmin, zmax, rmax) = (
        zc - 95.0,
        plan.tool_change.z.max(w.stock_front) + 12.0,
        r + 14.0,
    );
    let s = s.view(zmin, zmax, -30.0, rmax);
    std::fs::write(format!("{out}/section.svg"), s.to_svg(1000.0)).unwrap();

    // 3D: bar radius as the 2D placement, toolpost at the planned start (tool_change) pose.
    let asm = intuicam_io::machine_model::assembly_for(
        &MachineProfile::modulathe_v2(),
        w.stock_radius,
        None,
        0.05,
    )
    .expect("B-rep ModuLathe assembly");
    let pose = MachinePose {
        x: plan.tool_change.r,
        z: plan.tool_change.z - zc,
        ..MachinePose::default()
    };
    let rep = asm.check_pose(pose, None);
    eprintln!(
        "machine {} start pose {pose:?}: min clearance {:.2} mm",
        machine.id, rep.min_clearance_mm
    );
    for p in &rep.pairs {
        eprintln!(
            "  {:?} vs {:?}: {:.2} mm{}",
            p.moving,
            p.fixed,
            p.distance_mm,
            if p.colliding { " COLLISION" } else { "" }
        );
    }
    let id = |p| p;
    let tf_cross = DVec3::new(pose.x, 0.0, pose.z);
    let piv = asm.turret_pivot_local;
    let parts = serde_json::json!({
        "headstock": mesh_json(&asm.headstock, id),
        "chuck": mesh_json(&asm.chuck_body, id),
        "jaws": asm.chuck_jaws.iter().map(|j| mesh_json(j, id)).collect::<Vec<_>>(),
        "carriage": mesh_json(&asm.carriage, |p| p + DVec3::new(0.0, 0.0, pose.z)),
        "cross_slide": mesh_json(&asm.cross_slide, |p| p + tf_cross),
        "toolpost": mesh_json(&asm.turret_body, |p| p + tf_cross + piv),
        "bar": mesh_json(&intuicam_tooling::assembly::workpiece_stock_mesh(
            intuicam_tooling::workholding::StockForm::RoundBar, w.stock_radius, zb - zc, w.stock_front - zc, 48), id),
    });
    std::fs::write(format!("{out}/assembly.json"), parts.to_string()).unwrap();
}
