//! Edge finish of a real part, through the job: the sample collar shaft read as a mesh.
//!
//! Reference: the drawing of the collar shaft (`intuicam_cam::samples::collar_shaft_section`,
//! the ground truth the mesh is revolved from). Its edges, read off the drawing:
//!
//! | edge                       | angle | finish                               |
//! |----------------------------|-------|--------------------------------------|
//! | Ø12 bore mouth, z 0        | 90°   | broken                               |
//! | front face / 1 × 45° chamfer, z 0, Ø18 | 135° | none (chamfered)          |
//! | chamfer / Ø20, z −1        | 135°  | none (chamfered)                     |
//! | Ø20 / groove, z −21        | 90°   | broken                               |
//! | groove / Ø20, z −24        | 90°   | broken                               |
//! | shoulder / Ø30, z −30      | 90°   | broken                               |
//! | Ø30 / back face, z −60     | 90°   | left to parting off                  |
//!
//! the groove's floor corners, the shoulder's foot and the drill point being inside
//! corners. The removed volume is checked by Pappus (`2π·r̄·A` per break, `A = c²/2`,
//! `r̄ = r ∓ c/3`), ISO 13715 for the edge note.

use intuicam_cam::samples::{collar_shaft_mesh, collar_shaft_section};
use intuicam_cam::ThreadRequest;
use intuicam_geom::lathe::{revolved_volume, Zr};
use intuicam_project::{ChamferRequest, EdgeFinish, Job, Settings};
use intuicam_tooling::{MetricThread, ToolLibrary};
use std::f64::consts::PI;

/// The mesh is accurate to about a µm (profile extraction), the drawing exact.
const MESH_TOL: f64 = 2e-3;

fn job() -> Job {
    let mut j = Job::new(Settings {
        tools: ToolLibrary::builtin_by_id("generic-25mm").expect("built-in library"),
        ..Settings::default()
    });
    j.set_part("collar shaft", collar_shaft_mesh());
    j
}

/// (z, r, +1 for a bore edge / −1 outside) of the drawing's sharp convex edges.
const SHARP: [(f64, f64, f64); 4] = [
    (0.0, 6.0, 1.0),
    (-21.0, 10.0, -1.0),
    (-24.0, 10.0, -1.0),
    (-30.0, 15.0, -1.0),
];

#[test]
fn every_sharp_edge_of_the_collar_shaft_is_broken_and_no_chamfered_one() {
    let mut j = job();
    let f = j.finished().unwrap();
    let c = EdgeFinish::default().break_size;
    assert_eq!(f.changes.len(), SHARP.len(), "{:?}", f.changes);
    for (z, r, _) in SHARP {
        let at = Zr::new(z, r);
        let hit = f
            .changes
            .iter()
            .find(|e| e.corner.distance(at) < MESH_TOL)
            .unwrap_or_else(|| panic!("no break at z {z}, r {r}: {:?}", f.changes));
        assert!((hit.angle_deg - 90.0).abs() < 0.1, "{hit:?}");
        assert!((hit.size - c).abs() < 1e-12);
    }
    // the modelled chamfer's edges are left alone
    for at in [Zr::new(0.0, 9.0), Zr::new(-1.0, 10.0)] {
        assert!(f.changes.iter().all(|e| e.corner.distance(at) > 0.5));
    }
    // the back edge is the parting tool's
    assert!(
        f.notes.iter().any(|n| n.contains("parted off")),
        "{:?}",
        f.notes
    );

    // Pappus: the volume taken off is that of the four triangles
    let before = revolved_volume(&j.analysis().unwrap().profile.section());
    let after = revolved_volume(&f.profile.section());
    let exact: f64 = SHARP
        .iter()
        .map(|&(_, r, s)| 2.0 * PI * (r + s * c / 3.0) * c * c / 2.0)
        .sum();
    assert!(
        ((before - after) - exact).abs() < 1e-3 * exact,
        "{} vs {exact}",
        before - after
    );
    // and against the drawing itself
    let drawn = revolved_volume(&collar_shaft_section());
    assert!(((drawn - after) - exact).abs() < 2e-5 * drawn);
}

