//! Whether a program of a job may start.

mod common;

use intui_model::{Block, Does, Extensions, Finding, FoundBy, Gate, Job, Severity};

const PROGRAM: &[u8] = b"%\nO1000 (TEST)\nG7 G18 G21 G40 G80 G90\nM30\n%\n";

/// Example 1 of `docs/format`, its first program being [`PROGRAM`] with `findings`.
fn job(findings: Vec<Finding>) -> Job {
    let example = common::example("1-collar-shaft");
    let mut job = Job::read(example.kept[0].to_string().as_bytes()).unwrap();
    job.findings.clear();
    let p = &mut job.setups[0].programs[0];
    p.file = "test.ngc".into();
    p.sha256 = intui_model::Digest::of(PROGRAM);
    p.findings = findings;
    job
}

fn finding(severity: Severity) -> Finding {
    Finding {
        source: FoundBy::Readback,
        severity,
        message: format!("{} finding", severity.label()),
        action: None,
        surfaces: Vec::new(),
        steps: Vec::new(),
        extensions: Extensions::new(),
    }
}

// Reference: IntuiCAM's release gate (`intuicam_project::release`, roadmap phase 1): only a
// critical finding blocks; quality and incomplete findings do not (ISO 12100: the hazard is
// dealt with before use; the others are quality matters).
#[test]
fn only_critical_findings_block() {
    let gate = |j: &Job| j.gate("test.ngc", PROGRAM).unwrap();
    for s in [Severity::Info, Severity::Quality, Severity::Incomplete] {
        let j = job(vec![finding(Severity::Info), finding(s)]);
        assert_eq!(gate(&j), Gate::Clear(Some(s)));
    }
    let mut clean = job(vec![]);
    assert_eq!(gate(&clean), Gate::Clear(None));
    assert!(clean.gate("other.ngc", PROGRAM).is_none());
    let j = job(vec![
        finding(Severity::Quality),
        finding(Severity::Critical),
    ]);
    let blocked = Gate::Blocked(vec![Block::Critical(vec![finding(Severity::Critical)])]);
    assert_eq!(gate(&j), blocked);
    // one of the job as a whole blocks every program
    clean.findings = vec![finding(Severity::Critical)];
    assert_eq!(gate(&clean), blocked);
}

// Reference: FIPS 180-4 (a one-byte change gives a different digest); the findings belong to
// the bytes that were checked, so a changed file is blocked even with no finding.
#[test]
fn a_changed_program_is_blocked() {
    let mut edited = PROGRAM.to_vec();
    edited[10] = b'2';
    match job(vec![]).gate("test.ngc", &edited) {
        Some(Gate::Blocked(b)) => assert!(matches!(&b[..], [Block::Changed { .. }])),
        g => panic!("{g:?}"),
    }
}

// Reference: none outside; a part has to be turned before it is parted off.
#[test]
fn parting_off_comes_after_turning() {
    let mut j = job(vec![]);
    let programs = &mut j.setups[0].programs;
    let mut off = programs[0].clone();
    programs.truncate(1);
    programs[0].does = Some(Does::Turning);
    (off.file, off.does) = ("off.ngc".into(), Some(Does::PartingOff));
    programs.push(off);
    assert_eq!(j.runs_after("off.ngc").unwrap().file, "test.ngc");
    assert_eq!(j.parted_off_by("test.ngc").unwrap().file, "off.ngc");
    assert!(j.runs_after("test.ngc").is_none() && j.parted_off_by("off.ngc").is_none());
}
