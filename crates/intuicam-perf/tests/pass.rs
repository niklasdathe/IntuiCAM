//! One pass of a sample under the recorder names every stage of the methodology.
//!
//! Reference: none outside the code (the span names are this repository's own,
//! docs/perf/methodology.md); a regression test that the instrumentation stays wired.

use intuicam_perf::corpus::{self, Input};
use intuicam_perf::pass;
use intuicam_perf::recorder::Recorder;

#[test]
fn a_sample_pass_records_every_stage() {
    let case = corpus::generated()
        .into_iter()
        .find(|c| c.name == "samples/collar_shaft")
        .expect("sample in the corpus");
    let r = Recorder::new();
    let (_, outcome) = r.record(|| pass::run(&case.name, &case.input));
    assert_eq!(outcome.error, None);
    assert!(outcome.operations > 0 && outcome.program_lines > 0);
    let t = r.totals();
    for path in [
        "analysis",
        "plan",
        "plan/simulate",
        "post",
        "readback",
        "readback/nc.read",
        "readback/simulate",
    ] {
        assert!(t.contains_key(path), "no span {path}: {:?}", t.keys());
    }
}

#[test]
fn a_step_pass_records_the_reader_stages() {
    let text = intuicam_io::revolved_section_step(&corpus::grooved_shaft_section(1), "g1", "test")
        .expect("STEP written");
    let r = Recorder::new();
    let (_, outcome) = r.record(|| pass::run("g1", &Input::Step(text)));
    assert_eq!(outcome.error, None);
    let t = r.totals();
    for path in [
        "step.parse",
        "step.brep",
        "step.tessellate",
        "step.faces",
        "analysis",
    ] {
        assert!(t.contains_key(path), "no span {path}: {:?}", t.keys());
    }
}
