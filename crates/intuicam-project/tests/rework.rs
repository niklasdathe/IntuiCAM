//! An existing part read from its scan, changed and cut (issue #411).
//!
//! References:
//! - the shape and size errors put into IntuiSCAN's simulation of the collar shaft
//!   (`tests/reference/scan/scan_collar_shaft.py`), which its runtime never saw,
//! - IntuiSCAN `docs/formats/edges-v1.md` (flags, `u95_um` with k = 2, `null` samples),
//! - Pappus' theorem for removed volumes, DIN EN ISO 286-2:2019-09 (Ø19 h6: 0/−13 µm),
//! - LinuxCNC on the virtual ModuLathe v2 for the posted program (live run, in CI).

use geo::{Area, MultiPolygon};
use intuicam_analysis::FeatureKind;
use intuicam_cam::config::rect;
use intuicam_cam::grid::GridOps;
use intuicam_cam::OperationKind;
use intuicam_geom::Zr;
use intuicam_project::hollow::{Bore, Inside};
use intuicam_project::rework::{plan as plan_in, Clamping, Edit, End, Rework, ReworkError};
use intuicam_project::scan::{Axial, MeasuredProfile, Sample, Source};
use intuicam_project::scan_part::{ScanPartError, ScannedPart};
use intuicam_project::{FitRequest, Settings};
use intuicam_tooling::thread::MetricThread;

const SIMULATED: &str = include_str!("../../../tests/reference/scan/collar_shaft_profile.json");
const HELD: Clamping = Clamping {
    chuck_face_z: -50.0,
    gripped_mm: 25.0,
};

fn collar_shaft() -> ScannedPart {
    ScannedPart::from_profile(&MeasuredProfile::from_json(SIMULATED).unwrap()).unwrap()
}

/// A profile sampled every 0.1 mm from `z = 0` to `-length` on radius `r(z)`, with
/// U = 2 µm on every diameter; `None` leaves the sample out.
fn profile(length: u32, r: impl Fn(f64) -> Option<f64>) -> MeasuredProfile {
    let samples = (0..=10 * length)
        .filter_map(|i| {
            let z = -f64::from(i) / 10.0;
            let r = r(z)?;
            Some(Sample {
                z: Some(z),
                r_mean: Some(r),
                r_min: Some(r),
                r_max: Some(r),
                runout: Some(0.0),
                n: 100,
                u95_um: Some(2.0),
                ..Sample::default()
            })
        })
        .collect();
    MeasuredProfile {
        format: "intuiscan-profile-v1".into(),
        units: "mm".into(),
        axes: "ISO 841: z along spindle, r = radius".into(),
        calibration: "test".into(),
        dz: 0.1,
        samples,
        warnings: Vec::new(),
        source: Source::Sensor,
        u95_excludes: Vec::new(),
        surface: None,
        faces: Vec::new(),
        axial: Axial {
            u_per_mm_um: 0.0,
            excludes: Vec::new(),
        },
    }
}

/// The planner for a solid part.
fn plan(
    settings: &Settings,
    part: &ScannedPart,
    held: Clamping,
    edits: &[Edit],
) -> Result<Rework, ReworkError> {
    plan_in(settings, part, held, &Inside::Solid, edits)
}

/// The default settings with new edges left sharp, for closed forms without them.
fn sharp() -> Settings {
    Settings {
        edges: intuicam_project::EdgeFinish::none(),
        ..Settings::default()
    }
}

fn change(part: &ScannedPart, edits: &[Edit]) -> Rework {
    plan(&sharp(), part, HELD, edits).unwrap()
}

/// Material standing between two z.
fn between(m: &MultiPolygon<f64>, z0: f64, z1: f64) -> MultiPolygon<f64> {
    m.intersection(&MultiPolygon(vec![rect(z0, z1, 0.0, 100.0)]))
}

// Reference: scan_collar_shaft.py: Ø20 +12 µm in front, Ø17 −30 µm groove, Ø20 −7 µm behind
// it, Ø30 collar; walls at z −21, −24 and −30; 1 × 45° chamfer in front; 4 µm eccentric. The
// scanner's U holds with k = 2; it samples z every 0.2 mm, so a wall lies within half that.
#[test]
fn the_scanned_features_are_the_simulated_part() {
    let part = collar_shaft();
    assert!(part.simulated() && part.unknown.is_empty());
    let kinds: Vec<_> = part.features.iter().map(|f| f.kind).collect();
    use FeatureKind::{Chamfer, Diameter, Groove};
    assert_eq!(kinds, [Chamfer, Diameter, Groove, Diameter, Diameter]);
    for (i, d, front, back) in [
        (1, 20.012, -1.0, -21.0),
        (2, 16.970, -21.0, -24.0),
        (3, 19.993, -24.0, -30.0),
        (4, 30.000, -30.0, -60.0),
    ] {
        let f = &part.features[i];
        let m = f.measured.expect("measured");
        assert!((m.diameter_mm - d).abs() <= m.uncertainty_mm, "{f:?}");
        assert!((f.z_front - front).abs() <= 0.1, "{f:?}");
        assert!((f.z_back - back).abs() <= 0.1 + 1e-9, "{f:?}");
        // the run-out is twice the eccentricity
        assert!((m.runout_mm - 0.008).abs() <= 0.002, "{f:?}");
        assert!(m.cleans_up_at_mm < d - 0.008 + 0.002, "{f:?}");
    }
    let c = &part.features[0];
    assert!(c.measured.is_none(), "flagged samples give no measurement");
    let slope = (c.d_back - c.d_front) / 2.0 / (c.z_front - c.z_back);
    assert!((slope - 1.0).abs() < 0.05, "{c:?}");
}

// Reference: closed form (a cone of slope 1:20 behind a cylinder, r = 10 + (−10 − z)/20).
#[test]
fn a_shallow_taper_is_measured_as_one() {
    let p = profile(40, |z| Some(10.0 + (-10.0 - z).max(0.0) / 20.0));
    let part = ScannedPart::from_profile(&p).unwrap();
    let f = &part.features;
    assert_eq!(f.len(), 2, "{f:?}");
    assert_eq!(f[1].kind, FeatureKind::Taper);
    assert!((f[1].z_front + 10.0).abs() < 0.1, "{f:?}");
    // the back end lies half a sample behind the last one
    assert!(
        (f[1].d_back - 2.0 * (10.0 + 30.05 / 20.0)).abs() < 1e-3,
        "{f:?}"
    );
}

