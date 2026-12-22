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
use intuicam_project::rework::{plan, Clamping, Edit, Rework, ReworkError};
use intuicam_project::scan::{MeasuredProfile, Sample};
use intuicam_project::scan_part::{ScanPartError, ScannedPart};
use intuicam_project::{FitRequest, Settings};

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
        dz: Some(0.1),
        samples,
        warnings: Vec::new(),
        source: None,
        u95_excludes: None,
        surface: None,
    }
}

fn change(part: &ScannedPart, edits: &[Edit]) -> Rework {
    plan(&Settings::default(), part, HELD, edits).unwrap()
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
    let edge = |feature, width| Edit::Chamfer { feature, width };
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
    let edge = |width| Edit::Chamfer { feature: 1, width };
    let e = plan(&Settings::default(), &part, HELD, &[edge(0.9)]).unwrap_err();
    assert!(matches!(e, ReworkError::ChamferThere(_)), "{e}");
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

fn four_changes() -> Rework {
    change(
        &collar_shaft(),
        &[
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
            },
        ],
    )
}

// Reference: docs/job-handoff.md (the gate: nothing critical, and the file unchanged).
#[test]
fn the_program_passes_the_usual_gate_and_says_it_comes_from_a_simulation() {
    let settings = Settings::default();
    let r = four_changes();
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
fn the_change_is_cut_in_virtual_linuxcnc() {
    let (Some(lcnc), Some(sim)) = (
        std::env::var_os("LINUXCNC_DIR").map(std::path::PathBuf::from),
        std::env::var_os("LINUXCNC_LATHE_SIM_DIR").map(std::path::PathBuf::from),
    ) else {
        eprintln!("skipped: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let settings = Settings::default();
    let r = four_changes();
    let (program, _) = r.post(&settings).unwrap();
    let g54 = Zr::new(
        intuicam_nc::MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm - HELD.chuck_face_z,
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
    // material that was to stay and is gone (the plan's part also covers the air above
    // valleys nobody edited, which `v.gouge_depth` counts too)
    let part = r.plan.workpiece.part();
    let gone = r
        .plan
        .workpiece
        .stock()
        .intersection(&part)
        .difference(&left);
    for (what, depth) in [
        ("gouge", intuicam_cam::simulate::depth_into(&gone, &part)),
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
        let slice = between(&left, z - 0.05, z + 0.05);
        let got = 2.0 * slice.unsigned_area() / 0.1;
        assert!(
            (got - d).abs() <= 2.0 * allowed,
            "Ø{got} at z {z}, wanted Ø{d}"
        );
    }
}
