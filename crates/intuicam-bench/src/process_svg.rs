//! A drawing of what the program read back does to a part ([`crate::process`]): the
//! finish of every face on the section, the tolerance each face uses, and the peak load
//! of every tool. All values are predictions of the simulation.

use std::fmt::Write as _;

use intuicam_geom::lathe::Zr;

use crate::case::CaseRun;
use crate::process::{FaceSurface, ProcessReport, RA_MARGIN};

const INK: &str = "#0b0b0b";
const MUTED: &str = "#52514e";
const RULE: &str = "#d9d8d4";
const GOOD: &str = "#0aac23";
const BAD: &str = "#dc3c3d";
const NEUTRAL: &str = "#a3a29c";
const BAR: &str = "#2a78d6";

const WIDTH: f64 = 1000.0;

fn text(s: &mut String, x: f64, y: f64, size: u32, fill: &str, anchor: &str, t: &str) {
    let t = t.replace('&', "&amp;").replace('<', "&lt;");
    let _ = writeln!(
        s,
        r##"<text x="{x:.1}" y="{y:.1}" font-size="{size}" fill="{fill}" text-anchor="{anchor}" stroke="#fcfcfb" stroke-width="4" paint-order="stroke">{t}</text>"##
    );
}

/// One horizontal bar chart of shares of a limit: the limit is a line at 1.
fn shares(s: &mut String, y0: f64, title: &str, rows: &[(String, f64, String)]) -> f64 {
    let (x0, x1) = (250.0, 640.0);
    let most = rows.iter().map(|r| r.1).fold(1.25, f64::max).min(4.0);
    let x = |v: f64| x0 + v.min(most) / most * (x1 - x0);
    text(s, 40.0, y0, 15, INK, "start", title);
    let top = y0 + 14.0;
    let h = 22.0 * rows.len() as f64;
    for (i, (name, v, note)) in rows.iter().enumerate() {
        let y = top + 22.0 * i as f64;
        let out = *v > 1.0;
        text(s, x0 - 10.0, y + 14.0, 12, INK, "end", name);
        let _ = writeln!(
            s,
            r#"<rect x="{x0}" y="{:.1}" width="{:.1}" height="14" rx="3" fill="{}"/>"#,
            y + 3.0,
            (x(*v) - x0).max(1.0),
            if out { BAD } else { BAR }
        );
        text(
            s,
            x1 + 14.0,
            y + 14.0,
            12,
            if out { INK } else { MUTED },
            "start",
            &format!("{}{v:.2} · {note}", if out { "✕ over: " } else { "" }),
        );
    }
    let _ = writeln!(
        s,
        r#"<line x1="{0:.1}" y1="{top:.1}" x2="{0:.1}" y2="{1:.1}" stroke="{INK}" stroke-width="1.5"/>"#,
        x(1.0),
        top + h
    );
    text(s, x(1.0), top + h + 14.0, 11, MUTED, "middle", "limit");
    top + h + 44.0
}

/// The operations a tool does, in order.
fn work(run: &CaseRun, tool: u32) -> String {
    let mut kinds: Vec<String> = run
        .plan
        .iter()
        .flat_map(|p| &p.operations)
        .filter(|o| o.tool_number == tool)
        .map(|o| o.kind.label().to_lowercase())
        .collect();
    kinds.dedup();
    kinds.join(", ")
}

fn finish(f: &FaceSurface, p: &ProcessReport) -> (&'static str, Option<f64>) {
    match f.ra_um {
        _ if f.excused.is_some() => (NEUTRAL, None),
        None => (NEUTRAL, None),
        Some(ra) if ra <= p.requested_ra_um * RA_MARGIN => (GOOD, Some(ra)),
        Some(ra) => (BAD, Some(ra)),
    }
}

