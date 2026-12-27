//! Where the Intui lathe's tailstock stands, and what must stay clear of it there
//! (IntuiLATHE issue #123).

use intuicam_cam::stations::plan_stations;
use intuicam_cam::{OperationKind as K, Plan};
use intuicam_geom::distance::{prepared_distance, PreparedMesh};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DMat4, DVec3, Frame};
use intuicam_io::machine_model::exported::{ExportedGroup as G, ExportedMachine};
use intuicam_project::{Job, Settings};
use intuicam_tooling::assembly::MachinePose;
use intuicam_tooling::{MachineProfile, TailstockUse, ToolLibrary};

fn shaft(d: f64, length: f64, tailstock: TailstockUse) -> Job {
    let r = d / 2.0;
    let section = [
        Zr::new(0.0, 0.0),
        Zr::new(0.0, r),
        Zr::new(-length, r),
        Zr::new(-length, 0.0),
    ];
    let mut j = Job::new(Settings {
        tools: ToolLibrary::intui_standard(),
        tailstock,
        ..Settings::for_new_part()
    });
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    j.set_part("shaft", revolve(&section, 160, &frame));
    j
}

/// A shaft `d` thick with a flat bore of radius `r`, `deep` mm deep, in its front face.
fn drilled(d: f64, r: f64, deep: f64, length: f64) -> Job {
    let p = Zr::new;
    let section = [
        p(-deep, 0.0),
        p(-deep, r),
        p(0.0, r),
        p(0.0, d / 2.0),
        p(-length, d / 2.0),
        p(-length, 0.0),
    ];
    let mut j = shaft(d, length, TailstockUse::Off);
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    j.set_part("drilled shaft", revolve(&section, 160, &frame));
    j
}

fn tailstock_criticals(p: &Plan) -> Vec<String> {
    p.warnings
        .iter()
        .filter(|w| w.is_critical() && w.message.contains("tailstock"))
        .map(|w| w.message.clone())
        .collect()
}

