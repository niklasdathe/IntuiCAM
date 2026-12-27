//! Reading IntuiSCAN's measured profile and comparing it with the plan.
//!
//! References:
//! - IntuiSCAN `docs/formats/edges-v1.md`, "profile-v1.json" (the format and its rule that
//!   a sample with any flag set is unreliable),
//! - the shape and errors put into IntuiSCAN's simulation
//!   (`tests/reference/scan/scan_collar_shaft.py`), which its runtime did not see,
//! - ISO 14253-1:2017 §5.2–5.4 (decision rules), DIN EN ISO 286-2:2019-09 Table 22
//!   (Ø20 h6: 0/−13 µm), ISO 2768-1 Table 1 class m,
//! - closed form for the synthetic profiles.

use intuicam_analysis::TurnProfile;
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_geom::Zr;
use intuicam_project::scan::{
    compare, Axial, MeasuredProfile, ProfileError, Sample, Source, Surface, Use,
};
use intuicam_project::{
    Decision, FitRequest, Job, Project, Settings, ThreadRequest, ToleranceSource,
};
use intuicam_tooling::{MetricThread, Quality, ToolKind};

const SIMULATED: &str = include_str!("../../../tests/reference/scan/collar_shaft_profile.json");

fn collar_shaft() -> Job {
    let mut job = Job::new(Settings::default());
    job.set_part("collar shaft", collar_shaft_mesh());
    job.settings.fits = vec![FitRequest::parse("Ø20 h6").unwrap()];
    job
}

fn sample(z: f64, d: f64, u95_um: f64) -> Sample {
    Sample {
        z: Some(z),
        r_mean: Some(d / 2.0),
        r_min: Some(d / 2.0),
        r_max: Some(d / 2.0),
        runout: Some(0.0),
        n: 100,
        u95_um: Some(u95_um),
        ..Sample::default()
    }
}

fn profile(samples: Vec<Sample>) -> MeasuredProfile {
    MeasuredProfile {
        format: "intuiscan-profile-v1".into(),
        units: "mm".into(),
        axes: "ISO 841: z along spindle, r = radius".into(),
        source: Source::Sensor,
        calibration: "test".into(),
        dz: 0.1,
        samples,
        warnings: Vec::new(),
        u95_excludes: Vec::new(),
        surface: None,
        faces: Vec::new(),
        axial: Axial {
            u_per_mm_um: 0.0,
            excludes: Vec::new(),
        },
    }
}

// Reference: edges-v1.md, `source` and `u95_excludes`.
#[test]
fn a_profile_says_what_it_is_and_what_its_uncertainty_leaves_out() {
    let mut p = profile(vec![sample(-10.0, 19.993, 2.0)]);
    let r = collar_shaft().compare_scan(&p).unwrap();
    assert!(!r.simulated() && r.uncertainty_excludes.is_empty());
    p.source = Source::Sim;
    p.u95_excludes = vec!["surface".into()];
    let text = serde_json::to_string(&p).unwrap();
    let r = collar_shaft()
        .compare_scan(&MeasuredProfile::from_json(&text).unwrap())
        .unwrap();
    assert!(r.simulated());
    assert_eq!(r.uncertainty_excludes, ["surface"]);
}

// Reference: edges-v1.md names these keys for every `intuiscan-profile-v1` file. Without one
// of them the scan would be judged on something nobody measured, so it is refused by name.
#[test]
fn a_profile_that_leaves_something_out_is_refused() {
    let good = serde_json::to_value(profile(vec![sample(-10.0, 19.993, 2.0)])).unwrap();
    assert!(MeasuredProfile::from_json(&good.to_string()).is_ok());
    for key in [
        "units",
        "axes",
        "calibration",
        "dz",
        "source",
        "u95_excludes",
        "samples",
        "faces",
        "axial",
        "warnings",
    ] {
        let mut bad = good.clone();
        bad.as_object_mut().unwrap().remove(key).unwrap();
        let e = MeasuredProfile::from_json(&bad.to_string()).unwrap_err();
        assert!(e.to_string().contains(&format!("`{key}`")), "{key}: {e}");
    }
    for (key, value, says) in [
        ("source", "photo".into(), "`photo`"),
        ("dz", serde_json::Value::from(0.0), "dz"),
    ] {
        let mut bad = good.clone();
        bad[key] = value;
        let e = MeasuredProfile::from_json(&bad.to_string()).unwrap_err();
        assert!(e.to_string().contains(says), "{e}");
    }
}

