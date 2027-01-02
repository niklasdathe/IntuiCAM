//! `intuicam scan-features` and `intuicam rework`: an existing part read from its scan,
//! changed and cut ([`intuicam_project::scan_part`], [`intuicam_project::rework`]).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use intuicam_cam::thread::RUN_IN_PITCHES;
use intuicam_geom::lathe::Zr;
use intuicam_project::hollow::{Bore, Inside};
use intuicam_project::rework::{plan, Clamping, Edit, End, Rework};
use intuicam_project::scan::{MeasuredProfile, Source};
use intuicam_project::scan_part::ScannedPart;
use intuicam_project::{FitRequest, Settings};
use intuicam_tooling::thread::MetricThread;
use intuicam_tooling::{builtin_material, MachineProfile, ToolLibrary, ToolStationMap};

/// The options of `intuicam scan-features`.
#[derive(clap::Args)]
pub struct FeaturesArgs {
    /// The measured profile: IntuiSCAN's `profile-v1.json`, z 0 on the front face.
    pub profile: PathBuf,
    /// Write the part here (JSON).
    #[arg(long, value_name = "FILE")]
    pub json: Option<PathBuf>,
    /// Draw it here (SVG).
    #[arg(long, value_name = "FILE")]
    pub svg: Option<PathBuf>,
}

/// The options of `intuicam rework`.
#[derive(clap::Args)]
pub struct ReworkArgs {
    /// The measured profile: IntuiSCAN's `profile-v1.json`, z 0 on the front face.
    pub profile: PathBuf,
    /// z of the jaws' face (mm).
    #[arg(long, value_name = "Z", allow_hyphen_values = true)]
    pub chuck_face: f64,
    /// Length of the part inside the jaws (mm).
    #[arg(long, value_name = "MM")]
    pub gripped: f64,
    /// The part has no bore. This or `--bore` is needed: the scanner sees the outside only.
    #[arg(long, conflicts_with = "bores")]
    pub solid: bool,
    /// The part is hollow: a bore through it, `d16`, or between two z, a drill's point
    /// included, `z0:z-20:d16` (repeat for a stepped bore).
    #[arg(
        long = "bore",
        value_name = "[z<FRONT>:z<BACK>:]d<BORE>",
        allow_hyphen_values = true
    )]
    pub bores: Vec<String>,
    /// Turn feature N of `scan-features` to a diameter or a fit: `2=19.6`, `2=Ø19 h6`
    /// (repeat for more).
    #[arg(long = "set", value_name = "N=SIZE")]
    pub set: Vec<String>,
    /// Cut an outside metric thread on diameter N, as far as the insert gets or over a usable
    /// length in mm: `2=M20x1.5`, `2=M20x1.5-6g:12` (repeat for more).
    #[arg(long = "thread", value_name = "N=THREAD[:LENGTH]")]
    pub threads: Vec<String>,
    /// Cut a groove between two z, down to a diameter: `z-8:z-12:d16` (repeat for more).
    #[arg(
        long = "groove",
        value_name = "z<FRONT>:z<BACK>:d<FLOOR>",
        allow_hyphen_values = true
    )]
    pub grooves: Vec<String>,
    /// Cut a 45° chamfer on the front edge of diameter N, `5=1`, or on its edge towards the
    /// chuck, `2:back=0.5` (repeat for more).
    #[arg(long = "chamfer", value_name = "N[:back]=WIDTH")]
    pub chamfers: Vec<String>,
    /// Round the front edge of diameter N, `5=1`, or its edge towards the chuck, `2:back=0.5`
    /// (repeat for more).
    #[arg(long = "round", value_name = "N[:back]=RADIUS")]
    pub rounds: Vec<String>,
    /// Leave a fillet in the corner behind diameter N, which `--set` turns smaller: `4=1`
    /// (repeat for more).
    #[arg(long = "fillet", value_name = "N=RADIUS")]
    pub fillets: Vec<String>,
    /// Take this much off the shoulder in front of diameter N, `5=0.1`: cleans its face, or
    /// moves it towards the chuck (repeat for more).
    #[arg(long = "shoulder", value_name = "N=DEPTH")]
    pub shoulders: Vec<String>,
    /// Take this much off the front face: the part gets shorter, and the program's zero is
    /// the new face.
    #[arg(long = "face", value_name = "DEPTH")]
    pub face: Option<f64>,
    /// Break new sharp edges by this much in mm (ISO 13715), 0 for none.
    #[arg(long, value_name = "MM", default_value_t = 0.2)]
    pub edge_break: f64,
    /// Workpiece material (see `intuicam materials`).
    #[arg(long)]
    pub material: Option<String>,
    /// Machine (see `intuicam machines`).
    #[arg(long)]
    pub machine: Option<String>,
    /// Tool library (see `intuicam tools`).
    #[arg(long)]
    pub tools: Option<String>,
    /// Target roughness Ra in µm (ISO 21920-2).
    #[arg(long)]
    pub ra: Option<f64>,
    /// Write the G-code program here.
    #[arg(short, long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    /// Write the job for the machine screen (IntuiGUI) here (`.intuijob`); needs
    /// `--output`, in the same folder.
    #[arg(long, value_name = "FILE", requires = "output")]
    pub job: Option<PathBuf>,
    /// Write a LinuxCNC tool table for the program's tools here.
    #[arg(long, value_name = "FILE")]
    pub tool_table: Option<PathBuf>,
    /// Draw what is cut here (SVG).
    #[arg(long, value_name = "FILE")]
    pub svg: Option<PathBuf>,
}

