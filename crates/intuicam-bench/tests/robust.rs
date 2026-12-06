//! Every robustness case ends in a clear error or a clean program, and the inputs that
//! cannot be turned as drawn are refused or flagged.
//!
//! Reference: no standard covers this; the classes of input are those an ISO 10303-21
//! reader and a turning analysis must refuse (see `intuicam_bench::robust`).

use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use intuicam_bench::robust::{mutated_cases, robust_cases, run_robust};

#[test]
fn every_case_ends_cleanly() {
    let mut cases = robust_cases();
    cases.extend(mutated_cases(184, 40));
    let total = cases.len().max(1);
    let workers = thread::available_parallelism()
        .map_or(2, usize::from)
        .min(total);
    let queue = Mutex::new(cases.into_iter().enumerate());
    let mut indexed_bad: Vec<(usize, String)> = thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let next = queue.lock().expect("robust queue mutex poisoned").next();
                        let Some((idx, c)) = next else {
                            break;
                        };
                        let r = run_robust(c, "generic-25mm", Duration::from_secs(600));
                        if !r.problems.is_empty() {
                            local.push((
                                idx,
                                format!("{}: {:?} {:?}", r.name, r.problems, r.outcome),
                            ));
                        }
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("robust worker panicked"))
            .collect()
    });
    indexed_bad.sort_by_key(|(idx, _)| *idx);
    let bad: Vec<_> = indexed_bad.into_iter().map(|(_, msg)| msg).collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
