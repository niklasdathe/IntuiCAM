//! `intuicam measurement-report`: the measurement report of a turned part
//! ([`intuicam_report`]) as PDF, for one scan or for every scan that arrives in a folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use intuicam_project::scan::{MeasuredProfile, LOOKS_LIKE_ANOTHER_PART};
use intuicam_project::{Decision, Job};
use intuicam_report::{HandMeasurement, Header, Report};

/// How often `--watch` looks into the folder.
const POLL: Duration = Duration::from_secs(1);

/// The options of `intuicam measurement-report` beyond those of `plan`.
#[derive(clap::Args)]
#[command(group = clap::ArgGroup::new("scans").required(true).args(["profile", "watch"]))]
pub struct ReportArgs {
    /// The measured profile: IntuiSCAN's `profile-v1.json`, with work zero on the finished
    /// front face as in the program.
    #[arg(long, value_name = "FILE")]
    profile: Option<PathBuf>,
    /// Write a report beside every profile (`*.json`) in this folder that has none yet, and
    /// keep watching for new ones until stopped.
    #[arg(long, value_name = "DIR", conflicts_with_all = ["pdf", "hand", "data"])]
    watch: Option<PathBuf>,
    /// With `--watch`: stop once every profile in the folder has its report.
    #[arg(long, requires = "watch")]
    once: bool,
    /// The report (default: the profile's name with `.pdf`).
    #[arg(long, value_name = "FILE")]
    pdf: Option<PathBuf>,
    /// Who, when and where (TOML): `owner`, `customer`, `creator`, `approved_by`, `drawing`,
    /// `revision`, `order`, `serial`, `place`, `scanner`, `temperature_c`, `remarks`,
    /// `number`, `issued`, `measured_on`. What is left out reads "not given" in the report.
    #[arg(long, value_name = "FILE")]
    header: Option<PathBuf>,
    /// Serial or batch number of the part measured (with `--watch`: the profile's name).
    #[arg(long, conflicts_with = "watch")]
    serial: Option<String>,
    /// Characteristics measured by hand (JSON): a list of `{"characteristic": 6, "nominal":
    /// 10, "readings": [10.02], "uncertainty": 0.03, "instrument": "caliper 7"}`, or
    /// `"gauge_passed": true` instead of readings for a thread. The numbers are the report's.
    #[arg(long, value_name = "FILE")]
    hand: Option<PathBuf>,
    /// Mark the report as made from simulated data.
    #[arg(long)]
    simulated: bool,
    /// Write the report's data here too (JSON).
    #[arg(long, value_name = "FILE")]
    data: Option<PathBuf>,
}

fn at(p: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", p.display())
}

fn read(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| at(p, e))
}

/// `2026-12-21T21:19:07Z` (ISO 8601, UTC). The date from the day number is the usual
/// civil-calendar arithmetic on 400-year cycles that start on 1 March.
pub(crate) fn iso_8601(t: SystemTime) -> String {
    let s = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, s) = (s / 86_400 + 719_468, s % 86_400);
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let m = (5 * day + 2) / 153;
    let d = day - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// Writes one report and returns its decision.
fn one(
    job: &mut Job,
    profile: &Path,
    mut header: Header,
    hand: &[HandMeasurement],
    pdf: &Path,
    json: Option<&Path>,
) -> Result<Decision, String> {
    let measured = MeasuredProfile::from_json(&read(profile)?).map_err(|e| at(profile, e))?;
    let now = iso_8601(SystemTime::now());
    if header.issued.is_empty() {
        header.issued = now[..10].to_string();
    }
    if header.number.is_empty() {
        let digits: String = now.chars().filter(char::is_ascii_alphanumeric).collect();
        let stem = profile.file_stem().unwrap_or_default().to_string_lossy();
        header.number = format!("{digits}-{stem}");
    }
    let r = Report::new(job, &measured, header, hand).map_err(|e| e.to_string())?;
    if r.scan.another_part() {
        return Err(at(
            profile,
            format!("{LOOKS_LIKE_ANOTHER_PART}: no report written"),
        ));
    }
    // whole or not at all: --watch takes an existing PDF as done
    let part = pdf.with_extension("pdf.part");
    std::fs::write(&part, r.to_pdf()).map_err(|e| at(&part, e))?;
    std::fs::rename(&part, pdf).map_err(|e| at(pdf, e))?;
    if let Some(p) = json {
        let text = serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?;
        std::fs::write(p, text).map_err(|e| at(p, e))?;
        println!("wrote {}", p.display());
    }
    let n = |d| r.count(d);
    println!(
        "wrote {}: {} conform, {} do not conform, {} not proved, {} not measured",
        pdf.display(),
        n(Decision::Conform),
        n(Decision::NonConform),
        n(Decision::Indeterminate),
        n(Decision::Unmeasured)
    );
    Ok(r.decision())
}

