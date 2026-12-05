//! Draws the mesh robustness cases: what went in, what the analysis made of it and
//! the answer. `cargo run --example robust_sheet -- <dir>` writes one SVG per case.
use std::fmt::Write as _;

use intuicam_bench::robust::{robust_cases, Input};
use intuicam_geom::DVec3;
use intuicam_project::{Job, Settings};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn wrap(s: &str, n: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for w in s.split_whitespace() {
        if out.last().unwrap().len() + w.len() + 1 > n {
            out.push(String::new());
        }
        let l = out.last_mut().unwrap();
        if !l.is_empty() {
            l.push(' ');
        }
        l.push_str(w);
    }
    out
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let (w, h) = (620.0, 330.0);
    let (dx, dy, dw, dh) = (20.0, 40.0, 580.0, 200.0);
    for (i, case) in robust_cases().into_iter().enumerate() {
        let Input::Mesh(mesh) = case.input else {
            continue;
        };
        if mesh.positions.iter().any(|p| !p.is_finite()) || mesh.is_empty() {
            continue;
        }
        let mut job = Job::new(Settings::default());
        job.set_part("p", mesh.clone());
        let analysis = job.analysis().cloned();
        let plan = analysis
            .as_ref()
            .ok()
            .and_then(|_| job.plan().ok().cloned());
        // points to draw: (u, v) side view; in setup coordinates when analysed
        let (pts, local) = match &analysis {
            Ok(a) => (mesh.to_local(&a.setup.frame), true),
            Err(_) => (mesh.clone(), false),
        };
        let b = pts.bounds();
        let (u0, u1, v0, v1) = if local {
            let r = b
                .max
                .x
                .abs()
                .max(b.min.x.abs())
                .max(b.max.y.abs())
                .max(b.min.y.abs());
            (b.min.z, b.max.z, -r, r)
        } else {
            (b.min.x, b.max.x, b.min.z, b.max.z)
        };
        let s = (dw / (u1 - u0).max(1e-9)).min(dh / (v1 - v0).max(1e-9));
        let ox = dx + (dw - s * (u1 - u0)) / 2.0;
        let oy = dy + (dh - s * (v1 - v0)) / 2.0;
        let px = |u: f64| ox + (u - u0) * s;
        let py = |v: f64| oy + (v1 - v) * s;
        let uv = |p: DVec3| if local { (p.z, p.x) } else { (p.x, p.z) };
        let mut svg = String::new();
        let _ = writeln!(
            svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="sans-serif"><rect width="100%" height="100%" fill="#fff"/>"##
        );
        let _ = writeln!(
            svg,
            r#"<text x="20" y="24" font-size="15" font-weight="bold">{}</text>"#,
            esc(&case.name)
        );
        // the mesh, projected
        let mut d = String::new();
        let step = (pts.triangles.len() / 4000).max(1);
        for t in pts.triangle_points().step_by(step) {
            let a = t.map(uv);
            let _ = write!(
                d,
                "M{:.1},{:.1}L{:.1},{:.1}L{:.1},{:.1}Z",
                px(a[0].0),
                py(a[0].1),
                px(a[1].0),
                py(a[1].1),
                px(a[2].0),
                py(a[2].1)
            );
        }
        let _ = writeln!(
            svg,
            r##"<path d="{d}" fill="none" stroke="#9aa3ad" stroke-width="0.3"/>"##
        );
        let mut lines: Vec<(String, &str)> = Vec::new();
        match &analysis {
            Err(e) => lines.extend(
                wrap(&format!("refused: {e}"), 92)
                    .into_iter()
                    .map(|l| (l, "#b22")),
            ),
            Ok(a) => {
                // the section the analysis recovered, both halves
                let sec = a.profile.section();
                for m in [1.0, -1.0] {
                    let mut d = String::new();
                    for (k, q) in sec.iter().enumerate() {
                        let _ = write!(
                            d,
                            "{}{:.1},{:.1}",
                            if k == 0 { "M" } else { "L" },
                            px(q.z),
                            py(m * q.r)
                        );
                    }
                    let _ = writeln!(
                        svg,
                        r##"<path d="{d}Z" fill="#2a6fdb22" stroke="#2a6fdb" stroke-width="1.2"/>"##
                    );
                }
                // vertices off the profile
                if intuicam_analysis::detail::off_profile(&pts, &a.profile).is_some() {
                    let tol = intuicam_analysis::detail::tolerance(&a.profile);
                    let n = sec.len();
                    for p in &pts.positions {
                        let q = intuicam_geom::lathe::Zr::new(p.z, p.x.hypot(p.y));
                        let dist = (0..n)
                            .map(|i| {
                                intuicam_geom::lathe::point_segment_distance(
                                    q,
                                    sec[i],
                                    sec[(i + 1) % n],
                                )
                            })
                            .fold(f64::INFINITY, f64::min);
                        if dist > tol {
                            let _ = writeln!(
                                svg,
                                r##"<circle cx="{:.1}" cy="{:.1}" r="1.6" fill="#e33"/>"##,
                                px(p.z),
                                py(p.x)
                            );
                        }
                    }
                }
                if let Some(plan) = &plan {
                    for op in &plan.operations {
                        let mut at = op.path.start;
                        let mut d = String::new();
                        for m in &op.path.moves {
                            if m.kind.cuts() {
                                let _ = write!(
                                    d,
                                    "M{:.1},{:.1}L{:.1},{:.1}",
                                    px(at.z),
                                    py(at.r),
                                    px(m.to.z),
                                    py(m.to.r)
                                );
                            }
                            at = m.to;
                        }
                        let _ = writeln!(
                            svg,
                            r##"<path d="{d}" stroke="#2ca02c" stroke-width="0.6" fill="none" clip-path="none"/>"##
                        );
                    }
                    lines.push((
                        format!(
                            "planned: {} operations, cycle {:.0} s",
                            plan.operations.len(),
                            plan.cycle_time_s
                        ),
                        "#186a1d",
                    ));
                    for wmsg in a
                        .warnings
                        .iter()
                        .chain(plan.warnings.iter().map(|f| &f.message))
                    {
                        lines.extend(
                            wrap(&format!("warning: {wmsg}"), 92)
                                .into_iter()
                                .map(|l| (l, "#c25a00")),
                        );
                    }
                } else if let Err(e) = job.plan() {
                    lines.push((format!("refused: {e}"), "#b22"));
                }
            }
        }
        for (k, (l, c)) in lines.iter().take(5).enumerate() {
            let _ = writeln!(
                svg,
                r#"<text x="20" y="{}" font-size="11.5" fill="{c}">{}</text>"#,
                262.0 + 14.5 * k as f64,
                esc(l)
            );
        }
        svg.push_str("</svg>\n");
        std::fs::write(format!("{dir}/r{i:02}.svg"), svg).expect("write");
    }
}
