//! Renders back turning on the double-ended shaft (Ø20 × 15, Ø36 collar, Ø24 rear step)
//! to SVG: what right-hand tools leave behind the collar, and the left-hand pass.
//!
//! `cargo run -p intuicam-cam --example back_turning -- <out-dir>`

use std::path::PathBuf;

use geo::{Area, BooleanOps};
use intuicam_analysis::{recognize_features, TurnProfile};
use intuicam_cam::render::Scene;
use intuicam_cam::{plan, OperationKind, Plan, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn shaft(rear: f64) -> TurnProfile {
    let p = Zr::new;
    TurnProfile {
        face_recesses: Vec::new(),
        outer: vec![
            p(0.0, 10.0),
            p(-15.0, 10.0),
            p(-15.0, 18.0),
            p(-35.0, 18.0),
            p(-35.0, 12.0),
            p(-35.0 - rear, 12.0),
        ],
        inner: Vec::new(),
        length: 35.0 + rear,
        max_radius: 18.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: Vec::new(),
    }
}

fn run(rear: f64, lib: &ToolLibrary) -> Plan {
    let prof = shaft(rear);
    let feats = recognize_features(&prof);
    let machine = MachineProfile::generic_fanuc();
    let stock = intuicam_analysis::size_stock(&prof, &machine.chuck, &Default::default());
    let mat = builtin_material("c45").unwrap();
    plan(&PlanRequest {
        profile: &prof,
        features: &feats,
        stock: &stock,
        material: &mat,
        machine: &machine,
        tools: lib,
        quality: Quality::default(),
        threads: &[],
        fits: &[],
    })
    .unwrap()
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    std::fs::create_dir_all(&out).unwrap();
    let mut with_left = ToolLibrary::default_lathe();
    let mut l = ToolLibrary::paulimot_12mm()
        .get("sclcl-1212")
        .unwrap()
        .clone();
    l.number = 20;
    with_left.tools.push(l);
    for (name, rear, lib) in [
        ("rear20_right_hand_only", 20.0, ToolLibrary::default_lathe()),
        ("rear20_back_turned", 20.0, with_left.clone()),
        ("rear15_back_turned", 15.0, with_left.clone()),
    ] {
        let p = run(rear, &lib);
        let wp = &p.workpiece;
        // everything up to (not including) parting off, so the step stays visible
        let cuts = p.cuts();
        let k = p
            .operations
            .iter()
            .position(|o| o.kind == OperationKind::PartingOff)
            .unwrap_or(cuts.len());
        let left = p
            .simulate_material(&cuts[..k])
            .1
            .difference(&wp.keep_after_turning());
        let behind: f64 = left
            .intersection(&geo::MultiPolygon(vec![intuicam_cam::config::rect(
                -wp.length - 0.01,
                -34.99,
                0.0,
                40.0,
            )]))
            .unsigned_area();
        let mut s = Scene::new(&format!(
            "{name}: {behind:.3} mm² left behind the collar (z −{:.0} … −35)",
            wp.length
        ))
        .view(-wp.length - 12.0, -10.0, 8.0, 24.0);
        s.region(&wp.part(), "#4a6fa5", "#2c3e50", 0.9, false);
        // the web under the parting groove and the bar left for the chuck
        s.region(
            &wp.protected(0.0).difference(&wp.part()),
            "#bdc3c7",
            "#7f8c8d",
            0.9,
            false,
        );
        s.region(&left, "#d35400", "#d35400", 0.9, false);
        s.legend("#4a6fa5", "part");
        s.legend("#d35400", "material left before parting off");
        s.legend("#bdc3c7", "web and bar left for the chuck");
        if let Some(op) = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::BackTurning)
        {
            s.toolpath(&op.path, "#1b7f3b", "#c0392b");
            s.legend("#1b7f3b", &format!("back turning, {} (feed)", op.tool_name));
            s.legend("#c0392b", "rapid");
            // the tool and its holder at the end of its deepest cutting move
            if let Some(at) = op
                .path
                .segments()
                .filter(|(_, m)| m.kind.cuts())
                .map(|(_, m)| m.to)
                .min_by(|a, b| a.z.total_cmp(&b.z))
            {
                let place = |pts: &[Zr]| -> Vec<Zr> {
                    let mut v: Vec<Zr> = pts
                        .iter()
                        .map(|q| Zr::new(q.z + at.z, q.r + at.r))
                        .collect();
                    v.push(v[0]);
                    v
                };
                s.line(&place(&op.outline), "#000000", 0.15, false);
                for h in &op.holder {
                    s.line(&place(h), "#7f8c8d", 0.15, false);
                }
                s.legend("#7f8c8d", "left-hand holder at its deepest cut");
            }
        }
        for w in p.warnings.iter().filter(|w| w.message.contains("behind")) {
            println!("{name}: {}", w.message);
        }
        std::fs::write(out.join(format!("{name}.svg")), s.to_svg(1100.0)).unwrap();
        println!(
            "{name}: {behind:.3} mm², back relief {:.2} mm",
            wp.back_relief
        );
    }
}
