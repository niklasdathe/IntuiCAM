//! Renders each planning step for a sample part to SVG.
//!
//! `cargo run -p intuicam-cam --example steps -- <out-dir> [thread, e.g. M20x1.5] [sleeve]`
//!
//! Give `-` for no thread; `sleeve` plans the threaded sleeve instead of the collar
//! shaft (an internal thread needs its class, e.g. `M24x1.5-6H`).

use std::path::PathBuf;

use geo::{Area, BooleanOps, BoundingRect, MultiPolygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::config::{union_all, ConfigSpace};
use intuicam_cam::render::Scene;
use intuicam_cam::shape::turning_outline;
use intuicam_cam::simulate::sweep;
use intuicam_cam::{plan, OperationKind, PlanRequest, ThreadRequest, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, MetricThread, Quality, ToolLibrary};

const STOCK: &str = "#c9ced6";
const PART: &str = "#4a6fa5";
const KEEP: &str = "#9aa3ad";
const OBST: &str = "#e8a33d";
const FEED: &str = "#1b7f3b";
const RAPID: &str = "#c0392b";
const LEFT: &str = "#d35400";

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
        if m.kind.cuts() {
            wp = wp.difference(&s);
        } else {
            hits.extend(s.intersection(&wp).0);
        }
    }
    (wp, union_all(hits))
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    let threads: Vec<ThreadRequest> = std::env::args()
        .nth(2)
        .filter(|t| t != "-")
        .map(|t| ThreadRequest {
            thread: MetricThread::parse(&t, false).expect("thread designation"),
            length: None,
        })
        .into_iter()
        .collect();
    std::fs::create_dir_all(&out).expect("output directory");
    let save = |name: &str, s: &Scene| {
        std::fs::write(out.join(name), s.to_svg(1100.0)).expect("write svg");
        println!("wrote {}", out.join(name).display());
    };

    // analysis of a tilted mesh
    let mesh = if std::env::args().nth(3).as_deref() == Some("sleeve") {
        intuicam_cam::samples::threaded_sleeve_mesh()
    } else {
        intuicam_cam::samples::collar_shaft_mesh()
    };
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
        fits: &[],
        threads: &threads,
    })
    .expect("plan");
    for w in &p.warnings {
        println!("warning: {w}");
    }
    let wp = &p.workpiece;
    let view = |s: Scene| {
        s.view(
            wp.stock_back().min(wp.chuck_face - 12.0) - 4.0,
            wp.stock_front + 8.0,
            -wp.stock_radius - 10.0,
            wp.stock_radius + 12.0,
        )
    };

    // 1. part, stock and what must stay
    let mut s = view(Scene::new(&format!(
        "1 · Analysis: part section, Ø{} bar (EN 10060), {:.0} mm clamped in chuck jaws",
        2.0 * wp.stock_radius,
        wp.grip_length
    )));
    s.region(&wp.stock(), STOCK, "#888", 0.6, true);
    s.region(
        &wp.protected(0.0)
            .difference(&wp.part())
            .difference(&wp.fixture()),
        KEEP,
        "#666",
        0.8,
        true,
    );
    s.region(&wp.fixture(), "#525b66", "#333", 0.75, true);
    s.region(&wp.part(), PART, "#1d3557", 0.9, true);
    s.legend(STOCK, "bar stock")
        .legend(PART, "part")
        .legend(KEEP, "clamped remnant & parting web")
        .legend("#525b66", "chuck jaws");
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
        if o.kind == OperationKind::Threading {
            save(
                &format!("{:02}-threading-detail.svg", i + 3),
                &thread_detail(o, &threads[0].thread, &stock, &after, wp),
            );
        }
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

/// A close-up of a threading operation: its passes and the basic profile they cut
/// (ISO 68-1), which the axial section shows only as the turned groove.
fn thread_detail(
    o: &intuicam_cam::Operation,
    t: &MetricThread,
    before: &MultiPolygon<f64>,
    after: &MultiPolygon<f64>,
    wp: &intuicam_cam::workpiece::Workpiece,
) -> Scene {
    let c = o.thread.expect("threading cycle");
    let (crest, root) = (t.cut_diameters().0 / 2.0, t.cut_diameters().1 / 2.0);
    let mut s = Scene::new(&format!(
        "{} · {} with {}: {} passes, {} spring pass, compound {}°, depth {:.3} mm",
        t,
        o.kind.label(),
        o.tool_name,
        c.depths().len() - c.spring_passes as usize,
        c.spring_passes,
        c.compound_deg,
        c.depth
    ))
    .view(
        c.z_end - 3.0,
        c.z_start + 10.0,
        crest.min(root) - 3.0,
        crest.max(root) + 4.0,
    );
    s.region(before, STOCK, "#888", 0.6, true);
    s.region(after, "#aab4c0", "#666", 0.0, false);
    s.region(&wp.part(), PART, "#1d3557", 0.85, true);
    s.toolpath(&o.path, FEED, RAPID);
    // the thread's flanks: 60° Vs at the pitch from the end of the run-out forward
    let p = c.pitch;
    let half = (root - crest).abs() * 30f64.to_radians().tan();
    let mut teeth = Vec::new();
    let mut z = c.z_end + half;
    let front = 0.0; // work zero on the finished front face (ISO 841)
    while z + half < front {
        teeth.extend([
            Zr::new(z - half, crest),
            Zr::new(z, root),
            Zr::new(z + half, crest),
        ]);
        if z + p - half > z + half {
            teeth.push(Zr::new(z + p - half, crest));
        }
        z += p;
    }
    s.line(&teeth, "#ffffff", 1.4, false);
    s.label(
        Zr::new(c.z_start, c.crest_r + 0.4),
        "start, 3 P before the part",
        "#333",
    );
    s.label(
        Zr::new(c.z_end, crest.min(root) - 1.2),
        "end of the run-out",
        "#333",
    );
    s.legend(FEED, "synchronised feed (G32 / G33)")
        .legend(RAPID, "rapid")
        .legend("#ffffff", "basic profile, ISO 68-1");
    s
}