fn read(p: &Path) -> Result<ScannedPart, String> {
    let at = |e: String| format!("{}: {e}", p.display());
    let json = std::fs::read_to_string(p).map_err(|e| at(e.to_string()))?;
    let profile = MeasuredProfile::from_json(&json).map_err(|e| at(e.to_string()))?;
    ScannedPart::from_profile(&profile).map_err(|e| at(e.to_string()))
}

fn write(p: &Path, text: &str) -> Result<(), String> {
    std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))?;
    println!("wrote {}", p.display());
    Ok(())
}

/// The part in words, its features numbered from 1.
#[must_use]
pub fn text(part: &ScannedPart) -> String {
    let mut s = format!(
        "source    {}\n",
        match part.source {
            Source::Sim => "SIMULATED, not a measurement",
            Source::Sensor => "scanner",
        }
    );
    for (i, f) in part.features.iter().enumerate() {
        let _ = write!(
            s,
            "{:>3}  {:<26} z {:>7.2}…{:<7.2}",
            i + 1,
            f.label(),
            f.z_front,
            f.z_back
        );
        let _ = match &f.measured {
            Some(m) => writeln!(
                s,
                "  U {:.1} µm, run-out {:.1} µm, can be turned to Ø{:.3} or less",
                m.uncertainty_mm * 1e3,
                m.runout_mm * 1e3,
                m.cleans_up_at_mm
            ),
            None => writeln!(s, "  estimated, not measured"),
        };
    }
    for n in &part.not_round {
        let _ = writeln!(
            s,
            "  !  {:<26} z {:>7.2}…{:<7.2}  a flat, a hexagon or a keyway: cannot be changed",
            format!("not round Ø{:.2}…{:.2}", n.d_min, n.d_max),
            n.z_front,
            n.z_back
        );
    }
    for u in &part.unknown {
        let _ = writeln!(
            s,
            "  ?  not seen by the scanner   z {:>7.2}…{:<7.2}",
            u[0], u[1]
        );
    }
    s
}

pub fn features(a: &FeaturesArgs) -> Result<(), String> {
    let part = read(&a.profile)?;
    print!("{}", text(&part));
    if let Some(p) = &a.json {
        write(
            p,
            &serde_json::to_string_pretty(&part).map_err(|e| e.to_string())?,
        )?;
    }
    if let Some(p) = &a.svg {
        write(p, &svg(&part, None))?;
    }
    Ok(())
}

/// `N=SIZE` with N from 1.
fn parse_set(text: &str) -> Option<Edit> {
    let (n, size) = text.split_once('=')?;
    let feature = n.trim().parse::<usize>().ok()?.checked_sub(1)?;
    let bare = size.trim().trim_start_matches(['Ø', 'ø', '⌀']).trim();
    if let Ok(diameter) = bare.replace(',', ".").parse() {
        return Some(Edit::Diameter { feature, diameter });
    }
    FitRequest::parse(size).map(|fit| Edit::Fit { feature, fit })
}

