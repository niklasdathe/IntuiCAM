//! Where the scan stops for form and run-out.
//!
//! References:
//! - closed form: when `k` and `n` have no common divisor, `i·k/n mod 1` for `i < n` are the
//!   `n` multiples of `1/n`, so the angles are `2π/n` apart; with a common divisor only
//!   `n / gcd` angles are left,
//! - the simulated scan of the same part (`tests/reference/scan/scan_collar_shaft_gdt.py`),
//!   whose 160 frames per stop at 604 /min and 125 frames/s showed the form,
//! - the part's STEP file: Ø20 from z 0 to −21, Ø17 to −24, Ø20 to −30, Ø30 (datum A) to
//!   −60, a cylindricity on the Ø30, a circular run-out, a coaxiality, a roundness and a
//!   total run-out to A.
//!
//! Three stops on each cylinder are this module's own choice: a regression test.

use std::f64::consts::PI;

use intuicam_geom::exact::{GeometricCharacteristic as G, GeometricSpecification};
use intuicam_project::gdt::FORM_GAP;
use intuicam_project::scan_stops::{speed, widest_gap, ScanStops, StopError, StopOptions};
use intuicam_project::{Job, Settings};

const STEP: &[u8] = include_bytes!("../../../tests/reference/step/collar_shaft_gdt_occt.step");

fn job(keep: impl Fn(G) -> bool) -> Job {
    let m = intuicam_io::read_model("collar.step", STEP).unwrap();
    let mut job = Job::new(Settings::default());
    job.set_part_with_faces("collar", m.merged(), m.faces);
    job.set_gdt(GeometricSpecification {
        tolerances: m
            .gdt
            .tolerances
            .into_iter()
            .filter(|t| keep(t.characteristic))
            .collect(),
        datums: m.gdt.datums,
    });
    job
}

fn on(s: &ScanStops, front: f64, back: f64) -> usize {
    s.stops.iter().filter(|p| p.z < front && p.z > back).count()
}

// Reference: closed form (module docs).
#[test]
fn frames_see_evenly_spaced_angles_only_without_a_common_divisor() {
    let n = 149;
    let gap = widest_gap(12.0 / f64::from(n), n);
    assert!((gap - 2.0 * PI / f64::from(n)).abs() < 1e-9, "{gap}");
    // the simulated scan: 12 turns in 149 frames, 160 taken
    assert!(widest_gap(12.0 / 149.0, 160) <= FORM_GAP);
    // 600 /min at 125 frames/s: 12.5 frames a turn, only 25 angles ever
    let gap = widest_gap(600.0 / 60.0 / 125.0, 1000);
    assert!((gap - 2.0 * PI / 25.0).abs() < 1e-9, "{gap}");
}

// Reference: ISO 12181-2 as gdt.rs uses it (105 angles, unverified). The planner tries
// steps of a tenth of the gap; in between it may be that much wider.
#[test]
fn the_speed_shows_the_form_also_when_the_spindle_is_a_little_off() {
    for wanted in [300.0, 600.0, 1000.0, 1500.0] {
        let (rpm, frames) = speed(125.0, wanted).unwrap();
        assert!((rpm / wanted - 1.0).abs() <= 0.1, "{wanted}: {rpm}");
        println!("{wanted}: {rpm:.2} /min, {frames} frames");
        for i in -1000..=1000 {
            let off = 1.0 + 0.0003 * f64::from(i) / 1000.0;
            let gap = widest_gap(rpm * off / 60.0 / 125.0, frames);
            assert!(gap <= 1.1 * FORM_GAP, "{wanted}: {rpm} x {off}: {gap}");
        }
        assert!(widest_gap(rpm / 60.0 / 125.0, frames) <= FORM_GAP);
    }
    // 25 angles at 600 /min for ever: that speed itself must not come out
    assert!((speed(125.0, 600.0).unwrap().0 - 600.0).abs() > 0.5);
    assert_eq!(speed(0.0, 600.0), Err(StopError::Options));
    assert_eq!(speed(125.0, f64::NAN), Err(StopError::Options));
}

#[test]
fn every_cylinder_with_a_form_tolerance_and_its_datum_get_stops() {
    let s = job(|_| true).scan_stops(StopOptions::default()).unwrap();
    println!("{s:#?}");
    for (front, back) in [(0.0, -21.0), (-24.0, -30.0), (-30.0, -60.0)] {
        assert_eq!(on(&s, front, back), 3, "{front}: {s:?}");
    }
    assert!(s.stops.windows(2).all(|w| w[1].z - w[0].z >= 0.5));
    // in the middle of a sample of 0.1 or 0.2 mm (IntuiSCAN docs/formats/edges-v1.md)
    assert!(s
        .stops
        .iter()
        .all(|p| (p.z / 0.2 - (p.z / 0.2).round()).abs() < 1e-6));
    // no stop within 0.5 mm of a shoulder
    for step in [0.0, -21.0, -24.0, -30.0, -60.0] {
        assert!(s.stops.iter().all(|p| (p.z - step).abs() >= 0.5), "{step}");
    }
    assert!(s.not_served.is_empty(), "{s:?}");
}

// A run-out needs its datum too; a coaxiality needs centres only, which a moving carriage
// shows (IntuiSCAN docs/formats/edges-v1.md, "Form of a section").
#[test]
fn only_what_needs_the_form_gets_stops() {
    let s = job(|c| c == G::Cylindricity)
        .scan_stops(StopOptions::default())
        .unwrap();
    assert_eq!((s.stops.len(), on(&s, -30.0, -60.0)), (3, 3), "{s:?}");
    let s = job(|c| c == G::CircularRunout)
        .scan_stops(StopOptions::default())
        .unwrap();
    assert_eq!((s.stops.len(), on(&s, -30.0, -60.0)), (6, 3), "{s:?}");
    let s = job(|c| c == G::Coaxiality)
        .scan_stops(StopOptions::default())
        .unwrap();
    assert!(s.stops.is_empty() && s.not_served.is_empty(), "{s:?}");
}

#[test]
fn what_the_scanner_cannot_reach_is_named() {
    let s = job(|_| true)
        .scan_stops(StopOptions {
            back_limit: Some(-29.0),
            ..StopOptions::default()
        })
        .unwrap();
    assert!(s.stops.iter().all(|p| p.z >= -28.5), "{s:?}");
    // the Ø30 is behind the limit, and it is datum A of both run-outs
    let missing: Vec<_> = s.not_served.iter().map(|n| n.tolerance.as_str()).collect();
    assert_eq!(
        missing,
        [
            "cylindricity 0.01",
            "circular run-out 0.02 A",
            "total run-out 0.01 A"
        ]
    );
    assert!(s.not_served[0].why.contains("Ø30"), "{s:?}");
}
