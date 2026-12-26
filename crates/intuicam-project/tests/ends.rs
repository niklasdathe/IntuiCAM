//! The end of a new part that is turned first (`Job::turn_to_better_end`).

use intuicam_cam::samples::{stepped_ring_mesh, thin_pin_mesh};
use intuicam_cam::Severity;
use intuicam_geom::mesh::TriMesh;
use intuicam_project::{ChamferRequest, Job, Settings};

fn job(name: &str, mesh: TriMesh) -> Job {
    let mut job = Job::new(Settings {
        machine: intuicam_tooling::MachineProfile::builtin()
            .into_iter()
            .find(|m| m.id == "intui-lathe")
            .unwrap(),
        tools: intuicam_tooling::ToolLibrary::builtin_by_id("intui-standard").unwrap(),
        ..Settings::for_new_part()
    });
    job.set_part(name, mesh);
    job
}

fn open_points(job: &mut Job) -> usize {
    let plan = job.plan().unwrap();
    let open = |w: &&intuicam_cam::Finding| w.severity >= Severity::Incomplete;
    plan.warnings.iter().filter(open).count()
}

// Reference: geometry. A boring bar comes in from the front, so it cannot cut the Ø22 bore
// behind the Ø17 mouth, and cuts both when the wide end is in front. Volume by Pappus: the
// finished ring is π·(15²·8 − 8.5²·1.5 − 11²·6.5) mm³.
#[test]
fn a_bore_that_widens_behind_its_mouth_is_made_from_the_wide_end() {
    let mut ring = job("ring", stepped_ring_mesh());
    ring.settings.analysis.flip = ring.analysis().unwrap().profile.inner[0].r > 9.0;
    assert!(open_points(&mut ring) > 0, "the narrow end is in front");

    assert!(ring.turn_to_better_end());
    assert_eq!(
        open_points(&mut ring),
        0,
        "{:#?}",
        ring.plan().unwrap().warnings
    );
    let inner = &ring.analysis().unwrap().profile.inner;
    assert!((inner[0].r - 11.0).abs() < 0.02, "{inner:?}");
    let volume = std::f64::consts::PI
        * (15.0_f64.powi(2) * 8.0 - 8.5_f64.powi(2) * 1.5 - 11.0_f64.powi(2) * 6.5);
    let made =
        intuicam_geom::lathe::revolved_volume(&ring.analysis().unwrap().profile.finished_section());
    assert!((made / volume - 1.0).abs() < 2e-3, "{made} for {volume}");
    // it stays that way
    assert!(!ring.turn_to_better_end());
}

// Regression test, no outside reference: a part with nothing left open keeps its end, and so
// does one whose edges were already chosen.
#[test]
fn the_end_stays_where_turning_round_gains_nothing_or_edges_are_chosen() {
    let mut pin = job("pin", thin_pin_mesh());
    assert_eq!(open_points(&mut pin), 0);
    let before = pin.settings.clone();
    assert!(!pin.turn_to_better_end());
    assert_eq!(pin.settings, before);

    let mut ring = job("ring", stepped_ring_mesh());
    ring.settings.analysis.flip = ring.analysis().unwrap().profile.inner[0].r > 9.0;
    ring.settings.edges.chamfers.push(ChamferRequest {
        corner: intuicam_geom::Zr::new(0.0, 15.0),
        size: 0.5,
    });
    assert!(!ring.turn_to_better_end());
}
