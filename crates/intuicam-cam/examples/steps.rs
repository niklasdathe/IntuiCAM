//! Renders each planning step for a sample part to SVG.
//!
//! `cargo run -p intuicam-cam --example steps -- <out-dir>`

use std::path::PathBuf;

use geo::{Area, BooleanOps, BoundingRect, MultiPolygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::config::{union_all, ConfigSpace};
use intuicam_cam::render::Scene;
use intuicam_cam::shape::turning_outline;
use intuicam_cam::simulate::sweep;
use intuicam_cam::{plan, MoveKind, PlanRequest, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

const STOCK: &str = "#c9ced6";
const PART: &str = "#4a6fa5";
const KEEP: &str = "#9aa3ad";
const OBST: &str = "#e8a33d";
const FEED: &str = "#1b7f3b";
const RAPID: &str = "#c0392b";
const LEFT: &str = "#d35400";

fn sample_section() -> Vec<Zr> {
    // Ø20 shaft with 1×45° chamfer, 3 mm groove, Ø30 collar and a Ø12 blind bore 10 deep
    // with a 118° drill-point bottom
    let apex = -10.0 - 6.0 / 59f64.to_radians().tan();
    let pts = [
        (apex, 0.0),
        (-60.0, 0.0),
        (-60.0, 15.0),
        (-30.0, 15.0),
        (-30.0, 10.0),
        (-24.0, 10.0),
        (-24.0, 8.5),
        (-21.0, 8.5),
        (-21.0, 10.0),
        (-1.0, 10.0),
        (0.0, 9.0),
        (0.0, 6.0),
        (-10.0, 6.0),
    ];
    let mut v: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    v.reverse();
    v
}

/// Simulates `path` on `material` move by move; returns the material left and the
/// regions rapid moves would have cut.
fn run(
    outline: &[Zr],
    path: &Toolpath,
    material: &MultiPolygon<f64>,
) -> (MultiPolygon<f64>, MultiPolygon<f64>) {
    let mut wp = material.clone();
    let mut hits = Vec::new();
    for (a, m) in path.segments() {
        let s = MultiPolygon(vec![sweep(outline, a, m.to)]);
        match m.kind {
            MoveKind::Rapid => hits.extend(s.intersection(&wp).0),
            MoveKind::Feed { .. } => wp = wp.difference(&s),
        }
    }
    (wp, union_all(hits))
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    std::fs::create_dir_all(&out).expect("output directory");
    let save = |name: &str, s: &Scene| {
        std::fs::write(out.join(name), s.to_svg(1100.0)).expect("write svg");
        println!("wrote {}", out.join(name).display());
    };

    // analysis of a tilted mesh
    let frame = Frame::from_z(
        DVec3::new(40.0, 7.0, -3.0),
        -DVec3::new(1.0, -2.0, 0.5).normalize(),
        DVec3::X,
    );
    let mesh = revolve(&sample_section(), 160, &frame);
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").expect("material");
    let lib = ToolLibrary::default_lathe();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
    })
    .expect("plan");
    let wp = &p.workpiece;
    let view = |s: Scene| {
        s.view(
            wp.chuck_face - 4.0,
            wp.stock_front + 8.0,
            -wp.stock_radius - 3.0,
            wp.stock_radius + 9.0,
        )
    };

    // 1. part, stock and what must stay
    let mut s = view(Scene::new(&format!(
        "1 · Analysis: part section, Ø{} bar (EN 10060), bar kept for the chuck",
        2.0 * wp.stock_radius
    )));
    s.region(&wp.stock(), STOCK, "#888", 0.6, true);
    s.region(
        &wp.protected(0.0).difference(&wp.part()),
        KEEP,
        "#666",
        0.8,
        true,
    );
    s.region(&wp.part(), PART, "#1d3557", 0.9, true);
    s.legend(STOCK, "bar stock")
        .legend(PART, "part")
        .legend(KEEP, "bar in chuck / parting web / jaws");
    save("01-analysis.svg", &s);

    // 2. configuration space of the roughing tool
    let rough = &p.operations[0];
    let g = lib.get(&rough.tool_id).unwrap().geometry().unwrap();
    let kr = turning_outline(&g);
    let cs_r = ConfigSpace::new(&wp.protected(0.2), &kr);
    let mut s = view(Scene::new(&format!(
        "2 · Configuration space of {}: where its nose centre may not go",
        rough.tool_name
    )));
    s.region(&cs_r.obstacle, OBST, "#b5651d", 0.35, false);
    s.region(&wp.protected(0.0), KEEP, "#666", 0.8, false);
    s.region(&wp.part(), PART, "#1d3557", 0.9, false);
    let at = Zr::new(-12.0, 12.3);
    let tool: Vec<Zr> = kr.iter().map(|k| *k + at).collect();
    s.region(
        &MultiPolygon(vec![intuicam_cam::config::polygon(&tool)]),
        "#333",
        "#000",
        0.7,
        false,
    );
    s.dot(at, "#fff", 1.6);
    s.legend(OBST, "obstacle M ⊕ (−K), 0.2 mm finishing allowance")
        .legend("#333", "insert at a free position");
    save("02-config-space.svg", &s);

    // one render per planned operation
    let mut stock = wp.stock();
    for (i, o) in p.operations.iter().enumerate() {
        let (after, hits) = run(&o.outline, &o.path, &stock);
        let mut s = view(Scene::new(&format!(
            "{} · {} ({}) with {}: {}",
            i + 3,
            o.kind.label(),
            o.kind.iso_14649_name(),
            o.tool_name,
            o.reason
        )));
        s.region(&stock, STOCK, "#888", 0.6, true);
        s.region(&after, "#aab4c0", "#666", 0.0, false);
        s.region(&wp.part(), PART, "#1d3557", 0.85, true);
        s.toolpath(&o.path, FEED, RAPID);
        if hits.unsigned_area() > 1e-6 {
            s.region(&hits, "#ff0000", "#ff0000", 0.9, false);
            s.legend("#ff0000", "rapid move through material");
            println!(
                "  rapid hits in {}: {:.3e} mm²",
                o.kind.label(),
                hits.unsigned_area()
            );
        }
        s.legend(FEED, "feed (reference point)")
            .legend(RAPID, "rapid");
        let name = format!(
            "{:02}-{}.svg",
            i + 3,
            o.kind.label().to_lowercase().replace(' ', "-")
        );
        save(&name, &s);
        stock = after;
    }

    // result
    let v = &p.verification;
    let keep = wp.keep_after_turning();
    // drop zero-area slivers the polygon booleans leave along surfaces
    let left = MultiPolygon(
        stock
            .difference(&keep)
            .0
            .into_iter()
            .filter(|q| q.unsigned_area() > 1e-6)
            .collect(),
    );
    let mut s = view(Scene::new(&format!(
        "{} · Simulated result: gouge {:.4} mm², rapid collisions {:.4} mm², material left on the part {:.3} mm², cycle {:.0} s",
        p.operations.len() + 3,
        v.gouge_area,
        v.rapid_collision_area,
        v.leftover_area,
        p.cycle_time_s
    )));
    s.region(&stock, STOCK, "#888", 0.6, true);
    s.region(&wp.part(), PART, "#1d3557", 0.85, true);
    s.region(&left, LEFT, LEFT, 0.95, false);
    s.legend(LEFT, "material left").legend(PART, "part");
    save(&format!("{:02}-result.svg", p.operations.len() + 3), &s);
    println!("{v:?}");
    for poly in &left.0 {
        if let Some(b) = poly.bounding_rect() {
            println!(
                "  left {:.5} mm² at z {:.3}..{:.3}, r {:.3}..{:.3}",
                poly.unsigned_area(),
                b.min().x,
                b.max().x,
                b.min().y,
                b.max().y
            );
        }
    }
    for o in &p.operations {
        println!(
            "T{:02} {:<15} {:<18} vc {:>4.0} f {:.3} ap {:.2}  {:>6.1} s  {}",
            o.tool_number,
            o.kind.label(),
            o.kind.iso_14649_name(),
            o.cutting.cutting_speed,
            o.cutting.feed_per_rev,
            o.cutting.depth_of_cut,
            o.time_s,
            o.reason
        );
    }
    for w in &p.warnings {
        println!("warning: {w}");
    }
}
