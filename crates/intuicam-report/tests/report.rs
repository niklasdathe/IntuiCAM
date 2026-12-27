//! The measurement report.
//!
//! References:
//! - ISO 14253-1:2017 §5.2–5.4 (decisions), ISO 14405-1 (two-point size), ISO 2768-1
//!   Table 1 class m, DIN EN ISO 286-2:2019-09 Table 22 (Ø20 h6: 0/−13 µm),
//! - the errors put into IntuiSCAN's simulation (`tests/reference/scan`),
//! - the contents ISO/IEC 17025:2017 §7.8.2.1 and ISO 7200:2004 Tables 1–3 require,
//! - Poppler (`pdftotext`, `pdfinfo`) as the independent reader of the PDF.

use std::process::Command;

use intuicam_cam::samples::{collar_shaft_mesh, threaded_sleeve_mesh};
use intuicam_project::scan::{MeasuredProfile, Sample};
use intuicam_project::{Decision, FitRequest, Job, Settings, ThreadRequest};
use intuicam_report::{HandMeasurement, Header, Kind, Report, ReportError};
use intuicam_tooling::MetricThread;
use intuicam_words::Language;

const SIMULATED: &str = include_str!("../../../tests/reference/scan/collar_shaft_profile.json");

fn collar_shaft() -> Job {
    let mut job = Job::new(Settings::default());
    job.set_part("collar shaft", collar_shaft_mesh());
    job.settings.fits = vec![FitRequest::parse("Ø20 h6").unwrap()];
    job
}

const GEOMETRY_SCAN: &str =
    include_str!("../../../tests/reference/scan/collar_shaft_gdt_profile.json");

/// The collar shaft with geometrical tolerances in its model.
fn gdt_shaft() -> Job {
    let step = include_bytes!("../../../tests/reference/step/collar_shaft_gdt_occt.step");
    let m = intuicam_io::read_model("collar.step", step).unwrap();
    let mut job = Job::new(Settings::default());
    job.set_part_with_faces("collar", m.merged(), m.faces);
    job.set_gdt(m.gdt);
    job
}

fn hand(characteristic: usize, nominal: f64, readings: &[f64]) -> HandMeasurement {
    HandMeasurement {
        characteristic,
        nominal,
        readings: readings.to_vec(),
        uncertainty: 0.03,
        gauge_passed: None,
        instrument: "caliper 7".into(),
    }
}

/// A scan of the collar shaft in the middle of every tolerance.
fn good_scan() -> MeasuredProfile {
    let mut p = MeasuredProfile::from_json(SIMULATED).unwrap();
    p.source = Some("capture".into());
    p.samples = (0..600)
        .map(|i| {
            let z = -0.1 * f64::from(i) - 0.05;
            let r = match z {
                z if z > -21.0 => 9.997,
                z if z > -24.0 => 8.5,
                z if z > -30.0 => 9.997,
                _ => 15.0,
            };
            Sample {
                z: Some(z),
                r_mean: Some(r),
                r_min: Some(r - 0.0005),
                r_max: Some(r + 0.0005),
                runout: Some(0.001),
                n: 100,
                u95_um: Some(2.0),
                ..Sample::default()
            }
        })
        .collect();
    p.dz = Some(0.1);
    p
}

