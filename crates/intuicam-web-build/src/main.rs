//! Build steps of the web app, run by Trunk (`crates/intuicam-app/Trunk.toml`):
//!
//! - `samples` solves the app's sample parts into `samples/*.json` ([`SolvedJob`]), so the
//!   page opens on a planned part without planning it, and puts their drawings beside them;
//! - `finish` puts the safety notice (`assets/safety_notice.txt`, the desktop app's) and the
//!   build's version into the page, and in a release build adds the service worker that
//!   keeps the app for the next visit.
//!
//! Both work in Trunk's staging folder (`TRUNK_STAGING_DIR`) or the folder given.

use std::hash::Hasher;
use std::path::{Path, PathBuf};

use intuicam_project::record::Model;
use intuicam_project::{samples, FitRequest, Job, Settings, SolvedJob};

type Error = Box<dyn std::error::Error>;
type Setup = fn() -> Settings;

const SAMPLES: [(&str, Setup); 2] = [
    ("showcase_shaft", samples::showcase_shaft_settings),
    ("showcase_sleeve", samples::showcase_sleeve_settings),
];
const NOTICE: &str = include_str!("../../../assets/safety_notice.txt");
const SERVICE_WORKER: &str = include_str!("../../intuicam-app/web/sw.js");

fn main() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let step = args.next().unwrap_or_default();
    let dir = args
        .next()
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("TRUNK_STAGING_DIR").map(PathBuf::from))
        .ok_or("no folder given and TRUNK_STAGING_DIR is not set")?;
    match step.as_str() {
        "samples" => write_samples(&dir.join("samples")),
        "finish" => finish(
            &dir,
            std::env::var("TRUNK_PROFILE").is_ok_and(|p| p == "release"),
        ),
        _ => Err("usage: intuicam-web-build samples|finish [folder]".into()),
    }
}

/// The sample solved: read as the app reads it, settings as the app applies them
/// ([`samples`]).
fn solve(name: &str, step: &[u8], settings: Setup) -> Result<SolvedJob, Error> {
    let m = intuicam_io::read_model(&format!("{name}.step"), step)?;
    let (fits, _, _) = FitRequest::from_linked_callouts(&m.callouts, &m.faces);
    let mut job = Job::new(Settings { fits, ..settings() });
    let model = Model {
        mesh: m.merged(),
        faces: m.faces,
        labels: m.labels,
        callouts: m.callouts,
        gdt: m.gdt,
    };
    job.set_model(name, model);
    Ok(job.solve()?)
}

fn write_samples(dir: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(dir)?;
    for (name, settings) in SAMPLES {
        let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/models");
        let step = std::fs::read(models.join(format!("{name}.step")))?;
        let solved = serde_json::to_vec(&solve(name, &step, settings)?)?;
        std::fs::write(dir.join(format!("{name}.step")), step)?;
        std::fs::write(dir.join(format!("{name}.json")), solved)?;
    }
    Ok(())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The notice as HTML, and the sentence the user confirms.
fn notice_html(notice: &str) -> (String, String) {
    let (mut body, mut confirm) = (String::new(), String::new());
    for line in notice.lines() {
        match line.split_once(' ') {
            Some(("!", t)) => body += &format!("<p class=\"warning\">{}</p>\n", escape(t)),
            Some(("#", t)) => body += &format!("<h2>{}</h2>\n", escape(t)),
            Some(("?", t)) => confirm = escape(t),
            _ => body += &format!("<p>{}</p>\n", escape(line)),
        }
    }
    (body, confirm)
}

/// Every file below `dir`, as paths relative to it with `/`, sorted.
fn files(dir: &Path) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(d) = open.pop() {
        for entry in std::fs::read_dir(d)? {
            let path = entry?.path();
            if path.is_dir() {
                open.push(path);
            } else {
                let name = path.strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
                if !name.starts_with('.') {
                    out.push(name);
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// A name that changes with any byte of the build (not a cryptographic hash).
fn version(dir: &Path, files: &[String]) -> Result<String, Error> {
    #[expect(deprecated)] // its result is the same everywhere, unlike DefaultHasher's
    let mut h = std::hash::SipHasher::new();
    for f in files {
        h.write(f.as_bytes());
        h.write(&std::fs::read(dir.join(f))?);
    }
    Ok(format!("{:016x}", h.finish()))
}

fn finish(dir: &Path, release: bool) -> Result<(), Error> {
    let files = files(dir)?;
    let version = version(dir, &files)?;
    let page = dir.join("index.html");
    let (body, confirm) = notice_html(NOTICE);
    let mut html = std::fs::read_to_string(&page)?;
    for (mark, text) in [
        ("{{notice}}", body.as_str()),
        ("{{confirm}}", &confirm),
        ("{{version}}", &version),
        ("{{service-worker}}", if release { "sw.js" } else { "" }),
    ] {
        if !html.contains(mark) {
            return Err(format!("index.html has no {mark}").into());
        }
        html = html.replace(mark, text);
    }
    std::fs::write(&page, html)?;
    if release {
        // Trunk's own files have a hash in their name; the others are asked for by version
        let keep: Vec<String> = files
            .iter()
            .filter(|f| *f != "index.html" && *f != "sw.js")
            .map(|f| {
                if f.starts_with("intuicam-app-") {
                    f.clone()
                } else {
                    format!("{f}?v={version}")
                }
            })
            .collect();
        let sw = SERVICE_WORKER
            .replace("{{version}}", &version)
            .replace("['{{files}}']", &serde_json::to_string(&keep)?);
        std::fs::write(dir.join("sw.js"), sw)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // No outside reference: the page must show every line of the notice the desktop app
    // shows, and ask for the same confirmation.
    #[test]
    fn the_page_shows_the_whole_notice() {
        let (body, confirm) = notice_html(NOTICE);
        assert!(confirm.contains("full responsibility"));
        assert_eq!(body.matches("<h2>").count(), 4);
        assert_eq!(body.matches("<p").count(), 5);
        assert_eq!(
            body.lines().count() + 1,
            NOTICE.lines().count(),
            "one element per line"
        );
    }
}
