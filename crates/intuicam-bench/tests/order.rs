//! The order of work against programs people wrote (issue #184, P6): the reference jobs of
//! `tests/reference/order/jobs.json`, their sources named there and in its `SOURCE.md`.

use intuicam_bench::order::Verdict;
use intuicam_bench::reference_jobs::ReferenceJobs;

// Reference: eleven process plans published by CIMCO, Siemens, IHK/PAL, LS-Software, Makina
// Egitimi and the University of Wisconsin. A rule that a published plan breaks is no rule
// of the trade, whatever a handbook says.
#[test]
fn no_published_order_breaks_a_rule() {
    let jobs = ReferenceJobs::builtin().jobs;
    assert_eq!(jobs.len(), 11);
    for j in &jobs {
        assert!(
            !j.source.is_empty() && j.url.starts_with("http"),
            "{}",
            j.id
        );
        let mut applied = 0;
        for (rule, v) in j.verdicts() {
            assert!(!matches!(v, Verdict::Broken(_)), "{}: {rule:?} {v:?}", j.id);
            applied += usize::from(matches!(v, Verdict::Followed));
        }
        assert!(applied > 0, "{}: no rule says anything about it", j.id);
    }
}

// Reference: the published order of each job. Pairs the planner has the other way round
// are listed with the job and their reason; a new one fails, and so does a listed one that
// has gone.
#[test]
fn the_planner_orders_the_work_as_the_published_programs_do() {
    let mut compared = 0;
    for j in ReferenceJobs::builtin().jobs {
        let Some(c) = j.compare() else { continue };
        let c = c.unwrap_or_else(|e| panic!("{}: {e}", j.id));
        compared += 1;
        assert!(j.differs.iter().all(|d| !d.why.is_empty()), "{}", j.id);
        let mut listed: Vec<_> = j.differs.iter().map(|d| (d.first, d.then)).collect();
        let mut found = c.swapped.clone();
        listed.sort_unstable_by_key(|p| format!("{p:?}"));
        found.sort_unstable_by_key(|p| format!("{p:?}"));
        assert_eq!(found, listed, "{}: τ {:.2}", j.id, c.tau);
        assert_eq!(c.tau < 1.0, !listed.is_empty(), "{}", j.id);
    }
    assert_eq!(compared, 5);
}
