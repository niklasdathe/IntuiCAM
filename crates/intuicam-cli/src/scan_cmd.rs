//! `intuicam compare-scan`: the profile IntuiSCAN measured beside the planned one
//! ([`intuicam_project::scan`]), as text, JSON and a picture.

use std::fmt::Write as _;
use std::path::PathBuf;

use intuicam_geom::lathe::Zr;
use intuicam_project::gdt::GeometryCheck;
use intuicam_project::scan::{
    DiameterCheck, MeasuredProfile, ScanReport, Station, Use, LOOKS_LIKE_ANOTHER_PART,
};
use intuicam_project::scan_stops::{ScanStops, StopOptions};
use intuicam_project::{Decision, Job};

/// Exit status for each decision, as `intuicam verify` numbers its verdicts.
#[must_use]
pub fn exit_code(d: Decision) -> u8 {
    match d {
        Decision::Conform => 0,
        Decision::Indeterminate | Decision::Unmeasured => 3,
        Decision::NonConform => 4,
    }
}

/// The options of `intuicam compare-scan` beyond those of `plan`.
#[derive(clap::Args)]
pub struct ScanArgs {
    /// The measured profile: IntuiSCAN's `profile-v1.json`, with work zero on the finished
    /// front face as in the program.
    #[arg(long, value_name = "FILE")]
    pub profile: PathBuf,
    /// Draw the comparison here (SVG).
    #[arg(long, value_name = "FILE")]
    pub svg: Option<PathBuf>,
    /// Write the comparison here (JSON, every sample).
    #[arg(long, value_name = "FILE")]
    pub report: Option<PathBuf>,
}

fn decision_text(d: Decision) -> &'static str {
    match d {
        Decision::Conform => "in tolerance",
        Decision::Indeterminate => "not proved (within the uncertainty of a limit)",
        Decision::NonConform => "OUT OF TOLERANCE",
        Decision::Unmeasured => "not measured",
    }
}

/// Text for an SVG: names from the file may hold markup.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn check_line(c: &DiameterCheck) -> String {
    let mut s = format!(
        "  {:<16} z {:>7.2}…{:<7.2} {}",
        c.label,
        c.z_front,
        c.z_back,
        decision_text(c.decision)
    );
    if let (Some(lo), Some(mean), Some(hi), Some(u)) =
        (c.min_mm, c.mean_mm, c.max_mm, c.uncertainty_mm)
    {
        let _ = write!(
            s,
            "\n    measured Ø{mean:.4} (Ø{lo:.4}…Ø{hi:.4}, U {:.1} µm); allowed Ø{:.4}…Ø{:.4} ({})",
            u * 1e3,
            c.zone.lower_limit(),
            c.zone.upper_limit(),
            c.zone.source
        );
        let _ = write!(
            s,
            "\n    {} samples over {:.0} % of its length",
            c.compared,
            c.covered * 100.0
        );
        if let Some([lo, hi]) = c.local_mm {
            let _ = write!(s, ", local diameters within Ø{lo:.4}…Ø{hi:.4}");
        }
        if let Some(r) = c.runout_mm {
            let _ = write!(s, ", run-out up to {:.1} µm", r * 1e3);
        }
    }
    s
}

fn geometry_line(c: &GeometryCheck) -> String {
    let mut s = format!("  {:<28} {}", c.label(), decision_text(c.decision));
    if let (Some(v), Some(u)) = (c.value_mm, c.uncertainty_mm) {
        let _ = match c.bounds_mm {
            Some([lo, hi]) => write!(s, "\n    between {:.1} and {:.1} µm", lo * 1e3, hi * 1e3),
            None => write!(s, "\n    {:.1} µm", v * 1e3),
        };
        let _ = write!(s, ", U {:.1} µm, {} sections", u * 1e3, c.sections);
    }
    if let Some(n) = &c.note {
        let _ = write!(s, "\n    {n}");
    }
    s
}