/// `N=THREAD[:LENGTH]` with N from 1.
fn parse_thread(text: &str) -> Option<Edit> {
    let (n, thread) = text.split_once('=')?;
    let (name, length) = match thread.split_once(':') {
        Some((name, l)) => (name, Some(mm(l)?)),
        None => (thread, None),
    };
    Some(Edit::Thread {
        feature: n.trim().parse::<usize>().ok()?.checked_sub(1)?,
        thread: MetricThread::parse(name, false).ok()?,
        length,
    })
}

/// A millimetre value.
fn mm(text: &str) -> Option<f64> {
    let v: f64 = text.trim().replace(',', ".").parse().ok()?;
    v.is_finite().then_some(v)
}

/// `z<FRONT>:z<BACK>:d<DIAMETER>` as front, back and diameter.
fn parse_stretch(text: &str) -> Option<(f64, f64, f64)> {
    let mut parts = text.split(':').map(str::trim);
    let mut next = |prefix: [char; 2]| mm(parts.next()?.strip_prefix(prefix)?);
    let (z_front, z_back) = (next(['z', 'Z'])?, next(['z', 'Z'])?);
    let diameter = next(['d', 'D'])?;
    parts
        .next()
        .is_none()
        .then_some((z_front, z_back, diameter))
}

fn parse_groove(text: &str) -> Option<Edit> {
    parse_stretch(text).map(|(z_front, z_back, diameter)| Edit::Groove {
        z_front,
        z_back,
        diameter,
    })
}

/// `d16` or `z0:z-20:d16`.
fn parse_bore(text: &str) -> Option<Bore> {
    if let Some(d) = text.trim().strip_prefix(['d', 'D']) {
        return mm(d).map(Bore::through);
    }
    parse_stretch(text).map(|(z_front, z_back, diameter)| Bore {
        diameter,
        z_front,
        z_back: Some(z_back),
    })
}

/// `N[:front|:back]=MM` with N from 1.
fn parse_at_edge(text: &str) -> Option<(usize, End, f64)> {
    let (at, size) = text.split_once('=')?;
    let (n, end) = match at.split_once(':') {
        None => (at, End::Front),
        Some((n, "front")) => (n, End::Front),
        Some((n, "back")) => (n, End::Back),
        Some(_) => return None,
    };
    Some((
        n.trim().parse::<usize>().ok()?.checked_sub(1)?,
        end,
        mm(size)?,
    ))
}

fn settings(a: &ReworkArgs) -> Result<Settings, String> {
    let mut s = Settings::for_new_part();
    if let Some(id) = &a.material {
        s.material = builtin_material(id)
            .ok_or_else(|| format!("unknown material '{id}' (see `intuicam materials`)"))?;
    }
    if let Some(id) = &a.machine {
        let machine = MachineProfile::builtin()
            .into_iter()
            .find(|m| &m.id == id)
            .ok_or_else(|| format!("unknown machine '{id}' (see `intuicam machines`)"))?;
        s.choose_machine(machine);
    }
    if let Some(id) = &a.tools {
        s.tools = ToolLibrary::builtin_by_id(id)
            .ok_or_else(|| format!("unknown tool library '{id}' (see `intuicam tools`)"))?;
    }
    if let Some(ra) = a.ra {
        s.quality.roughness_ra_um = ra;
    }
    s.edges.deburr = a.edge_break > 0.0;
    s.edges.break_size = a.edge_break;
    let stem = a.profile.file_stem().unwrap_or_default().to_string_lossy();
    s.post.program_name = format!("{}_REWORK", stem.to_ascii_uppercase());
    Ok(s)
}

