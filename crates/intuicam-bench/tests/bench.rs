//! A fixed range of bench parts, every check of every part passing: the ground truth
//! of each check is named in `intuicam_bench::case` (Pappus volume, the constructed
//! section and ISO 14649-12 features, the closed-form corner leftover). The range is
//! the first seeds, taken as they come, half of them moved off the world axes.

use intuicam_bench::{run_case, BenchReport, CaseOptions};

#[test]
fn every_part_of_the_fixed_range_passes() {
    let opts = CaseOptions::default();
    let cases: Vec<_> = (0..60).map(|s| run_case(s, &opts).report).collect();
    let report = BenchReport::new(opts, cases);
    assert_eq!(
        report.passed(),
        report.cases.len(),
        "{}",
        report.text(report.cases.len())
    );
}