/// The report in words.
#[must_use]
pub fn text(r: &ScanReport) -> String {
    let mut s = format!(
        "scan      {} samples every {:.2} mm, calibration {}\n",
        r.stations.len() + r.unplaced,
        r.spacing_mm,
        r.calibration
    );
    let _ = writeln!(
        s,
        "source    {}",
        match r.source.as_deref() {
            Some("sim") => "SIMULATED, not a measurement",
            Some("sensor") => "scanner",
            _ => "unknown: the file does not say whether it was simulated",
        }
    );
    let _ = writeln!(s, "compared  {}", r.count(Use::Compared));
    for (n, why) in [
        (r.count(Use::Flagged), "flagged by the scanner"),
        (
            r.count(Use::Incomplete) + r.unplaced,
            "with a value missing",
        ),
        (r.count(Use::AtStep), "next to a step of the planned part"),
        (r.count(Use::OnThread), "on a thread"),
        (r.count(Use::OffPart), "off the part"),
    ] {
        if n > 0 {
            let _ = writeln!(s, "left out  {n} {why}");
        }
    }
    for w in &r.warnings {
        let _ = writeln!(s, "scanner   {w}");
    }
    if let Some(f) = r.surface {
        let _ = writeln!(
            s,
            "surface   +{:.1} µm on every diameter for the peaks of Ra {} (U {:.1} µm), as a micrometer reads",
            f.contact_minus_optical_um,
            f.ra_um,
            2.0 * f.u_um
        );
    }
    if r.another_part() {
        let _ = writeln!(
            s,
            "{LOOKS_LIKE_ANOTHER_PART}: most of its outside differs from the job by more than a \
             millimetre. Nothing is judged"
        );
        return s;
    }
    let _ = writeln!(s, "outside diameters (ISO 14253-1):");
    for c in &r.diameters {
        let _ = writeln!(s, "{}", check_line(c));
    }
    if !r.uncertainty_excludes.is_empty() {
        let _ = writeln!(
            s,
            "note      the scanner's uncertainty U leaves out: {}; sizes close to a limit are less certain than stated",
            r.excluded_text()
        );
    }
    if r.inside_not_seen > 0 {
        let _ = writeln!(
            s,
            "note      {} inside diameter(s) not judged: the scanner sees the outside only",
            r.inside_not_seen
        );
    }
    if !r.geometry.is_empty() {
        let _ = writeln!(s, "geometrical tolerances (ISO 1101, ISO 14253-1):");
    }
    for c in &r.geometry {
        let _ = writeln!(s, "{}", geometry_line(c));
    }
    let _ = writeln!(s, "no machine correction is made from a scan");
    s
}

pub fn run(mut job: Job, a: &ScanArgs) -> Result<Decision, String> {
    let at = |p: &PathBuf, e: String| format!("{}: {e}", p.display());
    let json = std::fs::read_to_string(&a.profile).map_err(|e| at(&a.profile, e.to_string()))?;
    let measured = MeasuredProfile::from_json(&json).map_err(|e| at(&a.profile, e.to_string()))?;
    let r = job.compare_scan(&measured).map_err(|e| e.to_string())?;
    print!("{}", text(&r));
    if let Some(p) = &a.report {
        let json = serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?;
        std::fs::write(p, json).map_err(|e| at(p, e.to_string()))?;
        println!("wrote {}", p.display());
    }
    if let Some(p) = &a.svg {
        let outer = job.finished().map_err(|e| e.to_string())?.profile.outer;
        std::fs::write(p, svg(&r, &outer)).map_err(|e| at(p, e.to_string()))?;
        println!("wrote {}", p.display());
    }
    Ok(r.decision())
}

/// The options of `intuicam scan-stops` beyond those of `plan`.
#[derive(clap::Args)]
pub struct StopsArgs {
    /// Wanted spindle speed, 1/min; the planned one is close to it.
    #[arg(long, default_value_t = StopOptions::default().rpm)]
    pub scan_rpm: f64,
    /// Frames per second of the scanner.
    #[arg(long, default_value_t = StopOptions::default().frame_rate_hz)]
    pub frame_rate: f64,
    /// The scanner sees nothing behind this z (mm, 0 on the front face), such as the chuck.
    #[arg(long, value_name = "Z", allow_hyphen_values = true)]
    pub back_limit: Option<f64>,
    /// Write the stops here (JSON).
    #[arg(long, value_name = "FILE")]
    pub report: Option<PathBuf>,
}

fn stops_text(s: &ScanStops) -> String {
    let mut t = if s.stops.is_empty() {
        "no stops: no form or run-out tolerance the scanner can judge\n".to_owned()
    } else {
        format!(
            "{} stops of {} frames ({:.2} s) at {:.2} /min; go on when no gap between angles is over {:.2}°\n",
            s.stops.len(),
            s.frames,
            s.dwell_s,
            s.rpm,
            s.max_gap_rad.to_degrees()
        )
    };
    for p in &s.stops {
        let _ = writeln!(t, "  z {:>8.2}  on Ø{:.3}", p.z, p.diameter);
    }
    for n in &s.not_served {
        let _ = writeln!(t, "not served  {}: {}", n.tolerance, n.why);
    }
    t
}

