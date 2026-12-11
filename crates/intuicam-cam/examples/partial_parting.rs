//! Section views of a parting-off cut, partial and full, for the docs.
//!
//! `cargo run -p intuicam-cam --example partial_parting -- <out-dir>`
//!
//! Writes `partial_parting_section.svg`, `full_parting_section.svg` and a `.txt` caption
//! beside each (the plan's own finding text). `scripts/svg_to_png.js` makes the PNGs.

use std::path::PathBuf;

use intuicam_analysis::{StockForm, StockSpec, TurnProfile};
use intuicam_cam::render::Scene;
use intuicam_cam::{plan_setup, OperationKind, PlanRequest, SetupPlanOptions};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// A plain Ø14 × 40 cylinder turned from a bar of `bar_d`, parted with the Paulimot blade.
fn render(out: &std::path::Path, name: &str, bar_d: f64) {
    let (r, len) = (7.0, 40.0);
    let prof = TurnProfile {
        outer: vec![
            Zr::new(0.0, 0.0),
            Zr::new(0.0, r),
            Zr::new(-len, r),
            Zr::new(-len, 0.0),
        ],
        inner: vec![],
        length: len,
        max_radius: r,
        through_bore: false,
        warnings: vec![],
    };
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: bar_d,
        length: 77.0,
        front_allowance: 1.0,
        chuck_face_z: -50.0,
        parting_z: -len,
        fits_chuck: true,
        reason: String::new(),
    };
    let lib = ToolLibrary::paulimot_12mm();
    let machine = MachineProfile::generic_fanuc();
    let p = plan_setup(
        &PlanRequest {
            profile: &prof,
            features: &[],
            stock: &stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        },
        &SetupPlanOptions::default(),
    )
    .expect("plan");
    let wp = &p.workpiece;
    let parting = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::PartingOff)
        .expect("parting off");
    let lowest_r = parting
        .path
        .segments()
        .map(|(a, m)| a.r.min(m.to.r))
        .fold(f64::INFINITY, f64::min)
        // the path is the centre of the blade's 0.1 mm corner (shape::tool_outline): the
        // tip is that much lower
        - 0.1;
    let rs = wp.stock_radius;
    let mut s = Scene::new(&format!(
        "Ø{bar_d:.0} bar, Ø14 × 40 part, {}: blade tip stops at r = {lowest_r:.2} mm",
        parting.tool_name
    ))
    .view(-len - 22.0, 6.0, -rs - 4.0, rs + 6.0);
    s.region(&wp.stock(), "#c9ced6", "#888", 0.5, true);
    s.region(&p.remaining_material(), "#aab4c0", "#666", 0.9, true);
    s.region(&wp.fixture(), "#525b66", "#333", 0.75, true);
    s.region(&wp.part(), "#4a6fa5", "#1d3557", 0.9, true);
    s.toolpath(&parting.path, "#1b7f3b", "#c0392b");
    // the cut's z: where the feed reaches its lowest radius
    let cz = parting
        .path
        .segments()
        .min_by(|a, b| a.1.to.r.total_cmp(&b.1.to.r))
        .map_or(0.0, |(_, m)| m.to.z);
    if let Some(pp) = &p.partial_parting {
        // blade reach limit and the web
        s.line(
            &[Zr::new(cz - 4.0, lowest_r), Zr::new(cz + 4.0, lowest_r)],
            "#d35400",
            1.5,
            true,
        );
        s.line(
            &[Zr::new(cz, 0.0), Zr::new(cz, lowest_r)],
            "#d35400",
            2.5,
            false,
        );
        s.dot(Zr::new(cz, lowest_r), "#d35400", 3.0);
        s.line(
            &[Zr::new(cz, lowest_r), Zr::new(cz + 4.0, rs + 2.0)],
            "#d35400",
            0.9,
            false,
        );
        s.label(
            Zr::new(cz + 3.0, rs + 2.4),
            &format!(
                "web Ø{:.1} mm  (R {:.1} − reach {:.1} = r {:.2})",
                pp.web_diameter, rs, pp.reach, lowest_r
            ),
            "#d35400",
        );
        s.legend("#d35400", "web left: cut off by hand");
    } else {
        s.label(
            Zr::new(cz + 3.0, rs + 2.4),
            "cut reaches the axis: no web, the part is free",
            "#1b7f3b",
        );
    }
    s.legend("#1b7f3b", "parting feed")
        .legend("#4a6fa5", "part");
    std::fs::write(out.join(format!("{name}.svg")), s.to_svg(1100.0)).expect("svg");
    let caption = p
        .warnings
        .iter()
        .find(|f| f.message.contains("PARTIAL PARTING"))
        .map_or_else(
            || {
                format!(
                    "Parted off completely: the blade reaches {:.1} mm, the bar needs {rs:.1} mm.",
                    9.5
                )
            },
            ToString::to_string,
        );
    std::fs::write(out.join(format!("{name}.txt")), caption).expect("caption");
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    std::fs::create_dir_all(&out).expect("output directory");
    render(&out, "partial_parting_section", 30.0);
    render(&out, "full_parting_section", 18.0);
}
