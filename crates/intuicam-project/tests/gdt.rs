//! Geometrical tolerances of a STEP model judged on a measured profile.
//!
//! References:
//! - the errors put into IntuiSCAN's simulation of the part
//!   (`tests/reference/scan/scan_collar_shaft_gdt.py`), which its runtime did not see,
//! - closed form for the synthetic sections: an eccentric circle about a point `d` off its
//!   centre runs out by `2·d` and is `2·d` off coaxial; an ellipse `r + a·cos 2θ` has the
//!   roundness `2·a`,
//! - ISO 14253-1:2017 §5.2–5.4 (decision rules).

use std::f64::consts::PI;

use intuicam_geom::exact::{
    DatumFeature, GeometricCharacteristic as G, GeometricSpecification, GeometricTolerance,
};
use intuicam_project::gdt::GeometryCheck;
use intuicam_project::scan::{Axial, MeasuredProfile, Sample, SectionForm, Source};
use intuicam_project::{Decision, Job, Settings};

const SIMULATED: &str = include_str!("../../../tests/reference/scan/collar_shaft_gdt_profile.json");
const STEP: &[u8] = include_bytes!("../../../tests/reference/step/collar_shaft_gdt_occt.step");

fn job() -> Job {
    let m = intuicam_io::read_model("collar.step", STEP).unwrap();
    let mut job = Job::new(Settings::default());
    job.set_part_with_faces("collar", m.merged(), m.faces);
    job.set_gdt(m.gdt);
    job
}

// Reference: scan_collar_shaft_gdt.py: Ø20 front 5 µm off the axis of the Ø30 (coaxiality
// 10 µm) with three lobes of 2 µm amplitude (roundness 4 µm), Ø20 back and Ø30 round; the
// scan's uncertainty leaves out the Z slide.
#[test]
fn a_simulated_scan_shows_the_errors_put_into_the_part() {
    let measured = MeasuredProfile::from_json(SIMULATED).unwrap();
    let r = job().compare_scan(&measured).unwrap();
    let is: Vec<_> = r.geometry.iter().map(|c| (c.label(), c.decision)).collect();
    let expected = [
        ("cylindricity 0.01", Decision::Indeterminate),
        ("circular run-out 0.02 A", Decision::Conform),
        ("coaxiality Ø0.008 A", Decision::NonConform),
        ("roundness 0.008", Decision::Conform),
        ("total run-out 0.01 A", Decision::Indeterminate),
        ("perpendicularity 0.02 A", Decision::Unmeasured),
        ("coaxiality Ø0.02 A", Decision::Unmeasured),
    ]
    .map(|(l, d)| (l.to_owned(), d));
    assert_eq!(is, expected);
    let c = &r.geometry[2];
    let off = (c.value_mm.unwrap() - 0.010).abs();
    assert!(off <= c.uncertainty_mm.unwrap(), "{c:?}");
    // the true run-out is 2·5 µm and up to the 4 µm of the lobes
    for (i, least, most) in [(1, 0.010, 0.014), (3, 0.004, 0.004)] {
        let c = &r.geometry[i];
        let ([lo, hi], u) = (c.bounds_mm.unwrap(), c.uncertainty_mm.unwrap());
        assert!(lo - u <= least && most <= hi + u, "{c:?}");
    }
    assert_eq!(r.decision(), Decision::NonConform);
}

/// Sections every 2 mm over the shaft: those in `z` by `front(z)`, the rest round and on
/// the axis; `(r error, centre, form amplitude)`.
fn scan(gap: f64, front: impl Fn(f64) -> (f64, [f64; 2], f64)) -> MeasuredProfile {
    let samples = (0..30)
        .map(|i| -0.5 - 2.0 * f64::from(i))
        .map(|z| {
            let r = match z {
                z if z > -21.0 => 10.0,
                z if z > -24.0 => 8.5,
                z if z > -30.0 => 10.0,
                _ => 15.0,
            };
            let (dr, c, a) = if z > -21.0 {
                front(z)
            } else {
                (0.0, [0.0; 2], 0.0)
            };
            let e = c[0].hypot(c[1]);
            Sample {
                z: Some(z),
                r_mean: Some(r + dr),
                r_min: Some(r + dr - e - a),
                r_max: Some(r + dr + e + a),
                runout: Some(2.0 * e),
                n: 200,
                u95_um: Some(1.0),
                flags: 0,
                ecc_phase: Some(c[1].atan2(c[0])),
                form: Some(SectionForm {
                    form_min: -a,
                    form_max: a,
                    u_ecc_um: 0.05,
                    sigma_um: 0.05,
                    theta_gap: gap,
                }),
            }
        })
        .collect();
    MeasuredProfile {
        faces: Vec::new(),
        axial: Axial {
            u_per_mm_um: 0.0,
            excludes: Vec::new(),
        },
        format: "intuiscan-profile-v1".into(),
        units: "mm".into(),
        axes: "ISO 841: z along spindle, r = radius".into(),
        source: Source::Sensor,
        calibration: "test".into(),
        dz: 2.0,
        u95_excludes: Vec::new(),
        surface: None,
        samples,
        warnings: Vec::new(),
    }
}

