//! `intuicam`: plan a turned part from a STEP or STL file and write its lathe program.
//!
//! ```text
//! intuicam plan part.step -o part.nc
//! intuicam plan part.step --machine bench-linuxcnc --ra 0.8 -o part.ngc --tool-table tool.tbl
//! intuicam plan part.step --thread M20x1.5 -o part.nc
//! intuicam plan part.step --fit "Ø20 h6" --fit "Ø12 H7" -o part.nc
//! intuicam plan part.step --edge-break 0.3 --chamfer z0:d20:0.5 -o part.nc
//! intuicam materials | machines | tools
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use intuicam_cam::{FitRequest, ThreadRequest};
use intuicam_post::Dialect;
use intuicam_project::{Job, Project, Settings};
use intuicam_tooling::{
    builtin_material, builtin_materials, MachineProfile, MetricThread, ToolLibrary,
};

#[derive(Parser)]
#[command(
    name = "intuicam",
    version,
    about = "CNC turning CAM: part in, lathe program out"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Analyse and plan a part, print the plan and write the program.
    Plan(Box<PlanArgs>),
    /// List the built-in materials.
    Materials,
    /// List the built-in machines.
    Machines,
    /// List the built-in tool libraries and their tools.
    Tools,
}

#[derive(Clone, Copy, ValueEnum)]
enum DialectArg {
    Fanuc,
    Linuxcnc,
}

#[derive(clap::Args)]
struct PlanArgs {
    /// The part: STEP (.stp, .step), STL (.stl) or an IntuiCAM project (.intuicam).
    input: PathBuf,
    /// Write the G-code program here.
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Workpiece material (see `intuicam materials`).
    #[arg(long)]
    material: Option<String>,
    /// Machine (see `intuicam machines`).
    #[arg(long)]
    machine: Option<String>,
    /// Load machine limits and travel from a LinuxCNC `.ini` file.
    #[arg(long, value_name = "FILE")]
    machine_ini: Option<PathBuf>,
    /// Tool library (see `intuicam tools`).
    #[arg(long)]
    tools: Option<String>,
    /// Target roughness Ra in µm (ISO 21920-2).
    #[arg(long)]
    ra: Option<f64>,
    /// G-code dialect; by default the machine's.
    #[arg(long, value_enum)]
    dialect: Option<DialectArg>,
    /// Turn the part end for end in the chuck.
    #[arg(long)]
    flip: bool,
    /// Cut a metric thread on the cylinder of its diameter, e.g. `M20`, `M20x1.5` or
    /// `M20x1.5-6g` outside, `M24x1.5-6H` in a bore (ISO 965-1 designation: the class's
    /// letter case gives the side; repeat for more threads).
    #[arg(long = "thread", value_name = "DESIGNATION")]
    threads: Vec<String>,
    /// Machine the cylinders of a diameter to the middle of an ISO 286 tolerance class,
    /// e.g. `Ø20 h6` or `12H7` (the class's letter case gives the side: shafts outside,
    /// holes in a bore; repeat for more diameters).
    #[arg(long = "fit", value_name = "CALLOUT")]
    fits: Vec<String>,
    /// Break every sharp edge without a chamfer by this much (mm, legs of a 45°
    /// chamfer; ISO 13715 edge state). `0` leaves the edges as modelled. Default 0.2.
    #[arg(long, value_name = "MM")]
    edge_break: Option<f64>,
    /// Chamfer one edge, given by its place in setup coordinates and its size:
    /// `z<Z>:d<DIAMETER>:<SIZE>`, e.g. `z0:d20:0.5` for 0.5 × 45° on the front edge of
    /// Ø20 (repeat for more edges).
    #[arg(long = "chamfer", value_name = "z<Z>:d<D>:<SIZE>")]
    chamfers: Vec<String>,
    /// LinuxCNC: write each thread as one G76 cycle instead of its G33 passes.
    #[arg(long)]
    g76: bool,
    /// Largest distance in mm between a written arc (G02/G03) and the planned moves it
    /// replaces; 0 writes lines only.
    #[arg(long, value_name = "MM")]
    arc_tolerance: Option<f64>,
    /// Bar stock diameter in mm, instead of the next EN 10060 size.
    #[arg(long)]
    stock_diameter: Option<f64>,
    /// Write a LinuxCNC tool table for the program's tools here.
    #[arg(long)]
    tool_table: Option<PathBuf>,
    /// Save the job as an IntuiCAM project here.
    #[arg(long)]
    project: Option<PathBuf>,
    /// Write the plan as JSON here.
    #[arg(long)]
    json: Option<PathBuf>,
    /// Write the program even when the simulation finds a gouge or a collision. It
    /// then names the problems in its header and stops with M00 before its first move.
    #[arg(long)]
    release_unverified: bool,
}

