//! Every robustness case ends in a clear error or a clean program, and the inputs that
//! cannot be turned as drawn are refused or flagged.
//!
//! Reference: no standard covers this; the classes of input are those an ISO 10303-21
//! reader and a turning analysis must refuse (see `intuicam_bench::robust`).

use std::time::Duration;

use intuicam_bench::robust::{mutated_cases, robust_cases, run_robust};

#[test]
fn every_case_ends_cleanly() {
    let mut cases = robust_cases();
    cases.extend(mutated_cases(184, 40));
    let mut bad = Vec::new();
    for c in cases {
        let r = run_robust(c, "generic-25mm", Duration::from_secs(600));
        if !r.problems.is_empty() {
            bad.push(format!("{}: {:?} {:?}", r.name, r.problems, r.outcome));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