/// One tolerance on the front Ø20, judged on `measured`.
fn judge(
    kind: G,
    value: f64,
    measured: &MeasuredProfile,
    change: impl Fn(&mut GeometricTolerance, &mut Vec<DatumFeature>),
) -> GeometryCheck {
    let mut job = job();
    let all = job.gdt().clone();
    let mut t = all.tolerances[1].clone();
    assert_eq!(t.characteristic, G::CircularRunout);
    t.characteristic = kind;
    t.value = value;
    if matches!(kind, G::Roundness | G::Cylindricity) {
        t.datums.clear();
    }
    let mut datums = all.datums.clone();
    change(&mut t, &mut datums);
    job.set_gdt(GeometricSpecification {
        tolerances: vec![t],
        datums,
    });
    job.compare_scan(measured).unwrap().geometry.remove(0)
}

const FINE: f64 = 0.03;

// Reference: closed form, a circle 5 µm off the datum axis. Its run-out is 10 µm; from the
// centre and the form alone it is known to be between π/2·5 = 7.85 µm and 10 µm.
#[test]
fn an_eccentric_circle_runs_out_by_twice_its_offset() {
    let m = scan(FINE, |_| (0.0, [0.003, 0.004], 0.0));
    let c = judge(G::Coaxiality, 0.02, &m, |_, _| ());
    assert!((c.value_mm.unwrap() - 0.010).abs() < 1e-6, "{c:?}");
    assert_eq!(c.decision, Decision::Conform);
    for kind in [G::CircularRunout, G::TotalRunout] {
        let c = judge(kind, 0.02, &m, |_, _| ());
        let [lo, hi] = c.bounds_mm.unwrap();
        assert!((lo - 0.005 * PI / 2.0).abs() < 1e-6, "{c:?}");
        assert!((hi - 0.010).abs() < 1e-6, "{c:?}");
        assert_eq!(c.decision, Decision::Conform);
        assert_eq!(
            judge(kind, 0.007, &m, |_, _| ()).decision,
            Decision::NonConform
        );
        assert_eq!(
            judge(kind, 0.009, &m, |_, _| ()).decision,
            Decision::Indeterminate
        );
    }
    // about its own axis it is a perfect cylinder
    let c = judge(G::Cylindricity, 0.002, &m, |_, _| ());
    assert!(c.value_mm.unwrap() < 1e-6, "{c:?}");
}

// Reference: closed form, r + a·cos 2θ lies between circles a apart from its mean: 2·a.
#[test]
fn an_ellipse_is_out_of_round_by_twice_its_amplitude() {
    let m = scan(FINE, |_| (0.0, [0.0; 2], 0.003));
    for kind in [G::Roundness, G::CircularRunout, G::Cylindricity] {
        let c = judge(kind, 0.008, &m, |_, _| ());
        assert!((c.value_mm.unwrap() - 0.006).abs() < 1e-6, "{c:?}");
        assert_eq!(c.decision, Decision::Conform, "{c:?}");
    }
    assert_eq!(
        judge(G::Roundness, 0.002, &m, |_, _| ()).decision,
        Decision::NonConform
    );
}

