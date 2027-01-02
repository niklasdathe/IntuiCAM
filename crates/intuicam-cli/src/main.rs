//! `intuicam`: plan a turned part from a STEP or STL file and write its lathe program.
//!
//! ```text
//! intuicam plan part.step -o part.nc
//! intuicam plan part.step --timings          # stage breakdown on stderr (docs/perf)
//! intuicam plan part.step --machine bench-linuxcnc --ra 0.8 -o part.ngc --tool-table tool.tbl
//! intuicam plan part.step --thread M20x1.5 -o part.nc
//! intuicam plan part.step --fit "Ø20 h6" --fit "Ø12 H7" -o part.nc
//! intuicam plan part.step --part-off-separately -o part.ngc --job part.intuijob
//! intuicam plan part.step --edge-break 0.3 --chamfer z0:d20:0.5 --round z-30:d30:1 -o part.nc
//! intuicam materials | machines | tools
//! intuicam machine-model --machine modulathe-v2 --step out.step --stl-dir stl/
//! intuicam verify part.step --lathe-sim ../linuxcnc-lathe-sim --linuxcnc ../linuxcnc --out verify/
//! intuicam verify part.step --trace run.csv.gz --lathe-sim ../linuxcnc-lathe-sim
//! intuicam compare-scan part.step --profile profile.json --svg scan.svg
//! intuicam scan-features profile.json
//! intuicam rework profile.json --chuck-face -50 --gripped 25 --solid --set 2=19.6 -o part.ngc
//! intuicam measurement-report part.step --profile profile.json --header report.toml -o report.pdf
//! intuicam measurement-report part.step --watch scans/ --header report.toml
//! ```

mod report_cmd;
mod rework_cmd;
mod scan_cmd;
mod twin;
mod verify_cmd;
mod verify_render;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use intuicam_analysis::PartAnalysis;
use intuicam_cam::{
    AxialDatum, DatumTransfer, FitRequest, MultiSetupPlan, Plan, SetupPlan, ThreadRequest,
};
use intuicam_post::{Dialect, PostOptions, Program, ToolEntry};
use intuicam_project::part_off::{part_off_file, Step};
use intuicam_project::record::{Model, Opened, Reopened, EXTENSION};
use intuicam_project::{
    post_setup, CheckReport, Job, JobError, MultiSetupOptions, Settings, SetupStrategy,
    StepNcProject,
};
use intuicam_tooling::{
    builtin_material, builtin_materials, JawType, MachineProfile, MetricThread, StockForm,
    TailstockUse, ToolLibrary, ToolStationMap,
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
    /// Write a machine's native B-rep model as STEP (assembly) and STL (one file per
    /// component), in the ISO 841 machine-part frame, millimetres.
    MachineModel(MachineModelArgs),
    /// Plan and post a part, run it on the machine in LinuxCNC (or replay a recorded run)
    /// and give one verdict: proven, proven with findings, not verified (exit 3) or
    /// refused (exit 4). Takes every option of `plan`.
    Verify(Box<VerifyArgs>),
    /// Compare the profile IntuiSCAN measured on the finished part with the planned one
    /// and judge every outside diameter (ISO 14253-1): in tolerance (exit 0), not proved
    /// or not measured (exit 3), out of tolerance (exit 4). Takes every option of `plan`
    /// that shapes the part. Reports only: no offset or program is changed.
    CompareScan(Box<CompareScanArgs>),
    /// List where the scanner's carriage has to stop so that the model's form and run-out
    /// tolerances can be judged, with the spindle speed and frames of each stop. Takes every
    /// option of `plan` that shapes the part.
    ScanStops(Box<ScanStopsArgs>),
    /// List the features of an existing part that IntuiSCAN measured (`profile-v1.json`):
    /// diameters, grooves, tapers and chamfers with their sizes and uncertainty. No model or
    /// drawing is needed.
    ScanFeatures(rework_cmd::FeaturesArgs),
    /// Change an existing part from its scan: turn a diameter smaller, bring it to an ISO 286
    /// fit or cut a groove. Only the changed stretches are cut; every other surface is left
    /// alone, and the program goes through the same simulation and release gate as any other.
    Rework(Box<rework_cmd::ReworkArgs>),
    /// Write the measurement report (PDF) of a turned part from its IntuiSCAN profile: the
    /// part drawn with its numbered sizes, and every characteristic with its limits, result
    /// and ISO 14253-1 decision. With `--watch`, one for every scan that arrives in a
    /// folder. Exits like `compare-scan`. Takes every option of `plan` that shapes the part.
    MeasurementReport(Box<MeasurementReportArgs>),
}

#[derive(clap::Args)]
struct MeasurementReportArgs {
    #[command(flatten)]
    plan: PlanArgs,
    #[command(flatten)]
    report: report_cmd::ReportArgs,
}

#[derive(clap::Args)]
struct CompareScanArgs {
    #[command(flatten)]
    plan: PlanArgs,
    #[command(flatten)]
    scan: scan_cmd::ScanArgs,
}

#[derive(clap::Args)]
struct ScanStopsArgs {
    #[command(flatten)]
    plan: PlanArgs,
    #[command(flatten)]
    stops: scan_cmd::StopsArgs,
}