/// The drawing of `run`'s process as an SVG document, `None` when no program was read
/// back.
#[must_use]
pub fn render(run: &CaseRun) -> Option<String> {
    let p = run.report.process.as_ref()?;
    let part = &run.part;
    let pad = 6.0;
    let r_max = part.max_diameter / 2.0;
    let scale = ((WIDTH - 120.0) / (part.length + 2.0 * pad)).min(260.0 / r_max);
    let left = (WIDTH - scale * part.length) / 2.0;
    let x = |z: f64| left + (z + part.length) * scale;
    let axis = 120.0 + r_max * scale;
    let y = |r: f64| axis - r * scale;
    let mut s = String::new();
    text(
        &mut s,
        40.0,
        30.0,
        18,
        INK,
        "start",
        &format!(
            "Part {}: finish, size and load of the posted program",
            run.report.seed
        ),
    );
    text(&mut s, 40.0, 52.0, 12, MUTED, "start", &run.report.part);
    text(
        &mut s,
        40.0,
        70.0,
        12,
        MUTED,
        "start",
        "Predicted from the program read back, not measured. Upper half of the section, chuck on the left.",
    );
    // the section as the program was judged against (the faces are in its frame)
    let mut d = String::new();
    let section: Vec<Zr> = run
        .analysis
        .as_ref()
        .map_or_else(|| part.section.clone(), |a| a.profile.section());
    for (i, q) in section.iter().enumerate() {
        let _ = write!(
            d,
            "{}{:.2},{:.2} ",
            if i == 0 { "M" } else { "L" },
            x(q.z),
            y(q.r)
        );
    }
    let _ = writeln!(
        s,
        r##"<path d="{d}Z" fill="#eeede9" stroke="{NEUTRAL}" stroke-width="1"/>"##
    );
    let _ = writeln!(
        s,
        r#"<line x1="{:.1}" y1="{axis:.1}" x2="{:.1}" y2="{axis:.1}" stroke="{MUTED}" stroke-dasharray="12 3 2 3"/>"#,
        x(-part.length) - 20.0,
        x(0.0) + 20.0
    );
    let mut faces: Vec<&FaceSurface> = p.faces.iter().collect();
    for f in &faces {
        let _ = writeln!(
            s,
            r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{}" stroke-width="4" stroke-linecap="round"/>"#,
            x(f.from.z),
            y(f.from.r),
            x(f.to.z),
            y(f.to.r),
            finish(f, p).0
        );
    }
    // the rough faces are labelled first, the others where there is room left
    faces.sort_by(|a, b| {
        let ra = |f: &FaceSurface| finish(f, p).1.unwrap_or(0.0);
        ra(b).total_cmp(&ra(a))
    });
    let mut taken: Vec<f64> = Vec::new();
    for f in &faces {
        let (colour, Some(ra)) = finish(f, p) else {
            continue;
        };
        let mark = if colour == BAD { "✕ " } else { "" };
        let label = format!("{mark}Ra {ra:.1}");
        let mid = f.from.lerp(f.to, 0.5);
        if f.shape == "face" {
            if colour == BAD {
                text(&mut s, x(mid.z) + 10.0, y(mid.r), 12, INK, "start", &label);
            }
        } else if f.internal {
            if colour == BAD {
                text(&mut s, x(mid.z) + 16.0, y(mid.r), 12, INK, "start", &label);
            }
        } else if taken.iter().all(|t| (t - x(mid.z)).abs() > 56.0) {
            // inside the material for a rough face: a groove floor has no room above it
            taken.push(x(mid.z));
            let dy = if colour == BAD { 20.0 } else { -10.0 };
            text(&mut s, x(mid.z), y(mid.r) + dy, 12, INK, "middle", &label);
        }
    }
    let mut at = axis + 30.0;
    for (i, (c, t)) in [
        (GOOD, format!("Ra up to {} µm, as asked", p.requested_ra_um)),
        (BAD, "✕ rougher than asked".to_string()),
        (
            NEUTRAL,
            "not judged (short, drilled or threaded)".to_string(),
        ),
    ]
    .iter()
    .enumerate()
    {
        let x0 = 40.0 + 260.0 * i as f64;
        let _ = writeln!(
            s,
            r#"<line x1="{x0}" y1="{0:.1}" x2="{1}" y2="{0:.1}" stroke="{c}" stroke-width="4" stroke-linecap="round"/>"#,
            at - 4.0,
            x0 + 20.0
        );
        text(&mut s, x0 + 28.0, at, 12, INK, "start", t);
    }
    at += 40.0;
    let mut worst: Vec<&FaceSurface> = p.faces.iter().filter(|f| f.excused.is_none()).collect();
    worst.sort_by(|a, b| b.tolerance_used().total_cmp(&a.tolerance_used()));
    let rows: Vec<_> = worst
        .iter()
        .take(6)
        .map(|f| {
            (
                format!(
                    "{}{} z {:.1}…{:.1}",
                    if f.internal { "inner " } else { "" },
                    f.shape,
                    f.from.z,
                    f.to.z
                ),
                f.tolerance_used(),
                format!(
                    "{:+.1} to {:+.1} µm, {}{}",
                    f.low * 1e3,
                    f.left * 1e3,
                    f.tolerance,
                    if f.bend_reported {
                        format!("; bends {:.1}", f.deflection * 1e3)
                    } else {
                        String::new()
                    }
                ),
            )
        })
        .collect();
    at = shares(
        &mut s,
        at,
        "Share of the tolerance used, worst faces",
        &rows,
    );
    let rows: Vec<_> = p
        .loads
        .iter()
        .map(|l| {
            (
                format!("T{} {}", l.tool, work(run, l.tool)),
                l.power.power_kw / l.power.available_kw,
                format!(
                    "{:.1} of {:.1} kW, {:.0} N, line {}",
                    l.power.power_kw, l.power.available_kw, l.power.cut.force, l.power.line
                ),
            )
        })
        .collect();
    at = shares(
        &mut s,
        at,
        "Peak share of the spindle power, per tool",
        &rows,
    );
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{at:.0}\" viewBox=\"0 0 {WIDTH} {at:.0}\" font-family=\"sans-serif\">\n<rect width=\"100%\" height=\"100%\" fill=\"#fcfcfb\"/>\n<rect x=\"0\" y=\"84\" width=\"{WIDTH}\" height=\"1\" fill=\"{RULE}\"/>\n{s}</svg>\n"
    ))
}
