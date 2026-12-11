//! The corpus ratchet: the CI profiles of `tests/reference/bench/corpus.json` (generic
//! library, Paulimot library, unmakeable parts, threaded parts among them), every check
//! of every case compared with its outside reference (named in
//! `intuicam_bench::case`, `::threads` and `::unmakeable`: Pappus volume, the constructed
//! section and ISO 14649-12 features, the closed-form corner leftover, ISO 261 pitch).
//!
//! A case that fails a check that is not a listed known failure fails the test; so does
//! a listed known failure that now passes (remove it from the list: the list only
//! shrinks).

use intuicam_bench::corpus::{run_profile, Corpus};

#[test]
fn the_ci_profiles_pass_except_for_their_known_failures() {
    let corpus = Corpus::builtin();
    let ci: Vec<_> = corpus.profiles.iter().filter(|p| p.ci).collect();
    assert!(ci.len() >= 3, "the manifest needs its CI profiles");
    let mut problems = String::new();
    let mut threaded = 0;
    for p in ci {
        let r = run_profile(p);
        threaded += r
            .report
            .cases
            .iter()
            .filter(|c| c.part.contains("thread M"))
            .count();
        if !r.ok() {
            problems += &r.text(0);
        }
    }
    assert!(problems.is_empty(), "\n{problems}");
    assert!(
        threaded >= 5,
        "only {threaded} threaded parts in the CI profiles"
    );
}