/// Smallest distance (mm) between the tailstock and all that rides on the turret's slides,
/// over the path of operation `i`, on the lathe's own solids.
fn room_on_the_solids(m: &ExportedMachine, plan: &Plan, i: usize) -> (f64, String) {
    let machine = MachineProfile::intui_lathe();
    let t = machine.tailstock.as_ref().unwrap();
    let op = &plan.operations[i];
    let place = plan.tailstock.unwrap();
    let (reading, quill) = if op.centre.is_empty() && place.supports {
        (t.parked, t.quill_out[0])
    } else {
        (place.reading, place.quill_out)
    };
    let library = ToolLibrary::intui_standard();
    let stations = plan_stations(&plan.operations, &library, &machine);
    let station = stations.map.pocket_of(op.tool_number).unwrap();
    let own = format!("station_{station}");
    let bodies = |keep: &dyn Fn(G) -> bool| -> Vec<(G, String, PreparedMesh, DMat4)> {
        m.parts
            .iter()
            .filter(|p| keep(p.group))
            .map(|p| {
                let at = ExportedMachine::slid(p, reading, t.parked, quill, t.quill_out[0]);
                (p.group, p.name.clone(), PreparedMesh::new(&p.mesh), at)
            })
            .collect()
    };
    let standing = bodies(&|g| g == G::Tailstock);
    let rides = |g: G| {
        matches!(
            g,
            G::CarriageZ | G::CrossSlideX | G::TurretDisc | G::TurretTools
        )
    };
    let mut moving = bodies(&rides);
    // a drill or bar in the CAD need not be the program's own
    moving.retain(|(g, name, ..)| *g != G::TurretTools || *name != own || op.tool_number < 5);
    let mut best = (f64::INFINITY, String::new());
    // the tool tip in the machine: X 0 for an outside tool at the axis, less for a bore
    let drill = matches!(op.kind, K::CentreDrilling | K::Drilling);
    let shift = if drill { -32.0 } else { -op.nose_radius };
    // the disc's tool plane behind the tip of a tool in a bore, by the tool's own length
    let behind = if drill {
        let tool = library.tools.iter().find(|t| t.number == op.tool_number);
        let back = tool.unwrap().holder_parts();
        back.iter().flatten().map(|p| p.z).fold(0.0, f64::max) - 8.0
    } else {
        -op.nose_radius
    };
    let points = op.path.segments().flat_map(|(a, m)| {
        let n = (a.distance(m.to) / 2.0).ceil().max(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        (0..=n as u32).map(move |k| a + (m.to - a) * (f64::from(k) / n))
    });
    let mut last: Option<(Zr, f64)> = None;
    for at in points {
        // nothing gets closer than the way moved since the last distance
        if last.is_some_and(|(q, d)| q.distance(at) + 0.5 < d - best.0.min(1.0)) {
            continue;
        }
        let pose = MachinePose {
            x: at.r + shift,
            z: at.z - plan.workpiece.chuck_face + behind,
            turret_angle_rad: m.station_angle(station),
            spindle_angle_rad: 0.0,
        };
        let mut here = f64::INFINITY;
        for (g, name, mesh, _) in &moving {
            let tf = m.motion(*g, &pose, 0.0);
            for (_, other, stand, at) in &standing {
                let d = prepared_distance(mesh, &tf, stand, at).unwrap().distance;
                here = here.min(d);
                if d < best.0 {
                    best = (d, format!("{name} to {other}"));
                }
            }
        }
        last = Some((at, here));
    }
    best
}

/// Where the plan puts the tailstock, nothing of the turret and its slides meets it on the
/// lathe's own solids, and where the plan warns, something does.
///
/// Reference: the solids of IntuiLATHE (`linuxcnc-lathe-sim`'s
/// `vismach/models/intui_lathe`), an independent model in 3D; the planner checks in the
/// lathe half-plane. Needs `LINUXCNC_LATHE_SIM_DIR`; skips otherwise.
#[test]
fn turret_and_slides_stay_clear_of_the_tailstock_on_the_solids() {
    let Some(sim) = std::env::var_os("LINUXCNC_LATHE_SIM_DIR") else {
        eprintln!("skipped: set LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let Some(m) = ExportedMachine::from_sim(std::path::Path::new(&sim), "intui-lathe").unwrap()
    else {
        eprintln!("skipped: this checkout has no meshes of the Intui lathe");
        return;
    };
    // the last three are held in the chuck alone, the tailstock left standing near or parked
    let cases = [
        (10.0, 90.0, TailstockUse::Auto),
        (20.0, 120.0, TailstockUse::Auto),
        (40.0, 185.0, TailstockUse::Auto),
        (40.0, 65.0, TailstockUse::At(190.0)),
        (40.0, 139.0, TailstockUse::Off),
        (40.0, 160.0, TailstockUse::Off),
    ];
    let check = |(d, length, at): (f64, f64, TailstockUse)| -> u32 {
        let mut job = if at == TailstockUse::Off {
            drilled(d, 5.2, 30.0, length)
        } else {
            shaft(d, length, at)
        };
        let plan = job.plan().unwrap().clone();
        assert_eq!(plan.tailstock.unwrap().supports, at == TailstockUse::Auto);
        let warnings = tailstock_criticals(&plan);
        let mut warned = 0;
        for (i, op) in plan.operations.iter().enumerate() {
            let label = op.kind.label();
            let (room, what) = room_on_the_solids(&m, &plan, i);
            let bad = warnings.iter().any(|w| w.starts_with(label));
            println!("Ø{d} x {length} {label}: {room:.2} mm, {what}, warned {bad}");
            // 2 mm are kept in front of the head: a warning may come that much early
            assert!(if bad { room <= 2.0 } else { room > 0.0 }, "{label}");
            warned += u32::from(bad);
        }
        warned
    };
    let warned: Vec<u32> = std::thread::scope(|s| {
        let runs = cases.map(|c| s.spawn(move || check(c)));
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let hit = warned.iter().map(|w| *w > 0).collect::<Vec<_>>();
    assert_eq!(hit, [false, false, false, true, false, true], "{warned:?}");
}

/// The place on the scale, by hand from IntuiLATHE's `mechanics/params/tailstock.yaml`.
///
/// Reference: the scale counts from the spindle nose, the jaws' front is at 74.5 on it, the
/// quill stands 24 mm behind the centre's tip and is meant to be 23 mm out; the tip stands
/// `D/2/tan 30°` in a centre hole of diameter `D` (closed form).
#[test]
fn the_program_says_where_to_put_it() {
    let mut j = shaft(20.0, 120.0, TailstockUse::Auto);
    let plan = j.plan().unwrap().clone();
    let hole = plan.workpiece.centre_hole.unwrap();
    let out_of_jaws = -plan.workpiece.chuck_face;
    let tip = hole.diameter / 2.0 / 30f64.to_radians().tan();
    let by_hand = 74.5 + out_of_jaws - tip + 24.0 + 23.0;
    let place = plan.tailstock.unwrap();
    assert!(
        (place.reading - by_hand).abs() <= 0.5,
        "{place:?} {by_hand}"
    );
    assert!((place.quill_out - (place.reading - by_hand) - 23.0).abs() < 1e-9);
    assert!(tailstock_criticals(&plan).is_empty());

    // ISO 6983-1: M05 stops the spindle, M02 ends the program, as an open lid does here
    // (linuxcnc-lathe-sim #92). The turret goes out before each, and the tailstock starts and
    // ends parked.
    let text = j.program().unwrap().text.clone();
    let at = |what: &str| text.find(what).unwrap_or_else(|| panic!("{what}\n{text}"));
    let marks = [
        at("TAILSTOCK MUST STAND AT 440."),
        at("Centre drilling"),
        at("Rough turning"),
        at(&format!("SLIDE THE TAILSTOCK TO {:.0}.", place.reading)),
        at("RUN THE TAILSTOCK CENTRE INTO"),
        at("Parting off"),
        at("BACK THE TAILSTOCK CENTRE OFF"),
        at("SLIDE THE TAILSTOCK BACK TO 440."),
    ];
    assert!(marks.windows(2).all(|w| w[0] < w[1]), "{marks:?}");
    let lines: Vec<&str> = text.lines().collect();
    for stop in ["SLIDE THE TAILSTOCK TO", "BACK THE TAILSTOCK CENTRE OFF"] {
        let k = lines.iter().position(|l| l.contains(stop)).unwrap();
        let end = k + lines[k..].iter().position(|l| *l == "M02").unwrap();
        assert!(lines[k..end].iter().all(|l| l.starts_with("(MSG, ")));
        let still = lines[..k].iter().rposition(|l| *l == "M05").unwrap();
        assert_eq!(lines[still - 1], "G00 G53 X120.");
        assert!(lines[still..k]
            .iter()
            .all(|l| !l.starts_with(['G', 'X', 'Z'])));
    }
}

/// A given place is used when the centre reaches the work from it, else the plan names the
/// places that do; without the need for a centre it only has to be out of the way.
///
/// Reference: as above; the quill comes 4 to 32 mm out.
#[test]
fn a_given_place_is_kept_or_refused() {
    let place = |mm: f64| {
        let p = shaft(20.0, 120.0, TailstockUse::At(mm))
            .plan()
            .unwrap()
            .clone();
        (p.tailstock.unwrap(), p.warnings)
    };
    let auto = shaft(20.0, 120.0, TailstockUse::Auto)
        .plan()
        .unwrap()
        .tailstock
        .unwrap();
    let (there, _) = place(auto.reading + 5.0);
    assert!(there.supports && (there.quill_out - auto.quill_out - 5.0).abs() < 1e-9);
    let (_, notes) = place(auto.reading + 20.0);
    let last = (auto.reading + 32.0 - auto.quill_out + 1e-9).floor();
    assert!(
        notes
            .iter()
            .any(|w| w.message.contains(&format!("and {last:.0};"))),
        "{notes:?}"
    );
    // far back, a short part is made as ever
    let short = shaft(30.0, 40.0, TailstockUse::At(400.0))
        .plan()
        .unwrap()
        .clone();
    assert!(!short.tailstock.unwrap().supports);
    assert!(tailstock_criticals(&short).is_empty());
}

/// Thin shafts are held in the centre as far as its point leaves the tool room: the lugs
/// behind the outside tools are hollowed out for the quill.
///
/// Reference: IntuiLATHE `mechanics/tailstock/README.md`, on the solids of the CAD: a Ø6
/// shaft is turned up to its end at the tailstock, the quill 1.35 mm from the lug and the
/// centre's point 0.3 mm from T1; below Ø6 the tool meets the point. Closed form for the
/// lug: hollow Ø37 about 92.5 mm from the index axis, tool tip at 90 mm, quill Ø35, so
/// 18.5 − 17.5 = 1 mm all round with the tip at a radius of 2.5 mm.
#[test]
fn thin_shafts_are_held_down_to_6_mm() {
    // the set's centre drills: A1.6 for the thin faces, A3.15 as soon as its Ø6.7 hole fits
    for (d, supported, tool) in [
        (5.0, false, None),
        (6.0, true, Some("is-centre-1.6")),
        (8.0, true, Some("is-centre-1.6")),
        (12.0, true, Some("is-centre")),
    ] {
        let mut j = shaft(d, 60.0, TailstockUse::Auto);
        let plan = j.plan().unwrap();
        let said = |w: &str| plan.warnings.iter().any(|f| f.message.contains(w));
        assert_eq!(plan.tailstock.unwrap().supports, supported, "Ø{d}");
        let drill = plan
            .operations
            .iter()
            .find(|o| o.kind == K::CentreDrilling)
            .map(|o| o.tool_id.as_str());
        assert_eq!(drill, tool, "Ø{d}");
        assert_eq!(said("it leaves no room for rough turning"), !supported);
        assert!(!said("the turret disc would run into it"));
    }
}

/// With a drill on the axis the back of the turret's housing comes to the parked quill first.
///
/// Reference: closed form with IntuiLATHE's sizes. The housing stands 10 mm from the axis up
/// to 128.5 mm behind the tool plane, the quill (radius 17.5) ends at 440 − 4 mm from the
/// spindle nose, the jaws at 74.5, and 2 mm are kept.
#[test]
fn a_long_shaft_is_drilled_only_as_far_as_the_housing_has_room() {
    let lib = ToolLibrary::intui_standard();
    let mut warned = Vec::new();
    for length in [130.0, 139.0, 146.0, 160.0] {
        let plan = drilled(40.0, 5.2, 30.0, length).plan().unwrap().clone();
        let op = plan.operations.iter().find(|o| o.kind == K::Drilling);
        let op = op.unwrap();
        let tool = lib.tools.iter().find(|t| t.number == op.tool_number);
        let back = tool.unwrap().holder_parts();
        let back = back.iter().flatten().map(|p| p.z).fold(0.0, f64::max);
        // the disc's front face, 8 mm behind the tool plane, holds the drill's back end
        let on_axis = op.path.segments().flat_map(|(a, m)| [a, m.to]);
        let tip = on_axis.filter(|p| p.r < 1e-6).map(|p| p.z);
        let plane = 74.5 - plan.workpiece.chuck_face + tip.fold(f64::MIN, f64::max) + back - 8.0;
        let room = 440.0 - 4.0 - (plane + 128.5);
        let said = tailstock_criticals(&plan);
        println!("{length}: plane {plane}, room {room:.1}, {said:?}");
        assert_eq!(!said.is_empty(), room < 2.0, "{length}: {room} {said:?}");
        assert!(said.iter().all(|w| w.contains("the turret housing")));
        warned.push(!said.is_empty());
    }
    assert_eq!(warned, [false, false, true, true]);
}