#[derive(clap::Args)]
struct VerifyArgs {
    #[command(flatten)]
    plan: PlanArgs,
    #[command(flatten)]
    run: verify_cmd::VerifyRunArgs,
}

#[derive(clap::Args)]
struct MachineModelArgs {
    /// Machine model to write (only `modulathe-v2` has a B-rep model so far).
    #[arg(long, default_value = "modulathe-v2")]
    machine: String,
    /// Radius of the bar or part the chuck jaws grip, mm (default: the Ø30 chuck bore).
    #[arg(long, default_value_t = 15.0)]
    grip_radius: f64,
    /// Slide pose of the exported model: `zero` (tool-tip reference at X = 0, Z = 0),
    /// `model` (as the upstream assembly leaves it, with the tool block inside the chuck)
    /// or `start` (the ModuLathe start pose, tool block clear of the chuck).
    #[arg(long, default_value = "start")]
    pose: String,
    /// Write the complete ModuLathe v2 (every part of the upstream assembly) instead of the
    /// simplified collision model: the directory holding `<part>.step` for each part (made
    /// by `tests/reference/machines/modulathe_v2/full_assembly_occt.py`). STL files go into
    /// one sub-folder per kinematic group.
    #[arg(long)]
    full: Option<PathBuf>,
    /// The extraction manifest of `--full` (default: `manifest.json` in that directory).
    #[arg(long)]
    manifest: Option<PathBuf>,
    /// Write the assembly as STEP (ISO 10303-21, AP242) to this file.
    #[arg(long)]
    step: Option<PathBuf>,
    /// Write one binary STL per component into this directory (created if missing).
    #[arg(long)]
    stl_dir: Option<PathBuf>,
    /// Largest chord error of the STL tessellation, mm.
    #[arg(long, default_value_t = 0.01)]
    chord: f64,
}

#[derive(Clone, Copy, ValueEnum)]
enum DialectArg {
    Fanuc,
    Linuxcnc,
}

#[derive(Clone, Copy, ValueEnum, Default)]
enum StockFormArg {
    #[default]
    Round,
    Tube,
    Hex,
}

#[derive(Clone, Copy, ValueEnum, Default)]
enum MultiSetupArg {
    #[default]
    Off,
    Auto,
    Two,
}