#[test]
fn the_breaks_are_planned_and_simulated_like_the_rest_of_the_part() {
    let mut j = job();
    j.settings.threads.push(ThreadRequest {
        thread: MetricThread::new(20.0, 1.5, false),
        length: None,
    });
    let with = j.plan().unwrap().clone();
    assert!(
        with.warnings.iter().all(|w| !w.is_critical()),
        "{:?}",
        with.warnings
    );
    assert!(with.warnings.iter().any(|w| w
        .message
        .contains("4 sharp edge(s) broken 0.2 × 45° (ISO 13715 −0.1 / −0.3)")));
    // the thread still runs out into its undercut, through the break on the rim
    assert!(
        with.warnings.iter().all(|w| !w.message.contains("run-out")),
        "{:?}",
        with.warnings
    );
    // nothing is left on the part that is not left without the breaks
    j.settings.edges = EdgeFinish::none();
    let without = j.plan().unwrap().clone();
    assert!(
        with.verification.leftover_area <= without.verification.leftover_area + 1e-3,
        "{} vs {}",
        with.verification.leftover_area,
        without.verification.leftover_area
    );
    // and the program reads back clean
    j.settings.edges = EdgeFinish::default();
    assert!(j
        .readback()
        .unwrap()
        .findings
        .iter()
        .all(|f| !f.is_critical()));
}

// Reference: closed form as above; a 1 × 45° chamfer on the Ø30 collar's edge takes the
// place of its break (A = 0.5 mm² at r̄ = 15 − 1/3).
#[test]
fn a_chamfer_asked_for_replaces_the_break() {
    let mut j = job();
    let plain = j.finished().unwrap();
    j.settings.edges.chamfers.push(ChamferRequest {
        corner: Zr::new(-30.0, 15.0),
        size: 1.0,
    });
    let f = j.finished().unwrap();
    assert_eq!(f.changes.len(), SHARP.len());
    let ch = f
        .changes
        .iter()
        .find(|e| e.corner.distance(Zr::new(-30.0, 15.0)) < MESH_TOL)
        .unwrap();
    assert_eq!(ch.action, intuicam_analysis::edges::EdgeAction::Chamfered);
    let c = 0.2;
    let more = revolved_volume(&plain.profile.section()) - revolved_volume(&f.profile.section());
    let exact = 2.0 * PI * ((15.0 - 1.0 / 3.0) * 0.5 - (15.0 - c / 3.0) * c * c / 2.0);
    assert!((more - exact).abs() < 1e-3 * exact, "{more} vs {exact}");
    // turned end for end, a chamfer moves with the part: z ↦ −L − z
    let length = j.analysis().unwrap().profile.length;
    let mut moved = EdgeFinish {
        chamfers: vec![ChamferRequest {
            corner: Zr::new(-21.0, 10.0),
            size: 0.5,
        }],
        ..EdgeFinish::default()
    };
    moved.mirror(length);
    assert!((moved.chamfers[0].corner.z + 39.0).abs() < MESH_TOL);
    // deburring off leaves only the chamfer
    j.settings.edges.deburr = false;
    let only = j.finished().unwrap();
    assert_eq!(only.changes.len(), 1);
    // and a project keeps the edge finish
    let back = intuicam_project::Project::from_json(&j.to_project().to_json()).expect("project");
    assert_eq!(back.settings.edges, j.settings.edges);
}