// Reference: edges-v1.md `surface` (add the offset to the diameter; u_um is k = 1) and GUM
// (JCGM 100:2008) 5.1.2, 6.2.1: U = 2·√((u95/2)² + u²) = √(3² + 4²) = 5 µm.
#[test]
fn the_surface_offset_moves_the_size_and_widens_its_uncertainty() {
    let mut p = profile(vec![sample(-10.0, 19.994, 3.0)]);
    p.u95_excludes = ["guideway", "datum-drift", "surface"]
        .map(Into::into)
        .into();
    let bare = collar_shaft().compare_scan(&p).unwrap();
    assert_eq!(bare.diameters[0].decision, Decision::Conform);
    p.surface = Some(Surface {
        ra_um: 1.6,
        contact_minus_optical_um: 8.3,
        u_um: 2.0,
    });
    let r = collar_shaft().compare_scan(&p).unwrap();
    let s = r.stations[0];
    assert!((s.measured_mm.unwrap() - 20.0023).abs() < 1e-9);
    assert!((s.uncertainty_mm.unwrap() - 0.005).abs() < 1e-9);
    let [lo, hi] = s.local_mm.unwrap();
    assert!((lo - 20.0023).abs() < 1e-9 && (hi - 20.0023).abs() < 1e-9);
    // 2.3 µm over h6, within 5 µm: neither proved good nor bad
    assert_eq!(r.diameters[0].decision, Decision::Indeterminate);
    assert_eq!(r.uncertainty_excludes, ["guideway", "datum-drift"]);

    let bad = serde_json::to_string(&p).unwrap().replace("8.3", "-8.3");
    assert!(matches!(
        MeasuredProfile::from_json(&bad),
        Err(ProfileError::Json(_))
    ));
}

// Reference: the errors in scan_collar_shaft.py (+12, −30, −7, 0 µm; 4 µm off centre) and
// the limits of h6 and ISO 2768-m: +12 µm breaks h6; −7 µm lies in it, but closer to its
// lower limit than the uncertainty there, so it is not proved; the others keep theirs.
#[test]
fn a_simulated_scan_shows_the_errors_put_into_the_part() {
    let measured = MeasuredProfile::from_json(SIMULATED).unwrap();
    let r = collar_shaft().compare_scan(&measured).unwrap();
    let expected = [
        ("Ø20.000", 0.012, Decision::NonConform),
        ("groove Ø17.000", -0.030, Decision::Conform),
        // 19.993 mm is inside h6, but 4 µm off centre the radii only bound the local
        // diameters to 19.985…19.999: not proved (ISO 14405-1 two-point size)
        ("Ø20.000", -0.007, Decision::Indeterminate),
        ("Ø30.000", 0.0, Decision::Conform),
    ];
    assert_eq!(r.diameters.len(), expected.len(), "{:?}", r.diameters);
    for (c, (label, error, decision)) in r.diameters.iter().zip(expected) {
        assert_eq!(c.label, label);
        assert_eq!(c.decision, decision, "{c:?}");
        // the mean size within the scanner's own expanded uncertainty of the true one
        let off = c.mean_mm.unwrap() - (c.zone.nominal_mm + error);
        assert!(off.abs() <= c.uncertainty_mm.unwrap(), "{c:?}");
        // run-out 2e of the 4 µm offset, give or take the spindle's own 2 × 1 µm and noise
        assert!((c.runout_mm.unwrap() - 0.008).abs() < 0.003, "{c:?}");
        assert!(c.covered > 0.75, "{c:?}");
    }
    assert_eq!(r.decision(), Decision::NonConform);
    assert!(matches!(
        r.diameters[0].zone.source,
        ToleranceSource::Iso286(_)
    ));

    // k = 2 (95 %): that share of the single samples holds the true diameter
    let truth = |z: f64| match z {
        z if z > -21.0 => 20.012,
        z if z > -24.0 => 16.970,
        z if z > -30.0 => 19.993,
        _ => 30.0,
    };
    let used: Vec<_> = r
        .stations
        .iter()
        .filter(|s| s.used == Use::Compared)
        .collect();
    let held = used
        .iter()
        .filter(|s| (s.measured_mm.unwrap() - truth(s.z)).abs() <= s.uncertainty_mm.unwrap())
        .count();
    assert!(
        used.len() > 250 && held * 100 >= used.len() * 95,
        "{held} of {}",
        used.len()
    );
    // every sample is accounted for
    assert_eq!(r.stations.len(), measured.samples.len());
    assert!(r.simulated());
    assert_eq!(r.uncertainty_excludes, ["datum-drift", "surface"]);
    // the Ø12 bore is out of sight
    assert_eq!(r.inside_not_seen, 1);
}

