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
    /// Feeds the workflow broken files, broken meshes and parts that are not turned
    /// parts; each must end in a clear error or a clean program.
    Robust {
        /// Mutated STEP files to add to the fixed cases.
        #[arg(long, default_value_t = 200)]
        mutants: usize,
        /// Seed of the mutations.
        #[arg(long, default_value_t = 184)]
        seed: u64,
        /// Seconds each case may take.
        #[arg(long, default_value_t = 60)]
        limit: u64,
        /// Tool library id.
        #[arg(long, default_value = "generic-25mm")]
        tools: String,
        /// Print every case, not only those with problems.
        #[arg(long)]
        verbose: bool,
    },
    /// Draws one case: chuck, holders and the deepest collision of the program read back.
    Render {
        /// The seed.
        #[arg(long)]
        seed: u64,
        /// Tool library id.
        #[arg(long, default_value = "generic-25mm")]
        tools: String,
        /// Analyse the part where it was built.
        #[arg(long)]
        no_tilt: bool,
        /// The SVG file to write.
        #[arg(long)]
        out: PathBuf,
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
        Command::Robust {
            mutants,
            seed,
            limit,
            tools,
            verbose,
        } => {
            use intuicam_bench::robust::{mutated_cases, robust_cases, run_robust, Outcome};
            let mut cases = robust_cases();
            cases.extend(mutated_cases(seed, mutants));
            let (mut bad, mut refused, mut planned) = (0, 0, 0);
            for c in cases {
                let r = run_robust(c, &tools, std::time::Duration::from_secs(limit));
                match &r.outcome {
                    Outcome::Refused(_) => refused += 1,
                    Outcome::Planned(_) => planned += 1,
                    _ => {}
                }
                if !r.problems.is_empty() {
                    bad += 1;
                }
                if verbose || !r.problems.is_empty() {
                    let what = match &r.outcome {
                        Outcome::Refused(m) => format!("refused: {m}"),
                        Outcome::Planned(w) => format!("planned, {} warnings {:?}", w.len(), w),
                        Outcome::Panicked(m) => format!("PANIC: {m}"),
                        Outcome::Hung => "HUNG".into(),
                    };
                    let what: String = what.chars().take(300).collect();
                    println!("{:<45} {:>6.2}s  {what}", r.name, r.seconds);
                    for p in &r.problems {
                        println!("    problem: {p}");
                    }
                }
            }
            println!("\n{refused} refused, {planned} planned, {bad} with problems");
            if bad == 0 {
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
        Command::Render {
            seed,
            tools,
            no_tilt,
            out,
        } => {
            let opts = CaseOptions {
                tools,
                tilt: !no_tilt,
                ..CaseOptions::default()
            };
            let run = run_case(seed, &opts);
            if let Err(e) = std::fs::write(&out, intuicam_bench::svg::render(&run)) {
                eprintln!("cannot write {}: {e}", out.display());
                return ExitCode::FAILURE;
            }
            print!("{}", BenchReport::new(opts, vec![run.report]).text(1));
            ExitCode::SUCCESS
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