/// The profiles in `dir` without a report, by name, with their size.
fn waiting(dir: &Path) -> Result<Vec<(PathBuf, u64)>, String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| at(dir, e))? {
        let e = e.map_err(|e| at(dir, e))?;
        let p = e.path();
        if p.extension().is_some_and(|x| x == "json") && !p.with_extension("pdf").exists() {
            // gone again: not waiting
            if let Ok(m) = e.metadata() {
                out.push((p, m.len()));
            }
        }
    }
    out.sort();
    Ok(out)
}

fn watch(job: &mut Job, dir: &Path, once: bool, header: &Header) -> Result<Decision, String> {
    println!("watching {}", dir.display());
    let mut seen: HashMap<PathBuf, u64> = HashMap::new();
    // files that are no profile, or cannot be reported: named once, then left alone until
    // they change
    let mut refused: HashMap<PathBuf, u64> = HashMap::new();
    let mut worst = Decision::Conform;
    loop {
        let files: Vec<_> = waiting(dir)?
            .into_iter()
            .filter(|(p, len)| refused.get(p) != Some(len))
            .collect();
        if files.is_empty() && once {
            return if refused.is_empty() {
                Ok(worst)
            } else {
                Err(format!("{} file(s) without a report", refused.len()))
            };
        }
        for (p, len) in files {
            // still being written: wait until its size stands still
            if seen.insert(p.clone(), len) != Some(len) {
                continue;
            }
            let mut h = header.clone();
            h.serial = p.file_stem().unwrap_or_default().to_string_lossy().into();
            match one(job, &p, h, &[], &p.with_extension("pdf"), None) {
                Ok(d) => {
                    if rank(d) > rank(worst) {
                        worst = d;
                    }
                }
                Err(e) => {
                    eprintln!("no report for {}: {e}", p.display());
                    refused.insert(p, len);
                }
            }
        }
        std::thread::sleep(POLL);
    }
}

fn rank(d: Decision) -> u8 {
    match d {
        Decision::Conform => 0,
        Decision::Indeterminate => 1,
        Decision::Unmeasured => 2,
        Decision::NonConform => 3,
    }
}

pub fn run(mut job: Job, a: &ReportArgs) -> Result<Decision, String> {
    let mut header: Header = match &a.header {
        Some(p) => toml::from_str(&read(p)?).map_err(|e| at(p, e))?,
        None => Header::default(),
    };
    header.simulated |= a.simulated;
    if let Some(s) = &a.serial {
        header.serial.clone_from(s);
    }
    if let Some(dir) = &a.watch {
        if !header.number.is_empty() {
            return Err("a report number in --header would be the same for every scan".into());
        }
        return watch(&mut job, dir, a.once, &header);
    }
    let profile = a.profile.as_ref().expect("clap requires one of the two");
    let hand: Vec<HandMeasurement> = match &a.hand {
        Some(p) => serde_json::from_str(&read(p)?).map_err(|e| at(p, e))?,
        None => Vec::new(),
    };
    let pdf = a
        .pdf
        .clone()
        .unwrap_or_else(|| profile.with_extension("pdf"));
    one(&mut job, profile, header, &hand, &pdf, a.data.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: `date -u -d @<seconds> +%FT%TZ` (GNU coreutils 9.4), with a leap day, the
    // skipped leap day of 2100 and the end of a 400-year cycle.
    #[test]
    fn dates_match_gnu_date() {
        for (s, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_797_887_947, "2026-12-21T21:19:07Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(iso_8601(UNIX_EPOCH + Duration::from_secs(s)), text);
        }
    }
}
