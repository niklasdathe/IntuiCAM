//! Parts that together use every tool of the Intui standard set, on the Intui lathe.

use std::collections::BTreeSet;

use intuicam_cam::{DimensionOptions, MultiSetupPlan, OperationKind, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_io::tool_model::{tool_solids, tool_step, MAX_FIT};
use intuicam_project::{Job, Settings, ThreadRequest};
use intuicam_tooling::{
    builtin_material, DrillHolder, DrillHolderKind, ErNutType, MachineProfile, MetricThread,
    TailstockUse, ToolKind, ToolLibrary,
};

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
        tailstock: if tailstock {
            TailstockUse::Auto
        } else {
            TailstockUse::Off
        },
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

/// A bush with a drilled hole of diameter `d` whose front edge is broken by 0.2 × 45°.
fn bush(d: f64) -> Job {
    let r = d / 2.0;
    let section = [
        (0.0, r + 0.2),
        (0.0, 7.0),
        (-8.0, 7.0),
        (-8.0, r),
        (-0.2, r),
    ]
    .map(|(z, r)| Zr::new(z, r));
    job(&section, None, false)
}

/// A bush with the groove of a Ø16 circlip in its bore (DIN 472: Ø16.8 × 1.1).
fn circlip_bush() -> Job {
    let section = [
        (0.0, 8.0),
        (0.0, 15.0),
        (-20.0, 15.0),
        (-20.0, 8.0),
        (-11.1, 8.0),
        (-11.1, 8.4),
        (-10.0, 8.4),
        (-10.0, 8.0),
    ]
    .map(|(z, r)| Zr::new(z, r));
    job(&section, None, false)
}

/// A neck 5 mm deep behind a collar, both walls at 45°, turned with the neutral holder
/// (κr 62.5° both ways): T1 (κr 93°) cannot follow the wall behind the collar.
fn neck() -> Job {
    let section = [
        (0.0, 0.0),
        (0.0, 13.0),
        (-10.0, 13.0),
        (-15.0, 8.0),
        (-17.0, 8.0),
        (-22.0, 13.0),
        (-30.0, 13.0),
        (-30.0, 0.0),
    ]
    .map(|(z, r)| Zr::new(z, r));
    job(&section, None, false)
}

// Reference: ISO 5608 position 5 and the drawing: both walls rise at 45°, less than the 62.5°
// of the neutral holder's edges, so it follows them; T1 trails at 180° − 93° − 55° = 32° and
// cannot. A neutral tool turns no square face, so T1 keeps the front.
#[test]
fn a_neck_is_finished_with_the_neutral_tool_in_one_setup() {
    let mut j = neck();
    let m = j.setups().unwrap().clone();
    assert!(m.op2.is_none());
    let tool = |kind| {
        let mut ops = m.op1.plan.operations.iter();
        let op = ops.find(|o| o.kind == kind).unwrap();
        assert!(!op.edited, "{}", op.reason);
        op.tool_id.clone()
    };
    assert_eq!(tool(OperationKind::FinishTurning), "is-neutral");
    assert_eq!(tool(OperationKind::FinishFacing), "is-turn");
    let v = &m.op1.plan.verification;
    assert!(v.leftover_area < 0.05 && v.gouge_area < 1e-3, "{v:?}");
}

// Reference: the same angles, and a square shoulder that faces the front: only T1 (κr 93°)
// turns it, only T2 follows the wall behind the collar, so the part takes both (#703).
#[test]
fn a_neck_beside_a_square_shoulder_takes_both_tools() {
    let section = [
        (0.0, 0.0),
        (0.0, 13.0),
        (-10.0, 13.0),
        (-15.0, 8.0),
        (-17.0, 8.0),
        (-22.0, 13.0),
        (-30.0, 13.0),
        (-30.0, 16.0),
        (-38.0, 16.0),
        (-38.0, 0.0),
    ]
    .map(|(z, r)| Zr::new(z, r));
    let mut j = job(&section, None, false);
    let m = j.setups().unwrap().clone();
    assert!(m.op2.is_none(), "one setup is enough");
    let finishing: Vec<&str> = (m.op1.plan.operations.iter())
        .filter(|o| o.kind == OperationKind::FinishTurning)
        .map(|o| o.tool_id.as_str())
        .collect();
    assert_eq!(finishing, ["is-turn", "is-neutral"]);
    let v = &m.op1.plan.verification;
    assert!(v.leftover_area < 0.05 && v.gouge_area < 1e-3, "{v:?}");
    let r = j.setup_readback(1).unwrap();
    let bad = |s: &Severity| *s >= Severity::Incomplete;
    assert!(
        !r.findings.iter().any(|f| bad(&f.severity)),
        "{:?}",
        r.findings
    );
}

fn plans(m: &MultiSetupPlan) -> impl Iterator<Item = &intuicam_cam::Plan> {
    std::iter::once(&m.op1.plan).chain(m.op2.as_ref().map(|s| &s.plan))
}

/// Reference: IntuiLATHE `mechanics/tools/README.md`: which drill and bar cut which
/// inside thread, M2 outside with the insert 16ER 0.4 ISO, and that the seven tools and
/// their swap parts cover them. The planner may take T8 for M10, whose maker's smallest
/// bore is Ø8 (ISO 724: D1 of M10 is 8.376). The spotting drill breaks the edge of the holes. Every plan must simulate without a collision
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
        (
            "thin shaft between chuck and centre",
            job(&part(&[(-50.0, 3.0), (-60.0, 6.0)], 0.0), None, true),
            vec![1, 51],
        ),
        (
            "M2.5 outside",
            job(
                &part(&[(-5.0, 1.25), (-10.0, 3.0), (-36.0, 8.0)], 0.0),
                Some(("M2.5-6g", false)),
                false,
            ),
            vec![32],
        ),
        ("circlip groove", circlip_bush(), vec![25]),
        ("neck", neck(), vec![2]),
        ("hole 2.0", bush(2.0), vec![10, 41]),
        ("hole 2.3", bush(2.3), vec![10, 42]),
        ("hole 2.6", bush(2.6), vec![10, 43]),
        ("hole 7.5", bush(7.5), vec![10, 44]),
        ("hole 7.8", bush(7.8), vec![10, 45]),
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

/// The set with the drill chuck it had until IntuiLATHE's `tools.yaml` 0.2.1: a 34 mm nut, which
/// reaches the jaws beside a thread tool. Today's 28 mm one does not.
fn with_wide_drill_chuck() -> ToolLibrary {
    with_drill_chuck(34.0, 16.4)
}

fn with_drill_chuck(diameter: f64, length: f64) -> ToolLibrary {
    let mut lib = ToolLibrary::intui_standard();
    for t in &mut lib.tools {
        if let ToolKind::Drill {
            holder:
                Some(DrillHolder {
                    kind:
                        DrillHolderKind::ErColletChuck {
                            nut,
                            body_diameter,
                            body_length,
                            ..
                        },
                    ..
                }),
            ..
        } = &mut t.kind
        {
            (*nut, *body_diameter, *body_length) = (ErNutType::SlimA, diameter, length);
        }
    }
    lib
}

/// Reference: IntuiLATHE `turret.reach` run for this pose on the solid models: with T4 on
/// an M2 thread 15 mm in front of the jaws, a 34 mm wide ER20 chuck of T6 beside it overlaps
/// the Ø100 chuck by 306 mm³. The same part standing further out is free, and so is the 28 mm
/// chuck of the set: 0.5 mm are left even at 5 mm from the jaws (`turret/reach.json`).
/// So the planner lets the bar stand further out for the wide chuck, and only for it (#686).
#[test]
fn the_drill_chuck_beside_the_thread_tool_must_not_reach_the_jaws() {
    // the critical findings, and whether the bar is pulled out
    let hits = |tools: ToolLibrary, len: f64| {
        let mut j = job(
            &part(&[(-4.0, 1.0), (-9.0, 3.0), (-len, 8.0)], 0.0),
            Some(("M2-6g", false)),
            false,
        );
        j.settings.tools = tools;
        let p = j.plan().unwrap().clone();
        let critical = p
            .warnings
            .iter()
            .filter(|w| w.severity == Severity::Critical)
            .map(|w| w.message.clone())
            .collect::<Vec<_>>();
        let out = p
            .warnings
            .iter()
            .any(|w| w.message.contains("more than the part needs"));
        (critical, out)
    };
    let none = Vec::<String>::new;
    assert_eq!(hits(with_wide_drill_chuck(), 12.0), (none(), true));
    assert_eq!(hits(with_wide_drill_chuck(), 36.0), (none(), false));
    assert_eq!(hits(ToolLibrary::intui_standard(), 12.0), (none(), false));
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
/// data, the models from SolidCraft with the same data. Each of the 28 models, stood on the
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
        let mut holder = t.holder_parts();
        if inside {
            for p in holder.iter_mut().flatten() {
                p.r = -p.r;
            }
        }
        let s = tool_solids(step, &outline, &holder).unwrap();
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

/// A sleeve whose stepped bore takes two drills of station 6 stops for the change by hand.
///
/// Reference: IntuiLATHE `mechanics/params/tools.yaml` (T6 and its swap parts
/// share station 6); ISO 6983-1 `M05` spindle stop, `M00` program stop, `M02` end of
/// program: an open lid ends any program here (linuxcnc-lathe-sim #92). The time is the
/// closed form: a change by hand each ([`MachineProfile::HAND_CHANGE_S`], assumed) on top
/// of the same program with every tool in a station of its own.
#[test]
fn drills_that_share_a_station_end_the_program_for_the_lid() {
    let section = [
        (0.0, 5.1),
        (0.0, 11.0),
        (-24.0, 11.0),
        (-24.0, 2.5),
        (-14.0, 2.5),
        (-14.0, 5.1),
    ]
    .map(|(z, r)| Zr::new(z, r));
    let mut j = job(&section, None, false);
    let p = j.plan().unwrap().clone();
    let changes = p.hand_changes();
    assert!(!changes.is_empty(), "{:?}", p.warnings);
    // the drills' point cones stay in the steps, which is reported; the shared station is
    // no fault any more
    assert!(p.warnings.iter().all(|f| f.severity < Severity::Critical));
    let shared: Vec<_> = p
        .warnings
        .iter()
        .filter(|f| f.message.contains("share station 6"))
        .collect();
    assert_eq!(shared.len(), changes.len());
    assert!(shared.iter().all(|f| f.severity == Severity::Info));
    let text = j.program().unwrap().text.clone();
    let lines: Vec<&str> = text.lines().collect();
    // one stop to check what stands in the station at the start, one end for each change
    let count = |what: &str| lines.iter().filter(|l| **l == what).count();
    assert_eq!(
        (count("M00"), count("M02")),
        (1, 1 + changes.len()),
        "{text}"
    );
    let first_motion = lines.iter().position(|l| l.starts_with("G00")).unwrap();
    assert!(lines[..first_motion].contains(&"M00"));
    for c in &changes {
        assert_eq!(c.pocket, 6);
        let called = format!("T{} M06 G43", c.into);
        let at = lines.iter().position(|l| *l == called).unwrap();
        let end = lines[..at].iter().rposition(|l| *l == "M02").unwrap();
        let out = format!("TAKE OUT T{} ", c.out);
        let into = format!("PUT IN T{} ", c.into);
        let stop = lines[..end].iter().rposition(|l| *l == "M05").unwrap();
        assert!(lines[stop - 1].starts_with("G00 G53 X"), "{text}");
        // the next start goes out again before the turret turns
        assert!(lines[end..at].contains(&lines[stop - 1]), "{text}");
        let said = lines[stop..end].join(" ");
        assert!(said.contains(&out) && said.contains(&into), "{said}");
    }

    let machine = MachineProfile::intui_lathe();
    let nc = intuicam_nc::read(&text, intuicam_nc::Dialect::LinuxCnc).unwrap();
    let lib = ToolLibrary::intui_standard();
    let placed = intuicam_cam::stations::plan_stations(&p.operations, &lib, &machine);
    let shared = intuicam_nc::estimate_cycle_time_at(&nc, &machine, &placed.with_swaps());
    #[allow(clippy::cast_precision_loss)]
    let by_hand = changes.len() as f64 * MachineProfile::HAND_CHANGE_S;
    let own = intuicam_nc::estimate_cycle_time_at(&nc, &machine, &placed.map);
    assert!((shared.total_s - own.total_s - by_hand).abs() < 20.0);
    assert!((shared.hand_change_s - by_hand).abs() < 1e-9);
    let timeline = intuicam_nc::Timeline::from_program_at(&nc, &machine, &placed.with_swaps());
    assert!((timeline.operator_s - by_hand).abs() < 1e-9);
    assert!((timeline.total_s() + by_hand - shared.total_s).abs() < 1e-6);
}

/// The first setup drills with T6 and leaves it in station 6, the second drills with T14
/// from the same station: its program asks for it before its first move (#522).
/// Reference: IntuiLATHE `mechanics/params/tools.yaml` (T6 and T14 share station 6);
/// ISO 6983-1 `M00` program stop.
#[test]
fn the_second_setup_asks_for_its_tool_in_a_shared_station() {
    let section = [
        (0.0, 5.1),
        (0.0, 11.0),
        (-40.0, 11.0),
        (-40.0, 2.5),
        (-30.0, 2.5),
        (-30.0, 0.0),
        (-12.0, 0.0),
        (-12.0, 5.1),
    ]
    .map(|(z, r)| Zr::new(z, r));
    let mut j = job(&section, None, false);
    j.settings.release_unverified = true; // the flat bottoms are not made, not looked at here
    let m = j.setups().unwrap().clone();
    let tools = |p: &intuicam_cam::Plan| -> BTreeSet<u32> {
        p.operations.iter().map(|o| o.tool_number).collect()
    };
    let op2 = &m.op2.as_ref().expect("second setup").plan;
    assert!(tools(&m.op1.plan).contains(&6) && !tools(op2).contains(&6));
    assert!(tools(op2).contains(&14), "{:?}", tools(op2));
    assert!(m.op1.plan.check_at_start().is_empty());
    // T14 drills first; the spotting drill that breaks its edge comes from station 6 too
    let changes = op2.hand_changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!((changes[0].out, changes[0].into), (14, 10));
    assert!(op2
        .warnings
        .iter()
        .any(|w| w.contains("setup 1 leaves T6 in station 6")));
    let program = j.setup_program(2).unwrap().text.clone();
    let lines: Vec<&str> = program.lines().collect();
    let first_motion = lines.iter().position(|l| l.starts_with("G00")).unwrap();
    let ask = lines
        .iter()
        .position(|l| l.contains("STATION 6 MUST HOLD T14"))
        .expect("asks for T14");
    assert!(ask < first_motion && lines[ask..first_motion].contains(&"M00"));
}

/// Reference: closed form. Three pitches of run-in in front of a thread at `z = −c` start at
/// `3·P − c`: for M12 (P = 1.75) behind a counterbore deeper than 3 mm that is less than half
/// the insert's width (`T8`: 1.08 mm) in front of the face, or inside the part. The tool may
/// cross the wall only in front of the face, so nothing is hit and the thread is cut (#681).
#[test]
fn a_thread_behind_a_counterbore_is_entered_along_the_axis() {
    let blind = |cb: f64, depth: f64, undercut: bool, drills: bool| {
        let r = 5.1;
        let mut section = vec![
            (0.0, cb / 2.0),
            (0.0, 12.0),
            (-36.0, 12.0),
            (-36.0, 0.0),
            (-20.0 - r / 59f64.to_radians().tan(), 0.0),
            (-20.0, r),
        ];
        if undercut {
            section.extend([(-20.0, 6.2), (-16.0, 6.2), (-16.0, r)]);
        }
        section.extend([(-depth, r), (-depth, cb / 2.0)]);
        let section: Vec<Zr> = section.iter().map(|&(z, r)| Zr::new(z, r)).collect();
        let mut j = job(&section, Some(("M12-6H", true)), false);
        j.settings.material = builtin_material("cuzn39pb3").unwrap();
        if !drills {
            let tools = &mut j.settings.tools.tools;
            tools.retain(|t| !matches!(t.kind, ToolKind::Drill { .. }));
        }
        let p = j.plan().unwrap().clone();
        (p, j.dimensions(DimensionOptions::default()).unwrap())
    };
    for (cb, depth, undercut) in [
        (15.0, 3.0, false),
        (15.0, 5.0, false),
        (13.0, 5.0, false),
        (15.0, 9.0, false),
        (15.0, 5.0, true),
    ] {
        let (p, report) = blind(cb, depth, undercut, true);
        let critical: Vec<&str> = p
            .warnings
            .iter()
            .filter(|w| w.is_critical())
            .map(|w| w.message.as_str())
            .collect();
        assert!(critical.is_empty(), "Ø{cb} × {depth}: {critical:?}");
        let mut ops = p.operations.iter();
        let op = ops.find(|o| o.kind == OperationKind::Threading).unwrap();
        // across the wall (Ø10.2 to Ø24) only in front of the face
        let mut at = op.path.start;
        for m in &op.path.moves {
            assert!(at.r.max(m.to.r) < 7.5 || at.z.min(m.to.z) > 1.08, "{at:?}");
            at = m.to;
        }
        let cycle = op.thread.unwrap();
        assert!((cycle.z_start - (3.0 * 1.75 - depth)).abs() < 1e-9);
        // the shoulder is gauged beside the thread, whose groove (D/2 = 6 at its root) is
        // wider than the drawn bore: its depth is the drawing's (#695)
        let label = format!("shoulder at {depth:.3} mm");
        let shoulder = report.checks.iter().find(|c| c.label == label);
        assert_eq!(shoulder.is_some(), cb > 14.0, "Ø{cb} × {depth}");
        if let Some(c) = shoulder {
            let (lo, hi) = (c.measured_min_mm.unwrap(), c.measured_max_mm.unwrap());
            assert!(
                (lo - depth).abs() < 0.01 && (hi - depth).abs() < 0.01,
                "{c:?}"
            );
        }
    }
    // without a drill the bar is solid: neither the undercut nor the thread is cut into it
    let (p, _) = blind(15.0, 5.0, true, false);
    assert!(p.warnings.iter().all(|w| !w.is_critical()));
    assert!(p.operations.iter().all(|o| !o.internal));
}

/// Reference: closed form. T1 trails at 180° − 93° − 55° = 32° (ISO 5608). A waist of radius
/// 7.5 that starts falling at 36.87° is steeper than that at its beginning: a straight edge at
/// 32° from there meets the arc again 9.74° further on and leaves `R·(1 − cos 4.87°)` =
/// 0.027 mm between, all of it off the corners of what is left. A waist that starts at 26° is
/// followed (#694). With the neutral T2 (62.5° both ways) in the set nothing is left (#703).
#[test]
fn a_waist_steeper_than_the_trailing_edge_is_named() {
    let named = |steepest: f64, neutral: bool| {
        let r = 7.5;
        let bottom = 10.5 - r * (1.0 - steepest.to_radians().cos());
        // a square shoulder in front, so the neutral T2 cannot finish alone
        let mut section = vec![(0.0, 0.0), (0.0, 8.0), (-12.0, 8.0), (-12.0, 12.0)];
        section.push((-18.0, 12.0));
        for i in -24..=24 {
            let t = (steepest * f64::from(-i) / 24.0).to_radians();
            section.push((-27.0 + r * t.sin(), bottom + r * (1.0 - t.cos())));
        }
        section.extend([(-36.0, 12.0), (-42.0, 12.0), (-42.0, 0.0)]);
        let section: Vec<Zr> = section.iter().map(|&(z, r)| Zr::new(z, r)).collect();
        let mut j = job(&section, None, false);
        let tools = &mut j.settings.tools.tools;
        tools.retain(|t| neutral || t.id != "is-neutral");
        let p = j.plan().unwrap();
        let mut w = p.warnings.iter();
        w.any(|w| w.severity == Severity::Incomplete && w.message.contains("behind a shoulder"))
    };
    assert!(named(36.87, false));
    assert!(!named(26.0, false));
    assert!(!named(36.87, true));
}

/// Reference: as `the_drill_chuck_beside_the_thread_tool_must_not_reach_the_jaws`, with a chuck so
/// long that no bar stands out far enough for it. Only the thread needs the station beside it, so
/// the rest of the pin is made and the thread is named as missing, with the reason (#680). That
/// it is left out instead of refusing the part is our choice.
#[test]
fn a_thread_that_is_not_safe_is_left_out_and_named() {
    let mut j = job(
        &part(&[(-4.0, 1.0), (-9.0, 3.0), (-12.0, 8.0)], 0.0),
        Some(("M2-6g", false)),
        false,
    );
    j.settings.tools = with_drill_chuck(34.0, 80.0);
    let p = j.plan().unwrap().clone();
    let bad: Vec<_> = p.warnings.iter().filter(|w| w.is_critical()).collect();
    assert!(bad.is_empty(), "{bad:?}");
    let threads = |p: &intuicam_cam::Plan| {
        (p.operations.iter()).any(|o| o.kind == intuicam_cam::OperationKind::Threading)
    };
    assert!(!threads(&p));
    let said = p
        .warnings
        .iter()
        .find(|w| w.message.starts_with("not made: "));
    let said = said.expect("what is missing");
    assert_eq!(said.severity, Severity::Incomplete);
    assert!(
        said.message.contains("hread") && said.message.contains("jaws"),
        "{said}"
    );
    assert!(j.program().is_ok());
}
