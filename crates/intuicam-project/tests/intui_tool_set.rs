//! Parts that together use every tool of the Intui standard set, on the Intui lathe.

use std::collections::BTreeSet;

use intuicam_cam::{MultiSetupPlan, OperationKind, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_io::tool_model::{tool_solids, tool_step, MAX_FIT};
use intuicam_project::{Job, Settings, ThreadRequest};
use intuicam_tooling::{MetricThread, ToolLibrary};

/// A part turned from `outer` (steps `(z_end, r)` from the front) with a through bore of
/// radius `bore` (0: solid).
fn part(outer: &[(f64, f64)], bore: f64) -> Vec<Zr> {
    let mut p = vec![Zr::new(0.0, bore)];
    let mut z = 0.0;
    for &(end, r) in outer {
        p.push(Zr::new(z, r));
        p.push(Zr::new(end, r));
        z = end;
    }
    p.push(Zr::new(z, bore));
    p.dedup_by(|a, b| a.distance(*b) < 1e-9);
    p
}

fn job(section: &[Zr], thread: Option<(&str, bool)>, tailstock: bool) -> Job {
    let mut s = Settings {
        tools: ToolLibrary::intui_standard(),
        tailstock,
        ..Settings::for_new_part()
    };
    s.threads.extend(thread.map(|(t, inside)| ThreadRequest {
        thread: MetricThread::parse(t, inside).unwrap(),
        length: None,
    }));
    let mut j = Job::new(s);
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    j.set_part("part", revolve(section, 160, &frame));
    j
}

/// A nut `len` long with this inside thread through it, its bore drawn at
/// `D1 = D − (5/4)·H` (ISO 68-1).
fn nut(thread: &str, d: f64, pitch: f64, len: f64, od: f64) -> Job {
    let d1 = d - 1.25 * 3f64.sqrt() / 2.0 * pitch;
    job(
        &part(&[(-len, od / 2.0)], d1 / 2.0),
        Some((thread, true)),
        false,
    )
}

fn plans(m: &MultiSetupPlan) -> impl Iterator<Item = &intuicam_cam::Plan> {
    std::iter::once(&m.op1.plan).chain(m.op2.as_ref().map(|s| &s.plan))
}

/// Reference: IntuiLATHE `mechanics/tools/README.md`: which drill and bar cut which
/// inside thread, M2 outside with the insert 16ER 0.4 ISO, and that the seven tools and
/// their swap parts cover them. The planner may take T8 for M10, whose maker's smallest
/// bore is Ø8 (ISO 724: D1 of M10 is 8.376). Every plan must simulate without a collision
/// and read back.
#[test]
fn every_tool_of_the_set_makes_a_part_in_simulation() {
    let mut jobs = vec![
        ("M3", nut("M3-6H", 3.0, 0.5, 6.0, 10.0), vec![11, 21]),
        ("M4", nut("M4-6H", 4.0, 0.7, 7.0, 10.0), vec![12, 21]),
        ("M5", nut("M5-6H", 5.0, 0.8, 10.0, 14.0), vec![13, 22]),
        ("M6", nut("M6-6H", 6.0, 1.0, 10.0, 14.0), vec![14, 22]),
        ("M8", nut("M8-6H", 8.0, 1.25, 14.0, 20.0), vec![15, 23]),
        ("M10", nut("M10-6H", 10.0, 1.5, 14.0, 20.0), vec![16, 8]),
        ("M12", nut("M12-6H", 12.0, 1.75, 16.0, 24.0), vec![6, 8]),
        ("M20", nut("M20-6H", 20.0, 2.5, 20.0, 30.0), vec![6, 7, 24]),
        (
            "M2 outside",
            job(
                &part(&[(-4.0, 1.0), (-10.0, 3.0), (-36.0, 8.0)], 0.0),
                Some(("M2-6g", false)),
                false,
            ),
            vec![31],
        ),
        (
            "M12 outside",
            job(
                &part(&[(-20.0, 6.0), (-24.0, 4.9), (-34.0, 10.0)], 0.0),
                Some(("M12-6g", false)),
                false,
            ),
            vec![3, 4],
        ),
        (
            "shaft between chuck and centre",
            job(&part(&[(-90.0, 12.0), (-120.0, 14.0)], 0.0), None, true),
            vec![1, 5],
        ),
    ];
    let mut used = BTreeSet::new();
    for (name, j, want) in &mut jobs {
        let m = j.setups().unwrap().clone();
        let mut here = BTreeSet::new();
        for (k, p) in plans(&m).enumerate() {
            here.extend(p.operations.iter().map(|o| o.tool_number));
            for w in &p.warnings {
                assert!(w.severity < Severity::Incomplete, "{name}: {}", w.message);
            }
            let r = j.setup_readback(u8::try_from(k + 1).unwrap()).unwrap();
            assert!(
                r.findings.iter().all(|f| f.severity < Severity::Critical),
                "{name}: {:?}",
                r.findings
            );
        }
        assert!(want.iter().all(|t| here.contains(t)), "{name}: {here:?}");
        used.extend(here);
    }
    let all: BTreeSet<u32> = ToolLibrary::intui_standard()
        .tools
        .iter()
        .map(|t| t.number)
        .collect();
    assert_eq!(used, all);
}

/// Reference: IntuiLATHE `turret.reach` run for this pose on the solid models: with T4 on
/// an M2 thread 15 mm in front of the jaws, the ER20 chuck of T6 beside it overlaps the
/// Ø100 chuck by 306 mm³. The same part standing further out is free.
#[test]
fn the_drill_chuck_beside_the_thread_tool_must_not_reach_the_jaws() {
    let hits = |len: f64| {
        let mut j = job(
            &part(&[(-4.0, 1.0), (-9.0, 3.0), (-len, 8.0)], 0.0),
            Some(("M2-6g", false)),
            false,
        );
        let p = j.plan().unwrap().clone();
        p.warnings
            .iter()
            .filter(|w| w.severity == Severity::Critical)
            .map(|w| w.message.clone())
            .collect::<Vec<_>>()
    };
    let near = hits(12.0);
    assert_eq!(near.len(), 1, "{near:?}");
    assert!(near[0].contains("T6") && near[0].contains("chuck jaws"));
    assert_eq!(hits(36.0), Vec::<String>::new());
}

/// Reference: closed form, a bar of width `w` in a bore `D1` can move `D1 − w` across it.
/// The bars' widths are the maker's necks (IntuiLATHE `params/tools.yaml`, `neck`).
#[test]
fn a_thread_bar_never_touches_the_wall_behind_it() {
    for (mut j, d, pitch, bar) in [
        (nut("M3-6H", 3.0, 0.5, 6.0, 10.0), 3.0, 0.5, 2.0),
        (nut("M5-6H", 5.0, 0.8, 10.0, 14.0), 5.0, 0.8, 3.8),
        (nut("M8-6H", 8.0, 1.25, 14.0, 20.0), 8.0, 1.25, 5.6),
        (nut("M10-6H", 10.0, 1.5, 14.0, 20.0), 10.0, 1.5, 7.6),
    ] {
        let d1 = d - 1.082_532 * pitch;
        let p = j.plan().unwrap();
        let o = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::Threading)
            .unwrap();
        // the tip's radius wherever the bar stands in the bore
        let least = o
            .path
            .segments()
            .flat_map(|(a, m)| [a, m.to])
            .filter(|q| q.z < 0.0)
            .map(|q| q.r + o.nose_radius)
            .fold(f64::INFINITY, f64::min);
        let gap = d1 / 2.0 + least - bar;
        assert!(gap > 0.04, "M{d}: {gap:.3} mm to the wall");
        assert!(least < d1 / 2.0 - 0.04, "M{d}: off the crest");
    }
}

