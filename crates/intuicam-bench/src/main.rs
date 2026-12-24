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
    /// Runs the profiles of the corpus manifest and holds them to their known failures.
    Corpus {
        /// Only this profile (default: every profile).
        #[arg(long)]
        profile: Option<String>,
        /// Only the profiles the CI test runs.
        #[arg(long)]
        ci: bool,
        /// A manifest to read instead of the one shipped.
        #[arg(long)]
        manifest: Option<PathBuf>,
        /// Write the results as JSON here.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Failed cases to list per profile.
        #[arg(long, default_value_t = 10)]
        failures: usize,
        /// Also print GitHub Actions annotations and append a table of every failing
        /// check to `$GITHUB_STEP_SUMMARY`.
        #[arg(long)]
        github: bool,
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
        /// Take the options of this corpus profile (its tools and generator) instead.
        #[arg(long)]
        profile: Option<String>,
        /// Machine profile id (e.g. `modulathe-v2`); the corpus uses `generic-fanuc`.
        #[arg(long, default_value = "generic-fanuc")]
        machine: String,
        /// The SVG file to write.
        #[arg(long)]
        out: PathBuf,
        /// Draw the finish, size and load of the posted program instead.
        #[arg(long)]
        process: bool,
    },
    /// Runs the real parts of `tests/reference/parts/parts.json` through the workflow.
    Real {
        /// Directory `scripts/fetch_real_parts.py` put the files in.
        #[arg(long, default_value = "target/real-parts")]
        dir: PathBuf,
        /// Only this part.
        #[arg(long)]
        only: Option<String>,
        /// Draw every part here as `<id>.svg`.
        #[arg(long)]
        svg: Option<PathBuf>,
    },
    /// Compares the planner's order of operations with published programs
    /// (`tests/reference/order/jobs.json`).
    Order,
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
        /// Make the part one of the unmakeable kinds (picked by the seed).
        #[arg(long)]
        unmakeable: bool,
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
        Command::Corpus {
            profile,
            ci,
            manifest,
            out,
            failures,
            github,
        } => run_corpus(
            profile.as_deref(),
            ci,
            manifest.as_deref(),
            out.as_deref(),
            failures,
            github,
        ),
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
            profile,
            machine,
            out,
            process,
        } => {
            if !intuicam_tooling::MachineProfile::builtin()
                .iter()
                .any(|m| m.id == machine)
            {
                eprintln!("no machine {machine}");
                return ExitCode::FAILURE;
            }
            let mut opts = CaseOptions {
                tools,
                tilt: !no_tilt,
                ..CaseOptions::default()
            };
            if let Some(name) = profile {
                match intuicam_bench::corpus::Corpus::builtin().profile(&name) {
                    Some(p) => opts = p.case_options(),
                    None => {
                        eprintln!("no profile {name}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            opts.machine = machine;
            let run = run_case(seed, &opts);
            let drawing = if process {
                intuicam_bench::process_svg::render(&run)
            } else {
                Some(intuicam_bench::svg::render(&run))
            };
            let Some(drawing) = drawing else {
                eprintln!("no program was read back");
                return ExitCode::FAILURE;
            };
            if let Err(e) = std::fs::write(&out, drawing) {
                eprintln!("cannot write {}: {e}", out.display());
                return ExitCode::FAILURE;
            }
            print!("{}", BenchReport::new(opts, vec![run.report]).text(1));
            ExitCode::SUCCESS
        }
        Command::Order => run_order(),
        Command::Real { dir, only, svg } => run_real(&dir, only.as_deref(), svg.as_deref()),
        Command::Part {
            seed,
            tools,
            dir,
            unmakeable,
        } => {
            let mut opts = CaseOptions {
                tools,
                ..CaseOptions::default()
            };
            if unmakeable {
                opts.generator.unmakeable = intuicam_bench::unmakeable::Unmakeable::ALL.to_vec();
            }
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

fn run_corpus(
    profile: Option<&str>,
    ci: bool,
    manifest: Option<&std::path::Path>,
    out: Option<&std::path::Path>,
    failures: usize,
    github: bool,
) -> ExitCode {
    use intuicam_bench::corpus::{run_profile, Corpus};
    let corpus = match manifest {
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))
            .and_then(|t| Corpus::parse(&t))
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        None => Corpus::builtin(),
    };
    let chosen: Vec<_> = corpus
        .profiles
        .iter()
        .filter(|p| profile.is_none_or(|n| p.name == n) && (!ci || p.ci))
        .collect();
    if chosen.is_empty() {
        eprintln!("no such profile");
        return ExitCode::FAILURE;
    }
    let results: Vec<_> = chosen.into_iter().map(run_profile).collect();
    for r in &results {
        print!("{}", r.text(failures));
    }
    if github {
        for r in &results {
            print!("{}", r.github_annotations());
        }
        if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
            use std::io::Write as _;
            let table: String = results.iter().map(|r| r.markdown()).collect();
            let written = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&path)
                .and_then(|mut f| f.write_all(format!("## Bench corpus\n\n{table}").as_bytes()));
            if let Err(e) = written {
                eprintln!("cannot write the job summary {path}: {e}");
            }
        }
    }
    if let Some(out) = out {
        let json = serde_json::to_string_pretty(&results).expect("results serialise");
        if let Err(e) = std::fs::write(out, json) {
            eprintln!("cannot write {}: {e}", out.display());
            return ExitCode::FAILURE;
        }
    }
    if results
        .iter()
        .all(intuicam_bench::corpus::ProfileResult::ok)
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The planner against the published orders, and the rules against both.
fn run_order() -> ExitCode {
    use intuicam_bench::order::{judge, OrderStep, RuleTally};
    use intuicam_bench::reference_jobs::ReferenceJobs;
    let line = |steps: &[OrderStep]| {
        steps
            .iter()
            .map(|s| s.work.label())
            .collect::<Vec<_>>()
            .join(" > ")
    };
    let (mut theirs, mut ours) = (RuleTally::default(), RuleTally::default());
    let mut ok = true;
    for job in ReferenceJobs::builtin().jobs {
        theirs.add(&job.verdicts());
        println!("{}: {}\n  {}", job.id, job.title, job.source);
        println!("  published  {}", line(&job.steps));
        match job.compare() {
            None => {}
            Some(Err(e)) => {
                ok = false;
                println!("  NOT PLANNED: {e}");
            }
            Some(Ok(c)) => {
                ours.add(&judge(&c.ours, &job.facts()));
                println!("  IntuiCAM   {}", line(&c.ours));
                println!(
                    "  tau {:.2}, tools {} against {}, tool changes {} against {}",
                    c.tau, c.tools.0, c.tools.1, c.changes.0, c.changes.1
                );
                for (a, b) in &c.swapped {
                    let known = job
                        .differs
                        .iter()
                        .find(|d| d.first == *a && d.then == *b)
                        .map_or("NEW".into(), |d| d.why.clone());
                    println!("  published {} before {}: {known}", a.label(), b.label());
                }
            }
        }
    }
    println!("\nrule: followed / broken / not applicable, published orders | IntuiCAM");
    for (r, a) in &theirs.0 {
        let b = ours.0.get(r).copied().unwrap_or_default();
        println!(
            "{:<58} {} / {} / {} | {} / {} / {}",
            r.text(),
            a.0,
            a.1,
            a.2,
            b.0,
            b.1,
            b.2
        );
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The real parts, held to the outcomes their manifest records.
fn run_real(dir: &std::path::Path, only: Option<&str>, svg: Option<&std::path::Path>) -> ExitCode {
    use intuicam_bench::real::{run_all, Outcome, RealParts};
    let m = RealParts::builtin();
    let parts: Vec<_> = m
        .parts
        .iter()
        .filter(|p| only.is_none_or(|o| p.id == o))
        .cloned()
        .collect();
    let runs = match run_all(&parts, dir, &m.settings()) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut surprises = Vec::new();
    for (p, r) in parts.iter().zip(&runs) {
        println!(
            "{:<22} {:<13} {} setups  {}",
            r.id,
            r.outcome.label(),
            r.setups,
            r.case.report.part
        );
        for t in &r.extra {
            println!("    with a tool the set does not have: {t}");
        }
        for n in &r.notes {
            println!("    {n}");
        }
        for n in &r.read_notes {
            println!("    (part) {n}");
        }
        surprises.extend(r.surprise(&p.expect));
        if let Some(d) = svg {
            let path = d.join(format!("{}.svg", r.id));
            let drawing = intuicam_bench::svg::render_titled(
                &r.case,
                &format!("{}: {}", r.id, r.outcome.label()),
            );
            if let Err(e) = std::fs::write(&path, drawing) {
                eprintln!("cannot write {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        }
    }
    println!();
    for o in Outcome::ALL {
        println!(
            "{:<13} {}",
            o.label(),
            runs.iter().filter(|r| r.outcome == o).count()
        );
    }
    for s in &surprises {
        println!("NOT AS RECORDED {s}");
    }
    if surprises.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