// Reference: edges-v1.md: a missing or flagged sample says nothing. The backlog's rule is
// that unseen stretches stay unknown and nothing is cut there.
#[test]
fn what_the_scanner_did_not_see_stays_unknown_and_uncut() {
    let part = ScannedPart::from_profile(&profile(40, |z| {
        (!(-15.0..=-12.0).contains(&z)).then_some(10.0)
    }))
    .unwrap();
    assert_eq!(part.unknown.len(), 1);
    let [front, back] = part.unknown[0];
    assert!((front + 12.0).abs() < 0.1 && (back + 15.0).abs() < 0.1);
    let across = Edit::Groove {
        z_front: -11.0,
        z_back: -14.0,
        diameter: 15.0,
    };
    let held = Clamping {
        chuck_face_z: -35.0,
        gripped_mm: 20.0,
    };
    let r = plan(&Settings::default(), &part, held, &[across]);
    assert!(
        matches!(
            r,
            Err(ReworkError::Unknown(..) | ReworkError::GrooveOffPart(..))
        ),
        "{r:?}"
    );
    let mut nothing = profile(5, |_| Some(10.0));
    nothing.samples.iter_mut().for_each(|s| s.flags = 2);
    assert_eq!(
        ScannedPart::from_profile(&nothing),
        Err(ScanPartError::NothingSeen)
    );
}

// Reference: Pappus. A plain Ø20 cylinder (U = 2 µm, so its envelope is Ø20.002) turned to
// Ø19 over the 20 mm in front of a Ø30 shoulder that stays 0.1 mm clear.
#[test]
fn the_removed_volume_is_the_difference() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let r = change(
        &part,
        &[Edit::Diameter {
            feature: 0,
            diameter: 19.0,
        }],
    );
    let length = 20.05 - 0.1;
    let want = std::f64::consts::PI / 4.0 * (20.002_f64.powi(2) - 19.0_f64.powi(2)) * length;
    assert!(
        (r.removed_mm3 - want).abs() < 1e-3 * want,
        "{} {want}",
        r.removed_mm3
    );
    // and the simulated cut leaves just the corner the tool's nose cannot reach:
    // rε²·(1 − π/4)
    let nose = r
        .plan
        .operations
        .iter()
        .rfind(|o| o.kind == OperationKind::FinishTurning)
        .unwrap()
        .nose_radius;
    let corner = nose * nose * (1.0 - std::f64::consts::FRAC_PI_4);
    let v = &r.plan.verification;
    assert!(v.gouge_area < 1e-6, "{v:?}");
    assert!((v.leftover_area - corner).abs() < 2e-3, "{v:?} {corner}");
}

// Reference: closed form, Pappus: a 45° chamfer of width w on a cylinder of radius R takes
// the triangle w²/2 whose centroid turns at R − w/3; behind a step h in front of it, no
// chamfer wider than h fits. The part is Ø20 and Ø30 behind it.
#[test]
fn a_chamfer_is_the_triangle_of_its_edge() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let edge = |feature, width| Edit::Chamfer {
        feature,
        width,
        end: End::Front,
    };
    for (feature, radius, width) in [(1, 15.0, 1.0), (1, 15.0, 2.0), (0, 10.0, 1.0)] {
        let r = change(&part, &[edge(feature, width)]);
        let want = std::f64::consts::PI * width * width * (radius - width / 3.0);
        // the envelope stands U/2 = 1 µm above the surface
        let above = std::f64::consts::TAU * radius * width * 0.002;
        assert!(
            (r.removed_mm3 - want).abs() < above,
            "{} {want}",
            r.removed_mm3
        );
        let v = &r.plan.verification;
        assert!(v.gouge_area < 1e-6, "{v:?}");
        assert!(v.leftover_area < 5e-3, "{v:?}");
        r.post(&Settings::default()).unwrap();
    }
    let refused = |edits: &[Edit]| plan(&Settings::default(), &part, HELD, edits).unwrap_err();
    assert!(
        matches!(refused(&[edge(1, 5.5)]), ReworkError::ChamferTooLarge { largest, .. } if (largest - 5.0).abs() < 0.011)
    );
    assert!(matches!(refused(&[edge(1, 0.0)]), ReworkError::Size(_)));
    // on the size the surface has after the other edit: Ø28, so the step is 4 mm
    let smaller = Edit::Diameter {
        feature: 1,
        diameter: 28.0,
    };
    let limited = plan(&Settings::default(), &part, HELD, &[smaller, edge(1, 4.5)]);
    assert!(limited.is_err());
}

// Reference: scan_collar_shaft.py: the part has a 1 × 45° chamfer in front.
#[test]
fn a_chamfer_the_part_has_is_not_cut_again() {
    let part = collar_shaft();
    let edge = |width| Edit::Chamfer {
        feature: 1,
        width,
        end: End::Front,
    };
    let e = plan(&Settings::default(), &part, HELD, &[edge(0.9)]).unwrap_err();
    assert!(matches!(e, ReworkError::ChamferThere(..)), "{e}");
    let r = change(&part, &[edge(1.5)]);
    let v = &r.plan.verification;
    assert!(v.gouge_area < 1e-6 && v.leftover_area < 5e-3, "{v:?}");
}

// Reference: closed form: outside the edited stretch the material before and after is the
// same. Stretches from scan_collar_shaft.py, a sample spacing (0.2 mm) wider for its ends.
#[test]
fn surfaces_nobody_edited_are_not_touched() {
    let part = collar_shaft();
    for (edit, stretch) in [
        (
            Edit::Diameter {
                feature: 1,
                diameter: 19.6,
            },
            (-21.2, -0.5),
        ),
        (
            Edit::Diameter {
                feature: 1,
                diameter: 18.0,
            },
            (-21.2, 0.0),
        ),
        (
            Edit::Diameter {
                feature: 3,
                diameter: 19.0,
            },
            (-30.0, -23.8),
        ),
        (
            Edit::Groove {
                z_front: -8.0,
                z_back: -12.0,
                diameter: 16.0,
            },
            (-12.0 - 1e-3, -8.0 + 1e-3),
        ),
    ] {
        let r = change(&part, std::slice::from_ref(&edit));
        let (before, after) = (r.plan.workpiece.stock(), r.plan.remaining_material());
        for (z0, z1) in [(-75.0, stretch.0), (stretch.1, 1.0)] {
            let gone = between(&before, z0, z1)
                .difference(&between(&after, z0, z1))
                .unsigned_area();
            assert!(gone < 1e-6, "{edit:?}: {gone} mm² gone at z {z0}…{z1}");
        }
        assert!(
            before.difference(&after).unsigned_area() > 0.1,
            "{edit:?} cuts nothing"
        );
        let v = &r.plan.verification;
        assert!(
            v.gouge_area < 1e-6 && v.leftover_area < 0.05,
            "{edit:?}: {v:?}"
        );
        assert!(r.plan.warnings.iter().all(|w| !w.is_critical()), "{edit:?}");
        let blade = r
            .plan
            .operations
            .iter()
            .any(|o| o.kind == OperationKind::Grooving);
        assert_eq!(blade, matches!(edit, Edit::Groove { .. }), "{edit:?}");
    }
}

// Reference: the blades of the default tool set are wider than the part's 3 mm groove
// (QA1212R-03 as measured, 3.5 mm): deepening it cannot be planned, and the refusal has to say why.
#[test]
fn a_groove_no_blade_fits_is_refused_with_the_reason() {
    let deeper = Edit::Diameter {
        feature: 2,
        diameter: 16.0,
    };
    let e = plan(&Settings::default(), &collar_shaft(), HELD, &[deeper]).unwrap_err();
    assert!(
        matches!(&e, ReworkError::NothingCut(why) if why.contains("groove")),
        "{e:?}"
    );
}