#[test]
fn every_characteristic_is_listed_and_none_is_claimed_unmeasured() {
    let scan = MeasuredProfile::from_json(SIMULATED).unwrap();
    let r = Report::new(&mut collar_shaft(), &scan, Header::default(), &[]).unwrap();
    use Decision::{Conform, Indeterminate, NonConform, Unmeasured};
    let expected = [
        ("Ø12 ±0.2", Unmeasured), // a bore: out of the scanner's sight
        ("Ø20 h6", NonConform),   // made 12 µm too large
        ("Ø17 ±0.2", Conform),
        ("Ø20 h6", Indeterminate), // inside, but only bounded with its run-out
        ("Ø30 ±0.2", Conform),
        ("10 ±0.2", Unmeasured),
        ("21 ±0.2", Unmeasured),
        ("24 ±0.2", Unmeasured),
        ("30 ±0.2", Unmeasured),
        ("60 ±0.3", Unmeasured),
        ("Ra 1.6", Unmeasured),
    ];
    let is: Vec<_> = r
        .items
        .iter()
        .map(|i| (i.label.as_str(), i.decision))
        .collect();
    assert_eq!(is, expected);
    for (n, i) in r.items.iter().enumerate() {
        assert_eq!(i.no, n + 1);
        assert_eq!(i.value.is_some(), i.decision != Unmeasured, "{i:?}");
    }
    assert_eq!(r.decision(), NonConform);
    // the file says that it was simulated; one that does not is not taken for a measurement
    assert_eq!(r.simulated, Some(true));
    let unknown = MeasuredProfile {
        source: None,
        ..scan
    };
    let r = Report::new(&mut collar_shaft(), &unknown, Header::default(), &[]).unwrap();
    assert_eq!(r.simulated, None);
}

#[test]
fn a_part_conforms_only_when_everything_was_measured() {
    let scan = good_scan();
    let mut all = vec![
        hand(1, 12.0, &[12.05, 12.06]),
        hand(6, 10.0, &[10.0]),
        hand(7, 21.0, &[21.1]),
        hand(8, 24.0, &[24.1]),
        hand(9, 30.0, &[30.0]),
        hand(10, 60.0, &[59.9]),
    ];
    let mut job = collar_shaft();
    let mut decide = |m: &[HandMeasurement]| {
        Report::new(&mut job, &scan, Header::default(), m)
            .unwrap()
            .decision()
    };
    assert_eq!(decide(&all), Decision::Unmeasured);
    let mut ra = hand(11, 1.6, &[1.2]);
    ra.uncertainty = 0.1;
    all.push(ra);
    assert_eq!(decide(&all), Decision::Conform);
    // 30.2 − 0.03 = 30.17 is the last value proved inside
    all[4].readings = vec![30.0, 30.18];
    assert_eq!(decide(&all), Decision::Indeterminate);
    // 30.2 + 0.03 = 30.23 is the last value not proved outside
    all[4].readings = vec![30.0, 30.24];
    assert_eq!(decide(&all), Decision::NonConform);
    all[4].readings = vec![30.0];
    // a roughness has no lower limit
    all[6].readings = vec![0.05];
    assert_eq!(decide(&all), Decision::Conform);
}

#[test]
fn a_hand_measurement_that_does_not_fit_is_refused() {
    let scan = good_scan();
    let mut job = collar_shaft();
    let mut with = |m: &[HandMeasurement]| Report::new(&mut job, &scan, Header::default(), m);
    let err = |r: Result<Report, ReportError>| r.unwrap_err();
    assert!(matches!(
        err(with(&[hand(0, 12.0, &[12.0])])),
        ReportError::NoSuchCharacteristic(0)
    ));
    assert!(matches!(
        err(with(&[hand(12, 12.0, &[12.0])])),
        ReportError::NoSuchCharacteristic(12)
    ));
    assert!(matches!(
        err(with(&[hand(6, 12.0, &[12.0])])),
        ReportError::OtherNominal { no: 6, .. }
    ));
    let twice = [hand(6, 10.0, &[10.0]), hand(6, 10.0, &[10.0])];
    assert!(matches!(err(with(&twice)), ReportError::Twice(6)));
    for broken in [
        hand(6, 10.0, &[]),
        hand(6, 10.0, &[f64::NAN]),
        HandMeasurement {
            uncertainty: 0.0,
            ..hand(6, 10.0, &[10.0])
        },
        HandMeasurement {
            instrument: " ".into(),
            ..hand(6, 10.0, &[10.0])
        },
    ] {
        assert!(matches!(err(with(&[broken])), ReportError::Incomplete(6)));
    }
    // a second opinion on a scanned diameter leaves the scan's result on the line
    let r = with(&[hand(2, 20.0, &[19.9])]).unwrap();
    assert_eq!(r.items[1].decision, Decision::NonConform);
    assert!(
        r.items[1]
            .method
            .contains("replaces the scan (19.9940, conforms)"),
        "{:?}",
        r.items[1]
    );
}