// Reference: the example of docs/formats/edges-v1.md, which has every required field.
#[test]
fn the_example_of_the_format_reads() {
    let text = r#"{
  "format": "intuiscan-profile-v1",
  "units": "mm",
  "axes": "ISO 841: z along spindle, r = radius",
  "calibration": "<calib id>",
  "method": "fit",
  "dz": 0.2,
  "source": "sensor",
  "u95_excludes": ["guideway", "datum-drift", "surface"],
  "samples": [
    {"z": -12.30, "r_mean": 9.9985, "r_min": 9.9960, "r_max": 10.0011,
     "runout": 0.0051, "n": 412, "u95_um": 2.1, "flags": 0,
     "datum": "centerline", "ecc_phase": 1.78}
  ],
  "shoulders": [],
  "faces": [],
  "axial": {"slice_mm": 0.2, "u_per_mm_um": 0.0, "excludes": ["beam-tilt", "z-scale"]},
  "warnings": []
}"#;
    let p = MeasuredProfile::from_json(text).unwrap();
    let r = collar_shaft().compare_scan(&p).unwrap();
    let s = r.stations[0];
    assert_eq!(s.used, Use::Compared);
    // 2 · 9.9985 − 20 = −3 µm; u95_um is of the diameter
    assert!((s.deviation_mm().unwrap() + 0.003).abs() < 1e-9);
    assert!((s.uncertainty_mm.unwrap() - 0.0021).abs() < 1e-12);

    let with = |from: &str, to: &str| MeasuredProfile::from_json(&text.replace(from, to));
    assert_eq!(
        with("profile-v1", "profile-v2"),
        Err(ProfileError::Format("intuiscan-profile-v2".into()))
    );
    assert_eq!(
        with("\"mm\"", "\"inch\""),
        Err(ProfileError::Units("inch".into()))
    );
    assert!(matches!(
        with("ISO 841: z", "x"),
        Err(ProfileError::Axes(_))
    ));
    assert!(matches!(
        with("\"flags\": 0", "\"n2\": 0"),
        Err(ProfileError::Json(_))
    ));
    // a number the scanner could not compute is null
    let p = with("\"u95_um\": 2.1", "\"u95_um\": null").unwrap();
    let r = collar_shaft().compare_scan(&p).unwrap();
    assert_eq!(r.stations[0].used, Use::Incomplete);
    assert_eq!(r.decision(), Decision::Unmeasured);
}