// Reference: DIN EN ISO 286-2:2019-09, Ø19 h6: 0/−13 µm, so its middle is Ø18.9935.
#[test]
fn a_fit_is_turned_to_the_middle_of_its_zone() {
    let r = change(
        &collar_shaft(),
        &[Edit::Fit {
            feature: 3,
            fit: FitRequest::parse("Ø19 h6").unwrap(),
        }],
    );
    let at = |z: f64| {
        r.contour
            .windows(2)
            .find(|w| z < w[0].z && z > w[1].z)
            .map(|w| 2.0 * w[0].r)
            .unwrap()
    };
    assert!((at(-27.0) - 18.9935).abs() < 1e-9);
    assert!((at(-10.0) - 20.012).abs() < 0.005);
}

// Reference: turning only removes material, and a surface true to the spindle has to lie
// under the lowest spot of one that runs out (closed form: Ø20.012 − 2·4 µm, less U).
#[test]
fn edits_the_part_has_no_material_for_are_refused() {
    let part = collar_shaft();
    let ask = |e: Edit| plan(&Settings::default(), &part, HELD, &[e]).unwrap_err();
    let turn = |feature, diameter| ask(Edit::Diameter { feature, diameter });
    let too_large = turn(1, 20.006);
    assert!(matches!(too_large, ReworkError::TooLarge { .. }));
    let says = too_large.to_string();
    assert!(
        says.contains("only removes material") && says.contains("runs out"),
        "{says}"
    );
    assert!(matches!(turn(1, f64::NAN), ReworkError::Size(_)));
    assert!(matches!(turn(1, 0.0), ReworkError::Size(_)));
    assert!(matches!(turn(0, 9.0), ReworkError::NotADiameter(_)));
    assert!(matches!(turn(9, 9.0), ReworkError::NoFeature(9)));
    // the collar goes on into the jaws
    assert!(matches!(turn(4, 29.0), ReworkError::InChuck { .. }));
    let groove = Edit::Groove {
        z_front: -19.0,
        z_back: -23.0,
        diameter: 15.0,
    };
    assert!(matches!(ask(groove), ReworkError::GrooveOffPart(..)));
    assert_eq!(
        plan(&Settings::default(), &part, HELD, &[]).unwrap_err(),
        ReworkError::NoEdits
    );
}

// Reference: closed form. Moving the shoulder of a Ø30 collar by t, down to the Ø19 cut in
// front of it, takes the ring π/4·(D² − d²)·t more (Pappus), and the step in front of the
// shoulder goes with it.
#[test]
fn a_shoulder_moves_by_its_ring_and_takes_the_step_along() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let turn = Edit::Diameter {
        feature: 0,
        diameter: 19.0,
    };
    let says_step = |r: &Rework| r.plan.warnings.iter().any(|w| w.message.contains("a step"));
    let with_step = change(&part, std::slice::from_ref(&turn));
    assert!(says_step(&with_step));
    for t in [0.1, 2.0] {
        let shoulder = Edit::Shoulder {
            feature: 1,
            depth: t,
        };
        let r = change(&part, &[turn.clone(), shoulder]);
        assert!(!says_step(&r), "{t}");
        // the envelope stands U/2 = 1 µm over both surfaces
        let ring = |d: f64, l: f64| {
            std::f64::consts::FRAC_PI_4 * ((d + 0.002).powi(2) - 19.0_f64.powi(2)) * l
        };
        let want = ring(20.0, 20.05) + ring(30.0, t);
        assert!(
            (r.removed_mm3 - want).abs() < 1e-3 * want,
            "{t}: {} {want}",
            r.removed_mm3
        );
        let left = r.plan.remaining_material();
        let ridge = between(&left, -20.04, -19.96).unsigned_area() / 0.08;
        assert!(
            ridge < 9.5 + 0.25,
            "{t}: Ø{} before the shoulder",
            2.0 * ridge
        );
        assert!(r.plan.verification.gouge_area < 1e-6);
        r.post(&Settings::default()).unwrap();
    }
    let refused = |feature, depth| {
        let e = Edit::Shoulder { feature, depth };
        plan(&Settings::default(), &part, HELD, &[e]).unwrap_err()
    };
    assert!(matches!(refused(1, 0.05), ReworkError::Shoulder(..)));
    assert!(matches!(refused(0, 1.0), ReworkError::Shoulder(..)));
    // into the jaws
    assert!(matches!(refused(1, 29.5), ReworkError::InChuck { .. }));
}

// Reference: closed form. Facing t off a shaft takes the disc π/4·D²·t (Pappus); the part is
// t shorter; a 45° chamfer on the new edge takes its ring, π·w²·(R − w/3).
#[test]
fn facing_takes_a_disc_and_moves_the_zero() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let pi = std::f64::consts::PI;
    for t in [0.1, 3.0] {
        let face = Edit::Face { depth: t };
        let r = change(&part, std::slice::from_ref(&face));
        let disc = pi * 10.001_f64.powi(2) * t;
        assert!((r.removed_mm3 - disc).abs() < 1e-6 * disc, "{t}");
        assert!((r.faced - t).abs() < 1e-12);
        assert!((r.contour[0].z + t).abs() < 1e-9, "{:?}", r.contour[0]);
        // nothing stands in front of the program's zero, and the jaws moved with the part
        let left = r.plan.remaining_material();
        assert!(between(&left, 1e-3, 100.0).unsigned_area() < 1e-6, "{t}");
        assert!((r.plan.workpiece.chuck_face - (HELD.chuck_face_z + t)).abs() < 1e-12);
        // the shoulder and both surfaces stay
        let length = between(&left, -20.0 + t, 0.0).unsigned_area() / 10.001;
        assert!((length - (20.0 - t)).abs() < 1e-3, "{t}: {length}");
        assert!(r.plan.verification.gouge_area < 1e-6);
        let kinds: Vec<_> = r.plan.operations.iter().map(|o| o.kind).collect();
        use OperationKind::{Facing, FinishFacing};
        assert!(
            kinds.iter().all(|k| matches!(k, Facing | FinishFacing)),
            "{kinds:?}"
        );
        let (program, _) = r.post(&Settings::default()).unwrap();
        let said = format!("{t:.2} mm behind its scanned front face");
        // the header is wrapped into lines of comment
        let header = program.text.replace(")\n(", " ");
        assert!(header.contains(&said), "{t}");

        let w = 1.0;
        let edge = Edit::Chamfer {
            feature: 0,
            width: w,
            end: End::Front,
        };
        let r = change(&part, &[face, edge]);
        let corner = r.contour[0];
        assert!(
            (corner.r - 9.0).abs() < 1e-9,
            "no point is left where the edge was"
        );
        // the envelope stands 1 µm over the surface the chamfer starts on
        let ring = pi * w * w * (10.0 - w / 3.0);
        assert!((r.removed_mm3 - disc - ring).abs() < 0.1, "{t}");
        assert!(r.plan.verification.gouge_area < 1e-6);
    }
    let refused = |edits: &[Edit]| plan(&Settings::default(), &part, HELD, edits).unwrap_err();
    let face = |depth| Edit::Face { depth };
    let turn = Edit::Diameter {
        feature: 0,
        diameter: 19.0,
    };
    let groove = Edit::Groove {
        z_front: -4.0,
        z_back: -8.0,
        diameter: 16.0,
    };
    assert!(matches!(refused(&[face(0.05)]), ReworkError::Face(_)));
    assert!(matches!(
        refused(&[face(1.0), face(1.0)]),
        ReworkError::Face(_)
    ));
    assert!(matches!(refused(&[face(20.5), turn]), ReworkError::Face(_)));
    assert!(matches!(
        refused(&[face(5.0), groove]),
        ReworkError::Face(_)
    ));
    assert!(matches!(
        refused(&[face(49.9)]),
        ReworkError::InChuck { .. }
    ));
}

