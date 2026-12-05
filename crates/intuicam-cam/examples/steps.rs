//! Renders each planning step for a sample part to SVG.
//!
//! `cargo run -p intuicam-cam --example steps -- <out-dir>`

use std::path::PathBuf;

use geo::{BooleanOps, MultiPolygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::config::{union_all, ConfigSpace};
use intuicam_cam::ops::{contour_chain, contour_pass, facing, levels, rough_turn};
use intuicam_cam::render::Scene;
use intuicam_cam::shape::turning_outline;
use intuicam_cam::simulate::{sweep, verify};
use intuicam_cam::workpiece::Workpiece;
use intuicam_cam::{MoveKind, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{MachineProfile, ToolLibrary};

const STOCK: &str = "#c9ced6";
const PART: &str = "#4a6fa5";
const KEEP: &str = "#9aa3ad";
const OBST: &str = "#e8a33d";
const FEED: &str = "#1b7f3b";
const RAPID: &str = "#c0392b";
const LEFT: &str = "#d35400";

fn sample_section() -> Vec<Zr> {
    // Ø20 shaft with 1×45° chamfer, 3 mm groove, Ø30 collar and a Ø8 blind bore
    let pts = [
        (-12.0, 0.0),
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
        (0.0, 4.0),
        (-10.0, 4.0),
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

    // 0. analysis of a tilted mesh
    let frame = Frame::from_z(
        DVec3::new(40.0, 7.0, -3.0),
        -DVec3::new(1.0, -2.0, 0.5).normalize(),
        DVec3::X,
    );
    let mesh = revolve(&sample_section(), 160, &frame);
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let wp = Workpiece::new(&a.profile, &a.stock, 3.0);
    let lib = ToolLibrary::default_lathe();
    let rough = lib.get("od-rough").unwrap();
    let finish = lib.get("od-finish").unwrap();
    let (gr, gf) = (rough.geometry().unwrap(), finish.geometry().unwrap());
    let (kr, kf) = (turning_outline(&gr), turning_outline(&gf));
    let view = |s: Scene| {
        s.view(
            wp.chuck_face - 4.0,
            wp.stock_front + 8.0,
            -wp.stock_radius - 3.0,
            wp.stock_radius + 9.0,
        )
    };

    // 1. part, stock and what must stay
    let mut s = view(Scene::new(
        "1 · Analysis: part section, Ø32 bar (EN 10060), bar kept for the chuck",
    ));
    s.region(&wp.stock(), STOCK, "#888", 0.6, true);
    s.region(
        &wp.protected(0.0).difference(&wp.part()),
        KEEP,
        "#666",
        0.8,
        true,
    );
    s.region(&wp.part(), PART, "#1d3557", 0.9, true);
    for f in &a.features {
        let p = f.profile[0];
        s.dot(
            Zr::new(
                p.z,
                if f.side == intuicam_analysis::features::Side::Inner {
                    -p.r
                } else {
                    p.r
                },
            ),
            "#000",
            2.0,
        );
    }
    s.legend(STOCK, "bar stock")
        .legend(PART, "part")
        .legend(KEEP, "bar in chuck / parting web / jaws");
    save("01-analysis.svg", &s);

    // 2. configuration space of the roughing tool
    let cs_r = ConfigSpace::new(&wp.protected(0.2), &kr);
    let mut s = view(Scene::new(&format!(
        "2 · Configuration space of {} ({}): where its nose centre may not go",
        rough.name, "κr 95°, εr 80°"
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

    // 3. facing
    let face = facing(
        &levels(wp.stock_front, 0.0, 0.5),
        gr.nose_radius,
        wp.stock_radius,
        0.25,
        -0.1,
    );
    // 4. roughing
    let mut rough_path = rough_turn(
        &cs_r,
        wp.stock_radius,
        0.0,
        wp.remnant_start(),
        gr.nose_radius,
        2.0,
        0.3,
    );
    // G71's closing pass along the profile + allowance removes the stairs
    let rough_chain = contour_chain(&cs_r, wp.front_outer_radius - 1.0, wp.remnant_start() + 1.0)
        .expect("rough contour");
    let rough_home = Zr::new(wp.stock_front + 5.0, wp.stock_radius + 6.0);
    rough_path.append(&contour_pass(&cs_r, &rough_chain, 0.25, rough_home));
    // 5. finishing
    let cs_f = ConfigSpace::new(&wp.protected(0.0), &kf);
    let chain = contour_chain(&cs_f, wp.front_outer_radius - 1.0, wp.remnant_start() + 1.0)
        .expect("contour");
    let home = Zr::new(wp.stock_front + 5.0, wp.stock_radius + 6.0);
    let fin = contour_pass(&cs_f, &chain, 0.1, home);

    let steps: [(&str, &str, &[Zr], &Toolpath); 3] = [
        (
            "03-facing.svg",
            "3 · Facing (facing_rough/finish), CNMG 120408",
            &kr,
            &face,
        ),
        (
            "04-roughing.svg",
            "4 · Roughing, G71 pattern: passes of ap 2 mm, then a contour pass leaving 0.2 mm",
            &kr,
            &rough_path,
        ),
        (
            "05-finishing.svg",
            "5 · Finishing contour with VBMT 160404 (κr 93°, εr 35°)",
            &kf,
            &fin,
        ),
    ];
    let mut stock = wp.stock();
    for (name, title, k, p) in steps {
        let (after, hits) = run(k, p, &stock);
        let mut s = view(Scene::new(title));
        s.region(&stock, STOCK, "#888", 0.6, true);
        s.region(&after, "#aab4c0", "#666", 0.0, false);
        s.region(&wp.part(), PART, "#1d3557", 0.85, true);
        s.toolpath(p, FEED, RAPID);
        if !hits.0.is_empty() {
            s.region(&hits, "#ff0000", "#ff0000", 0.9, false);
            s.legend("#ff0000", "rapid move through material");
        }
        s.legend(FEED, "feed (nose centre)").legend(RAPID, "rapid");
        save(name, &s);
        stock = after;
    }

    // 6. result
    let cuts = vec![(kr.clone(), face), (kr, rough_path), (kf, fin)];
    let (v, remaining) = verify(&wp.stock(), &wp.part(), &wp.keep_after_turning(), &cuts);
    let left = remaining.difference(&wp.keep_after_turning());
    let mut s = view(Scene::new(&format!(
        "6 · Simulated result: gouge {:.4} mm², material left {:.2} mm² (groove and bore not machined yet)",
        v.gouge_area, v.leftover_area
    )));
    s.region(&remaining, STOCK, "#888", 0.6, true);
    s.region(&wp.part(), PART, "#1d3557", 0.85, true);
    s.region(&left, LEFT, LEFT, 0.95, false);
    s.legend(LEFT, "material still to remove")
        .legend(PART, "part");
    save("06-result.svg", &s);
    println!("{v:?}");
}