#[derive(clap::Args)]
struct PlanArgs {
    /// The part: STEP (.stp, .step), STL (.stl) or a saved part (.intui).
    input: PathBuf,
    /// Write the G-code program here (in two-setup mode, Op2 is written as `<stem>_op2.<ext>`).
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Workpiece material (see `intuicam materials`).
    #[arg(long)]
    material: Option<String>,
    /// Machine (see `intuicam machines`).
    #[arg(long)]
    machine: Option<String>,
    /// Load machine limits and travel from a LinuxCNC `.ini` file (supports `#INCLUDE`).
    #[arg(long, value_name = "FILE")]
    machine_ini: Option<PathBuf>,
    /// Tool library (see `intuicam tools`); by default the one the machine comes with.
    #[arg(long)]
    tools: Option<String>,
    /// Target roughness Ra in µm (ISO 21920-2).
    #[arg(long, allow_hyphen_values = true)]
    ra: Option<f64>,
    /// G-code dialect; by default the machine's.
    #[arg(long, value_enum)]
    dialect: Option<DialectArg>,
    /// Turn the part end for end in the chuck.
    #[arg(long)]
    flip: bool,
    /// Keep the end the analysis turns first, also where the other one leaves less undone.
    #[arg(long)]
    keep_end: bool,
    /// Print the wall time of every pipeline stage (STEP read, analysis, planning,
    /// simulation, post, readback) to stderr; see docs/perf.
    #[arg(long)]
    timings: bool,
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
    /// Round over one edge with a radius tangent to both faces, given by its place in
    /// setup coordinates and its radius: `z<Z>:d<DIAMETER>:<RADIUS>`, e.g. `z0:d20:0.5`
    /// for R0.5 on the front edge of Ø20 (ISO 129-1 radius; repeat for more edges).
    #[arg(long = "round", value_name = "z<Z>:d<D>:<RADIUS>")]
    rounds: Vec<String>,
    /// LinuxCNC: write each thread as one G76 cycle instead of its G33 passes.
    #[arg(long)]
    g76: bool,
    /// Largest distance in mm between a written arc (G02/G03) and the planned moves it
    /// replaces; 0 writes lines only.
    #[arg(long, value_name = "MM")]
    arc_tolerance: Option<f64>,
    /// Bar stock outer diameter in mm, instead of the next EN 10060 size.
    #[arg(long)]
    stock_diameter: Option<f64>,
    /// The bar already has the part's largest diameter (cold drawn or ground bar, h class
    /// of ISO 286): that surface stays as it is and is not turned.
    #[arg(long, conflicts_with = "stock_diameter")]
    finished_bar: bool,
    /// Raw stock cross-section form (`round`, `tube`, or `hex`).
    #[arg(long, value_enum, default_value_t = StockFormArg::Round)]
    stock_form: StockFormArg,
    /// Inner bore diameter in mm when `--stock-form tube`. Where it is the part's own bore,
    /// that bore stays as bought and only its edges are broken.
    #[arg(long, value_name = "MM")]
    stock_inner_diameter: Option<f64>,
    /// Hexagon across-flats width SW in mm when `--stock-form hex`.
    #[arg(long, value_name = "MM")]
    stock_across_flats: Option<f64>,
    /// Multi-setup planning (`off`, `auto`, or `two` for `G54` -> flipped `G55`).
    #[arg(long, value_enum, default_value_t = MultiSetupArg::Off)]
    multi_setup: MultiSetupArg,
    /// Export ISO 14649-12/-121 STEP-NC Part 21 workingsteps here.
    #[arg(long, value_name = "FILE")]
    step_nc: Option<PathBuf>,
    /// Write a LinuxCNC tool table for the program's tools here.
    #[arg(long)]
    tool_table: Option<PathBuf>,
    /// Save the part with its settings here (`.intui`).
    #[arg(long)]
    project: Option<PathBuf>,
    /// Write the plan as JSON here.
    #[arg(long)]
    json: Option<PathBuf>,
    /// Write the job for the machine screen (IntuiGUI) here: a `.intuijob` manifest with
    /// each program's SHA-256 and every finding of the checks (docs/job-handoff.md).
    /// Needs `--output`, in the same folder.
    #[arg(long, value_name = "FILE", requires = "output")]
    job: Option<PathBuf>,
    /// Write the program even when the simulation finds a gouge or a collision. It
    /// then names the problems in its header and stops with M00 before its first move.
    #[arg(long)]
    release_unverified: bool,
    /// Do not part off partway when no blade reaches the centre: leave the bar uncut
    /// (the plan says so) instead of plunging as deep as the longest blade reaches and
    /// leaving a web to cut off by hand.
    #[arg(long)]
    no_partial_parting: bool,
    /// Write the parting cut as a program of its own (`<stem>_part_off.<ext>` beside
    /// `--output`): the part can then be scanned while its bar still holds it. For parts
    /// made in one setup; `verify` runs the whole job as one program.
    #[arg(long)]
    part_off_separately: bool,
    /// Hold a part too slender for the chuck alone in a tailstock centre as well: drills
    /// a centre hole (ISO 6411 form A) into the front face, and stops the program to run
    /// the centre in and to back it off before parting: with M00, or on the Intui lathe,
    /// whose open lid ends any program, by ending it to be started again. Needs a centre
    /// drill in the tool set. On a machine whose tailstock is known (the Intui lathe) the program says
    /// where to put it on the scale of its rail; `--tailstock=236` plans for it standing at
    /// 236 mm there instead, and keeps the tools off it when the part does not need it.
    #[arg(
        long,
        value_name = "POSITION",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "auto",
        default_value = "off"
    )]
    tailstock: TailstockUse,
    /// Begin the program with the turret bringing the bar stop to where the bar's front has
    /// to be, and end there for the bar to be pulled out against it and clamped. Started
    /// again it goes on. For a machine that has a stop (the Intui lathe).
    #[arg(long)]
    bar_stop: bool,
}

/// `z<Z>:d<DIAMETER>:<SIZE>` (mm): a chamfer of `SIZE` × 45° on the edge at `Z`, `Ø D`.
fn parse_chamfer(text: &str) -> Option<intuicam_project::ChamferRequest> {
    let (corner, size) = parse_edge(text)?;
    Some(intuicam_project::ChamferRequest { corner, size })
}

/// `z<Z>:d<DIAMETER>:<RADIUS>` (mm): a roundover of `RADIUS` on the edge at `Z`, `Ø D`.
fn parse_round(text: &str) -> Option<intuicam_project::RoundRequest> {
    let (corner, radius) = parse_edge(text)?;
    Some(intuicam_project::RoundRequest { corner, radius })
}