pub fn run(a: &ReworkArgs) -> Result<(), String> {
    let part = read(&a.profile)?;
    let settings = settings(a)?;
    let mut edits = Vec::new();
    for t in &a.set {
        edits.push(parse_set(t).ok_or_else(|| format!("--set {t}: expected N=SIZE"))?);
    }
    for t in &a.threads {
        edits.push(
            parse_thread(t)
                .ok_or_else(|| format!("--thread {t}: expected 2=M20x1.5 or 2=M20:12"))?,
        );
    }
    for t in &a.grooves {
        edits.push(parse_groove(t).ok_or_else(|| format!("--groove {t}: expected z-8:z-12:d16"))?);
    }
    for t in &a.chamfers {
        let (feature, end, width) =
            parse_at_edge(t).ok_or_else(|| format!("--chamfer {t}: expected 5=1 or 2:back=0.5"))?;
        edits.push(Edit::Chamfer {
            feature,
            width,
            end,
        });
    }
    for t in &a.rounds {
        let (feature, end, radius) =
            parse_at_edge(t).ok_or_else(|| format!("--round {t}: expected 5=1 or 2:back=0.5"))?;
        edits.push(Edit::Round {
            feature,
            radius,
            end,
        });
    }
    for t in &a.fillets {
        let (feature, _, radius) = parse_at_edge(t)
            .filter(|(_, end, _)| *end == End::Front)
            .ok_or_else(|| format!("--fillet {t}: expected 4=1"))?;
        edits.push(Edit::Fillet { feature, radius });
    }
    for t in &a.shoulders {
        let (feature, _, depth) = parse_at_edge(t)
            .filter(|(_, end, _)| *end == End::Front)
            .ok_or_else(|| format!("--shoulder {t}: expected 5=0.1"))?;
        edits.push(Edit::Shoulder { feature, depth });
    }
    if let Some(depth) = a.face {
        edits.push(Edit::Face { depth });
    }
    let inside = if a.solid {
        Inside::Solid
    } else if a.bores.is_empty() {
        return Err(
            "is the part hollow? The scanner sees the outside only: give its bore with --bore \
             d16 (through) or --bore z0:z-20:d16, or say --solid"
                .into(),
        );
    } else {
        let bore = |t: &String| {
            parse_bore(t).ok_or_else(|| format!("--bore {t}: expected d16 or z0:z-20:d16"))
        };
        Inside::Bored(a.bores.iter().map(bore).collect::<Result<_, _>>()?)
    };
    let clamping = Clamping {
        chuck_face_z: a.chuck_face,
        gripped_mm: a.gripped,
    };
    let r = plan(&settings, &part, clamping, &inside, &edits).map_err(|e| e.to_string())?;
    print!("{}", text(&part));
    println!("removes   {:.1} mm³", r.removed_mm3);
    for o in &r.plan.operations {
        println!(
            "T{} {:<16} {:>5.0} s  {}",
            o.tool_number,
            o.kind.label(),
            o.time_s,
            o.tool_name
        );
    }
    for w in &r.plan.warnings {
        println!("{}: {w}", w.severity.label());
    }
    if let Some(p) = &a.svg {
        write(p, &svg(&part, Some(&r)))?;
    }
    let (program, readback) = r.post(&settings).map_err(|e| e.to_string())?;
    for f in &readback.findings {
        println!("read back, {}: {f}", f.severity.label());
    }
    if let Some(p) = &a.tool_table {
        let stations = ToolStationMap::of_library(&settings.tools, &settings.machine);
        write(p, &program.linuxcnc_tool_table_at(&stations))?;
    }
    let Some(out) = &a.output else { return Ok(()) };
    write(out, &program.text)?;
    if let Some(p) = &a.job {
        if p.parent() != out.parent() {
            return Err("--job has to be in the folder of --output".into());
        }
        let file = out.file_name().unwrap_or_default().to_string_lossy();
        let made = r.job_file(&settings, &file, &program, &readback);
        let text = made.and_then(|j| intuicam_project::handoff::text(&j));
        write(p, &text.map_err(|e| e.to_string())?)?;
    }
    Ok(())
}

const BLUE: &str = "#1f5fbf";
const RED: &str = "#c62828";