/// Reference: the plan's outlines come from ISO 1832 / ISO 5608 codes and IntuiLATHE's
/// data, the models from SolidCraft with the same data. Each of the 18 models, stood on the
/// machine, covers its insert outline at the cutting corner. The holder plan is an envelope:
/// it stands up to 3.3 mm out of the blade's chamfered head and 1.4 mm out of the rounded
/// ER20 nut; a wrong stand is off by tens of millimetres.
#[test]
fn every_model_stands_on_its_insert_outline() {
    let lib = ToolLibrary::intui_standard();
    let mut bad = Vec::new();
    for t in &lib.tools {
        let step = tool_step(&t.id).unwrap_or_else(|| panic!("no model of {}", t.id));
        let outline = intuicam_cam::shape::tool_outline(t).unwrap();
        let inside = t.is_internal();
        let outline = if inside {
            outline.iter().rev().map(|p| Zr::new(p.z, -p.r)).collect()
        } else {
            outline
        };
        let s = tool_solids(step, &outline, &t.holder_parts()).unwrap();
        println!(
            "{:14} insert {:.3} holder {:.3}",
            t.id, s.fit_mm, s.holder_mm
        );
        if s.fit_mm > MAX_FIT || s.holder_mm > 3.5 {
            bad.push(t.id.clone());
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// A nut whose bore is drawn at the tap drill's size or rounded, not at exactly D1, is
/// drilled through and threaded all the same.
/// Reference: DIN 336 tap drill Ø10.2 for M12 and the limits of the minor diameter 6H,
/// 10.106 to 10.441 (ISO 965-2); the drilled depth is the nut's 16 mm.
#[test]
fn a_bore_drawn_at_the_tap_drill_size_is_drilled_and_threaded() {
    for d in [10.12, 10.2] {
        let mut j = job(
            &part(&[(-16.0, 12.0)], d / 2.0),
            Some(("M12-6H", true)),
            false,
        );
        let p = j.plan().unwrap();
        let kinds: Vec<_> = p.operations.iter().map(|o| o.kind).collect();
        assert!(
            kinds.contains(&OperationKind::Threading),
            "Ø{d}: {kinds:?} {:?}",
            p.warnings
        );
        let drill = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::Drilling)
            .unwrap();
        let tip = drill.path.moves.iter().map(|m| m.to.z).fold(0.0, f64::min);
        assert!(tip < -16.0, "Ø{d}: the drill stops at {tip}");
        assert!(
            p.warnings.iter().all(|f| f.severity < Severity::Incomplete),
            "{:?}",
            p.warnings
        );
    }
}