// Reference: edges-v1.md: samples with any flag set must not be used, whatever the bit.
#[test]
fn a_flagged_sample_never_counts() {
    let good = vec![sample(-10.0, 19.993, 2.0), sample(-10.1, 19.993, 2.0)];
    let clean = collar_shaft().compare_scan(&profile(good.clone())).unwrap();
    assert_eq!(clean.diameters[0].decision, Decision::Conform);
    for bit in [0, 1, 2, 3, 4, 5, 6, 30] {
        let mut s = good.clone();
        s.push(Sample {
            flags: 1 << bit,
            ..sample(-10.2, 25.0, 2.0)
        });
        let r = collar_shaft().compare_scan(&profile(s)).unwrap();
        assert_eq!(r.diameters, clean.diameters, "bit {bit}");
        assert_eq!(r.count(Use::Flagged), 1);
        assert_eq!(r.stations[2].deviation_mm(), None);
    }
}

// Reference: ISO 14253-1:2017 §5.2–5.4 on Ø20 h6 (19.987…20.000) with U = 2 µm.
#[test]
fn each_diameter_follows_the_decision_rules() {
    for (d, decision) in [
        (19.9935, Decision::Conform),
        (19.9981, Decision::Indeterminate),
        (20.0019, Decision::Indeterminate),
        (20.0021, Decision::NonConform),
        (19.9849, Decision::NonConform),
    ] {
        // one such sample among good ones decides
        let p = profile(vec![sample(-10.0, 19.9935, 2.0), sample(-10.1, d, 2.0)]);
        let r = collar_shaft().compare_scan(&p).unwrap();
        assert_eq!(r.diameters[0].decision, decision, "Ø{d}");
        assert!((r.diameters[0].covered - 0.2 / 20.0).abs() < 1e-6);
        // the other diameters were not scanned, so the part is never passed
        let all = if decision == Decision::NonConform {
            decision
        } else {
            Decision::Unmeasured
        };
        assert_eq!(r.decision(), all);
    }
}

// Reference: closed form, a cone r = 10 + z·tan 2° between z = 0 and −20 and a cylinder
// Ø30 behind it. A measured radius on the cone deviates by nothing; at the step, off the
// part and on a wall there is no single planned radius.
#[test]
fn the_planned_radius_follows_a_cone_and_stops_at_steps() {
    let t = 2f64.to_radians().tan();
    let planned = TurnProfile {
        face_recesses: Vec::new(),
        outer: [
            (0.0, 0.0),
            (0.0, 10.0),
            (-20.0, 10.0 - 20.0 * t),
            (-20.0, 15.0),
            (-30.0, 15.0),
            (-30.0, 0.0),
        ]
        .map(|(z, r)| Zr::new(z, r))
        .to_vec(),
        inner: Vec::new(),
        length: 30.0,
        max_radius: 15.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: Vec::new(),
    };
    let at = |z: f64, d: f64| {
        let p = profile(vec![sample(z, d, 2.0)]);
        compare(&p, &planned, &[], &[], &[], Quality::default()).stations[0]
    };
    for z in [-0.5, -7.3, -19.5] {
        let s = at(z, 2.0 * (10.0 + z * t) + 0.004);
        assert_eq!(s.used, Use::Compared, "z {z}");
        assert!((s.deviation_mm().unwrap() - 0.004).abs() < 1e-9, "z {z}");
    }
    assert_eq!(at(-19.95, 18.6).used, Use::AtStep);
    assert_eq!(at(-20.05, 30.0).used, Use::AtStep);
    assert_eq!(at(-20.5, 30.0).used, Use::Compared);
    assert_eq!(at(-0.05, 20.0).used, Use::AtStep);
    assert_eq!(at(0.5, 20.0).used, Use::OffPart);
    assert_eq!(at(-30.5, 32.0).used, Use::OffPart);
}

// Reference: ISO 965-1: a thread's size is its pitch diameter, not its silhouette.
#[test]
fn a_thread_is_not_judged_as_a_diameter() {
    let mut job = collar_shaft();
    job.settings.fits.clear();
    job.settings.threads = vec![ThreadRequest {
        thread: MetricThread::parse("M20x1.5-6g", false).unwrap(),
        length: None,
    }];
    // a thread stays one when no tool cuts it
    job.settings
        .tools
        .tools
        .retain(|t| !matches!(t.kind, ToolKind::Threading { .. }));
    assert!(job.plan().unwrap().thread_zones.is_empty());
    let p = profile(vec![sample(-10.0, 18.5, 2.0), sample(-45.0, 30.0, 2.0)]);
    let r = job.compare_scan(&p).unwrap();
    assert_eq!(r.stations[0].used, Use::OnThread);
    assert_eq!(r.stations[1].used, Use::Compared);
    assert!(r.diameters.iter().all(|c| c.z_front < -1.0 - 1e-9));
}