// Reference: closed form (Pappus). A quarter circle of radius q on an edge of radius R takes
// the square less the quarter disc: A = q²(1 − π/4), its centroid q·(10 − 3π)/(12 − 3π) under
// the edge. In front of a shoulder, on the front face, and on the new face of a shorter part.
#[test]
fn a_radius_takes_the_square_less_the_quarter_disc() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let pi = std::f64::consts::PI;
    for (feature, edge, q, faced) in [
        (0, 10.0, 0.5, 0.0),
        (0, 10.0, 3.0, 0.0),
        (1, 15.0, 2.0, 0.0),
        (0, 10.0, 2.0, 4.0),
    ] {
        let mut edits = vec![Edit::Round {
            feature,
            radius: q,
            end: End::Front,
        }];
        let mut want = 0.0;
        if faced > 0.0 {
            edits.push(Edit::Face { depth: faced });
            want += pi * 10.001_f64.powi(2) * faced;
        }
        let r = change(&part, &edits);
        // the scan's edge is broken no finer than its bins: 1 µm of envelope over q
        let area = q * q * (1.0 - pi / 4.0);
        want += 2.0 * pi * area * (edge - q * (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi));
        let slack = 2.0 * pi * edge * q * 3e-3;
        assert!(
            (r.removed_mm3 - want).abs() < slack,
            "R{q}: {} mm³, {want}",
            r.removed_mm3
        );
        assert!(r.plan.verification.gouge_area < 1e-6, "R{q}");
        // every point of the new contour beside the edge lies on the arc
        let shoulder = if feature == 0 { 0.0 } else { -20.05 } - faced;
        let on: Vec<f64> = r
            .contour
            .iter()
            .filter(|p| p.z <= shoulder + 1e-9 && p.z > shoulder - q && p.r > edge - q)
            .map(|p| (p.z - (shoulder - q)).hypot(p.r - (edge - q)))
            .collect();
        assert!(on.len() > 5, "R{q}: {on:?}");
        assert!(on.iter().all(|d| (d - q).abs() < 2e-3), "R{q}: {on:?}");
        r.post(&Settings::default()).unwrap();
    }
    let refused = |feature, radius, end| {
        let e = Edit::Round {
            feature,
            radius,
            end,
        };
        plan(&Settings::default(), &part, HELD, &[e]).unwrap_err()
    };
    assert!(matches!(
        refused(1, 6.0, End::Front),
        ReworkError::ChamferTooLarge { .. }
    ));
    assert!(matches!(
        refused(0, 1.0, End::Back),
        ReworkError::NoEdge(..)
    ));
    assert!(matches!(refused(0, 0.0, End::Front), ReworkError::Size(_)));
}

// Reference: closed form (Pappus). A fillet of radius q in the corner between a shaft of
// radius r and a shoulder leaves the square less the quarter disc, A = q²(1 − π/4), its
// centroid q·(10 − 3π)/(12 − 3π) over the shaft.
#[test]
fn a_fillet_leaves_the_square_less_the_quarter_disc() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let pi = std::f64::consts::PI;
    let turn = Edit::Diameter {
        feature: 0,
        diameter: 18.0,
    };
    let shoulder = Edit::Shoulder {
        feature: 1,
        depth: 3.0,
    };
    let without = change(&part, &[turn.clone(), shoulder.clone()]).removed_mm3;
    for q in [0.8, 2.0, 3.0] {
        let edits = [
            turn.clone(),
            shoulder.clone(),
            Edit::Fillet {
                feature: 0,
                radius: q,
            },
        ];
        let r = change(&part, &edits);
        let area = q * q * (1.0 - pi / 4.0);
        let want = 2.0 * pi * area * (9.0 + q * (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi));
        let kept = without - r.removed_mm3;
        // the straight pieces lie up to 1 µm off the arc, q·π/2 long
        let slack = 2.0 * pi * (9.0 + q) * q * pi / 2.0 * 1e-3;
        assert!((kept - want).abs() < slack, "R{q}: {kept} {want}");
        assert!(r.plan.verification.gouge_area < 1e-6, "R{q}");
        // cut as an arc about its centre
        let (z, x) = (-23.05 + q, 9.0 + q);
        let on: Vec<f64> = r
            .contour
            .iter()
            .filter(|p| p.z < z - 1e-6 && p.z > -23.05 + 1e-6)
            .map(|p| (p.z - z).hypot(p.r - x))
            .collect();
        assert!(
            on.len() > 5 && on.iter().all(|d| (d - q).abs() < 2e-3),
            "R{q}: {on:?}"
        );
        let left = r.plan.remaining_material();
        let middle = q * std::f64::consts::FRAC_1_SQRT_2;
        let at = between(&left, z - middle - 0.005, z - middle + 0.005).unsigned_area() / 0.01;
        assert!((at - (x - middle)).abs() < 0.02, "R{q}: {at}");
        let (program, _) = r.post(&Settings::default()).unwrap();
        assert!(program.text.contains("G02"), "R{q}");
    }
    let refused = |edits: &[Edit]| plan(&Settings::default(), &part, HELD, edits).unwrap_err();
    let fillet = |radius| Edit::Fillet { feature: 0, radius };
    // nothing turned; no material where the shoulder stays; larger than the step
    for edits in [
        vec![fillet(1.0)],
        vec![turn.clone(), fillet(3.0)],
        vec![turn, shoulder, fillet(7.0)],
    ] {
        let e = refused(&edits);
        assert!(matches!(e, ReworkError::Fillet(..)), "{e}");
    }
}

