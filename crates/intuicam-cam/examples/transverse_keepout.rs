//! Renders transverse (G72-pattern) roughing behind a collar with the Paulimot
//! SCLCR1212-06, planned with the longitudinal trailing-edge shadow and with the
//! transverse holder keep-out (issue #251), to SVG.
//!
//! `cargo run -p intuicam-cam --example transverse_keepout -- <out-dir>`

use std::path::PathBuf;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_analysis::{StockSpec, TurnProfile};
use intuicam_cam::config::{polygon, ConfigSpace};
use intuicam_cam::ops::{rough_face, rough_face_with_holder};
use intuicam_cam::render::Scene;
use intuicam_cam::shape::turning_outline;
use intuicam_cam::simulate::remove;
use intuicam_cam::workpiece::Workpiece;
use intuicam_cam::Toolpath;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::ToolLibrary;

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "renders".into()));
    std::fs::create_dir_all(&out).expect("output directory");
    let profile = TurnProfile {
        face_recesses: Vec::new(),
        outer: [
            (0.0, 0.0),
            (0.0, 10.0),
            (-15.0, 10.0),
            (-15.0, 18.0),
            (-35.0, 18.0),
            (-35.0, 12.0),
            (-60.0, 12.0),
            (-60.0, 0.0),
        ]
        .iter()
        .map(|&(z, r)| Zr::new(z, r))
        .collect(),
        inner: vec![],
        length: 60.0,
        max_radius: 18.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 38.0,
        length: 90.0,
        front_allowance: 0.0,
        chuck_face_z: -70.0,
        parting_z: -60.0,
        fits_chuck: true,
        reason: String::new(),
    };
    let wp = Workpiece::new(&profile, &stock, 3.0);
    let part = wp.protected(0.2);
    let lib = ToolLibrary::paulimot_12mm();
    let tool = lib.get("sclcr-1212").expect("SCLCR1212");
    let g = tool.geometry().expect("geometry");
    let (rn, k, holder) = (g.nose_radius, turning_outline(&g), tool.holder_parts());
    let (ap, feed) = (1.0, 0.2);

    let shadow = ConfigSpace::with_holder(&part, &k, &holder, rn);
    let old = rough_face(
        &shadow,
        wp.stock_radius,
        0.0,
        wp.remnant_start(),
        rn,
        rn,
        ap,
        feed,
    );
    let bare = ConfigSpace::with_holder_obstacle(&part, &part, &k, &holder);
    let (new, _) = rough_face_with_holder(
        &bare,
        &k,
        &holder,
        wp.stock_radius,
        0.0,
        wp.remnant_start(),
        rn,
        rn,
        ap,
        feed,
    );

    let draw = |name: &str, title: &str, path: &Toolpath, obstacle: &MultiPolygon<f64>| {
        let left = remove(&wp.stock(), &[(k.clone(), path.clone())]).difference(&part);
        let mut s = Scene::new(&format!(
            "{title}: {:.0} mm² left behind the collar",
            left.unsigned_area()
        ))
        .view(-66.0, 2.0, 8.0, 32.0);
        s.region(obstacle, "#e8a33d", "#b5651d", 0.25, false);
        s.region(&left, "#d35400", "#a04000", 0.8, false);
        s.region(&part, "#4a6fa5", "#1d3557", 0.9, false);
        s.toolpath(path, "#1b7f3b", "#c0392b");
        // the tool at the end of the deepest pass behind the collar
        let mut at = path.start;
        let mut show = None;
        for m in &path.moves {
            if m.kind.cuts() && (at.z - m.to.z).abs() < 1e-12 && m.to.z < -50.0 && m.to.z > -51.5 {
                show = Some(m.to);
            }
            at = m.to;
        }
        if let Some(p) = show {
            let moved = |pts: &[Zr]| polygon(&pts.iter().map(|q| *q + p).collect::<Vec<_>>());
            let parts: Vec<_> = holder.iter().map(|h| moved(h)).collect();
            s.region(&MultiPolygon(parts), "#555", "#222", 0.55, false);
            s.region(
                &MultiPolygon(vec![moved(&k)]),
                "#f1c40f",
                "#7d6608",
                0.9,
                false,
            );
        }
        s.legend("#d35400", "stock left by the passes")
            .legend("#e8a33d", "obstacle the passes are planned in")
            .legend("#555", "SCLCR1212 holder at z ≈ −50.5");
        std::fs::write(out.join(name), s.to_svg(1100.0)).expect("write svg");
    };
    draw(
        "transverse-shadow.svg",
        "Before: longitudinal trailing-edge shadow",
        &old,
        &shadow.obstacle,
    );
    draw(
        "transverse-keepout.svg",
        "After: transverse keep-out (holder vs. stock left standing)",
        &new,
        &bare.obstacle,
    );
}
