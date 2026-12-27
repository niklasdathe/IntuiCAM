//! The job manifest: hashing, the gate and the file format.

use intuicam_job::{
    sha256_hex, Block, Finding, Gate, Manifest, ManifestError, ProgramFile, Setup, Severity,
    Source, Step, Tool, VERSION,
};

// Reference: FIPS 180-2 Appendix B.1 and B.2 (NIST's SHA-256 examples, repeated in the
// NIST CSRC "Examples with intermediate values"), and the digest of the empty message
// listed there.
#[test]
fn sha256_matches_the_nist_examples() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

const PROGRAM: &[u8] = b"%\nO1000 (TEST)\nG7 G18 G21 G40 G80 G90\nM30\n%\n";

fn setup(findings: Vec<Finding>) -> Setup {
    Setup {
        number: 1,
        step: Step::Whole,
        work_offset: Some("G54".into()),
        program: ProgramFile::new("test.ngc", PROGRAM, "linuxcnc"),
        blank: "bar".into(),
        clamping: None,
        work_mm: Vec::new(),
        tools: vec![Tool {
            number: 1,
            name: "SCLCR 1212H09".into(),
            nose_radius_mm: 0.4,
            orientation: 3,
            outline_mm: Vec::new(),
        }],
        cycle_time_s: 12.0,
        released_unverified: false,
        findings,
    }
}

fn finding(severity: Severity) -> Finding {
    Finding {
        source: Source::Readback,
        severity,
        message: format!("{} finding", severity.label()),
        action: None,
    }
}

// Reference: IntuiCAM's release gate (`intuicam_project::release`, roadmap phase 1):
// only a critical finding blocks; quality and incomplete findings do not (ISO 12100: the
// hazard is dealt with before use; the others are quality matters).
#[test]
fn only_critical_findings_block() {
    let job = Manifest::new("t", "p", "m", "c45");
    for s in [Severity::Info, Severity::Quality, Severity::Incomplete] {
        let st = setup(vec![finding(Severity::Info), finding(s)]);
        assert_eq!(st.gate(PROGRAM, &job.findings), Gate::Clear(Some(s)));
    }
    assert_eq!(setup(vec![]).gate(PROGRAM, &[]), Gate::Clear(None));
    let st = setup(vec![
        finding(Severity::Quality),
        finding(Severity::Critical),
    ]);
    assert_eq!(
        st.gate(PROGRAM, &[]),
        Gate::Blocked(vec![Block::Critical(vec![finding(Severity::Critical)])])
    );
    // a job-wide critical finding (clamping) blocks every setup
    assert!(!setup(vec![])
        .gate(PROGRAM, &[finding(Severity::Critical)])
        .is_clear());
}

// Reference: FIPS 180-4 (a one-byte change gives a different digest); the findings belong
// to the bytes that were checked, so a changed file is blocked even with no finding.
#[test]
fn a_changed_program_is_blocked() {
    let mut edited = PROGRAM.to_vec();
    edited[10] = b'2';
    match setup(vec![]).gate(&edited, &[]) {
        Gate::Blocked(b) => assert!(matches!(&b[..], [Block::Changed { .. }])),
        g => panic!("{g:?}"),
    }
}

// Reference: none outside; a regression test of the file format (JSON, RFC 8259).
#[test]
fn round_trip_and_version_check() {
    let mut m = Manifest::new("IntuiCAM 0.1.0", "flange", "ModuLathe v2", "C45");
    m.setups.push(setup(vec![finding(Severity::Quality)]));
    let text = m.to_json();
    assert_eq!(Manifest::from_json(&text).unwrap(), m);
    assert!(m.gate("test.ngc", PROGRAM).unwrap().is_clear());
    assert!(m.gate("other.ngc", PROGRAM).is_none());

    let newer = text.replace(
        &format!("\"version\": {VERSION}"),
        &format!("\"version\": {}", VERSION + 1),
    );
    assert!(matches!(
        Manifest::from_json(&newer),
        Err(ManifestError::Newer { .. })
    ));
    let other = text.replace("intuicam-job", "something-else");
    assert!(matches!(
        Manifest::from_json(&other),
        Err(ManifestError::Format(_))
    ));
    assert!(matches!(
        Manifest::from_json("{"),
        Err(ManifestError::Json(_))
    ));
}

// Reference: none outside, the format is our own (docs/job-handoff.md): a file from before the
// fields for the clamping and for what to do still reads, and a file without them is written as
// it was.
#[test]
fn files_from_before_the_clamping_numbers_still_read() {
    let mut m = Manifest::new("IntuiCAM 0.1.0", "p", "m", "s");
    m.setups.push(setup(vec![finding(Severity::Quality)]));
    let text = m.to_json();
    for new in ["clamping", "action", "outline_mm", "work_mm"] {
        assert!(!text.contains(new), "{new}");
    }
    assert_eq!(Manifest::from_json(&text).unwrap(), m);
}
