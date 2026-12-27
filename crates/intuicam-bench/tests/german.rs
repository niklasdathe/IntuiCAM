//! What IntuiCAM says about whole parts, in German: nothing of a sentence stays English.
//!
//! Reference: none outside for the wording, which is ours; the parts are those of the
//! robustness cases and of the generator. English is told by its function words (Longman
//! Communication Corpus: "the", "of", "and", "to" and "is" are among its most frequent words),
//! which no German sentence, tool name or designation has.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

use intuicam_bench::case::run_case;
use intuicam_bench::corpus::Corpus;
use intuicam_bench::robust::{mutated_cases, robust_cases, run_robust, Outcome};
use intuicam_words::Language;

const ENGLISH: [&str; 22] = [
    "the", "of", "and", "to", "is", "are", "that", "with", "from", "for", "not", "no", "it", "its",
    "on", "by", "at", "than", "or", "be", "which", "this",
];

#[test]
fn no_sentence_about_a_part_stays_english() {
    let mut cases = robust_cases();
    cases.extend(mutated_cases(184, 10));
    let queue = Mutex::new(cases);
    let made = Corpus::builtin()
        .profiles
        .iter()
        .flat_map(|p| (0..12).map(|n| (p.seed_start + n, p.case_options())))
        .collect::<Vec<_>>();
    let made = Mutex::new(made);
    let said = Mutex::new(BTreeSet::new());
    let take = || queue.lock().ok().and_then(|mut q| q.pop());
    let next = || made.lock().ok().and_then(|mut q| q.pop());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(2, usize::from) {
            s.spawn(|| {
                while let Some(case) = take() {
                    let r = run_robust(case, "paulimot-12mm-drills", Duration::from_secs(600));
                    let texts = match r.outcome {
                        Outcome::Refused(e) => vec![e],
                        Outcome::Planned(w) => w,
                        _ => Vec::new(),
                    };
                    said.lock().expect("no worker panicked").extend(texts);
                }
                while let Some((seed, options)) = next() {
                    let r = run_case(seed, &options);
                    let mut texts = r.analysis.map_or(Vec::new(), |a| a.warnings);
                    let read = r.readbacks.iter().flat_map(|b| &b.report.findings);
                    let plan = r.plan.iter().flat_map(|p| &p.warnings);
                    texts.extend(plan.chain(read).map(ToString::to_string));
                    said.lock().expect("no worker panicked").extend(texts);
                }
            });
        }
    });
    let said = said.into_inner().expect("no worker panicked");
    assert!(said.len() > 50, "only {} sentences", said.len());
    let mut left = String::new();
    for english in &said {
        let german = Language::German.say(english);
        // the STEP reader's own words (solidcore) stay as they are, in brackets at the end
        let read = !["cannot parse the file", "no body could be read"]
            .iter()
            .any(|w| english.starts_with(w));
        let german = match german.split_once(" (") {
            Some((said, _)) if !read => said.to_string(),
            _ => german.into_owned(),
        };
        let word = |w: &str| ENGLISH.contains(&w);
        if german.split(|c: char| !c.is_alphanumeric()).any(word) {
            left += &format!("{english}\n    {german}\n");
        }
    }
    assert!(left.is_empty(), "\n{left}");
}