// Reference: ISO 965-1 (M20×1.5-6g: es = −32 µm and Td = 236 µm, so the crest is turned to
// Ø19.850, the middle; Td2 = 140 µm) and DIN 13-1 (d3 = d − 1.22687·P = Ø18.160, so the root
// is cut to 18.160 − 0.032 − 0.070 = Ø18.058); Pappus for the
// chamfer the thread starts on.
#[test]
fn a_thread_is_cut_on_its_crest_behind_a_chamfer() {
    let p = profile(60, |z| {
        Some(match z {
            z if z > -20.05 => 10.05,
            z if z > -24.05 => 8.0,
            _ => 15.0,
        })
    });
    let part = ScannedPart::from_profile(&p).unwrap();
    let thread = MetricThread::parse("M20x1.5-6g", false).unwrap();
    let cut = |feature, length| Edit::Thread {
        feature,
        thread,
        length,
    };
    for (faced, length) in [(0.0, None), (3.0, Some(8.0))] {
        let mut edits = vec![cut(0, length)];
        if faced > 0.0 {
            edits.push(Edit::Face { depth: faced });
        }
        let r = change(&part, &edits);
        let c = r.plan.operations.iter().find_map(|o| o.thread).unwrap();
        assert!((c.pitch - 1.5).abs() < 1e-12);
        let crest = r.contour.iter().filter(|p| p.z > -20.0);
        let d = 2.0 * crest.map(|p| p.r).fold(0.0, f64::max);
        assert!((d - 19.850).abs() < 1e-3, "crest Ø{d}");
        // the simulation takes the thread down to its root
        let left = r.plan.remaining_material();
        let d = 2.0 * between(&left, -6.0, -5.0).unsigned_area();
        assert!((d - 18.058).abs() < 2e-3, "root Ø{d}");
        match length {
            Some(l) => assert!((c.z_end + l).abs() < 1e-9, "{c:?}"),
            // not into the shoulder behind the groove
            None => assert!(c.z_end < -18.0 && c.z_end > -24.05, "{c:?}"),
        }
        // the chamfer reaches the root and is no larger than the next tenth
        let w = 9.925 - r.contour[0].r;
        assert!((0.89..1.001).contains(&w), "chamfer {w}");
        let pi = std::f64::consts::PI;
        let length = 20.05 - faced;
        let want = pi * 10.051_f64.powi(2) * faced
            + pi * (10.051_f64.powi(2) - 9.925_f64.powi(2)) * length
            + pi * w * w * (9.925 - w / 3.0);
        assert!(
            (r.removed_mm3 - want).abs() < 0.01 * want,
            "{} {want}",
            r.removed_mm3
        );
        assert!(r.plan.verification.gouge_area < 1e-6);
        let (program, _) = r.post(&Settings::default()).unwrap();
        // synchronised passes, the last ones on the root
        let (_, thread) = program.text.split_once("G33").unwrap();
        assert!(thread.contains("K1.5") && thread.contains("X18.058"));
    }
    let refused = |edits: &[Edit]| plan(&Settings::default(), &part, HELD, edits).unwrap_err();
    assert!(matches!(
        refused(&[
            cut(0, None),
            Edit::Diameter {
                feature: 0,
                diameter: 19.0
            }
        ]),
        ReworkError::Thread(..)
    ));
    let inside = Edit::Thread {
        feature: 0,
        thread: MetricThread::parse("M20x1.5", true).unwrap(),
        length: None,
    };
    assert!(matches!(refused(&[inside]), ReworkError::Thread(..)));
    let larger = Edit::Thread {
        feature: 0,
        thread: MetricThread::parse("M22", false).unwrap(),
        length: None,
    };
    assert!(matches!(refused(&[larger]), ReworkError::TooLarge { .. }));
    let in_front = |diameter| {
        Inside::Bored(vec![Bore {
            diameter,
            z_front: 0.0,
            z_back: Some(-15.0),
        }])
    };
    // over a bore the root counts, Ø18.058, and the chamfer in front of it, 1 mm below the
    // crest: 9.925 − 1 − 8.5 = 0.425 mm
    let bored = in_front(17.0);
    let r = plan_in(&sharp(), &part, HELD, &bored, &[cut(0, None)]).unwrap();
    assert!(
        (r.wall.unwrap().thickness - 0.425).abs() < 0.01,
        "{:?}",
        r.wall
    );
    let open = in_front(18.5);
    assert!(matches!(
        plan_in(&sharp(), &part, HELD, &open, &[cut(0, None)]).unwrap_err(),
        ReworkError::IntoBore { .. }
    ));
}

// Reference: DIN 13-1 and ISO 965-1 for the roots (d3 + es, 6g).
#[test]
fn a_thread_needs_a_way_in_and_a_groove_its_blade() {
    let p = profile(60, |z| {
        Some(match z {
            z if z > -8.05 => 9.0,
            z if z > -30.05 => 9.0 + 1.05,
            _ => 15.0,
        })
    });
    let part = ScannedPart::from_profile(&p).unwrap();
    let m20 = |pitch: &str| Edit::Thread {
        feature: 1,
        thread: MetricThread::parse(&format!("M20x{pitch}"), false).unwrap(),
        length: Some(10.0),
    };
    // the root of an M20×1.5 is Ø18.13, over the Ø18 in front; an M20×2's is Ø17.51
    plan(&Settings::default(), &part, HELD, &[m20("1.5")]).unwrap();
    let e = plan(&Settings::default(), &part, HELD, &[m20("2")]).unwrap_err();
    assert!(matches!(e, ReworkError::Thread(..)), "{e}");
    // one edit that can be cut does not hide a groove that cannot
    let edits = [
        Edit::Face { depth: 1.0 },
        Edit::Groove {
            z_front: -20.0,
            z_back: -20.8,
            diameter: 19.0,
        },
    ];
    let e = plan(&Settings::default(), &part, HELD, &edits).unwrap_err();
    assert!(matches!(e, ReworkError::NothingCut(_)), "{e}");
}

// Reference: closed form, as for the front edge; whether a tool gets there is its geometry
// (ISO 3002-1): behind a tool of κr 93° an insert of εr trails at κr' = 87° − εr, 32° for
// the set's 55° DCMT (ISO 1832) and 52° for a 35° VBMT, so only the second one cuts 45°.
#[test]
fn an_edge_towards_the_chuck_needs_a_slim_insert() {
    let p = profile(60, |z| {
        Some(match z {
            z if z > -20.05 => 10.0,
            z if z > -30.05 => 8.0,
            _ => 15.0,
        })
    });
    let part = ScannedPart::from_profile(&p).unwrap();
    let edge = Edit::Chamfer {
        feature: 0,
        width: 1.0,
        end: End::Back,
    };
    let e = plan(&sharp(), &part, HELD, std::slice::from_ref(&edge)).unwrap_err();
    assert!(matches!(e, ReworkError::ChamferNotCut(_)), "{e}");
    let slim = Settings {
        tools: intuicam_tooling::ToolLibrary::builtin_by_id("generic-25mm").unwrap(),
        ..sharp()
    };
    let r = plan(&slim, &part, HELD, &[edge]).unwrap();
    let want = std::f64::consts::PI * (10.0 - 1.0 / 3.0);
    assert!(
        (r.removed_mm3 - want).abs() < 0.13,
        "{} {want}",
        r.removed_mm3
    );
    let v = &r.plan.verification;
    assert!(v.gouge_area < 1e-6 && v.leftover_area < 5e-3, "{v:?}");
}