// Reference: ISO 965-1: a thread is accepted by its gauges, not by a diameter.
#[test]
fn a_thread_needs_its_gauges() {
    let mut job = Job::new(Settings::default());
    job.set_part("threaded sleeve", threaded_sleeve_mesh());
    job.settings.threads = vec![ThreadRequest {
        thread: MetricThread::parse("M24x1.5-6H", true).unwrap(),
        length: None,
    }];
    let scan = good_scan();
    let r = Report::new(&mut job, &scan, Header::default(), &[]).unwrap();
    let t = r.items.iter().find(|i| i.kind == Kind::Thread).unwrap();
    assert_eq!(t.decision, Decision::Unmeasured);
    // the tapped bore is not a size of its own
    assert!(!r.items.iter().any(|i| i.label.contains("22.376")));
    let mut m = hand(t.no, 24.0, &[]);
    m.gauge_passed = Some(true);
    let decide = |job: &mut Job, m: &HandMeasurement| {
        Report::new(job, &scan, Header::default(), std::slice::from_ref(m))
            .map(|r| r.items[t.no - 1].decision)
    };
    assert_eq!(decide(&mut job, &m).unwrap(), Decision::Conform);
    m.gauge_passed = Some(false);
    assert_eq!(decide(&mut job, &m).unwrap(), Decision::NonConform);
    m.gauge_passed = None;
    assert!(matches!(
        decide(&mut job, &m),
        Err(ReportError::NeedsGauge(_))
    ));
}

/// The output of a Poppler tool on `pdf`. `None` where Poppler is not installed; the Linux
/// CI installs it.
fn poppler(tool: &str, name: &str, pdf: &[u8]) -> Option<String> {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, pdf).unwrap();
    let mut c = Command::new(tool);
    if tool == "pdftotext" {
        c.args(["-layout", "-enc", "UTF-8"]).arg(&path).arg("-");
    } else {
        c.arg(&path);
    }
    let Ok(out) = c.output() else {
        assert!(
            !(cfg!(target_os = "linux") && std::env::var_os("CI").is_some()),
            "{tool} is missing in CI"
        );
        eprintln!("skipped: {tool} is not installed");
        return None;
    };
    assert!(out.status.success(), "{out:?}");
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8(out.stdout).unwrap())
}

