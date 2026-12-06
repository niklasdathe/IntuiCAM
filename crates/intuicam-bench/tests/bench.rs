//! A fixed range of bench parts, every check of every part passing: the ground truth
//! of each check is named in `intuicam_bench::case` (Pappus volume, the constructed
//! section and ISO 14649-12 features, the closed-form corner leftover). The range is
//! the first seeds, taken as they come, half of them moved off the world axes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use intuicam_bench::{run_case, BenchReport, CaseOptions};

#[test]
fn every_part_of_the_fixed_range_passes() {
    let opts = CaseOptions::default();
    let total = 60usize;
    let workers = thread::available_parallelism()
        .map_or(2, usize::from)
        .min(total);
    let next = AtomicUsize::new(0);
    let mut seeded: Vec<(usize, _)> = thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let worker_opts = CaseOptions::default();
                    let mut local = Vec::new();
                    loop {
                        let seed = next.fetch_add(1, Ordering::Relaxed);
                        if seed >= total {
                            break;
                        }
                        local.push((
                            seed,
                            run_case(u64::try_from(seed).expect("seed fits in u64"), &worker_opts)
                                .report,
                        ));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("bench worker panicked"))
            .collect()
    });
    seeded.sort_by_key(|(seed, _)| *seed);
    let cases: Vec<_> = seeded.into_iter().map(|(_, report)| report).collect();
    let report = BenchReport::new(opts, cases);
    assert_eq!(
        report.passed(),
        report.cases.len(),
        "{}",
        report.text(report.cases.len())
    );
}
