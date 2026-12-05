//! `intuicam-bench`: runs the bench and shows its reports.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use intuicam_bench::{run_case, BenchReport, CaseOptions};

#[derive(Parser)]
#[command(
    name = "intuicam-bench",
    about = "Runs IntuiCAM on generated turned parts and checks every result"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Runs the cases of a range of seeds.
    Run {
        /// First seed.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// How many parts.
        #[arg(long, default_value_t = 100)]
        count: u64,
        /// Tool library id.
        #[arg(long, default_value = "generic-25mm")]
        tools: String,
        /// Analyse every part where it was built, without moving half of them.
        #[arg(long)]
        no_tilt: bool,
        /// Write the report as JSON here.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Failed cases to list.
        #[arg(long, default_value_t = 20)]
        failures: usize,
    },
    /// Prints a saved report.
    Show {
        /// The JSON report.
        report: PathBuf,
        /// Failed cases to list.
        #[arg(long, default_value_t = 20)]
        failures: usize,
    },
    /// Writes one case's part (STEP) and drawing (SVG).
    Part {
        /// The seed.
        seed: u64,
        /// Tool library id.
        #[arg(long, default_value = "generic-25mm")]
        tools: String,
        /// Directory to write `bench-<seed>.step` and `.svg` to.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Run {
            seed,
            count,
            tools,
            no_tilt,
            out,
            failures,
        } => {
            let opts = CaseOptions {
                tools,
                tilt: !no_tilt,
                ..CaseOptions::default()
            };
            let cases = (seed..seed + count)
                .map(|s| run_case(s, &opts).report)
                .collect();
            let report = BenchReport::new(opts, cases);
            print!("{}", report.text(failures));
            if let Some(out) = out {
                let json = serde_json::to_string_pretty(&report).expect("report serialises");
                if let Err(e) = std::fs::write(&out, json) {
                    eprintln!("cannot write {}: {e}", out.display());
                    return ExitCode::FAILURE;
                }
            }
            if report.passed() == report.cases.len() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Command::Show { report, failures } => {
            let text = match std::fs::read_to_string(&report) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("cannot read {}: {e}", report.display());
                    return ExitCode::FAILURE;
                }
            };
            match serde_json::from_str::<BenchReport>(&text) {
                Ok(r) => {
                    print!("{}", r.text(failures));
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("not a bench report: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Part { seed, tools, dir } => {
            let opts = CaseOptions {
                tools,
                ..CaseOptions::default()
            };
            let run = run_case(seed, &opts);
            let base = dir.join(format!("bench-{seed}"));
            let mut ok = true;
            if let Some(step) = &run.step {
                ok &= std::fs::write(base.with_extension("step"), step).is_ok();
            }
            ok &= std::fs::write(
                base.with_extension("svg"),
                intuicam_bench::svg::render(&run),
            )
            .is_ok();
            print!("{}", BenchReport::new(opts, vec![run.report]).text(1));
            if ok {
                ExitCode::SUCCESS
            } else {
                eprintln!("cannot write to {}", dir.display());
                ExitCode::FAILURE
            }
        }
    }
}