#[test]
fn the_pdf_says_what_the_standards_ask_for() {
    let scan = MeasuredProfile::from_json(SIMULATED).unwrap();
    let header = Header {
        number: "MR-0001".into(),
        issued: "2026-12-21".into(),
        measured_on: "2026-12-20".into(),
        owner: "Workshop, Street 1".into(),
        customer: "Łukasz Müller".into(),
        serial: "SN-7".into(),
        creator: "C. Reator".into(),
        approved_by: "A. Pprover".into(),
        simulated: true,
        ..Header::default()
    };
    let r = Report::new(&mut collar_shaft(), &scan, header, &[]).unwrap();
    assert_eq!(r.missing(), ["serial number of the scanner"]);
    let pdf = r.to_pdf();
    let Some(info) = poppler("pdfinfo", "report.pdf", &pdf) else {
        return;
    };
    assert!(info.contains("(A4)"), "{info}");
    assert!(info.contains("MR-0001"), "{info}");
    let text = poppler("pdftotext", "report.pdf", &pdf).unwrap();
    let pages: Vec<&str> = text
        .split('\u{c}')
        .filter(|p| !p.trim().is_empty())
        .collect();
    for (n, p) in pages.iter().enumerate() {
        // ISO 7200: the mandatory fields on every sheet
        for s in [
            "Workshop, Street 1",
            "MR-0001",
            "2026-12-21",
            "C. Reator",
            "A. Pprover",
            "collar shaft",
        ] {
            assert!(p.contains(s), "{s} is not on page {}", n + 1);
        }
        let packed: String = p.split_whitespace().collect();
        assert!(packed.contains(&format!("{}/{}", n + 1, pages.len())));
        assert!(p.contains("SIMULATED DATA"));
    }
    // ISO/IEC 17025 §7.8.2.1, §7.8.6
    for s in [
        "Measurement report",
        "Łukasz Müller",
        "SN-7",
        "2026-12-20",
        "The part does not conform",
        "ISO 14253-1:2017",
        "relate only to the part",
        "End of report MR-0001",
    ] {
        assert!(text.contains(s), "{s}");
    }
    // DIN EN ISO 129-1:2022 §4.1.1: the decimal sign is a comma
    for i in &r.items {
        let label = i.label.replace('.', ",");
        assert!(text.contains(&label), "{label}");
    }
    assert!(
        text.contains("20,0117") && text.contains("19,9870") && !text.contains("20.0117"),
        "{text}"
    );
}