// Reference: ISO 965-1 (M20x1.5-6g crest d + es = 19.968 mm) vs DIN EN ISO 286-2:2019-09
// Table 22 (Ø20 h6: 0/−13 µm, midpoint 19.9935 mm) and ISO 13715 edge break on the
// groove rim. The front Ø20 cylinder (chamfered in front, broken behind) carries the
// thread and keeps its thread crest while emitting the overlap warning; the rear
// unthreaded Ø20 cylinder behind the groove still receives the Ø20 h6 fit.
#[test]
fn fit_check_recognises_chamfered_and_broken_threaded_cylinder() {
    let mut j = job();
    j.settings.threads.push(ThreadRequest {
        thread: MetricThread::new(20.0, 1.5, false),
        length: None,
    });
    j.settings
        .fits
        .push(intuicam_cam::FitRequest::parse("Ø20 h6").unwrap());
    let plan = j.plan().unwrap().clone();
    assert!(
        plan.warnings.iter().any(|w| w
            .message
            .contains("carries a thread, which sets its diameter")),
        "{:?}",
        plan.warnings
    );
    let fin = plan
        .operations
        .iter()
        .find(|o| o.kind == intuicam_cam::OperationKind::FinishTurning)
        .expect("finish turning");
    let turned_r = |z0: f64, z1: f64| {
        fin.path
            .segments()
            .find(|(a, m)| a.z >= z0 && m.to.z <= z1 && (a.r - m.to.r).abs() < 1e-12)
            .map(|(a, _)| a.r - fin.nose_radius)
            .expect("longitudinal finishing pass")
    };
    let front_crest = turned_r(-2.0, -20.0);
    let rear_fit = turned_r(-24.5, -29.5);
    assert!(
        (front_crest - 19.968 / 2.0).abs() < 1e-3,
        "threaded front Ø20 should stay at crest 9.984, got {front_crest}"
    );
    assert!(
        (rear_fit - 19.9935 / 2.0).abs() < 1e-3,
        "unthreaded rear Ø20 should hit Ø20 h6 midpoint 9.99675, got {rear_fit}"
    );
    // Circumscribed nose polygon offset cancels out in the difference:
    // (19.9935 - 19.968) / 2 = 0.01275 mm exact.
    assert!(
        ((rear_fit - front_crest) - 0.01275).abs() < 1e-6,
        "radial difference should be 0.01275, got {}",
        rear_fit - front_crest
    );
}

// Reference: ISO 68-1 / ISO 965-1 (M24x1.5-6H minor D1 = 22.37628 mm) vs ISO 286-2
// Table 6 (Ø22.376 H7: 0/+21 µm, midpoint 22.3865 mm) on the countersunk/edge-broken
// threaded sleeve bore.
#[test]
fn fit_check_recognises_chamfered_internal_threaded_bore() {
    let mut j = Job::new(Settings {
        tools: ToolLibrary::builtin_by_id("generic-25mm").expect("built-in library"),
        ..Settings::default()
    });
    j.set_part(
        "threaded sleeve",
        intuicam_cam::samples::threaded_sleeve_mesh(),
    );
    j.settings.threads.push(ThreadRequest {
        thread: MetricThread::new(24.0, 1.5, true),
        length: None,
    });
    j.settings.fits.push(
        intuicam_cam::FitRequest::new(
            22.376,
            intuicam_tooling::fits::ToleranceClass::parse("H7").unwrap(),
        )
        .unwrap(),
    );
    let plan = j.plan().unwrap().clone();
    assert!(
        plan.warnings.iter().any(|w| w
            .message
            .contains("carries a thread, which sets its diameter")),
        "{:?}",
        plan.warnings
    );
    let fin = plan
        .operations
        .iter()
        .find(|o| o.kind == intuicam_cam::OperationKind::FinishBoring)
        .expect("finish boring");
    let bore_r = fin
        .path
        .segments()
        .find(|(a, m)| a.z >= -3.0 && m.to.z <= -14.0 && (a.r - m.to.r).abs() < 1e-12)
        .map(|(a, _)| a.r + fin.nose_radius)
        .expect("finish boring cut along tapped bore");
    let expected_crest_r = (24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.5) / 2.0;
    assert!(
        (bore_r - expected_crest_r).abs() < 1e-3,
        "tapped bore should stay at D1/2 = {expected_crest_r:.4}, got {bore_r:.4}"
    );
}