// Reference: ISO 13715 (edges left undefined are broken); the size is the note's middle,
// 0.2 mm × 45°, so a new edge at radius R loses a triangle of Pappus volume
// 2π·(w²/2)·(R − w/3). Values of the standard's table unverified.
#[test]
fn new_edges_are_broken_and_old_ones_left() {
    let p = profile(60, |z| Some(if z > -20.05 { 10.0 } else { 15.0 }));
    let part = ScannedPart::from_profile(&p).unwrap();
    let edits = [Edit::Diameter {
        feature: 0,
        diameter: 19.0,
    }];
    let with = plan(&Settings::default(), &part, HELD, &edits).unwrap();
    let without = change(&part, &edits);
    let want = std::f64::consts::PI * 0.04 * (9.5 - 0.2 / 3.0);
    let got = with.removed_mm3 - without.removed_mm3;
    assert!((got - want).abs() < 1e-3, "{got} {want}");
    // the collar's own edge stays
    let at = |r: &Rework| between(&r.plan.remaining_material(), -20.2, -20.06).unsigned_area();
    assert!((at(&with) - at(&without)).abs() < 1e-9);
    assert!(with.plan.verification.gouge_area < 1e-6);
    // a groove's front rim faces the chuck: the set has no tool for it, and the plan says so
    let groove = [Edit::Groove {
        z_front: -8.0,
        z_back: -12.0,
        diameter: 16.0,
    }];
    let r = plan(&Settings::default(), &part, HELD, &groove).unwrap();
    assert!(r
        .plan
        .warnings
        .iter()
        .any(|w| w.message.contains("new edge at z -8.00: it stays sharp")));
}

const GROOVE: Edit = Edit::Groove {
    z_front: -8.0,
    z_back: -12.0,
    diameter: 16.0,
};

fn tube() -> ScannedPart {
    ScannedPart::from_profile(&profile(60, |_| Some(10.0))).unwrap()
}

// Reference: closed form: a Ø16 groove over a bore of Ø d leaves (16 − d)/2, over the floor
// of a blind bore the shortest way to its edge. The stock has the bore's volume less
// (Pappus).
#[test]
fn a_cut_leaves_a_wall_over_the_bore_or_is_refused() {
    let part = tube();
    let ask = |inside: &Inside| plan_in(&sharp(), &part, HELD, inside, &[GROOVE]);
    let bored = |b: Bore| Inside::Bored(vec![b]);
    let solid = ask(&Inside::Solid).unwrap();
    assert_eq!(solid.wall, None);
    let r = ask(&bored(Bore::through(10.0))).unwrap();
    assert!((r.wall.unwrap().thickness - 3.0).abs() < 1e-9);
    assert!((r.removed_mm3 - solid.removed_mm3).abs() < 1e-6);
    let volume =
        |r: &Rework| intuicam_cam::multi_setup::pappus_volume_mm3(&r.plan.workpiece.stock());
    let bore = std::f64::consts::FRAC_PI_4 * 100.0 * 75.0;
    assert!((volume(&solid) - volume(&r) - bore).abs() < 1e-6 * bore);
    assert!(r.plan.verification.gouge_area < 1e-6);
    // the program says what it was made for
    let (program, _) = r.post(&Settings::default()).unwrap();
    assert!(program.text.contains("bore D10 through as stated"));
    assert!(solid.blank.contains("solid as stated"));

    // blind, ending 0.3 mm in front of and 0.4 mm over the groove's floor: 0.5 mm
    let blind = Bore {
        diameter: 15.2,
        z_front: 0.0,
        z_back: Some(-7.7),
    };
    let w = ask(&bored(blind)).unwrap().wall.unwrap();
    assert!((w.thickness - 0.5).abs() < 1e-9, "{w:?}");

    for d in [16.0, 17.0] {
        let e = ask(&bored(Bore::through(d))).unwrap_err();
        assert!(matches!(e, ReworkError::IntoBore { .. }), "{e}");
    }
    for bad in [
        Inside::Bored(vec![]),
        bored(Bore::through(20.01)),
        bored(Bore::through(f64::NAN)),
        bored(Bore {
            diameter: 5.0,
            z_front: -5.0,
            z_back: Some(-9.0),
        }),
    ] {
        let e = ask(&bad).unwrap_err();
        assert!(matches!(e, ReworkError::Inside(_)), "{bad:?}: {e}");
    }
}

// Reference: Timoshenko & Woinowsky-Krieger §19 and §114 through
// `intuicam_tooling::wall::min_wall_under_cut` (its own tests hold it against the book);
// the force is Kienzle's for the blade's width. A wall under that limit is not released.
#[test]
fn a_wall_too_thin_for_the_cut_is_not_released() {
    let settings = sharp();
    let part = tube();
    let ask = |d: f64| {
        let inside = Inside::Bored(vec![Bore::through(d)]);
        plan_in(&settings, &part, HELD, &inside, &[GROOVE]).unwrap()
    };
    let r = ask(10.0);
    let op = r
        .plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::Grooving)
        .unwrap();
    let blade = match settings.tools.get(&op.tool_id).unwrap().kind {
        intuicam_tooling::ToolKind::Grooving { width, .. }
        | intuicam_tooling::ToolKind::Parting { width, .. } => width,
        _ => unreachable!(),
    };
    let f = op.cutting.feed_per_rev;
    let m = &settings.material;
    let force = m.specific_cutting_force(f * 0.996) * blade * f;
    let least = intuicam_tooling::wall::min_wall_under_cut(
        force,
        8.0,
        blade,
        m.poisson_ratio.unwrap_or(0.3),
        m.yield_strength.unwrap(),
    );
    assert!(ask(16.0 - 2.0 * (least + 0.02)).post(&settings).is_ok());
    let thin = ask(16.0 - 2.0 * (least - 0.02));
    let e = thin.post(&settings).unwrap_err().to_string();
    assert!(e.contains("too thin"), "{e}");
}

/// One turn of a scan from 12 angles, 30° apart, starting at `start`: smallest, mean and
/// largest radius of a silhouette `h(θ)`.
fn turn(h: impl Fn(f64) -> f64, start: f64) -> (f64, f64, f64) {
    let r: Vec<f64> = (0..12)
        .map(|k| h(start + f64::from(k) * std::f64::consts::PI / 6.0))
        .collect();
    (
        r.iter().copied().fold(f64::INFINITY, f64::min),
        r.iter().sum::<f64>() / 12.0,
        r.iter().copied().fold(0.0, f64::max),
    )
}

/// The profile of a Ø20 shaft with the silhouette `h` at z −15…−25. `flagged` marks it as
/// the scanner does (a section 20 µm out of round has the transition flag).
fn shaft_with(h: &dyn Fn(f64) -> f64, flagged: bool) -> MeasuredProfile {
    let mut p = profile(60, |_| Some(10.0));
    for (i, s) in p.samples.iter_mut().enumerate() {
        s.n = 12;
        if (-25.0..=-15.0).contains(&s.z.unwrap()) {
            #[allow(clippy::cast_precision_loss)]
            let (lo, mean, hi) = turn(h, 0.1 * i as f64);
            (s.r_min, s.r_mean, s.r_max) = (Some(lo), Some(mean), Some(hi));
            s.flags = u32::from(flagged);
        }
    }
    p
}

