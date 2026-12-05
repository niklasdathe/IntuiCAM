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

    // 7. grooving: blade as wide as the groove, planned 2 µm narrower so it fits the
    // configuration space; the groove width then comes from the blade's own tolerance
    let groove_tool = lib.get("od-groove-3").unwrap();
    let (gw, grc) = match groove_tool.kind {
        intuicam_tooling::ToolKind::Grooving {
            width,
            corner_radius,
            ..
        } => (width, corner_radius),
        _ => unreachable!(),
    };
    let kg = intuicam_cam::shape::blade_outline(gw - 0.002, grc, 11.0);
    let cs_g = ConfigSpace::new(&wp.protected(0.0), &kg);
    let mut grooving = Toolpath::new(home);
    for f in a
        .features
        .iter()
        .filter(|f| f.kind == intuicam_analysis::FeatureKind::Groove)
    {
        let rim = f.d_front.max(f.d_back) / 2.0;
        let pos = intuicam_cam::ops::groove_positions(f.z_back, f.z_front, gw - 0.002, grc);
        grooving.append(&intuicam_cam::ops::plunges(
            &cs_g,
            &pos,
            rim + grc + 2.0,
            0.06,
        ));
    }
    grooving.rapid(home);

    // 8. drilling: Ø10 leaves 1 mm a side for the boring bar (min bore Ø10)
    let drill_tool = lib.get("drill-10").expect("Ø10 drill");
    let kd = intuicam_cam::shape::tool_outline(drill_tool).unwrap();
    let cs_d = ConfigSpace::new(&wp.protected_for_drilling(), &kd);
    let drilling = intuicam_cam::ops::drill(
        &cs_d,
        0.0,
        wp.remnant_start(),
        f64::NEG_INFINITY,
        15.0,
        0.15,
    );

    // 9. boring, planned mirrored (r → −r) like external turning
    let bar = lib.get("id-finish").unwrap();
    let gb = bar.geometry().unwrap();
    let kb = turning_outline(&gb);
    let cs_br = ConfigSpace::new(&wp.protected_for_boring(0.1), &kb);
    let mut boring_m = rough_turn(
        &cs_br,
        -5.0,
        0.0,
        -wp.length,
        gb.nose_radius,
        -1e3,
        0.5,
        0.12,
    );
    let cs_bf = ConfigSpace::new(&wp.protected_for_boring(0.0), &kb);
    let bchain = intuicam_cam::ops::contour_chain_until(
        &cs_bf,
        -wp.front_bore_radius - 1.0,
        -wp.length,
        -0.3,
    )
    .expect("bore contour");
    let bhome = Zr::new(wp.stock_front + 5.0, -2.8);
    boring_m.append(&contour_pass(&cs_bf, &bchain, 0.08, bhome));
    let boring = intuicam_cam::workpiece::mirror_path(&boring_m);
    let kb_real: Vec<Zr> = kb.iter().map(|q| Zr::new(q.z, -q.r)).rev().collect();

    // 10. parting off
    let kp = intuicam_cam::shape::tool_outline(lib.get("parting-3").unwrap()).unwrap();
    let parting =
        intuicam_cam::ops::part_off(-wp.length, 3.0, 0.1, wp.stock_radius + 2.1, -0.3, 0.08, 2.0);

    let steps: [(&str, &str, &[Zr], &Toolpath); 7] = [
        ("03-facing.svg", "3 · Facing (facing_rough/finish), CNMG 120408", &kr, &face),
        ("04-roughing.svg", "4 · Roughing, G71 pattern: passes of ap 2 mm, then a contour pass leaving 0.2 mm", &kr, &rough_path),
        ("05-finishing.svg", "5 · Finishing contour with VBMT 160404 (κr 93°, εr 35°)", &kf, &fin),
        ("07-grooving.svg", "7 · Grooving: one plunge with the 3 mm blade (groove width = blade width)", &kg, &grooving),
        ("08-drilling.svg", "8 · Drilling Ø10, 118° point: depth from the drill's configuration space", &kd, &drilling),
        ("09-boring.svg", "9 · Boring to Ø12 with DCMT 070202: two passes, then the finishing contour into the bottom", &kb_real, &boring),
        ("10-parting.svg", "10 · Parting off with the 3 mm blade, half feed over the last 2 mm", &kp, &parting),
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
        s.legend(FEED, "feed (reference point)")
            .legend(RAPID, "rapid");
        save(name, &s);
        stock = after;
    }

    // 11. result
    let cuts = vec![
        (kr.clone(), face),
        (kr, rough_path),
        (kf, fin),
        (kg, grooving),
        (kd, drilling),
        (kb_real, boring),
        (kp, parting),
    ];
    let (v, remaining) = verify(&wp.stock(), &wp.part(), &wp.keep_after_turning(), &cuts);
    let left = remaining.difference(&wp.keep_after_turning());
    let mut s = view(Scene::new(&format!(
        "11 · Simulated result: gouge {:.4} mm², rapid collisions {:.4} mm², material left on the part {:.3} mm²",
        v.gouge_area, v.rapid_collision_area, v.leftover_area
    )));
    s.region(&remaining, STOCK, "#888", 0.6, true);
    s.region(&wp.part(), PART, "#1d3557", 0.85, true);
    s.region(&left, LEFT, LEFT, 0.95, false);
    s.legend(LEFT, "material left").legend(PART, "part");
    save("11-result.svg", &s);
    println!("{v:?}");
    for poly in &left.0 {
        use geo::{Area, BoundingRect};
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
}
