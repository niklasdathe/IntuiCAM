//! Data for the setting-tooltip mockup (roadmap, illustrated tooltips): plans the
//! collar shaft sample with the real planner under a few settings and prints the
//! section, the stock and the roughing / finishing paths as JSON.
//!
//! `cargo run -p intuicam-project --example tip_mockup > tips.json`

use intuicam_cam::{MoveKind, OperationKind, Plan, RoughingStrategy};
use intuicam_project::{Job, Settings};
use serde_json::{json, Value};

fn pts(p: &[intuicam_geom::lathe::Zr]) -> Value {
    p.iter().map(|q| json!([q.z, q.r])).collect()
}

fn path(plan: &Plan, kind: OperationKind) -> Value {
    plan.operations
        .iter()
        .filter(|o| o.kind == kind)
        .map(|o| {
            let mut v = vec![json!(["s", o.path.start.z, o.path.start.r])];
            for m in &o.path.moves {
                let k = if m.kind == MoveKind::Rapid { "r" } else { "f" };
                v.push(json!([k, m.to.z, m.to.r]));
            }
            json!({"moves": v, "nose": o.nose_radius, "outline": pts(&o.outline),
                   "holder": o.holder.iter().map(|h| pts(h)).collect::<Vec<_>>()})
        })
        .collect()
}

fn main() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/models/collar_shaft.step"
    ))
    .unwrap();
    let m = intuicam_io::read_model("collar_shaft.step", &bytes).unwrap();
    let mut out = serde_json::Map::new();
    for (name, allowance, strategy) in [
        ("allow_02", Some(0.2), None),
        ("allow_08", Some(0.8), None),
        ("long", None, None),
        ("trans", None, Some(RoughingStrategy::Transverse)),
    ] {
        let mut job = Job::new(Settings::default());
        job.set_part_with_faces("collar_shaft", m.merged(), m.faces.clone());
        job.settings.overrides.finish_allowance = allowance;
        job.settings.overrides.roughing = strategy;
        let profile = job.analysis().unwrap().profile.outer.clone();
        let plan = job.plan().unwrap().clone();
        let stock = &plan.workpiece;
        out.insert(
            name.into(),
            json!({
                "profile": pts(&profile),
                "stock_r": stock.stock_radius,
                "rough": path(&plan, OperationKind::RoughTurning),
                "finish": path(&plan, OperationKind::FinishTurning),
                "finish_fn": plan.operations.iter().find(|o| o.kind == OperationKind::FinishTurning).map(|o| o.cutting.feed_per_rev),
            }),
        );
    }
    println!("{}", serde_json::to_string(&Value::Object(out)).unwrap());
}