// Reference: closed form: a Ø20 shaft with an R5 front edge (centre z −5, r 5), an R3
// fillet (centre z −27, r 13) up to a Ø40 collar, sampled every 0.1 mm; the scanner flags
// what changes by more than 20 µm a sample (its `shoulder_um`).
#[test]
fn radii_are_read_as_arcs() {
    let h = |z: f64| {
        if z > -5.0 {
            5.0 + (25.0 - (z + 5.0).powi(2)).max(0.0).sqrt()
        } else if z > -27.0 {
            10.0
        } else if z > -30.0 {
            13.0 - (9.0 - (z + 27.0).powi(2)).max(0.0).sqrt()
        } else {
            20.0
        }
    };
    let mut p = profile(60, |z| Some(h(z)));
    for (i, s) in p.samples.iter_mut().enumerate() {
        let z = s.z.unwrap();
        // noise within the uncertainty of the radius, 1 µm
        s.r_mean = s
            .r_mean
            .map(|r| r + [0.0, 4e-4, -3e-4, 5e-4, -5e-4][i * i % 5]);
        s.flags = u32::from((h(z + 0.1) - h(z)).abs().max((h(z) - h(z - 0.1)).abs()) > 0.020);
    }
    let part = ScannedPart::from_profile(&p).unwrap();
    let kinds: Vec<_> = part.features.iter().map(|f| f.kind).collect();
    use FeatureKind::{Diameter, Round};
    assert_eq!(
        kinds,
        [Round, Diameter, Round, Diameter],
        "{:?}",
        part.features
    );
    for (i, radius, front, back) in [(0, 5.0, 0.0, -5.0), (2, 3.0, -27.0, -30.0)] {
        let f = &part.features[i];
        assert!((f.radius - radius).abs() < 0.02 * radius, "{f:?}");
        assert!((f.z_front - front).abs() < 0.15, "{f:?}");
        assert!((f.z_back - back).abs() < 0.25, "{f:?}");
        assert!(f.measured.is_none());
    }
    // the shaft made smaller goes out over the rounded edge and stops at the fillet
    let r = change(
        &part,
        &[Edit::Diameter {
            feature: 1,
            diameter: 19.0,
        }],
    );
    let (before, after) = (r.plan.workpiece.stock(), r.plan.remaining_material());
    let gone = between(&before, -75.0, -27.2)
        .difference(&between(&after, -75.0, -27.2))
        .unsigned_area();
    assert!(gone < 1e-6, "{gone} mm² of the fillet gone");
    let front = between(&after, -4.0, -3.0).unsigned_area();
    assert!(front < 9.5 + 0.01, "Ø{} over the rounded edge", 2.0 * front);
}

// Reference: closed form. The silhouette of a convex section is its support function: a
// hexagon of width s across flats reads between s/2 (on a flat) and its corner s/√3, and
// R·cos φ at φ from a corner; a flat at a distance reads that distance; a keyway of width b
// is seen as the flat between its edges, √(R² − (b/2)²); a circle off the axis by e reads
// R + e·cos θ and is round.
#[test]
fn flats_hexagons_and_keyways_are_not_round_and_stay() {
    use std::f64::consts::{FRAC_PI_3, PI};
    let corner = 17.0 / 3.0_f64.sqrt();
    let hexagon = move |t: f64| {
        let near = (t + PI / 6.0).rem_euclid(FRAC_PI_3) - PI / 6.0;
        corner * near.cos()
    };
    // support function of a Ø20 circle cut at the distance a: the flat's corners stand at
    // ±acos(a/R)
    let cut = |a: f64| {
        move |t: f64| {
            let half = (a / 10.0).acos();
            let t = (t + PI).rem_euclid(2.0 * PI) - PI;
            if t.abs() < half {
                10.0 * (half - t.abs()).cos()
            } else {
                10.0
            }
        }
    };
    let flat = cut(9.0);
    let keyway = cut((100.0_f64 - 9.0).sqrt());
    // name, silhouette, smallest and largest diameter
    type Shape<'a> = (&'a str, &'a dyn Fn(f64) -> f64, f64, f64);
    let shapes: [Shape<'_>; 3] = [
        ("hexagon", &hexagon, 17.0, 2.0 * corner),
        ("flat", &flat, 18.0, 20.0),
        ("keyway", &keyway, 2.0 * 91.0_f64.sqrt(), 20.0),
    ];
    for (name, h, least, most) in shapes {
        for flagged in [false, true] {
            let part = ScannedPart::from_profile(&shaft_with(h, flagged)).unwrap();
            assert_eq!(part.not_round.len(), 1, "{name}: {:?}", part.not_round);
            let n = part.not_round[0];
            assert!((n.z_front + 15.0).abs() <= 0.1, "{name}: {n:?}");
            assert!((n.z_back + 25.0).abs() <= 0.1, "{name}: {n:?}");
            // one of all the angles comes within a degree or two of a flat and a corner
            assert!((n.d_min - least).abs() < 0.02 * least, "{name}: {n:?}");
            assert!((n.d_max - most).abs() < 0.001 * most, "{name}: {n:?}");
            // the shaft in front and behind are two features of their own
            assert_eq!(part.features.len(), 2, "{name}: {:?}", part.features);
            assert!(part.features.iter().all(|f| f.measured.is_some()));
            let e = plan(
                &sharp(),
                &part,
                HELD,
                &[Edit::Groove {
                    z_front: -13.0,
                    z_back: -17.0,
                    diameter: 15.0,
                }],
            );
            assert!(
                matches!(
                    e,
                    Err(ReworkError::NotRound { .. } | ReworkError::GrooveOffPart(..))
                ),
                "{name}: {e:?}"
            );
            // beside it the shaft can be turned, and the stretch stays whole
            let r = change(
                &part,
                &[Edit::Diameter {
                    feature: 0,
                    diameter: 19.0,
                }],
            );
            let (before, after) = (r.plan.workpiece.stock(), r.plan.remaining_material());
            let gone = between(&before, -75.0, -15.0)
                .difference(&between(&after, -75.0, -15.0))
                .unsigned_area();
            assert!(gone < 1e-6, "{name}: {gone} mm² gone");
            assert!(r
                .plan
                .warnings
                .iter()
                .any(|w| w.message.contains("not round")));
            // no corner of the hexagon stands over the material the tools expect
            let top = part
                .envelope
                .iter()
                .filter(|l| l.z_front < -15.2 && l.z_back > -24.8)
                .map(|l| l.r)
                .fold(f64::INFINITY, f64::min);
            assert!(2.0 * top >= most - 1e-9, "{name}: {top}");
        }
    }
    // 0.3 mm off the axis, but round
    let mut p = shaft_with(&|t| 10.0 + 0.3 * t.cos(), false);
    p.samples.iter_mut().for_each(|s| {
        s.runout = s.r_max.zip(s.r_min).map(|(a, b)| a - b);
    });
    let part = ScannedPart::from_profile(&p).unwrap();
    assert!(part.not_round.is_empty(), "{:?}", part.not_round);
}

