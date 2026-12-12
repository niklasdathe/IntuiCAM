//! `intuicam-perf`: measures the pipeline's stages on the pinned corpus by the
//! protocol of `docs/perf/methodology.md` and writes the raw samples as JSON.
//!
//! ```text
//! taskset -c 1 target/release/intuicam-perf run --out docs/perf/data/run.json
//! target/release/intuicam-perf report docs/perf/data/run.json
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use intuicam_perf::corpus::{self, Case};
use intuicam_perf::pass::{self, Outcome};
use intuicam_perf::recorder::Recorder;
use intuicam_perf::stats::{scaling_exponent, Exponent, SplitMix64, Summary};
use serde::{Deserialize, Serialize};

#[derive(Parser)]
#[command(name = "intuicam-perf", about = "Stage timings of IntuiCAM's pipeline")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Measure the corpus and write the raw samples.
    Run(RunArgs),
    /// Summarise a run: medians with 95 % intervals per stage, scaling exponents.
    Report {
        /// A JSON file written by `run`.
        input: PathBuf,
    },
    /// Derive the guard budgets from a run (rule in docs/perf/budgets.md) as JSON.
    Budgets {
        /// A JSON file written by `run`.
        input: PathBuf,
    },
    /// Compare a run with the budgets; exits 1 when a guard is exceeded.
    Check {
        /// A JSON file written by `run`.
        input: PathBuf,
        /// The budgets (default: the committed crates/intuicam-perf/budgets.json).
        #[arg(long)]
        budgets: Option<PathBuf>,
    },
    /// Write each case's posted program to a directory, for byte-for-byte comparison of
    /// two versions (an optimisation must leave them unchanged, backlog 8 step 6).
    Programs {
        /// The directory (created).
        out: PathBuf,
        /// Only the cases whose name contains one of these (comma separated).
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
    },
    /// List the corpus.
    List,
}

/// What a person waits for, per case, built from the spans of one pass: opening a
/// file (read and analyse) and an edit in the operation panel (the analysis is cached,
/// so plan, post and the read-back check run again).
const COMPOSITES: [(&str, &[&str]); 2] = [
    (
        "open",
        &[
            "step.parse",
            "step.brep",
            "step.tessellate",
            "step.faces",
            "analysis",
        ],
    ),
    ("edit", &["plan", "post", "readback"]),
];

/// The human-factors targets (s) of docs/perf/budgets.md, by composite and case set:
/// Nielsen's 0.1 s (feels instantaneous) for the samples, 1 s (keeps the flow of
/// thought) for the scale sets.
fn target(composite: &str, set: &str) -> f64 {
    match (composite, set) {
        ("edit", "samples" | "step") => 0.1,
        _ => 1.0,
    }
}

/// The guard of one measured quantity: 1.5 × the upper end of the 95 % interval of
/// its median, rounded up to two significant figures.
fn guard(s: &Summary) -> f64 {
    let g = 1.5 * s.ci_high;
    if g <= 0.0 {
        return 0.0;
    }
    let scale = 10f64.powf(g.log10().floor() - 1.0);
    (g / scale).ceil() * scale
}

