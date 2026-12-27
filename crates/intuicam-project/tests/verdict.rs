//! One line says whether the part can be made, and each finding has a plain sentence (#671).
//!
//! No outside reference: the wording is ours; a regression test. What the parts themselves
//! have wrong is known from elsewhere: `k5` is finer than turning holds, and the pin is far
//! longer than the 3 × D of US Army TC 9-524 p. 7-30.

use intuicam_cam::{Finding, Severity};
use intuicam_project::samples::showcase_shaft_settings;
use intuicam_project::verdict::readiness;
use intuicam_project::Job;

fn shaft() -> Job {
    let path = "/../../assets/models/showcase_shaft.step";
    let bytes = std::fs::read(format!("{}{path}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let m = intuicam_io::read_model("shaft.step", &bytes).unwrap();
    let mut job = Job::new(showcase_shaft_settings());
    job.set_part_with_faces("shaft", m.merged(), m.faces.clone());
    job
}

/// The sample's findings come as plain sentences, none in the planner's own words, and the
/// planner's words are kept behind them.
#[test]
fn the_sample_shaft_has_a_few_things_to_look_at() {
    let r = shaft().readiness().unwrap();
    assert!(r.headline.ends_with("things to look at"), "{r:?}");
    assert!(r.severity < Some(Severity::Critical), "{r:?}");
    for p in &r.points {
        assert!(!p.details.contains(&p.text), "no plain sentence: {p:?}");
    }
}

/// A part that cannot be made says so whatever else there is, the reason first.
#[test]
fn a_critical_finding_is_said_first() {
    let sharp = "2 sharp edge(s) of the back face are left as parted off: break them";
    let slips = "workholding: the part slips or tips in the jaws: a 900 N cut";
    let r = readiness(&[
        Finding::quality(sharp),
        Finding::critical(slips),
        Finding::quality(sharp),
    ]);
    assert_eq!(r.headline, "Cannot be made yet");
    assert_eq!(r.points[0].text, "The part would move in the chuck");
    assert_eq!(r.points[0].details, [slips]);
    // the same thing twice is one point
    assert_eq!(r.points.len(), 2, "{r:?}");
}

/// Notes, and a program that agrees with the plan within its own tolerance, ask for nothing;
/// a finding without a plain sentence is shown as it is, never dropped.
#[test]
fn what_asks_for_nothing_leaves_the_part_ready() {
    let within = "posted program: 0.0100 mm² cut from the part, up to 0.0020 mm deep, \
                  within the post's 0.003 mm tolerance";
    let r = readiness(&[Finding::info("a note"), Finding::quality(within)]);
    assert_eq!((r.headline.as_str(), r.severity), ("Ready to make", None));
    let r = readiness(&[Finding::quality("something new")]);
    assert_eq!(r.headline, "One thing to look at");
    assert_eq!(r.points[0].text, "something new");
}