// Reference: scan_collar_shaft.py: every section of the simulated part is a circle, with
// chamfers, a groove and a shoulder that the scanner flags.
#[test]
fn shoulders_and_chamfers_are_round() {
    assert_eq!(collar_shaft().not_round, []);
    // the same shaft scanned with stops: one diameter stays one feature
    let scan = include_str!("../../../tests/reference/scan/collar_shaft_gdt_profile.json");
    let part = ScannedPart::from_profile(&MeasuredProfile::from_json(scan).unwrap()).unwrap();
    assert_eq!(part.not_round, []);
    assert_eq!(part.features.len(), 5, "{:?}", part.features);
}

/// Five changes on a part shortened by 2 mm, more than its old chamfer.
fn six_changes() -> Rework {
    change(
        &collar_shaft(),
        &[
            Edit::Face { depth: 2.0 },
            Edit::Round {
                feature: 1,
                radius: 1.5,
                end: End::Front,
            },
            Edit::Diameter {
                feature: 1,
                diameter: 19.6,
            },
            Edit::Fit {
                feature: 3,
                fit: FitRequest::parse("Ø19 h6").unwrap(),
            },
            Edit::Groove {
                z_front: -8.0,
                z_back: -12.0,
                diameter: 16.0,
            },
            Edit::Chamfer {
                feature: 4,
                width: 1.0,
                end: End::Front,
            },
        ],
    )
}

// Reference: docs/job-handoff.md (the gate: nothing critical, and the file unchanged).
#[test]
fn the_program_passes_the_usual_gate_and_says_it_comes_from_a_simulation() {
    let settings = Settings::default();
    let r = six_changes();
    let (program, readback) = r.post(&settings).unwrap();
    assert!(program.text.contains("SIMULATED"));
    let job = r.manifest(&settings, "part.ngc", &program, &readback);
    assert!(job
        .gate("part.ngc", program.text.as_bytes())
        .unwrap()
        .is_clear());
    assert!(!job.gate("part.ngc", b"G0 X0").unwrap().is_clear());
}

// Reference: LinuxCNC running the posted program on the virtual ModuLathe v2: the part cut
// from its servo-rate positions stands off the wanted one by no more than the post's
// deviation, LinuxCNC's blend (G64 P) and the trace's simplification.
#[test]
#[ignore = "needs LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR"]
fn the_change_is_cut_in_virtual_linuxcnc() {
    let lcnc = std::env::var_os("LINUXCNC_DIR").expect("set LINUXCNC_DIR");
    let sim = std::env::var_os("LINUXCNC_LATHE_SIM_DIR").expect("set LINUXCNC_LATHE_SIM_DIR");
    let (lcnc, sim) = (
        std::path::PathBuf::from(lcnc),
        std::path::PathBuf::from(sim),
    );
    let settings = Settings::default();
    let r = six_changes();
    let (program, _) = r.post(&settings).unwrap();
    let g54 = Zr::new(
        intuicam_nc::MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm
            - (HELD.chuck_face_z + r.faced),
        0.0,
    );
    let dir = std::env::temp_dir().join(format!("intuicam-rework-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |n: &str| dir.join(n);
    std::fs::write(file("prog.ngc"), &program.text).unwrap();
    std::fs::write(file("tool.tbl"), program.linuxcnc_tool_table()).unwrap();
    let index = std::fs::read_to_string(sim.join("machines.json")).unwrap();
    let index: serde_json::Value = serde_json::from_str(&index).unwrap();
    let ini = index["machines"]["modulathe-v2"]["ini"].as_str().unwrap();
    let out = std::process::Command::new("python3")
        .arg(sim.join("runner/run_sim.py"))
        .arg("--linuxcnc-dir")
        .arg(&lcnc)
        .arg("--ini")
        .arg(sim.join(ini))
        .arg("--ngc")
        .arg(file("prog.ngc"))
        .arg("--tool-table")
        .arg(file("tool.tbl"))
        .args(["--g54-x", "0", "--g54-z", &format!("{:.6}", g54.z)])
        .args(["--feed-override", "100", "--timeout", "600", "--trace"])
        .arg(file("trace.csv"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let result: serde_json::Value = serde_json::from_str(&said)
        .unwrap_or_else(|e| panic!("{e}: {said}{}", String::from_utf8_lossy(&out.stderr)));
    assert_eq!(result["ok"], true, "{result}");
    assert!(
        result["errors"].as_array().is_none_or(Vec::is_empty),
        "{result}"
    );
    let trace = std::fs::read_to_string(file("trace.csv")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let trace = intuicam_nc::MachineTrace::parse(&trace).unwrap();
    assert_eq!(trace.dropped_samples(), 0);
    let nc = intuicam_nc::read(&program.text, intuicam_nc::Dialect::LinuxCnc).unwrap();
    let first = i32::try_from(nc.motions[0].line).unwrap();
    let tools: Vec<_> = program
        .tools
        .iter()
        .map(|t| intuicam_nc::ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect();
    let (v, left, cuts) = intuicam_nc::simulate_trace(&r.plan, &trace, &tools, g54, first);
    assert_eq!(cuts.unknown_tool_samples_moving, 0);
    if let Some(p) = std::env::var_os("INTUICAM_REWORK_DUMP") {
        let rings = |m: &MultiPolygon<f64>| -> Vec<Vec<(f64, f64)>> {
            m.0.iter()
                .map(|p| p.exterior().coords().map(|c| (c.x, c.y)).collect())
                .collect()
        };
        let dump = serde_json::json!({
            "before": rings(&r.plan.workpiece.stock()), "after": rings(&left),
            "verification": v, "elapsed_s": result["program_elapsed_s"],
        });
        std::fs::write(p, dump.to_string()).unwrap();
    }
    let allowed = settings.post.deviation()
        + nc.path_tolerance_mm.unwrap()
        + intuicam_nc::trace::TRACE_SIMPLIFY_MM;
    for (what, depth) in [
        ("gouge", v.gouge_depth),
        ("rapid collision", v.rapid_collision_depth),
        ("holder collision", v.holder_collision_depth),
        ("fixture collision", v.fixture_collision_depth),
    ] {
        assert!(depth <= allowed, "{what} {depth} mm > {allowed} mm");
    }
    // the diameters as cut, in the middle of each edited stretch; halfway up the chamfer the
    // collar is 1 mm smaller
    let collar = collar_shaft().features[4].clone();
    for (z, d) in [
        (-5.0, 19.6),
        (-16.0, 19.6),
        (-10.0, 16.0),
        (-27.0, 18.9935),
        (collar.z_front - 0.5, collar.d_front - 1.0),
    ] {
        let slice = between(&left, z + r.faced - 0.05, z + r.faced + 0.05);
        let got = 2.0 * slice.unsigned_area() / 0.1;
        assert!(
            (got - d).abs() <= 2.0 * allowed,
            "Ø{got} at z {z}, wanted Ø{d}"
        );
    }
}
