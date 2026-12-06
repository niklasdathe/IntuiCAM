//! A drawing of a case: the constructed section (both halves, chuck on the left as in a
//! lathe drawing, ISO 841 `Z` to the right), the section the analysis recovered, and the
//! planned toolpaths in the upper half.

use std::fmt::Write as _;

use intuicam_geom::lathe::Zr;

use crate::case::CaseRun;
use crate::check::Status;

const COLOURS: [&str; 8] = [
    "#1f77b4", "#d62728", "#2ca02c", "#9467bd", "#ff7f0e", "#17becf", "#8c564b", "#e377c2",
];

/// The drawing of `run` as an SVG document.
#[must_use]
pub fn render(run: &CaseRun) -> String {
    let p = &run.part;
    let r_max = run
        .analysis
        .as_ref()
        .map_or(p.max_diameter / 2.0, |a| a.stock.radius())
        .max(p.max_diameter / 2.0);
    let z_min = run
        .analysis
        .as_ref()
        .map_or(-p.length - 6.0, |a| a.stock.z_back() - 4.0)
        .min(-p.length - 6.0);
    let z_max = run
        .analysis
        .as_ref()
        .map_or(6.0, |a| a.stock.z_front() + 5.0)
        .max(6.0);
    let width = 960.0;
    let scale = (width - 80.0) / (z_max - z_min);
    let height = 2.0 * (r_max + 6.0) * scale + 140.0;
    let x = |z: f64| 40.0 + (z - z_min) * scale;
    let y = |r: f64| 70.0 + (r_max + 6.0 - r) * scale;
    let path = |pts: &[Zr], mirror: bool| {
        let mut d = String::new();
        for (i, q) in pts.iter().enumerate() {
            let r = if mirror { -q.r } else { q.r };
            let _ = write!(
                d,
                "{}{:.2},{:.2} ",
                if i == 0 { "M" } else { "L" },
                x(q.z),
                y(r)
            );
        }
        d
    };
    let mut s = String::new();
    let _ = writeln!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height:.0}" viewBox="0 0 {width} {height:.0}" font-family="sans-serif">"#
    );
    let _ = writeln!(s, r##"<rect width="100%" height="100%" fill="#fff"/>"##);
    let status = if run.report.passed() {
        "passed"
    } else {
        "FAILED"
    };
    let _ = writeln!(
        s,
        r#"<text x="40" y="26" font-size="16" font-weight="bold">seed {} — {status}</text>"#,
        p.seed
    );
    let _ = writeln!(
        s,
        r#"<text x="40" y="48" font-size="13">{}</text>"#,
        run.report.part
    );
    // stock (extending back to z_back inside chuck jaws) and chuck-face marker
    if let Some(a) = &run.analysis {
        let rs = a.stock.radius();
        let zb = a.stock.z_back();
        let zf = a.stock.z_front();
        let _ = writeln!(
            s,
            r##"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="none" stroke="#bbb" stroke-dasharray="4 3"/>"##,
            x(zb),
            y(rs),
            x(zf) - x(zb),
            y(-rs) - y(rs)
        );
        let zc = a.stock.chuck_face_z;
        let _ = writeln!(
            s,
            r##"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="#c87800" stroke-width="1.5" stroke-dasharray="3 2"/>"##,
            x(zc),
            y(rs + 4.0),
            x(zc),
            y(-rs - 4.0)
        );
    }
    // the constructed section, both halves
    for mirror in [false, true] {
        let _ = writeln!(
            s,
            r##"<path d="{}Z" fill="#cfd8e3" stroke="#334" stroke-width="1"/>"##,
            path(&p.section, mirror)
        );
    }
    // the axis
    let _ = writeln!(
        s,
        r##"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="#888" stroke-dasharray="12 3 2 3"/>"##,
        x(z_min),
        y(0.0),
        x(z_max),
        y(0.0)
    );
    // what the analysis recovered, lower half
    if let Some(a) = &run.analysis {
        let _ = writeln!(
            s,
            r##"<path d="{}Z" fill="none" stroke="#d62728" stroke-width="1.2" stroke-dasharray="5 3"/>"##,
            path(&a.profile.section(), true)
        );
    }
    // toolpaths, upper half
    if let Some(plan) = &run.plan {
        for (i, op) in plan.operations.iter().enumerate() {
            let colour = COLOURS[i % COLOURS.len()];
            let mut at = op.path.start;
            for m in &op.path.moves {
                let dash = if m.kind.cuts() {
                    ""
                } else {
                    r#" stroke-dasharray="2 3""#
                };
                let _ = writeln!(
                    s,
                    r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{colour}" stroke-width="0.8"{dash}/>"#,
                    x(at.z),
                    y(at.r),
                    x(m.to.z),
                    y(m.to.r)
                );
                at = m.to;
            }
            let _ = writeln!(
                s,
                r#"<text x="{:.0}" y="{:.0}" font-size="12" fill="{colour}">{:?} T{}</text>"#,
                40.0 + 150.0 * (i % 6) as f64,
                height - 46.0 + 18.0 * (i / 6) as f64,
                op.kind,
                op.tool_number
            );
        }
    }
    // failed checks
    let failed: Vec<String> = run
        .report
        .checks
        .iter()
        .filter(|c| c.status == Status::Fail)
        .map(|c| c.name.clone())
        .collect();
    if !failed.is_empty() {
        let _ = writeln!(
            s,
            r##"<text x="{:.0}" y="26" font-size="13" fill="#d62728" text-anchor="end">failed: {}</text>"##,
            width - 40.0,
            failed.join(", ")
        );
    }
    s.push_str("</svg>\n");
    s
}