// Reference: Poppler reads the title block back: the lettering (a font of stroked lines) and
// words with a letter it lacks, which are in Roboto.
// Reference: ISO 7200:2004 Table 3 asks for the language code of ISO 639; Poppler reads the
// words. English is told by its commonest function words. The German wording is ours.
#[test]
fn the_german_report_has_no_english_in_it() {
    for (mut job, scan) in [
        (
            collar_shaft(),
            MeasuredProfile::from_json(SIMULATED).unwrap(),
        ),
        (
            gdt_shaft(),
            MeasuredProfile::from_json(GEOMETRY_SCAN).unwrap(),
        ),
    ] {
        let r = Report::new(&mut job, &scan, Header::default(), &[]).unwrap();
        let pdf = r.to_pdf_in(Language::German);
        if let Some(dir) = std::env::var_os("INTUICAM_REPORT_DIR") {
            let name = format!("{}.pdf", r.part.replace(' ', "-"));
            std::fs::write(std::path::Path::new(&dir).join(name), &pdf).unwrap();
        }
        let Some(text) = poppler("pdftotext", "german.pdf", &pdf) else {
            return;
        };
        for s in ["Messbericht", "nicht angegeben", "Entscheidungsregel"] {
            assert!(text.contains(s), "{s}");
        }
        // the scanner's own warning is a quotation from its file
        for line in text.lines().filter(|l| !l.contains("Der Scanner warnt")) {
            let word = |w: &str| ["the", "of", "and", "is", "not", "to", "by", "with"].contains(&w);
            assert!(
                !line.split(|c: char| !c.is_alphanumeric()).any(word),
                "{line}"
            );
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        assert!(words.contains(&"de"), "language code");
    }
}

#[test]
fn the_title_block_is_lettered_and_can_be_searched() {
    let header = Header {
        owner: "Müller & Söhne, Straße 5, 12345 Beispielstadt".into(),
        creator: "Łukasz Čapek".into(),
        ..Header::default()
    };
    let r = Report::new(&mut collar_shaft(), &good_scan(), header, &[]).unwrap();
    let pdf = r.to_pdf();
    let Some(fonts) = poppler("pdffonts", "lettering.pdf", &pdf) else {
        return;
    };
    assert!(fonts.contains("Type 3"), "{fonts}");
    let text = poppler("pdftotext", "lettering.pdf", &pdf).unwrap();
    // only the title block names the owner and the creator
    for s in [
        "Müller & Söhne, Straße 5, 12345 Beispielstadt",
        "Łukasz Čapek",
    ] {
        assert_eq!(
            text.matches(s).count(),
            text.matches('\u{c}').count(),
            "{text}"
        );
    }
}

// A simulated scan is marked by its file alone, a real one is not marked.
#[test]
fn simulated_data_is_marked() {
    let mut scan = good_scan();
    let mut job = collar_shaft();
    let mut simulated = |scan: &MeasuredProfile| {
        Report::new(&mut job, scan, Header::default(), &[])
            .unwrap()
            .simulated
    };
    assert_eq!(simulated(&scan), Some(false));
    scan.source = Some("sim".into());
    assert_eq!(simulated(&scan), Some(true));
}

// Regression test: many sizes, an empty scan and long texts neither panic nor lose a line.
#[test]
fn a_long_report_keeps_every_line() {
    use intuicam_geom::Zr;
    let mut section = vec![Zr::new(-150.0, 0.0)];
    for i in 0..30 {
        let r = 10.0 + f64::from((i * 7) % 11);
        section.push(Zr::new(-150.0 + 5.0 * f64::from(i), r));
        section.push(Zr::new(-145.0 + 5.0 * f64::from(i), r));
    }
    section.push(Zr::new(0.0, 0.0));
    let frame = intuicam_geom::Frame::from_z(
        intuicam_geom::DVec3::ZERO,
        intuicam_geom::DVec3::Z,
        intuicam_geom::DVec3::X,
    );
    let mut job = Job::new(Settings::default());
    job.set_part(
        "thirty steps",
        intuicam_geom::mesh::revolve(&section, 160, &frame),
    );
    let mut scan = good_scan();
    scan.samples.clear();
    let header = Header {
        remarks: "word ".repeat(600) + &"x".repeat(900),
        ..Header::default()
    };
    let r = Report::new(&mut job, &scan, header, &[]).unwrap();
    assert_eq!(r.decision(), Decision::Unmeasured);
    let sizes = r.items.iter().filter(|i| i.kind == Kind::Diameter).count();
    assert!(sizes >= 20, "{sizes}");
    if let Some(text) = poppler("pdftotext", "long.pdf", &r.to_pdf()) {
        assert_eq!(text.matches("not measured:").count(), r.items.len());
        assert_eq!(text.matches("word").count(), 600);
        assert!(text.contains("End of report"));
    }
}

// Reference: the tolerances write_gdt.py put into the STEP file, and the errors
// scan_collar_shaft_gdt.py put into the simulated part: Ø20 front 5 µm off the axis of
// datum A (coaxiality 10 µm of 8 allowed). A hand measurement (DIN EN ISO 14253-1) can
// fill in what the scanner does not see.
#[test]
fn geometrical_tolerances_of_the_model_are_reported() {
    let mut job = gdt_shaft();
    let scan = MeasuredProfile::from_json(GEOMETRY_SCAN).unwrap();
    let r = Report::new(&mut job, &scan, Header::default(), &[]).unwrap();
    let geometry: Vec<_> = r
        .items
        .iter()
        .filter(|i| i.kind == Kind::Geometry)
        .collect();
    use Decision::{Conform, Indeterminate, NonConform, Unmeasured};
    let is: Vec<_> = geometry
        .iter()
        .map(|i| (i.label.as_str(), i.limits, i.decision))
        .collect();
    let expected = [
        ("cylindricity 0.01", 0.01, Indeterminate),
        ("circular run-out 0.02 A", 0.02, Conform),
        ("coaxiality Ø0.008 A", 0.008, NonConform),
        ("roundness 0.008", 0.008, Conform),
        ("total run-out 0.01 A", 0.01, Indeterminate),
        ("perpendicularity 0.02 A", 0.02, Unmeasured),
        ("coaxiality Ø0.02 A", 0.02, Unmeasured),
    ]
    .map(|(l, v, d)| (l, [None, Some(v)], d));
    assert_eq!(is, expected);
    assert_eq!(r.decision(), NonConform);
    // datum A is the Ø30
    let datums: Vec<_> = r
        .items
        .iter()
        .filter_map(|i| Some((i.label.as_str(), i.datum.as_deref()?)))
        .collect();
    assert_eq!(datums, [("Ø30 ±0.2", "A")]);

    // the shoulder's perpendicularity, measured on a plate
    let no = geometry[5].no;
    let by_hand = Report::new(
        &mut job,
        &scan,
        Header::default(),
        &[HandMeasurement {
            uncertainty: 0.004,
            ..hand(no, 0.02, &[0.006])
        }],
    )
    .unwrap();
    assert_eq!(by_hand.items[no - 1].decision, Conform);

    let Some(text) = poppler("pdftotext", "geometry.pdf", &r.to_pdf()) else {
        return;
    };
    for s in [
        "coaxiality",
        "Ø0,008",
        "≤ 0,0150",
        "A is the cylinder Ø30 from 30 to 60 mm",
        "straightness of the Z slide",
    ] {
        assert!(text.contains(s), "{s}: {text}");
    }
}

/// Reference: IntuiSCAN `docs/formats/edges-v1.md`, Faces (the uncertainty of a length), and the
/// lengths put into IntuiSCAN's simulation (`tests/reference/scan/scan_collar_shaft_faces.py`),
/// which its runtime did not see; ISO 2768-1 Table 1 class m; ISO 14253-1:2017 §5.2–5.4 (#661).
#[test]
fn lengths_between_scanned_faces_are_judged() {
    let text = include_str!("../../../tests/reference/scan/collar_shaft_faces_profile.json");
    let mut scan = MeasuredProfile::from_json(text).unwrap();
    // the two ends, the collar and the groove as made; the chamfers are no faces (#718)
    let made = [
        (0.0, 15.0),
        (15.0, 9.9965),
        (9.9965, 8.485),
        (8.485, 10.006),
        (10.006, 0.0),
    ];
    assert_eq!(scan.faces.len(), made.len());
    for (f, (before, after)) in scan.faces.iter().zip(made) {
        let off = (f.r_before - before).abs().max((f.r_after - after).abs());
        assert!(off < 0.004, "{f:?}"); // the run-out put in
    }
    let mut job = collar_shaft();
    let r = Report::new(&mut job, &scan, Header::default(), &[]).unwrap();
    let lengths: Vec<_> = (r.items.iter())
        .filter(|i| i.kind == intuicam_report::Kind::Length)
        .collect();
    let made = [
        ("10 ±0.2", None, Decision::Unmeasured), // the bore's end: out of the scanner's sight
        ("21 ±0.2", Some(21.05), Decision::Conform),
        ("24 ±0.2", Some(24.05), Decision::Conform),
        ("30 ±0.2", Some(30.05), Decision::Conform),
        ("60 ±0.3", Some(60.45), Decision::NonConform),
    ];
    assert_eq!(lengths.len(), made.len());
    for (is, (label, length, decision)) in lengths.iter().zip(made) {
        assert_eq!(
            (is.label.as_str(), is.decision),
            (label, decision),
            "{is:?}"
        );
        assert_eq!(is.value.is_some(), length.is_some());
        if let (Some(v), Some(l)) = (&is.value, length) {
            assert!((v.mean - l).abs() <= v.uncertainty, "{is:?} for {l}");
            // the document gives about 0.074 mm for short lengths
            assert!(v.uncertainty > 0.07 && v.uncertainty < 0.08, "{is:?}");
            assert!(is.method.contains("a beam out of square"), "{}", is.method);
        }
    }

    // a file from before does not say how well it knows Z
    scan.axial = None;
    let r = Report::new(&mut job, &scan, Header::default(), &[]).unwrap();
    let mut lengths = r
        .items
        .iter()
        .filter(|i| i.kind == intuicam_report::Kind::Length);
    assert!(lengths.all(|i| i.decision == Decision::Unmeasured));
}
