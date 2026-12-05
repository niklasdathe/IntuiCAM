//! Imports the bundled chuck STEP file and writes a flat-shaded view of each body
//! (`renders/import-*.svg`), with the body's facts in the caption.
//!
//! `cargo run --release -p intuicam-io --example import [file.step|file.stl]`

use std::fmt::Write as _;

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "assets/models/three_jaw_chuck.step".into());
    let bytes = std::fs::read(&path).expect("read the model");
    let model = intuicam_io::read_model(&path, &bytes).expect("import");
    std::fs::create_dir_all("renders").unwrap();
    let mut all = TriMesh::new();
    for (name, mesh) in &model.bodies {
        println!(
            "{name}: {} vertices, {} triangles, volume {:.1} mm³, area {:.1} mm²",
            mesh.positions.len(),
            mesh.triangles.len(),
            mesh.volume(),
            mesh.area()
        );
        all.append(mesh);
    }
    for w in &model.warnings {
        println!("warning: {w}");
    }
    let stem = std::path::Path::new(&path)
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_string();
    let caption = format!(
        "{stem}: {} bodies, {} triangles, {:.0} mm³",
        model.bodies.len(),
        all.triangles.len(),
        all.volume()
    );
    let out = format!("renders/import-{stem}.svg");
    std::fs::write(&out, shaded_svg(&all, &caption, 900.0)).unwrap();
    println!("wrote {out}");
}

/// Isometric view, flat Lambert shading, back faces culled, painter's order.
fn shaded_svg(mesh: &TriMesh, caption: &str, size: f64) -> String {
    let view = DVec3::new(1.0, -1.0, 0.8).normalize(); // towards the viewer
    let up = DVec3::Z;
    let right = up.cross(view).normalize();
    let up = view.cross(right);
    let light = DVec3::new(0.4, -0.6, 1.0).normalize();
    let mut tris: Vec<(f64, [DVec3; 3], f64)> = mesh
        .triangle_points()
        .filter_map(|[a, b, c]| {
            let n = (b - a).cross(c - a);
            if n.length_squared() == 0.0 {
                return None;
            }
            let n = n.normalize();
            if n.dot(view) <= 0.0 {
                return None;
            }
            let depth = (a + b + c).dot(view) / 3.0;
            Some((depth, [a, b, c], 0.25 + 0.75 * n.dot(light).max(0.0)))
        })
        .collect();
    tris.sort_by(|x, y| x.0.total_cmp(&y.0));
    let proj = |p: DVec3| (p.dot(right), -p.dot(up));
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in &mesh.positions {
        let (x, y) = proj(*p);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let scale = (size - 40.0) / (x1 - x0).max(y1 - y0);
    let h = (y1 - y0) * scale + 80.0;
    let mut s = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{size}' height='{h:.0}' viewBox='0 0 {size} {h:.0}'>\
         <rect width='100%' height='100%' fill='#f4f5f7'/>"
    );
    for (_, t, shade) in tris {
        let g = (shade * 255.0) as u8;
        let col = format!(
            "rgb({},{},{})",
            (g as f64 * 0.75) as u8,
            (g as f64 * 0.85) as u8,
            g
        );
        let pts: Vec<String> = t
            .iter()
            .map(|p| {
                let (x, y) = proj(*p);
                format!(
                    "{:.2},{:.2}",
                    (x - x0) * scale + 20.0,
                    (y - y0) * scale + 20.0
                )
            })
            .collect();
        let _ = write!(
            s,
            "<polygon points='{}' fill='{col}' stroke='{col}' stroke-width='0.3'/>",
            pts.join(" ")
        );
    }
    let _ = write!(
        s,
        "<text x='20' y='{:.0}' font-family='sans-serif' font-size='18' fill='#333'>{caption}</text></svg>",
        h - 25.0
    );
    s
}