#[derive(Debug, Serialize, Deserialize)]
struct Budget {
    case: String,
    quantity: String,
    /// Median of the run the guard was derived from (s).
    measured_median: f64,
    /// Guard (s): above it the change is a regression to explain.
    guard: f64,
    /// Human-factors target (s), for the composites only.
    target: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BudgetFile {
    derived_from: String,
    commit: String,
    rule: String,
    budgets: Vec<Budget>,
}

fn composite_samples(c: &CaseSamples, paths: &[&str]) -> Option<Vec<f64>> {
    let cols: Vec<&Vec<f64>> = paths.iter().filter_map(|p| c.spans.get(*p)).collect();
    if cols.is_empty() {
        return None;
    }
    Some(
        (0..c.total.len())
            .map(|i| cols.iter().map(|v| v[i]).sum())
            .collect(),
    )
}

fn quantities(c: &CaseSamples) -> Vec<(String, Vec<f64>)> {
    let mut v = vec![("pass".to_string(), c.total.clone())];
    for (name, paths) in COMPOSITES {
        if let Some(s) = composite_samples(c, paths) {
            v.push((name.to_string(), s));
        }
    }
    for (p, s) in &c.spans {
        if !p.contains('/') {
            v.push((p.clone(), s.clone()));
        }
    }
    v
}

fn budgets(input: &PathBuf) -> Result<(), String> {
    let file = load(input)?;
    let mut out = Vec::new();
    for c in file.cases.iter().filter(|c| c.outcome.error.is_none()) {
        for (q, s) in quantities(c) {
            let sum = Summary::of(&s);
            out.push(Budget {
                case: c.name.clone(),
                target: COMPOSITES
                    .iter()
                    .any(|(n, _)| *n == q)
                    .then(|| target(&q, &c.set)),
                quantity: q,
                measured_median: sum.median,
                guard: guard(&sum),
            });
        }
    }
    let b = BudgetFile {
        derived_from: input.display().to_string(),
        commit: file.environment.commit.clone(),
        rule: "guard = 1.5 x upper 95 % CI of the median, rounded up to 2 significant figures; target from Nielsen's response-time limits (docs/perf/budgets.md)".into(),
        budgets: out,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&b).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn check(input: &PathBuf, budgets: Option<&PathBuf>) -> Result<bool, String> {
    let file = load(input)?;
    let path = budgets
        .cloned()
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("budgets.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let b: BudgetFile = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut ok = true;
    println!("| case | quantity | median ms | guard ms | target ms | |");
    println!("|---|---|---:|---:|---:|---|");
    for c in &file.cases {
        for (q, s) in quantities(c) {
            let Some(budget) = b
                .budgets
                .iter()
                .find(|x| x.case == c.name && x.quantity == q)
            else {
                continue;
            };
            let m = Summary::of(&s).median;
            let over_guard = m > budget.guard;
            let over_target = budget.target.is_some_and(|t| m > t);
            ok &= !over_guard;
            if budget.target.is_some() || over_guard {
                println!(
                    "| {} | {q} | {} | {} | {} | {}{} |",
                    c.name,
                    ms(m),
                    ms(budget.guard),
                    budget.target.map_or("–".into(), ms),
                    if over_guard { "over guard " } else { "" },
                    if over_target {
                        "over target (known)"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    Ok(ok)
}

fn load(input: &PathBuf) -> Result<RunFile, String> {
    let text = std::fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[derive(clap::Args)]
struct RunArgs {
    /// Measured passes per case (fewer for slow cases, see --case-seconds).
    #[arg(long, default_value_t = 30)]
    runs: usize,
    /// Fewest measured passes of a slow case.
    #[arg(long, default_value_t = 10)]
    min_runs: usize,
    /// Warm-up passes per case, discarded.
    #[arg(long, default_value_t = 3)]
    warmup: usize,
    /// Time a case may take in total (s); slow cases get fewer runs, not below --min-runs.
    #[arg(long, default_value_t = 90.0)]
    case_seconds: f64,
    /// Only the cases whose name contains one of these (comma separated).
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Also run the cases of these sets without the recorder, to measure its overhead.
    #[arg(long, value_delimiter = ',', default_value = "samples,step")]
    overhead_sets: Vec<String>,
    /// Seed of the round order shuffles.
    #[arg(long, default_value_t = 20_261_212)]
    seed: u64,
    /// Write the samples here.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Environment {
    cpu: String,
    logical_cpus: usize,
    cpus_allowed: String,
    governor: String,
    os: String,
    rustc: String,
    commit: String,
    profile: String,
    started_utc_unix: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CaseSamples {
    name: String,
    set: String,
    size: f64,
    outcome: Outcome,
    /// Whole pass, with the recorder (s).
    total: Vec<f64>,
    /// Whole pass, no subscriber (s); only for the overhead sets.
    bare: Vec<f64>,
    /// Per span path, one time per pass (s; 0 when the span did not run).
    spans: BTreeMap<String, Vec<f64>>,
    /// Per span path, how often it was entered in one pass (the same every pass).
    counts: BTreeMap<String, u32>,
}

#[derive(Debug, Serialize, Deserialize)]
struct RunFile {
    method: String,
    environment: Environment,
    warmup: usize,
    runs: usize,
    seed: u64,
    cases: Vec<CaseSamples>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let r = match cli.command {
        Command::Run(a) => run(&a),
        Command::Report { input } => report(&input),
        Command::Budgets { input } => budgets(&input),
        Command::Programs { out, only } => programs(&out, &only),
        Command::Check { input, budgets } => match check(&input, budgets.as_ref()) {
            Ok(true) => Ok(()),
            Ok(false) => Err("a guard budget was exceeded".into()),
            Err(e) => Err(e),
        },
        Command::List => corpus_all().map(|cases| {
            for c in cases {
                let tri = match &c.input {
                    corpus::Input::Mesh(m) => format!("{} triangles", m.triangles.len()),
                    corpus::Input::Step(t) => format!("STEP, {} bytes", t.len()),
                };
                println!("{:28} {tri}", c.name);
            }
        }),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus_all() -> Result<Vec<Case>, String> {
    let mut v = corpus::generated();
    v.extend(corpus::reference_step(&repo_root())?);
    v.extend(corpus::step_grooves()?);
    v.extend(corpus::haas());
    Ok(v)
}

fn command_out(cmd: &str, args: &[&str]) -> String {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map_or_else(|| "unknown".into(), |s| s.trim().to_string())
}

fn environment() -> Environment {
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |text: &str, key: &str| {
        text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split(':').nth(1))
            .map_or_else(|| "unknown".into(), |v| v.trim().to_string())
    };
    Environment {
        cpu: field(&cpuinfo, "model name"),
        logical_cpus: std::thread::available_parallelism().map_or(0, std::num::NonZero::get),
        cpus_allowed: field(&status, "Cpus_allowed_list"),
        governor: std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
            .map_or_else(
                |_| "not readable (no cpufreq)".into(),
                |s| s.trim().to_string(),
            ),
        os: format!(
            "{} {}",
            std::env::consts::OS,
            std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .unwrap_or_default()
                .trim()
        ),
        rustc: command_out("rustc", &["-V"]),
        commit: command_out("git", &["rev-parse", "--short=12", "HEAD"]),
        profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
        .into(),
        started_utc_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    }
}

fn run(a: &RunArgs) -> Result<(), String> {
    let env = environment();
    if env.profile != "release" {
        eprintln!("warning: debug build; measure with --release");
    }
    let cases: Vec<Case> = corpus_all()?
        .into_iter()
        .filter(|c| a.only.is_empty() || a.only.iter().any(|o| c.name.contains(o.as_str())))
        .collect();
    let rec = Recorder::new();
    let mut samples: Vec<CaseSamples> = Vec::new();
    let mut quota: Vec<usize> = Vec::new();
    // warm-up, which also sizes each case's number of runs
    for c in &cases {
        let mut times = Vec::new();
        let mut outcome = Outcome::default();
        for _ in 0..a.warmup.max(1) {
            rec.reset();
            let (t, o) = rec.record(|| pass::run(&c.name, &c.input));
            times.push(t);
            outcome = o;
        }
        let typical = intuicam_perf::stats::median(&times);
        let n = ((a.case_seconds / typical.max(1e-9)) as usize)
            .clamp(a.min_runs, a.runs.max(a.min_runs));
        let n = n.min(a.runs);
        eprintln!(
            "warm-up {:28} {:9.4} s/pass -> {n} runs{}",
            c.name,
            typical,
            outcome
                .error
                .as_ref()
                .map_or(String::new(), |e| format!("  ({e})"))
        );
        quota.push(n);
        samples.push(CaseSamples {
            name: c.name.clone(),
            set: c.set.into(),
            size: c.size,
            outcome,
            ..CaseSamples::default()
        });
    }
    let mut rng = SplitMix64(a.seed);
    let rounds = quota.iter().copied().max().unwrap_or(0);
    for round in 0..rounds {
        let mut order: Vec<usize> = (0..cases.len()).filter(|&i| quota[i] > round).collect();
        rng.shuffle(&mut order);
        for i in order {
            let c = &cases[i];
            let bare_too = a.overhead_sets.iter().any(|s| s == c.set);
            let bare_first = bare_too && rng.below(2) == 0;
            if bare_first {
                samples[i].bare.push(pass::run(&c.name, &c.input).0);
            }
            rec.reset();
            let (t, o) = rec.record(|| pass::run(&c.name, &c.input));
            if o != samples[i].outcome {
                return Err(format!(
                    "{}: the pass made something else on round {round}",
                    c.name
                ));
            }
            let s = &mut samples[i];
            s.total.push(t);
            let totals = rec.totals();
            for (path, v) in &totals {
                let col = s
                    .spans
                    .entry(path.clone())
                    .or_insert_with(|| vec![0.0; round]);
                col.push(v.time.as_secs_f64());
                s.counts.insert(path.clone(), v.count);
            }
            for (path, col) in &mut s.spans {
                if !totals.contains_key(path) {
                    col.push(0.0);
                }
            }
            if bare_too && !bare_first {
                samples[i].bare.push(pass::run(&c.name, &c.input).0);
            }
        }
        eprintln!("round {}/{rounds}", round + 1);
    }
    let file = RunFile {
        method: "docs/perf/methodology.md".into(),
        environment: env,
        warmup: a.warmup,
        runs: a.runs,
        seed: a.seed,
        cases: samples,
    };
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    if let Some(out) = &a.out {
        std::fs::write(out, &text).map_err(|e| format!("{}: {e}", out.display()))?;
        eprintln!("wrote {}", out.display());
    }
    print_report(&file);
    Ok(())
}

fn programs(out: &PathBuf, only: &[String]) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for c in corpus_all()?
        .into_iter()
        .filter(|c| only.is_empty() || only.iter().any(|o| c.name.contains(o.as_str())))
    {
        let text = pass::program(&c.name, &c.input)?;
        let path = out.join(format!("{}.ngc", c.name.replace('/', "__")));
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}

fn report(input: &PathBuf) -> Result<(), String> {
    let file = load(input)?;
    print_report(&file);
    Ok(())
}

fn ms(x: f64) -> String {
    let v = x * 1e3;
    if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

/// The summaries and exponents as Markdown (what `docs/perf/results.md` quotes).
fn print_report(f: &RunFile) {
    let e = &f.environment;
    println!(
        "Machine: {} ({} logical CPUs, allowed {}), {}, governor {}",
        e.cpu, e.logical_cpus, e.cpus_allowed, e.os, e.governor
    );
    println!(
        "Build: {} {}, commit {}; {} warm-up passes, up to {} measured passes per case.\n",
        e.profile, e.rustc, e.commit, f.warmup, f.runs
    );
    println!("### Whole pass\n");
    println!("| case | N | triangles | profile pts | ops | median ms | 95 % CI ms | IQR/median |");
    println!("|---|---:|---:|---:|---:|---:|---|---:|");
    for c in &f.cases {
        let s = Summary::of(&c.total);
        println!(
            "| {}{} | {} | {} | {} | {} | {} | {}–{} | {:.1} % |",
            c.name,
            if c.outcome.error.is_some() {
                " †"
            } else {
                ""
            },
            s.n,
            c.outcome.triangles,
            c.outcome.profile_points,
            c.outcome.operations,
            ms(s.median),
            ms(s.ci_low),
            ms(s.ci_high),
            100.0 * s.relative_iqr()
        );
    }
    let errors: Vec<_> = f
        .cases
        .iter()
        .filter_map(|c| c.outcome.error.as_ref().map(|e| (c, e)))
        .collect();
    if !errors.is_empty() {
        println!();
        for (c, e) in errors {
            println!("† {}: stopped with: {e}", c.name);
        }
    }
    println!("\n### Stages (median ms, share of the pass median)\n");
    let mut paths: Vec<String> = f
        .cases
        .iter()
        .flat_map(|c| c.spans.keys().cloned())
        .collect();
    paths.sort();
    paths.dedup();
    print!("| case |");
    for p in &paths {
        print!(" {p} |");
    }
    println!(" other |");
    print!("|---|");
    for _ in &paths {
        print!("---:|");
    }
    println!("---:|");
    for c in &f.cases {
        let total = Summary::of(&c.total).median;
        print!("| {} |", c.name);
        let mut top = 0.0;
        for p in &paths {
            match c.spans.get(p) {
                Some(v) => {
                    let m = Summary::of(v).median;
                    if !p.contains('/') {
                        top += m;
                    }
                    print!(" {} ({:.0} %) |", ms(m), 100.0 * m / total);
                }
                None => print!(" – |"),
            }
        }
        println!(
            " {} ({:.0} %) |",
            ms((total - top).max(0.0)),
            100.0 * (total - top).max(0.0) / total
        );
    }
    println!("\n### What a person waits for (median ms [95 % CI], target)\n");
    println!("| case | open (read + analyse) | target | edit (plan + post + readback) | target |");
    println!("|---|---:|---:|---:|---:|");
    for c in f.cases.iter().filter(|c| c.outcome.error.is_none()) {
        let cell = |name: &str, paths: &[&str]| match composite_samples(c, paths) {
            Some(s) => {
                let s = Summary::of(&s);
                (
                    format!("{} [{}–{}]", ms(s.median), ms(s.ci_low), ms(s.ci_high)),
                    format!(
                        "{}{}",
                        ms(target(name, &c.set)),
                        if s.median > target(name, &c.set) {
                            " ✗"
                        } else {
                            " ✓"
                        }
                    ),
                )
            }
            None => ("–".into(), "–".into()),
        };
        let (o, ot) = cell("open", COMPOSITES[0].1);
        let (e, et) = cell("edit", COMPOSITES[1].1);
        println!("| {} | {o} | {ot} | {e} | {et} |", c.name);
    }
    println!("\n### Span counts per pass\n");
    for c in &f.cases {
        let list: Vec<String> = c.counts.iter().map(|(p, n)| format!("{p} ×{n}")).collect();
        println!("- {}: {}", c.name, list.join(", "));
    }
    println!("\n### Scaling exponents b of t ≈ a·nᵇ (Theil–Sen, bootstrap 95 % CI)\n");
    println!("| set | n | span | b | 95 % CI |");
    println!("|---|---|---|---:|---|");
    let mut sets: Vec<&str> = f.cases.iter().map(|c| c.set.as_str()).collect();
    sets.dedup();
    for set in sets {
        let cs: Vec<&CaseSamples> = f
            .cases
            .iter()
            .filter(|c| c.set == set && c.outcome.error.is_none())
            .collect();
        if cs.len() < 3 {
            continue;
        }
        let sizes: Vec<f64> = cs.iter().map(|c| c.size).collect();
        let mut rows: Vec<(String, Exponent)> = vec![(
            "pass".into(),
            scaling_exponent(
                &sizes,
                &cs.iter().map(|c| c.total.clone()).collect::<Vec<_>>(),
                1000,
                f.seed,
            ),
        )];
        for p in &paths {
            if cs
                .iter()
                .all(|c| c.spans.get(p).is_some_and(|v| v.iter().all(|t| *t > 0.0)))
            {
                let s: Vec<Vec<f64>> = cs.iter().map(|c| c.spans[p].clone()).collect();
                rows.push((p.clone(), scaling_exponent(&sizes, &s, 1000, f.seed)));
            }
        }
        let n_label = match set {
            "grooves" | "step-grooves" => "grooves",
            "mesh" => "segments",
            "profile" => "profile segments",
            _ => "size",
        };
        for (p, e) in rows {
            println!(
                "| {set} | {n_label} | {p} | {:.2} | {:.2}–{:.2} |",
                e.b, e.low, e.high
            );
        }
    }
    println!("\n### Recorder overhead (same binary, interleaved)\n");
    println!("| case | with recorder ms | without ms | difference |");
    println!("|---|---:|---:|---:|");
    for c in f.cases.iter().filter(|c| !c.bare.is_empty()) {
        let w = Summary::of(&c.total);
        let b = Summary::of(&c.bare);
        println!(
            "| {} | {} [{}–{}] | {} [{}–{}] | {:+.2} % |",
            c.name,
            ms(w.median),
            ms(w.ci_low),
            ms(w.ci_high),
            ms(b.median),
            ms(b.ci_low),
            ms(b.ci_high),
            100.0 * (w.median - b.median) / b.median
        );
    }
}