/// The scanned half-section with its features numbered, and in red what a rework cuts.
#[must_use]
pub fn svg(part: &ScannedPart, rework: Option<&Rework>) -> String {
    let (width, left, right, top) = (1000.0, 40.0, 30.0, 80.0);
    let highest = part.contour.iter().map(|p| p.r).fold(1.0, f64::max);
    let k = (width - left - right) / -part.z_back;
    let x = |z: f64| left + k * (z - part.z_back);
    let axis = top + 40.0 + k * highest;
    let y = |r: f64| axis - k * r;
    let table = axis + 60.0;
    #[allow(clippy::cast_precision_loss)]
    let height = table
        + 24.0 * (part.features.len() + part.unknown.len() + part.not_round.len()) as f64
        + 20.0;
    let path = |c: &[Zr]| {
        let mut d = format!("M{:.2},{:.2}", x(c.first().map_or(0.0, |p| p.z)), axis);
        for p in c {
            let _ = write!(d, "L{:.2},{:.2}", x(p.z), y(p.r));
        }
        let _ = write!(d, "L{:.2},{axis:.2}Z", x(part.z_back));
        d
    };
    let title = match (part.simulated(), rework.is_some()) {
        (true, false) => "Features of a scanned part (SIMULATED scan, not a measurement)",
        (true, true) => "Changing a scanned part (SIMULATED scan, not a measurement)",
        (false, false) => "Features of a scanned part",
        (false, true) => "Changing a scanned part",
    };
    let mut s = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}" font-family="sans-serif" font-size="14" fill="#222"><rect width="100%" height="100%" fill="#fff"/><text x="{left}" y="28" font-size="18" font-weight="bold">{title}</text>"##
    );
    let kept = "#dfe5ec";
    if let Some(r) = rework {
        let _ = write!(
            s,
            r##"<text x="{left}" y="50" fill="{RED}">Red is cut ({:.0} mm³); every other surface stays as it is</text><path d="{}" fill="{RED}"/><path d="{}" fill="{kept}" stroke="#4a5563"/>"##,
            r.removed_mm3,
            path(&part.contour),
            path(&r.contour)
        );
    } else {
        let _ = write!(
            s,
            r##"<path d="{}" fill="{kept}" stroke="#4a5563"/>"##,
            path(&part.contour)
        );
    }
    for b in rework.iter().flat_map(|r| r.inside.bores()) {
        let back = b.z_back.unwrap_or(part.z_back).max(part.z_back);
        let _ = write!(
            s,
            r##"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="#fff" stroke="#4a5563" stroke-dasharray="6 4"/>"##,
            x(back),
            y(b.diameter / 2.0),
            x(b.z_front) - x(back),
            axis - y(b.diameter / 2.0)
        );
        let _ = write!(
            s,
            r##"<text x="{:.1}" y="{:.1}" text-anchor="middle" fill="#555">Bore {b}, as stated: the scanner does not see it</text>"##,
            (x(b.z_front) + x(back)) / 2.0,
            axis - 10.0
        );
    }
    if let Some(w) = rework.and_then(|r| r.wall) {
        let _ = write!(
            s,
            r##"<text x="{left}" y="68" fill="#222">Thinnest wall left: {:.2} mm at z {:.2}{}</text>"##,
            w.thickness,
            w.z,
            if rework.is_some_and(|r| r.plan.warnings.iter().any(|w| w.is_critical())) {
                r##"<tspan fill="#c62828" font-weight="bold">. Not released: see the findings</tspan>"##
            } else {
                ""
            }
        );
    }
    let _ = write!(
        s,
        r##"<path d="M{:.1},{axis:.1}H{:.1}" stroke="#444" stroke-width="0.8" stroke-dasharray="12 3 2 3"/><text x="{:.1}" y="{:.1}" text-anchor="end" fill="#555">z 0, front face</text><text x="{left}" y="{:.1}" fill="#555">z {:.1}</text>"##,
        left - 15.0,
        width - right + 15.0,
        width - right,
        axis + 20.0,
        axis + 20.0,
        part.z_back
    );
    // threads as ISO 6410-1 draws them: the root as a thin line, the end as a thick one
    if let Some(r) = rework {
        for (o, c) in r
            .plan
            .operations
            .iter()
            .filter_map(|o| Some((o, o.thread?)))
        {
            let root = c.crest_r - c.depth;
            // on the scan's z, without the run-in
            let front = c.z_start - RUN_IN_PITCHES * c.pitch - r.faced;
            let back = c.z_end - r.faced;
            let name = o.reason.split(" on ").next().unwrap_or_default();
            let _ = write!(
                s,
                r##"<path d="M{0:.1},{1:.1}H{2:.1}V{3:.1}H{0:.1}Z" fill="{RED}" fill-opacity="0.35"/><path d="M{0:.1},{1:.1}H{2:.1}" stroke="#222" stroke-width="0.8"/><path d="M{0:.1},{3:.1}V{1:.1}" stroke="#222" stroke-width="1.8"/><text x="{4:.1}" y="{5:.1}" text-anchor="middle" fill="{RED}" font-weight="bold">{name}</text>"##,
                x(back),
                y(root),
                x(front),
                y(c.crest_r),
                (x(back) + x(front)) / 2.0,
                y(root) + 18.0
            );
        }
    }
    if let Some(r) = rework.filter(|r| r.faced > 0.0) {
        let _ = write!(
            s,
            r##"<path d="M{0:.1},{1:.1}V{2:.1}" stroke="{RED}" stroke-width="2"/><text x="{3:.1}" y="{4:.1}" text-anchor="end" fill="{RED}">Program zero (red mark): the new face, {5:.2} mm behind z 0</text>"##,
            x(-r.faced),
            axis - 8.0,
            axis + 8.0,
            width - right,
            axis + 38.0,
            r.faced
        );
    }
    for (i, f) in part.features.iter().enumerate() {
        let colour = if f.measured.is_some() {
            BLUE
        } else {
            "#7a5b00"
        };
        let cx = x((f.z_front + f.z_back) / 2.0);
        let cy = y((f.d_front + f.d_back) / 4.0) - 20.0;
        #[allow(clippy::cast_precision_loss)]
        let row = table + 24.0 * i as f64;
        let size = match &f.measured {
            Some(m) => format!(
                "U {:.1} µm (k = 2), run-out {:.1} µm",
                m.uncertainty_mm * 1e3,
                m.runout_mm * 1e3
            ),
            None => "estimated from flagged samples".into(),
        };
        for (cx, cy) in [(cx, cy), (left + 12.0, row)] {
            let _ = write!(
                s,
                r##"<circle cx="{cx:.1}" cy="{cy:.1}" r="10" fill="{colour}"/><text x="{cx:.1}" y="{:.1}" text-anchor="middle" fill="#fff" font-size="12" font-weight="bold">{}</text>"##,
                cy + 4.5,
                i + 1
            );
        }
        let _ = write!(
            s,
            r#"<text x="{:.1}" y="{:.1}">{}</text><text x="{:.1}" y="{1:.1}">z {:.2} to {:.2}</text><text x="{:.1}" y="{1:.1}">{size}</text>"#,
            left + 32.0,
            row + 5.0,
            f.label(),
            left + 260.0,
            f.z_front,
            f.z_back,
            left + 430.0
        );
    }
    for (j, n) in part.not_round.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let row = table + 24.0 * (part.features.len() + part.unknown.len() + j) as f64;
        let _ = write!(
            s,
            r##"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="#8e44ad" fill-opacity="0.35"/><rect x="{:.1}" y="{:.1}" width="20" height="16" fill="#8e44ad" fill-opacity="0.35"/><text x="{:.1}" y="{:.1}">Not round, Ø{:.2} to Ø{:.2} over one turn (flat, hexagon or keyway): z {:.2} to {:.2}, cannot be changed</text>"##,
            x(n.z_back),
            y(n.d_max / 2.0),
            x(n.z_front) - x(n.z_back),
            axis - y(n.d_max / 2.0),
            left + 2.0,
            row - 8.0,
            left + 32.0,
            row + 5.0,
            n.d_min,
            n.d_max,
            n.z_front,
            n.z_back
        );
    }
    for (j, u) in part.unknown.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let row = table + 24.0 * (part.features.len() + j) as f64;
        let _ = write!(
            s,
            r##"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="#f2c94c" fill-opacity="0.45"/><text x="{:.1}" y="{:.1}">Not seen by the scanner: z {:.2} to {:.2}</text>"##,
            x(u[1]),
            top,
            x(u[0]) - x(u[1]),
            axis - top,
            left + 32.0,
            row + 5.0,
            u[0],
            u[1]
        );
    }
    s.push_str("</svg>");
    s
}