// Reference: closed form, a taper of 0.5 µm in radius per mm: each section is round and
// centred, all of them, 2 mm apart, need a zone of 1 µm for each step.
#[test]
fn a_taper_breaks_total_but_not_circular_run_out() {
    let m = scan(FINE, |z| (0.010 * (z + 10.5) / 20.0, [0.0; 2], 0.0));
    assert_eq!(
        judge(G::CircularRunout, 0.005, &m, |_, _| ()).decision,
        Decision::Conform
    );
    for kind in [G::TotalRunout, G::Cylindricity] {
        let c = judge(kind, 0.005, &m, |_, _| ());
        assert!(c.sections >= 8);
        let zone = 0.001 * f64::from(u32::try_from(c.sections - 1).unwrap());
        assert!((c.value_mm.unwrap() - zone).abs() < 1e-6, "{c:?}");
        assert_eq!(c.decision, Decision::NonConform, "{c:?}");
        assert_eq!(judge(kind, 0.02, &m, |_, _| ()).decision, Decision::Conform);
    }
    // with an unknown Z slide the radii of different places prove nothing
    let mut m = m;
    m.u95_excludes = vec!["guideway".to_owned()];
    for limit in [0.005, 0.02] {
        let c = judge(G::TotalRunout, limit, &m, |_, _| ());
        assert_eq!(c.decision, Decision::Indeterminate, "{c:?}");
    }
}

// Reference: ISO 12181-2, 7 points per wave and 15 waves per turn (unverified against the
// text): 105 angles. The centre of a section is known from fewer.
#[test]
fn a_few_angles_never_prove_the_form() {
    let m = scan(0.5, |_| (0.0, [0.0; 2], 0.0));
    for kind in [
        G::Roundness,
        G::CircularRunout,
        G::TotalRunout,
        G::Cylindricity,
    ] {
        let c = judge(kind, 0.02, &m, |_, _| ());
        assert_eq!(c.decision, Decision::Indeterminate, "{c:?}");
        assert!(c.note.is_some());
    }
    assert_eq!(
        judge(G::Coaxiality, 0.02, &m, |_, _| ()).decision,
        Decision::Conform
    );
}

// Regression: what the scan cannot judge is listed as not measured, with the reason.
#[test]
fn what_cannot_be_judged_says_why() {
    let m = scan(FINE, |_| (0.0, [0.0; 2], 0.0));
    type Change = fn(&mut GeometricTolerance, &mut Vec<DatumFeature>);
    let cases: [(G, f64, Change, &str); 9] = [
        (G::Position, 0.02, |_, _| (), "not evaluated for it"),
        (
            G::CircularRunout,
            0.02,
            |t, _| t.datums.push("B".into()),
            "several datums",
        ),
        (
            G::CircularRunout,
            0.02,
            |t, _| t.datums.clear(),
            "names no datum",
        ),
        (G::CircularRunout, 0.02, |_, d| d.clear(), "no datum A"),
        (
            G::CircularRunout,
            0.02,
            |t, _| t.modifiers.push("FREE_STATE".into()),
            "free state",
        ),
        (
            G::CircularRunout,
            0.02,
            |t, _| t.face_indices.clear(),
            "not found in the part",
        ),
        // Open CASCADE writes 0.02 mm as 0.02 m
        (G::CircularRunout, 20.0, |_, _| (), "unit"),
        // and 0.0015 mm as 0.0015 m, which is under a tenth of the diameter (#646)
        (
            G::CircularRunout,
            1.5,
            |t, _| t.unit_doubtful = true,
            "0.0015 m although",
        ),
        (
            G::CircularRunout,
            0.02,
            |t, _| t.face_indices = vec![usize::MAX],
            "not found",
        ),
    ];
    for (kind, value, change, why) in cases {
        let c = judge(kind, value, &m, change);
        assert_eq!(c.decision, Decision::Unmeasured, "{c:?}");
        assert!(c.note.as_ref().unwrap().contains(why), "{why}: {c:?}");
    }
    // a material requirement can only widen the zone
    let off = scan(FINE, |_| (0.0, [0.02, 0.0], 0.0));
    let c = judge(G::Coaxiality, 0.02, &off, |t, _| {
        t.modifiers.push("MAXIMUM_MATERIAL_REQUIREMENT".into());
    });
    assert_eq!(c.decision, Decision::Indeterminate, "{c:?}");
}

// Regression: the tolerances are kept in the project file, and a new part drops them.
#[test]
fn the_project_file_keeps_the_tolerances() {
    let mut job = job();
    let gdt = job.gdt().clone();
    assert_eq!(gdt.tolerances.len(), 7);
    let again = Job::from_project(job.to_project());
    assert_eq!(again.gdt(), &gdt);
    let m = intuicam_io::read_model("collar.step", STEP).unwrap();
    job.set_part("other", m.merged());
    assert!(job.gdt().is_empty());
}