/// `z<Z>:d<DIAMETER>:<SIZE>` (mm): a chamfer of `SIZE` × 45° on the edge at `Z`, `Ø D`.
fn parse_chamfer(text: &str) -> Option<intuicam_project::ChamferRequest> {
    let mut parts = text.split(':');
    let z: f64 = parts
        .next()?
        .trim()
        .strip_prefix(['z', 'Z'])?
        .parse()
        .ok()?;
    let d = parts.next()?.trim();
    let d: f64 = d
        .strip_prefix(['d', 'D'])
        .or_else(|| d.strip_prefix('Ø'))?
        .parse()
        .ok()?;
    let size: f64 = parts.next()?.trim().parse().ok()?;
    let ok = parts.next().is_none()
        && z.is_finite()
        && d.is_finite()
        && d > 0.0
        && size.is_finite()
        && size > 0.0;
    ok.then(|| intuicam_project::ChamferRequest {
        corner: intuicam_geom::lathe::Zr::new(z, d / 2.0),
        size,
    })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Plan(a) => plan(&a),
        Command::Materials => {
            for m in builtin_materials() {
                println!("{:<12} {:?}  {}", m.id, m.group, m.name);
            }
            Ok(())
        }
        Command::Machines => {
            for m in MachineProfile::builtin() {
                println!(
                    "{:<20} {}  ({}, post: {})",
                    m.id,
                    m.name,
                    m.tool_changer.label(),
                    m.post
                );
            }
            Ok(())
        }
        Command::Tools => {
            for (i, l) in ToolLibrary::builtin().into_iter().enumerate() {
                if i > 0 {
                    println!();
                }
                println!("{}  {}", l.id, l.name);
                for t in l.tools {
                    println!("  T{:<3} {:<14} {}", t.number, t.id, t.name);
                }
            }
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn read(path: &PathBuf) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &PathBuf, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn plan(a: &PlanArgs) -> Result<(), String> {
    let name = a.input.to_string_lossy().to_string();
    let bytes = read(&a.input)?;
    let mut job = if name.to_ascii_lowercase().ends_with(".intuicam") {
        let text = String::from_utf8(bytes).map_err(|_| "the project is not UTF-8".to_string())?;
        Job::from_project(Project::from_json(&text).map_err(|e| e.to_string())?)
    } else {
        let model = intuicam_io::read_model(&name, &bytes).map_err(|e| e.to_string())?;
        for w in &model.warnings {
            eprintln!("warning: {w}");
        }
        let mut job = Job::new(Settings::default());
        // ISO 286 classes the file's semantic PMI gives; --fit can replace them
        let (fits, left_out) = FitRequest::from_callouts(
            model
                .callouts
                .iter()
                .map(|c| (c.size.as_str(), c.nominal, c.letter.as_str(), c.grade)),
        );
        for f in &fits {
            println!("fit       {f} (from the file)");
        }
        for w in left_out {
            eprintln!("warning: tolerance class in the file not used: {w}");
        }
        job.settings.fits = fits;
        let stem = a
            .input
            .file_stem()
            .map_or(name.clone(), |s| s.to_string_lossy().to_string());
        job.set_part(stem, model.merged());
        job
    };
    let program_name = job.part_name().to_ascii_uppercase();
    let s = &mut job.settings;
    s.post.program_name = program_name;
    if let Some(id) = &a.material {
        s.material = builtin_material(id)
            .ok_or_else(|| format!("unknown material '{id}' (see `intuicam materials`)"))?;
    }
    if let Some(id) = &a.machine {
        s.machine = MachineProfile::builtin()
            .into_iter()
            .find(|m| &m.id == id)
            .ok_or_else(|| format!("unknown machine '{id}' (see `intuicam machines`)"))?;
    }
    if let Some(ini_path) = &a.machine_ini {
        let raw = std::fs::read_to_string(ini_path)
            .map_err(|e| format!("{}: {e}", ini_path.display()))?;
        let ini = intuicam_tooling::LinuxCncIni::parse(&raw)
            .map_err(|e| format!("{}: {e}", ini_path.display()))?;
        let id = ini_path.file_stem().map_or_else(
            || "linuxcnc-ini".into(),
            |f| f.to_string_lossy().to_string(),
        );
        s.machine = ini
            .to_machine_profile(&id, None)
            .map_err(|e| format!("{}: {e}", ini_path.display()))?;
    }
    if let Some(id) = &a.tools {
        s.tools = ToolLibrary::builtin_by_id(id)
            .ok_or_else(|| format!("unknown tool library '{id}' (see `intuicam tools`)"))?;
    }
    if let Some(ra) = a.ra {
        s.quality.roughness_ra_um = ra;
    }
    if let Some(d) = a.dialect {
        s.dialect = Some(match d {
            DialectArg::Fanuc => Dialect::Fanuc,
            DialectArg::Linuxcnc => Dialect::LinuxCnc,
        });
    }
    s.analysis.flip ^= a.flip;
    if let Some(d) = a.stock_diameter {
        s.analysis.stock.diameter = Some(d);
    }
    s.post.linuxcnc_g76 |= a.g76;
    s.release_unverified = a.release_unverified;
    if let Some(t) = a.arc_tolerance {
        if !(t >= 0.0 && t.is_finite()) {
            return Err(format!("--arc-tolerance: {t} is not a length of 0 or more"));
        }
        s.post.arc_tolerance = t;
    }
    for t in &a.threads {
        let thread = MetricThread::parse(t, false).map_err(|e| format!("--thread: {e}"))?;
        s.threads.push(ThreadRequest {
            thread,
            length: None,
        });
    }
    if let Some(b) = a.edge_break {
        if !(b >= 0.0 && b.is_finite()) {
            return Err(format!("--edge-break: {b} is not a length of 0 or more"));
        }
        s.edges.deburr = b > 0.0;
        if b > 0.0 {
            s.edges.break_size = b;
        }
    }
    for c in &a.chamfers {
        s.edges.chamfers.push(parse_chamfer(c).ok_or_else(|| {
            format!("--chamfer: {c:?} is not z<Z>:d<DIAMETER>:<SIZE>, such as z0:d20:0.5")
        })?);
    }
    for f in &a.fits {
        let fit = FitRequest::parse(f).ok_or_else(|| {
            format!("--fit: {f:?} is not a diameter and ISO 286 class, such as \"Ø20 h6\"")
        })?;
        // a class given here replaces the file's on the same diameter and side
        s.fits
            .retain(|o| o.diameter_um != fit.diameter_um || o.side() != fit.side());
        s.fits.push(fit);
    }

    let an = job.analysis().map_err(|e| e.to_string())?.clone();
    println!("part      {}", job.part_name());
    println!(
        "size      Ø{:.3} × {:.3} mm{}",
        2.0 * an.profile.max_radius,
        an.profile.length,
        if an.profile.through_bore {
            ", through bore"
        } else {
            ""
        }
    );
    println!(
        "stock     Ø{:.1} × {:.1} mm bar{}",
        an.stock.diameter,
        an.stock.length,
        if an.stock.fits_chuck {
            String::new()
        } else {
            format!(" ({})", an.stock.reason)
        }
    );
    let feats: Vec<String> = an
        .features
        .iter()
        .map(|f| format!("{:?}", f.kind))
        .collect();
    println!("features  {}", feats.join(", "));
    for w in &an.warnings {
        println!("warning   {w}");
    }

    let p = job.plan().map_err(|e| e.to_string())?.clone();
    println!();
    println!("  #  operation          tool               vc m/min  f mm/rev  ap mm   time s");
    for (i, o) in p.operations.iter().enumerate() {
        println!(
            "{:>3}  {:<18} T{:<2} {:<14} {:>8.0} {:>9.3} {:>6.2} {:>8.1}",
            i + 1,
            o.kind.label(),
            o.tool_number,
            o.tool_id,
            o.cutting.cutting_speed,
            o.cutting.feed_per_rev,
            o.cutting.depth_of_cut,
            o.time_s
        );
    }
    println!("cycle time {:.0} s", p.cycle_time_s);
    for w in &p.warnings {
        println!("{:<10} {w}", w.severity.label().to_lowercase());
    }

    let program = job.program().map_err(|e| e.to_string())?.clone();
    let readback = job.readback().map_err(|e| e.to_string())?;
    if readback.findings.is_empty() {
        println!(
            "program read back and simulated: {} motions, clean",
            readback.motions
        );
    }
    for f in &readback.findings {
        println!("{:<10} {f}", f.severity.label().to_lowercase());
    }
    if let Some(out) = &a.output {
        write(out, &program.text)?;
        println!(
            "wrote {} ({:?}, {} lines)",
            out.display(),
            program.dialect,
            program.text.lines().count()
        );
    }
    if let Some(out) = &a.tool_table {
        write(out, &program.linuxcnc_tool_table())?;
        println!("wrote {}", out.display());
    }
    if let Some(out) = &a.project {
        write(out, &job.to_project().to_json())?;
        println!("wrote {}", out.display());
    }
    if let Some(out) = &a.json {
        write(
            out,
            &serde_json::to_string_pretty(&p).map_err(|e| e.to_string())?,
        )?;
        println!("wrote {}", out.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: the setup coordinates of the collar shaft's drawing (ISO 841, work zero
    // on the front face): its Ø30 collar's front edge is at z −30, r 15.
    #[test]
    fn chamfer_argument() {
        let c = parse_chamfer("z-30:d30:0.5").expect("valid");
        assert_eq!((c.corner.z, c.corner.r, c.size), (-30.0, 15.0, 0.5));
        assert_eq!(parse_chamfer("Z0:Ø20:1").map(|c| c.corner.r), Some(10.0));
        for bad in [
            "z0:d20",
            "0:d20:1",
            "z0:d20:-1",
            "z0:d0:1",
            "z0:d20:1:2",
            "z0:dx:1",
        ] {
            assert!(parse_chamfer(bad).is_none(), "{bad}");
        }
    }
}
