//! Section views of tools that stand beside the cutting one on the Intui lathe's turret,
//! for the docs.
//!
//! `cargo run -p intuicam-cam --example turret_neighbours -- <out-dir>`
//!
//! Writes `thread_near_jaws_wide_chuck.svg` (an M2 thread 15 mm in front of the jaws with the
//! 34 mm wide drill chuck the set had first: beside the thread tool it reaches them) and
//! `thread_near_jaws.svg` (the same thread with the 28 mm chuck of today's set), each with the
//! plan's own finding.

use std::path::Path;

use intuicam_analysis::{recognize_features, StockForm, StockSpec, TurnProfile};
use intuicam_cam::neighbours::StationedTool;
use intuicam_cam::render::Scene;
use intuicam_cam::{
    plan_setup, OperationKind, PlanRequest, SetupPlanOptions, Severity, ThreadRequest,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{
    builtin_material, DrillHolder, DrillHolderKind, ErNutType, MachineProfile, MetricThread,
    Quality, ToolKind, ToolLibrary,
};

fn render(out: &Path, name: &str, len: f64, wide: bool) {
    let steps = [(0.0, 1.0), (-4.0, 3.0), (-9.0, 8.0)];
    let mut outer = vec![Zr::new(0.0, 0.0)];
    for (i, &(z, r)) in steps.iter().enumerate() {
        outer.push(Zr::new(z, r));
        outer.push(Zr::new(steps.get(i + 1).map_or(-len, |s| s.0), r));
    }
    outer.push(Zr::new(-len, 0.0));
    let prof = TurnProfile {
        face_recesses: Vec::new(),
        outer,
        inner: vec![],
        length: len,
        max_radius: 8.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: 18.0,
        length: len + 30.0,
        front_allowance: 1.0,
        chuck_face_z: -len - 6.0,
        parting_z: -len,
        fits_chuck: true,
        reason: String::new(),
    };
    let mut lib = ToolLibrary::intui_standard();
    for t in lib.tools.iter_mut().filter(|_| wide) {
        if let ToolKind::Drill {
            holder:
                Some(DrillHolder {
                    kind:
                        DrillHolderKind::ErColletChuck {
                            nut,
                            body_diameter,
                            body_length,
                            ..
                        },
                    ..
                }),
            ..
        } = &mut t.kind
        {
            (*nut, *body_diameter, *body_length) = (ErNutType::SlimA, 34.0, 16.4);
        }
    }
    let machine = MachineProfile::intui_lathe();
    let p = plan_setup(
        &PlanRequest {
            profile: &prof,
            features: &recognize_features(&prof),
            stock: &stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            fits: &[],
            threads: &[ThreadRequest {
                thread: MetricThread::parse("M2-6g", false).expect("thread"),
                length: None,
            }],
        },
        &SetupPlanOptions::default(),
    )
    .expect("plan");
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Threading)
        .unwrap_or_else(|| panic!("no threading: {:?}", p.warnings));
    // the pose with the tool nearest to the jaws
    let at = op
        .path
        .segments()
        .map(|(_, m)| m.to)
        .min_by(|a, b| a.z.total_cmp(&b.z))
        .expect("a move");
    let hit = p
        .warnings
        .iter()
        .find(|w| w.severity == Severity::Critical)
        .map_or("nothing on the turret touches anything".to_string(), |w| {
            w.message.clone()
        });
    println!("{name}: {hit}");
    let title = if p.warnings.iter().any(|w| w.severity == Severity::Critical) {
        "M2 thread close to the jaws: a drill chuck 34 mm wide hits them"
    } else {
        "The same thread: the 28 mm drill chuck of the Intui set passes beside the jaws"
    };
    let mut s = Scene::new(title).view(-len - 45.0, 32.0, 0.0, 92.0);
    let wp = &p.workpiece;
    let face = wp.chuck_face;
    let jaws = geo::MultiPolygon(vec![intuicam_cam::config::rect(
        face + machine
            .chuck
            .body
            .iter()
            .map(|q| q.z)
            .fold(f64::MIN, f64::max),
        face,
        wp.stock_radius,
        50.0,
    )]);
    s.region(&wp.fixture(), "#525b66", "#333", 0.8, true);
    s.region(&jaws, "#7b8794", "#333", 0.9, true);
    s.region(&p.remaining_material(), "#aab4c0", "#666", 0.9, true);
    s.region(&wp.part(), "#4a6fa5", "#1d3557", 0.9, true);
    let turret = machine.turret_geometry.expect("turret");
    let tool = |n: u32| lib.tools.iter().find(|t| t.number == n).expect("tool");
    let active = StationedTool::new(tool(op.tool_number), &turret).expect("body");
    let place = |n: u32| i64::from(lib.station_of(n).expect("station"));
    let drill = StationedTool::new(tool(6), &turret).expect("body");
    let slices = drill.beside(&active, at, place(6) - place(op.tool_number), 8);
    let boxes = geo::MultiPolygon(
        slices
            .iter()
            .map(|&(z0, z1, r)| intuicam_cam::config::rect(z0, z1, r, r.max(90.0)))
            .collect(),
    );
    s.region(&boxes, "#e67e22", "#a04000", 0.55, true);
    for k in op.holder.iter().chain([&op.outline]) {
        let poly = geo::MultiPolygon(vec![intuicam_cam::config::polygon(
            &k.iter()
                .map(|q| Zr::new(q.z + at.z, q.r + at.r))
                .collect::<Vec<_>>(),
        )]);
        s.region(&poly, "#2e8b57", "#145a32", 0.8, true);
    }
    s.legend("#4a6fa5", "part");
    s.legend("#7b8794", "jaws (the ring they sweep) and chuck");
    s.legend("#2e8b57", "cutting tool T31, station 7");
    s.legend(
        "#e67e22",
        "drill chuck T6, station 6: nearest to the spindle axis",
    );
    std::fs::write(out.join(format!("{name}.svg")), s.to_svg(1100.0)).expect("svg");
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let out = Path::new(&out);
    std::fs::create_dir_all(out).expect("out dir");
    render(out, "thread_near_jaws_wide_chuck", 12.0, true);
    render(out, "thread_near_jaws", 12.0, false);
}