// Reference: ISO 14405-1 (a size without a modifier is the two-point size) and closed form:
// an ellipse with half-axes a, b has the local diameters 2b…2a, with a mean (to first order)
// of a + b. Ø20 h6: 19.987…20.000 (DIN EN ISO 286-2:2019-09 Table 22).
#[test]
fn an_oval_diameter_is_not_passed_on_its_mean() {
    let decision = |a: f64, b: f64, bounds: bool| {
        let samples = (15..195)
            .map(|i| Sample {
                r_min: bounds.then_some(b),
                r_max: bounds.then_some(a),
                ..sample(-0.1 * f64::from(i), a + b, 1.0)
            })
            .collect();
        let r = collar_shaft().compare_scan(&profile(samples)).unwrap();
        r.diameters[0].decision
    };
    // round, in the middle of h6
    assert_eq!(decision(9.9970, 9.9970, true), Decision::Conform);
    // the same mean, oval by 2 × 5 µm: local diameters 19.984…20.004
    assert_eq!(decision(10.0020, 9.9920, true), Decision::Indeterminate);
    // without the bounds nothing is proved inside
    assert_eq!(decision(9.9970, 9.9970, false), Decision::Indeterminate);
    // a mean above the limit proves local diameters above it, with or without bounds
    assert_eq!(decision(10.0040, 10.0000, true), Decision::NonConform);
    assert_eq!(decision(10.0040, 10.0000, false), Decision::NonConform);
}

// Reference: the section the part is drawn with (`samples::collar_shaft_section`),
// ISO 2768-1 Table 1 class m (±0.1 above 3 up to 6 mm, ±0.2 up to 30 mm, ±0.3 up to 120 mm)
// and DIN EN ISO 286-2:2019-09 Table 22 (Ø20 h6: 0/−13 µm).
#[test]
fn every_size_of_the_part_is_listed() {
    use intuicam_project::DimensionKind as K;
    let list = collar_shaft().characteristics().unwrap();
    let expected = [
        (K::InnerDiameter, 12.0, -0.2, 0.2, 0.0, -10.0),
        (K::OuterDiameter, 20.0, -0.013, 0.0, -1.0, -21.0),
        (K::GrooveDiameter, 17.0, -0.2, 0.2, -21.0, -24.0),
        (K::OuterDiameter, 20.0, -0.013, 0.0, -24.0, -30.0),
        (K::OuterDiameter, 30.0, -0.2, 0.2, -30.0, -60.0),
        (K::ShoulderPosition, 10.0, -0.2, 0.2, 0.0, -10.0),
        (K::ShoulderPosition, 21.0, -0.2, 0.2, 0.0, -21.0),
        (K::ShoulderPosition, 24.0, -0.2, 0.2, 0.0, -24.0),
        (K::ShoulderPosition, 30.0, -0.2, 0.2, 0.0, -30.0),
        (K::OverallLength, 60.0, -0.3, 0.3, 0.0, -60.0),
    ];
    assert_eq!(list.len(), expected.len(), "{list:#?}");
    for (c, (kind, nominal, lower, upper, front, back)) in list.iter().zip(expected) {
        assert_eq!(c.kind, kind);
        for (is, wanted) in [
            (c.zone.nominal_mm, nominal),
            (c.zone.lower_dev_mm, lower),
            (c.zone.upper_dev_mm, upper),
            (c.z_front, front),
            (c.z_back, back),
        ] {
            assert!((is - wanted).abs() < 1e-6, "{c:?}: {is} is not {wanted}");
        }
    }
}