pub fn run_stops(mut job: Job, a: &StopsArgs) -> Result<(), String> {
    let s = job
        .scan_stops(StopOptions {
            frame_rate_hz: a.frame_rate,
            rpm: a.scan_rpm,
            back_limit: a.back_limit,
        })
        .map_err(|e| e.to_string())?;
    print!("{}", stops_text(&s));
    if let Some(p) = &a.report {
        let json = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
        std::fs::write(p, json).map_err(|e| format!("{}: {e}", p.display()))?;
        println!("wrote {}", p.display());
    }
    Ok(())
}

const BLUE: &str = "#1f5fbf";
const RED: &str = "#c62828";
const GREY: &str = "#8a929c";

/// A step of 1, 2 or 5 × 10ⁿ that divides `span` into at most `most` parts.
fn nice_step(span: f64, most: f64) -> f64 {
    let raw = span / most;
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * p)
        .find(|s| *s >= raw * (1.0 - 1e-9))
        .unwrap_or(10.0 * p)
}

/// The picture: the planned half-section with the measured samples (ISO 841, `z` to the
/// right), and below it the deviation of the diameter in µm with the uncertainty of every
/// sample and the tolerance of every diameter.
#[must_use]
#[allow(clippy::too_many_lines)] // one drawing
pub fn svg(r: &ScanReport, outer: &[Zr]) -> String {
    let (width, left, right) = (1000.0, 70.0, 20.0);
    let back = outer.iter().map(|p| p.z).fold(0.0, f64::min);
    let top = outer.iter().map(|p| p.r).fold(1.0, f64::max);
    let pad = 0.02 * -back;
    let k = (width - left - right) / (2.0 * pad - back);
    let x = |z: f64| left + k * (z - back + pad);
    let (sec_top, sec_h) = (62.0, k * 1.08 * top);
    let y = |rad: f64| sec_top + sec_h - k * rad;

    // deviations: scaled to the samples, so a wide general tolerance may run off the plot
    let dev: Vec<(&Station, f64, f64)> = r
        .stations
        .iter()
        .filter_map(|s| {
            Some((
                s,
                s.deviation_mm()? * 1e3,
                s.uncertainty_mm.unwrap_or(0.0) * 1e3,
            ))
        })
        .collect();
    let reach = dev.iter().map(|(_, d, u)| d.abs() + u).fold(5.0, f64::max) * 1.15;
    let (dev_top, dev_h) = (sec_top + sec_h + 62.0, 260.0);
    let height = dev_top + dev_h + 100.0;
    let e = |um: f64| dev_top + dev_h * (0.5 - um.clamp(-reach, reach) / (2.0 * reach));

    let mut s = String::new();
    let _ = write!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}" font-family="sans-serif" font-size="13" fill="#222"><rect width="100%" height="100%" fill="#fff"/><text x="{left}" y="24" font-size="17" font-weight="bold">{} profile beside the planned part: {}</text><text x="{left}" y="46" fill="#555">Planned outer contour with the scan's samples{}</text>"##,
        if r.simulated() {
            "SIMULATED"
        } else {
            "Measured"
        },
        decision_text(r.decision()),
        match r.source.as_deref() {
            Some("sim") => " (simulated scan, not a measurement)",
            Some("sensor") => "",
            _ => " (source of the scan unknown)",
        }
    );
    // planned part
    let mut d = format!("M{:.2},{:.2}", x(0.0), y(0.0));
    for p in outer {
        let _ = write!(d, "L{:.2},{:.2}", x(p.z), y(p.r));
    }
    let _ = write!(
        s,
        r##"<path d="{d}L{:.2},{:.2}Z" fill="#e6eaef" stroke="#6b7785"/><path d="M{left},{:.1}H{:.1}" stroke="#444" stroke-width="0.8" stroke-dasharray="12 3 2 3"/>"##,
        x(back),
        y(0.0),
        y(0.0),
        width - right
    );
    // samples
    for st in &r.stations {
        let Some(m) = st.measured_mm else { continue };
        let (cx, cy) = (x(st.z), y(m / 2.0));
        if st.z > pad || st.z < back - pad || cy < sec_top - 8.0 {
            continue;
        }
        if st.used == Use::Compared {
            let _ = write!(
                s,
                r#"<circle cx="{cx:.2}" cy="{cy:.2}" r="1.7" fill="{BLUE}"/>"#
            );
        } else {
            let _ = write!(
                s,
                r#"<path d="M{:.2},{:.2}l5,5m0,-5l-5,5" stroke="{GREY}" stroke-width="1.2"/>"#,
                cx - 2.5,
                cy - 2.5
            );
        }
    }
    // deviation plot
    let _ = write!(
        s,
        r##"<text x="{left}" y="{:.1}" fill="#555">Diameter, scan minus nominal (µm). Bars: expanded uncertainty, k = 2. Bands: tolerance.</text>"##,
        dev_top - 14.0
    );
    for c in &r.diameters {
        let (x0, x1) = (x(c.z_back), x(c.z_front));
        let (y0, y1) = (e(c.zone.upper_dev_mm * 1e3), e(c.zone.lower_dev_mm * 1e3));
        let _ = write!(
            s,
            r##"<rect x="{x0:.2}" y="{y0:.2}" width="{:.2}" height="{:.2}" fill="#d9efdc"/>"##,
            x1 - x0,
            y1 - y0
        );
    }
    let step = nice_step(2.0 * reach, 8.0);
    let mut v = -(reach / step).floor() * step;
    while v <= reach {
        let yy = e(v);
        let _ = write!(
            s,
            r##"<path d="M{left},{yy:.2}H{:.1}" stroke="{}" stroke-width="{}"/><text x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"##,
            width - right,
            if v.abs() < 1e-9 { "#444" } else { "#d5d9de" },
            if v.abs() < 1e-9 { 1.2 } else { 0.8 },
            left - 8.0,
            yy + 4.0,
            if v.abs() < 1e-9 {
                "0".into()
            } else {
                format!("{v:+.0}")
            }
        );
        v += step;
    }
    for (st, dv, u) in &dev {
        let out = r
            .diameters
            .iter()
            .filter(|c| st.z <= c.z_front && st.z >= c.z_back)
            .any(|c| {
                let m = st.measured_mm.unwrap_or(f64::NAN);
                c.zone.evaluate(m, m, u * 1e-3) == Decision::NonConform
            });
        let colour = if out { RED } else { BLUE };
        let _ = write!(
            s,
            r#"<path d="M{0:.2},{1:.2}V{2:.2}" stroke="{colour}" stroke-opacity="0.35"/><circle cx="{0:.2}" cy="{3:.2}" r="2" fill="{colour}"/>"#,
            x(st.z),
            e(dv + u),
            e(dv - u),
            e(*dv)
        );
    }
    for c in &r.diameters {
        let bad = c.decision != Decision::Conform;
        let _ = write!(
            s,
            r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="12" fill="{}">{}</text>"##,
            x(0.5 * (c.z_front + c.z_back)),
            y(0.5 * c.zone.nominal_mm) + 22.0,
            if c.decision == Decision::NonConform {
                RED
            } else if bad {
                "#7a5b00"
            } else {
                "#222"
            },
            c.label
        );
    }
    // z axis
    let bottom = dev_top + dev_h;
    let step = nice_step(-back, 12.0);
    let mut z = 0.0;
    while z >= back - 1e-9 {
        let _ = write!(
            s,
            r##"<path d="M{0:.2},{bottom:.1}v5" stroke="#444"/><text x="{0:.2}" y="{1:.1}" text-anchor="middle">{z:.0}</text>"##,
            x(z),
            bottom + 19.0
        );
        z -= step;
    }
    let ly = bottom + 58.0;
    let mut notes = Vec::new();
    if let Some(f) = r.surface {
        notes.push(format!(
            "Diameters include +{:.1} µm for the peaks of Ra {}, as a micrometer reads.",
            f.contact_minus_optical_um, f.ra_um
        ));
    }
    if !r.uncertainty_excludes.is_empty() {
        notes.push(format!(
            "The uncertainty leaves out: {}.",
            r.excluded_text()
        ));
    }
    if !notes.is_empty() {
        let _ = write!(
            s,
            r##"<text x="{left}" y="{:.1}" fill="#7a5b00">{}</text>"##,
            ly + 22.0,
            esc(&notes.join(" "))
        );
    }
    let _ = write!(
        s,
        r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="#555">z (mm), 0 on the front face</text><circle cx="{}" cy="{:.1}" r="3" fill="{BLUE}"/><text x="{}" y="{ly:.1}">compared</text><circle cx="{}" cy="{:.1}" r="3" fill="{RED}"/><text x="{}" y="{ly:.1}">proved out of tolerance</text><path d="M{},{:.1}l6,6m0,-6l-6,6" stroke="{GREY}" stroke-width="1.4"/><text x="{}" y="{ly:.1}">left out (flagged by the scanner, or next to a step)</text></svg>"##,
        0.5 * (left + width - right),
        bottom + 37.0,
        left + 4.0,
        ly - 4.0,
        left + 14.0,
        left + 104.0,
        ly - 4.0,
        left + 114.0,
        left + 284.0,
        ly - 7.0,
        left + 298.0
    );
    s
}