/// `z<Z>:d<DIAMETER>:<SIZE>` (mm): an edge and a positive size.
fn parse_edge(text: &str) -> Option<(intuicam_geom::lathe::Zr, f64)> {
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
    ok.then(|| (intuicam_geom::lathe::Zr::new(z, d / 2.0), size))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Command::Verify(a) = &cli.command {
        let multi = match a.plan.multi_setup {
            MultiSetupArg::Off => None,
            MultiSetupArg::Auto => Some(SetupStrategy::Auto),
            MultiSetupArg::Two => Some(SetupStrategy::TwoSetup),
        };
        return match build_job(&a.plan).and_then(|job| verify_cmd::run(job, &a.run, multi)) {
            Ok(v) => ExitCode::from(verify_cmd::exit_code(v)),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Command::CompareScan(a) = &cli.command {
        return match build_job(&a.plan).and_then(|job| scan_cmd::run(job, &a.scan)) {
            Ok(d) => ExitCode::from(scan_cmd::exit_code(d)),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if let Command::MeasurementReport(a) = &cli.command {
        return match build_job(&a.plan).and_then(|job| report_cmd::run(job, &a.report)) {
            Ok(d) => ExitCode::from(scan_cmd::exit_code(d)),
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = match cli.command {
        Command::Verify(_) | Command::CompareScan(_) | Command::MeasurementReport(_) => {
            unreachable!("handled above")
        }
        Command::ScanFeatures(a) => rework_cmd::features(&a),
        Command::Rework(a) => rework_cmd::run(&a),
        Command::ScanStops(a) => {
            build_job(&a.plan).and_then(|job| scan_cmd::run_stops(job, &a.stops))
        }
        Command::Plan(a) if a.timings => {
            let recorder = intuicam_perf::recorder::Recorder::new();
            let start = std::time::Instant::now();
            let r = recorder.record(|| plan(&a));
            print_timings(&recorder, start.elapsed());
            r
        }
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
        Command::MachineModel(a) => machine_model(&a),
        Command::Tools => {
            for (i, l) in ToolLibrary::builtin().into_iter().enumerate() {
                if i > 0 {
                    println!();
                }
                println!("{}  {}", l.id, l.name);
                if l.stations.is_empty() {
                    for t in l.tools {
                        println!("  T{:<3} {:<14} {}", t.number, t.id, t.name);
                    }
                    continue;
                }
                let last = l.stations.iter().map(|a| a.pocket).max().unwrap_or(0);
                for p in 1..=last {
                    if l.at_station(p).next().is_none() {
                        println!("  station {p}  free");
                    }
                    for (k, t) in l.at_station(p).enumerate() {
                        let place = if k == 0 {
                            format!("station {p}")
                        } else {
                            "  or swap".into()
                        };
                        println!("  {place:<10} T{:<3} {:<14} {}", t.number, t.id, t.name);
                    }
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

fn machine_model(a: &MachineModelArgs) -> Result<(), String> {
    if a.step.is_none() && a.stl_dir.is_none() {
        return Err("give --step FILE and/or --stl-dir DIR".into());
    }
    if !(a.chord.is_finite() && a.chord > 0.0) {
        return Err("--chord must be positive".into());
    }
    if !(a.grip_radius.is_finite() && a.grip_radius > 0.0) {
        return Err("--grip-radius must be positive".into());
    }
    if let Some(dir) = &a.full {
        return machine_model_full(a, dir);
    }
    let model = match a.machine.as_str() {
        "modulathe-v2" => intuicam_io::machine_model::modulathe_v2(a.grip_radius),
        other => {
            return Err(format!(
                "no B-rep model for machine '{other}' (available: modulathe-v2)"
            ))
        }
    }
    .map_err(|e| e.to_string())?;
    let mut model = model;
    match a.pose.as_str() {
        "start" => model
            .place_at(intuicam_io::machine_model::modulathe_start_pose())
            .map_err(|e| e.to_string())?,
        "zero" => model
            .place_at(intuicam_tooling::assembly::MachinePose::default())
            .map_err(|e| e.to_string())?,
        "model" => {}
        other => {
            return Err(format!(
                "--pose must be 'zero', 'start' or 'model', not '{other}'"
            ))
        }
    }
    if let Some(path) = &a.step {
        let text = model.step().map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!(
            "wrote {} ({} solids)",
            path.display(),
            model.components.len()
        );
    }
    if let Some(dir) = &a.stl_dir {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (name, mesh) in model.meshes(a.chord).map_err(|e| e.to_string())? {
            let path = dir.join(format!("{name}.stl"));
            std::fs::write(&path, intuicam_io::write_stl(&name, &mesh))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            eprintln!(
                "wrote {} ({} triangles)",
                path.display(),
                mesh.triangles.len()
            );
        }
    }
    Ok(())
}

fn machine_model_full(a: &MachineModelArgs, dir: &Path) -> Result<(), String> {
    use intuicam_io::machine_model::full::{full_assembly_from, part_stems, read_parts};
    if a.machine != "modulathe-v2" {
        return Err(format!(
            "no full model for machine '{}' (available: modulathe-v2)",
            a.machine
        ));
    }
    let manifest = a
        .manifest
        .clone()
        .unwrap_or_else(|| dir.join("manifest.json"));
    let manifest =
        std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let stems = part_stems(&manifest).map_err(|e| e.to_string())?;
    let parts = read_parts(dir, &stems)?;
    let mut model =
        full_assembly_from(&manifest, parts, a.grip_radius).map_err(|e| e.to_string())?;
    model.place_at(match a.pose.as_str() {
        "zero" => intuicam_tooling::assembly::MachinePose::default(),
        "start" => intuicam_io::machine_model::modulathe_start_pose(),
        "model" => model.model_pose,
        other => {
            return Err(format!(
                "--pose must be 'zero', 'start' or 'model', not '{other}'"
            ))
        }
    });
    if let Some(path) = &a.step {
        let text = model.step().map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!(
            "wrote {} ({} instances of {} parts)",
            path.display(),
            model.instances.len(),
            model.parts.len()
        );
    }
    if let Some(out) = &a.stl_dir {
        let mut n = 0;
        for (label, group, mesh) in model.meshes(a.chord).map_err(|e| e.to_string())? {
            let folder = out.join(group.name());
            std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            let path = folder.join(format!("{label}.stl"));
            std::fs::write(&path, intuicam_io::write_stl(&label, &mesh))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            n += 1;
        }
        eprintln!("wrote {n} STL files under {}", out.display());
    }
    Ok(())
}

/// The stage breakdown of `--timings`: inclusive wall time per span path, in the order
/// the stages first ran, with the share of the whole command.
fn print_timings(recorder: &intuicam_perf::recorder::Recorder, total: std::time::Duration) {
    let totals = recorder.ordered();
    let whole = total.as_secs_f64();
    eprintln!("timings   stage{:>24}  share  calls", "ms");
    for (path, t) in &totals {
        let depth = path.matches('/').count();
        let label = format!(
            "{}{}",
            "  ".repeat(depth),
            path.rsplit('/').next().unwrap_or(path)
        );
        let secs = t.time.as_secs_f64();
        eprintln!(
            "timings   {label:<20}{:>9.2}  {:>4.0} %  {:>5}",
            secs * 1e3,
            100.0 * secs / whole,
            t.count
        );
    }
    eprintln!("timings   {:<20}{:>9.2}  100 %", "total", whole * 1e3);
}

fn read(path: &PathBuf) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Saves the job as an `.intui` file.
fn save(path: &Path, job: &mut Job) -> Result<(), String> {
    let saved = job.save().map_err(|e| format!("{}: {e}", path.display()))?;
    for n in saved.notes {
        eprintln!("warning: not saved: {n}");
    }
    write(path, saved.bytes)?;
    println!("wrote {}", path.display());
    Ok(())
}

/// The job of an `.intui` file.
fn open(bytes: &[u8]) -> Result<Job, String> {
    let opened = Opened::read(bytes).map_err(|e| e.to_string())?;
    let (drawing, bytes) = opened.drawing();
    let m = intuicam_io::read_model(drawing, bytes).map_err(|e| e.to_string())?;
    let model = Model {
        mesh: m.merged(),
        faces: m.faces,
        labels: m.labels,
        callouts: m.callouts,
        gdt: m.gdt,
    };
    let Reopened { job, notes } = opened.into_job(model).map_err(|e| e.to_string())?;
    for n in m.warnings.iter().chain(&notes) {
        eprintln!("warning: {n}");
    }
    Ok(job)
}

fn plan(a: &PlanArgs) -> Result<(), String> {
    let mut job = build_job(a)?;
    let an = job.analysis().map_err(|e| e.to_string())?.clone();
    print_analysis_summary(&job, &an);

    match a.multi_setup {
        MultiSetupArg::Off => run_single_setup(a, &mut job),
        MultiSetupArg::Auto | MultiSetupArg::Two => run_multi_setup(a, &mut job, &an),
    }
}

/// The job `a` describes: the part read and every setting applied.
fn build_job(a: &PlanArgs) -> Result<Job, String> {
    let name = a.input.to_string_lossy().to_string();
    let bytes = read(&a.input)?;
    let saved = a
        .input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
    let mut job = if saved {
        open(&bytes)?
    } else {
        let model = intuicam_io::read_model(&name, &bytes).map_err(|e| e.to_string())?;
        for w in &model.warnings {
            eprintln!("warning: {w}");
        }
        let mut job = Job::new(Settings::for_new_part());
        // ISO 286 classes the file's semantic PMI gives; --fit can replace them
        let (fits, left_out, notes) =
            FitRequest::from_linked_callouts(&model.callouts, &model.faces);
        for f in &fits {
            if f.faces.is_empty() {
                println!("fit       {f} (from the file)");
            } else {
                println!("fit       {f} (from the file) on its faces {:?}", f.faces);
            }
        }
        for n in notes {
            eprintln!("note: {n}");
        }
        for w in left_out {
            eprintln!("warning: tolerance class in the file not used: {w}");
        }
        job.settings.fits = fits;
        let stem = a
            .input
            .file_stem()
            .map_or(name.clone(), |s| s.to_string_lossy().to_string());
        job.set_model(
            stem,
            Model {
                mesh: model.merged(),
                faces: model.faces,
                labels: model.labels,
                callouts: model.callouts,
                gdt: model.gdt,
            },
        );
        let file = a.input.file_name().unwrap_or_default();
        job.set_drawing(file.to_string_lossy(), bytes);
        // the material the file names; --material can replace it
        let stated = intuicam_tooling::material_from_file(&model.materials, &job.settings.material);
        if let (Some(m), None) = (stated, &a.material) {
            if m.check {
                eprintln!("warning: material: {}", m.note);
            } else {
                println!("material  {}", m.note);
            }
            if let Some(material) = m.material {
                job.settings.material = material;
            }
        }
        job
    };
    let program_name = job.part_name().to_ascii_uppercase();
    let s = &mut job.settings;
    if s.post.program_name == PostOptions::default().program_name {
        s.post.program_name = program_name;
    }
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
    if let Some(ini_path) = &a.machine_ini {
        let raw = std::fs::read_to_string(ini_path)
            .map_err(|e| format!("{}: {e}", ini_path.display()))?;
        let base_dir = ini_path.parent().unwrap_or_else(|| Path::new("."));
        let ini = intuicam_tooling::LinuxCncIni::parse_with_includes(&raw, |inc| {
            let resolved = base_dir.join(inc);
            std::fs::read_to_string(&resolved).map_err(|e| format!("{}: {e}", resolved.display()))
        })
        .map_err(|e| format!("{}: {e}", ini_path.display()))?;
        let id = ini_path.file_stem().map_or_else(
            || "linuxcnc-ini".into(),
            |f| f.to_string_lossy().to_string(),
        );
        let machine = ini
            .to_machine_profile(&id, None)
            .map_err(|e| format!("{}: {e}", ini_path.display()))?;
        s.choose_machine(machine);
    }
    if let Some(id) = &a.tools {
        s.tools = ToolLibrary::builtin_by_id(id)
            .ok_or_else(|| format!("unknown tool library '{id}' (see `intuicam tools`)"))?;
    }
    if let Some(ra) = a.ra {
        if !(ra > 0.0 && ra.is_finite()) {
            return Err(format!("--ra: {ra} must be a positive roughness in µm"));
        }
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
        if !(d > 0.0 && d.is_finite()) {
            return Err(format!("--stock-diameter: {d} must be > 0"));
        }
        s.analysis.stock.diameter = Some(d);
    }
    if a.finished_bar {
        if matches!(a.stock_form, StockFormArg::Hex) {
            return Err("--finished-bar is for round bar and tube".into());
        }
        s.analysis.stock.finished_outside = true;
    }
    s.analysis.stock.form = match a.stock_form {
        StockFormArg::Round => {
            if a.stock_inner_diameter.is_some() {
                return Err("--stock-inner-diameter requires `--stock-form tube`".into());
            }
            if a.stock_across_flats.is_some() {
                return Err("--stock-across-flats requires `--stock-form hex`".into());
            }
            // the bar of a saved part stays unless another one is asked for
            if saved {
                s.analysis.stock.form
            } else {
                StockForm::RoundBar
            }
        }
        StockFormArg::Tube => {
            if a.stock_across_flats.is_some() {
                return Err("--stock-across-flats is only valid with `--stock-form hex`".into());
            }
            let id = a
                .stock_inner_diameter
                .ok_or("--stock-form tube requires `--stock-inner-diameter <MM>`")?;
            if !(id > 0.0 && id.is_finite()) {
                return Err(format!("--stock-inner-diameter: {id} must be > 0"));
            }
            if let Some(od) = a.stock_diameter {
                if id >= od {
                    return Err(format!(
                        "--stock-inner-diameter ({id}) must be less than --stock-diameter ({od})"
                    ));
                }
            }
            StockForm::Tube { inner_diameter: id }
        }
        StockFormArg::Hex => {
            if a.stock_inner_diameter.is_some() {
                return Err("--stock-inner-diameter is only valid with `--stock-form tube`".into());
            }
            let sw = a
                .stock_across_flats
                .ok_or("--stock-form hex requires `--stock-across-flats <MM>`")?;
            if !(sw > 0.0 && sw.is_finite()) {
                return Err(format!("--stock-across-flats: {sw} must be > 0"));
            }
            StockForm::HexBar { across_flats: sw }
        }
    };
    s.post.linuxcnc_g76 |= a.g76;
    s.release_unverified = a.release_unverified;
    s.partial_parting &= !a.no_partial_parting;
    s.part_off_separately |= a.part_off_separately;
    if !saved || a.tailstock.wanted() {
        s.tailstock = a.tailstock;
    }
    s.bar_stop |= a.bar_stop;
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
    for c in &a.rounds {
        s.edges.rounds.push(parse_round(c).ok_or_else(|| {
            format!("--round: {c:?} is not z<Z>:d<DIAMETER>:<RADIUS>, such as z0:d20:0.5")
        })?);
    }
    for f in &a.fits {
        let fit = FitRequest::parse(f).ok_or_else(|| {
            format!("--fit: {f:?} is not a diameter and ISO 286 class, such as \"Ø20 h6\"")
        })?;
        // a class given here replaces the file's on the same diameter and side (explicit
        // limits from the file have no side: they are replaced too)
        s.fits.retain(|o| {
            o.diameter_um != fit.diameter_um || o.side().is_some_and(|s| Some(s) != fit.side())
        });
        s.fits.push(fit);
    }
    if !(saved || a.flip || a.keep_end) {
        let strategy = job.settings.setup_strategy;
        job.settings.setup_strategy = match a.multi_setup {
            MultiSetupArg::Off => SetupStrategy::SingleSetup,
            MultiSetupArg::Auto => SetupStrategy::Auto,
            MultiSetupArg::Two => SetupStrategy::TwoSetup,
        };
        if job.turn_to_better_end() {
            println!(
                "note      turned end for end: less is left to do this way (--keep-end keeps it)"
            );
        }
        job.settings.setup_strategy = strategy;
    }
    Ok(job)
}

fn print_analysis_summary(job: &Job, an: &PartAnalysis) {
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
    let form_label = match an.stock.form {
        StockForm::RoundBar => "bar".to_string(),
        StockForm::Tube { inner_diameter } => format!("tube (ID {inner_diameter:.1} mm)"),
        StockForm::HexBar { across_flats } => format!("hex (SW {across_flats:.1} mm)"),
    };
    println!(
        "stock     Ø{:.1} × {:.1} mm {form_label}{}",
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
}

/// Writes the STEP-NC file with the time it is made.
fn write_step_nc(out: &Path, made: Result<StepNcProject, JobError>) -> Result<(), String> {
    let mut stepnc = made.map_err(|e| e.to_string())?;
    stepnc.created = report_cmd::iso_8601(std::time::SystemTime::now());
    write(out, &stepnc.to_part21())
}

fn run_single_setup(a: &PlanArgs, job: &mut Job) -> Result<(), String> {
    let p = job.plan().map_err(|e| e.to_string())?.clone();
    print_plan_table(&p);

    let steps = job.step_programs().map_err(|e| e.to_string())?;
    if job.settings.part_off_separately && steps.len() == 1 {
        println!("warning   the plan does not part off: there is one program");
    }
    for step in &steps {
        let label = match step.step {
            Step::Whole => None,
            Step::Turning => Some("turning"),
            Step::PartingOff => Some("parting off"),
        };
        print_readback(label, &step.readback);
        let Some(out) = &a.output else { continue };
        let out = match step.step {
            Step::PartingOff => out.with_file_name(part_off_file(&file_name(out)?)),
            Step::Whole | Step::Turning => out.clone(),
        };
        write_program(&out, &step.program)?;
    }
    if let Some(out) = &a.tool_table {
        // one table for all of them
        let programs: Vec<&Program> = steps.iter().map(|s| &s.program).collect();
        write_tool_table(out, &programs, job)?;
    }
    if let (Some(out), Some(prog)) = (&a.job, &a.output) {
        same_folder(out, prog)?;
        let manifest = job.steps_manifest(&file_name(prog)?, &steps);
        write(out, &manifest.to_json())?;
        println!("wrote {}", out.display());
    }
    if let Some(out) = &a.step_nc {
        write_step_nc(out, job.step_nc(None))?;
        println!("wrote {}", out.display());
    }
    if let Some(out) = &a.project {
        save(out, job)?;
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

fn run_multi_setup(a: &PlanArgs, job: &mut Job, an: &PartAnalysis) -> Result<(), String> {
    let strategy = match a.multi_setup {
        MultiSetupArg::Auto => SetupStrategy::Auto,
        MultiSetupArg::Two => SetupStrategy::TwoSetup,
        MultiSetupArg::Off => unreachable!(),
    };
    let opts = MultiSetupOptions {
        strategy,
        stock_form: job.settings.analysis.stock.form,
        ..MultiSetupOptions::default()
    };
    let multi: MultiSetupPlan = job.multi_setup_plan(opts).map_err(|e| e.to_string())?;

    println!();
    println!(
        "setup {} ({}) — {}",
        multi.op1.setup_number, multi.op1.work_offset, multi.op1.note
    );
    print_plan_table(&multi.op1.plan);
    print_clamping(&multi.op1);
    if let Some(dt) = &multi.datum_transfer {
        print_datum_transfer(dt);
    }
    if let Some(op2) = &multi.op2 {
        println!();
        println!(
            "setup {} ({}) — {}",
            op2.setup_number, op2.work_offset, op2.note
        );
        print_plan_table(&op2.plan);
        print_clamping(op2);
    }
    println!("total cycle time {:.0} s", multi.total_cycle_time_s);
    if job.settings.part_off_separately {
        println!("warning   parting off stays in the program: only --multi-setup off splits it");
    }
    for w in &multi.warnings {
        println!("{:<10} {w}", w.severity.label().to_lowercase());
    }

    // posted as the app posts them (`Job::setup_program`)
    let (prog1, rb1) = post_setup(&multi, 1, &job.settings, &an.warnings)
        .expect("setup 1 is always planned")
        .map_err(|e| e.to_string())?;
    print_readback(Some(multi.op1.work_offset.g_code()), &rb1);
    let posted_op2 = match (
        &multi.op2,
        post_setup(&multi, 2, &job.settings, &an.warnings),
    ) {
        (Some(op2), Some(r)) => {
            let (prog2, rb2) = r.map_err(|e| e.to_string())?;
            print_readback(Some(op2.work_offset.g_code()), &rb2);
            Some((prog2, rb2))
        }
        _ => None,
    };
    if let (Some(out), Some(prog)) = (&a.job, &a.output) {
        same_folder(out, prog)?;
        let mut programs = vec![(file_name(prog)?, prog1.clone(), rb1.clone())];
        if let Some((prog2, rb2)) = &posted_op2 {
            programs.push((
                file_name(&op2_output_path(prog))?,
                prog2.clone(),
                rb2.clone(),
            ));
        }
        write(out, &job.multi_setup_manifest(&multi, &programs).to_json())?;
        println!("wrote {}", out.display());
    }
    let posted_op2 = posted_op2.map(|(p, _)| p);

    if let Some(out) = &a.output {
        write_program(out, &prog1)?;
        if let Some(prog2) = &posted_op2 {
            write_program(&op2_output_path(out), prog2)?;
        }
    }
    if let Some(out) = &a.tool_table {
        let programs: Vec<&Program> = std::iter::once(&prog1).chain(&posted_op2).collect();
        write_tool_table(out, &programs, job)?;
    }
    if let Some(out) = &a.step_nc {
        write_step_nc(out, job.step_nc_of(&multi))?;
        println!("wrote {}", out.display());
    }
    if let Some(out) = &a.project {
        save(out, job)?;
    }
    if let Some(out) = &a.json {
        write(
            out,
            &serde_json::to_string_pretty(&multi).map_err(|e| e.to_string())?,
        )?;
        println!("wrote {}", out.display());
    }
    Ok(())
}

fn write_program(out: &Path, program: &Program) -> Result<(), String> {
    write(out, &program.text)?;
    println!(
        "wrote {} ({:?}, {} lines)",
        out.display(),
        program.dialect,
        program.text.lines().count()
    );
    Ok(())
}

/// Writes one LinuxCNC tool table with the tools of all `programs`.
fn write_tool_table(out: &Path, programs: &[&Program], job: &Job) -> Result<(), String> {
    let mut tools: Vec<ToolEntry> = Vec::new();
    for t in programs.iter().flat_map(|p| &p.tools) {
        if !tools.iter().any(|o| o.number == t.number) {
            tools.push(t.clone());
        }
    }
    let merged = Program {
        dialect: programs[0].dialect,
        text: String::new(),
        tools,
    };
    let stations = ToolStationMap::of_library(&job.settings.tools, &job.settings.machine);
    write(out, &merged.linuxcnc_tool_table_at(&stations))?;
    println!("wrote {}", out.display());
    Ok(())
}

fn print_plan_table(p: &Plan) {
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
    if let Some(pp) = &p.partial_parting {
        println!(
            "!!! PARTIAL PARTING: web \u{d8}{:.1} mm remains at z {:.2} (T{} {}); cut it off by hand",
            pp.web_diameter, pp.cut_z, p.operations.iter().find(|o| o.tool_id == pp.tool_id).map_or(0, |o| o.tool_number), pp.tool_id
        );
    }
}

fn print_clamping(setup: &SetupPlan) {
    let c = &setup.clamping;
    let en1550 = if c.max_safe_rpm_en1550.is_finite() {
        format!("{:.0} rpm", c.max_safe_rpm_en1550)
    } else {
        "unlimited".into()
    };
    println!(
        "clamping  {} — {} (force {:.0} % of VDI 3106, n_max_EN1550 {}, grip_len {})",
        setup.work_offset,
        setup.clamping_verdict().label(),
        100.0 * c.guideline_ratio,
        en1550,
        if c.grip_length_ok { "OK" } else { "SHORT" },
    );
}

fn print_datum_transfer(dt: &DatumTransfer) {
    let jaw = match dt.jaw_type {
        JawType::HardSerrated => "hard serrated jaws".into(),
        JawType::HardClawed => "hard clawed jaws".into(),
        JawType::SoftBored {
            bore_diameter_mm,
            depth_mm,
        } => format!("bored soft jaws Ø{bore_diameter_mm:.2} × {depth_mm:.1} mm"),
        JawType::Collet => "spring collet".into(),
    };
    let axial = match dt.axial_datum {
        AxialDatum::JawStepBackstop { z_back_mm } => {
            format!("jaw backstop z={z_back_mm:.3} mm")
        }
        AxialDatum::ProbedFrontFace { z_front_mm, .. } => {
            format!("probed G38.2 face z={z_front_mm:.3} mm")
        }
    };
    println!(
        "datum     {} -> {}: grip Ø{:.3} × {:.1} mm in {}, {}, TIR ~{:.3} mm",
        dt.op1_work_offset,
        dt.op2_work_offset,
        dt.radial_datum_diameter_mm,
        dt.op2_grip_length_mm,
        jaw,
        axial,
        dt.expected_tir_mm,
    );
}

fn print_readback(label: Option<&str>, readback: &CheckReport) {
    let prefix = label.map_or_else(String::new, |l| format!("[{l}] "));
    if readback.findings.is_empty() {
        println!(
            "{prefix}program read back and simulated: {} motions, clean",
            readback.motions
        );
    }
    for f in &readback.findings {
        println!("{prefix}{:<10} {f}", f.severity.label().to_lowercase());
    }
}

/// A job manifest names its programs by file name, so it must lie beside them.
fn same_folder(job: &Path, program: &Path) -> Result<(), String> {
    let dir = |p: &Path| {
        p.parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    };
    if dir(job) == dir(program) {
        Ok(())
    } else {
        Err(format!(
            "--job {} must be in the folder of --output {}",
            job.display(),
            program.display()
        ))
    }
}

/// The file name of `path`, as a job manifest names its programs.
fn file_name(path: &Path) -> Result<String, String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .ok_or_else(|| format!("{}: no file name", path.display()))
}

fn op2_output_path(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("program");
    let name = match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stem}_op2.{ext}"),
        _ => format!("{stem}_op2"),
    };
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(name),
        _ => PathBuf::from(name),
    }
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

    // Reference: as above; R1 on the Ø30 collar's front edge.
    #[test]
    fn round_argument() {
        let c = parse_round("z-30:d30:1").expect("valid");
        assert_eq!((c.corner.z, c.corner.r, c.radius), (-30.0, 15.0, 1.0));
        assert!(parse_round("z0:d20:0").is_none());
        assert!(parse_round("z0:d20").is_none());
    }
}