// Reference: ISO 965-1:2013 Table 2: the crest of an M24×1.5-6g thread lies between Ø23.732
// and Ø23.968 (es = −32 µm, Td = 236 µm), so a good thread is never "Ø24 out of tolerance".
// The showcase shaft's thread is at its back end and only the second setup cuts it.
#[test]
fn a_thread_the_second_setup_cuts_is_not_judged_as_a_diameter() {
    let text = include_str!("../../../assets/models/showcase_shaft.intuicam");
    let mut job = Job::from_project(Project::from_json(text).unwrap());
    let on_thread = |i: i32| sample(-60.0 - 0.1 * f64::from(i), 23.75, 1.0);
    let r = job
        .compare_scan(&profile((0..100).map(on_thread).collect()))
        .unwrap();
    assert_eq!(r.count(Use::OnThread), 100);
    assert!(
        r.diameters.iter().all(|c| c.z_back > -59.0),
        "{:?}",
        r.diameters
    );
}

/// Reference: closed form, two parts by drawing. A ball-headed pin of the shaft's length is no
/// collar shaft with an error: nothing is judged. A tool offset wrong by 1.5 mm moves every
/// diameter by the same 3 mm, which is judged and out of tolerance (ISO 14253-1), and the
/// shaft's own simulated scan is judged as before (#684).
#[test]
fn a_scan_of_another_part_is_not_judged() {
    let mut job = collar_shaft();
    let own = MeasuredProfile::from_json(SIMULATED).unwrap();
    let r = job.compare_scan(&own).unwrap();
    assert!(!r.another_part());

    let mut shifted = own.clone();
    let mut other = own;
    for s in &mut shifted.samples {
        for r in [&mut s.r_mean, &mut s.r_min, &mut s.r_max] {
            *r = r.map(|r| r + 1.5);
        }
        s.form = None;
    }
    let r = job.compare_scan(&shifted).unwrap();
    assert_eq!(
        (r.another_part(), r.decision()),
        (false, Decision::NonConform)
    );

    for s in &mut other.samples {
        // a ball Ø16 on a cone that widens by 1:5
        let z = -s.z.unwrap_or(0.0);
        let r = if z < 14.0 {
            (64.0 - (z - 8.0).powi(2)).max(0.0).sqrt()
        } else {
            5.0 + 0.2 * (z - 14.0)
        };
        (s.r_mean, s.r_min, s.r_max) = (Some(r), Some(r), Some(r));
        s.form = None;
    }
    let r = job.compare_scan(&other).unwrap();
    assert_eq!(
        (r.another_part(), r.decision()),
        (true, Decision::Unmeasured)
    );
}

/// Reference: the errors put into the simulated part (tests/reference/scan/SOURCE.md): the
/// front Ø20 is 12 µm too large. h6 allows 0/−13 µm there (ISO 286-2 Table 22), the general
/// tolerance ±0.2 mm (ISO 2768-1 m).
#[test]
fn the_verdict_says_good_or_what_is_wrong() {
    let scan = MeasuredProfile::from_json(SIMULATED).unwrap();
    let mut j = collar_shaft();
    j.settings.fits.clear();
    let v = j.compare_scan(&scan).unwrap().verdict();
    assert_eq!(v.decision, Decision::Conform);
    assert_eq!(
        v.headline,
        "Good: 4 of 4 measured sizes inside their tolerance"
    );
    assert_eq!(v.not_checked, None);
    j.settings.fits = vec![FitRequest::parse("Ø20 h6").unwrap()];
    let v = j.compare_scan(&scan).unwrap().verdict();
    assert_eq!(v.decision, Decision::NonConform);
    let (start, end) = ("Not good: Ø20 (z ", " mm too large");
    assert!(
        v.headline.starts_with(start) && v.headline.ends_with(end),
        "{v:?}"
    );
    let by: f64 = v.headline.split(' ').rev().nth(3).unwrap().parse().unwrap();
    assert!((by - 0.012).abs() < 0.002, "{v:?}");
}
