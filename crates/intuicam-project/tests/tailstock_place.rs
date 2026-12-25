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
        eprintln!("skipped: this checkout has no model of the Intui lathe");
        return;
    };
    // the last one is held in the chuck alone, the tailstock left standing near it
    let cases = [
        (18.0, 100.0, TailstockUse::Auto),
        (20.0, 120.0, TailstockUse::Auto),
        (40.0, 170.0, TailstockUse::Auto),
        (40.0, 185.0, TailstockUse::Auto),
        (40.0, 65.0, TailstockUse::At(190.0)),
    ];
    let check = |(d, length, at): (f64, f64, TailstockUse)| -> u32 {
        let plan = shaft(d, length, at).plan().unwrap().clone();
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
    // since the slide's cover sheet ends in front of the column, a long shaft is clear too
    assert_eq!(warned[..4], [0, 0, 0, 0]);
    assert!(warned[4] > 0, "{warned:?}");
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

    // ISO 6983-1: M05 stops the spindle, M00 the program. The turret goes out before each
    // stop, and it starts and ends parked.
    let text = j.program().unwrap().text.clone();
    let at = |what: &str| text.find(what).unwrap_or_else(|| panic!("{what}\n{text}"));
    let marks = [
        at("TAILSTOCK MUST STAND AT 440."),
        at("Centre drilling"),
        at(&format!("SLIDE THE TAILSTOCK TO {:.0}.", place.reading)),
        at("RUN THE TAILSTOCK CENTRE INTO"),
        at("Rough turning"),
        at("BACK THE TAILSTOCK CENTRE OFF"),
        at("SLIDE THE TAILSTOCK BACK TO 440."),
        at("Parting off"),
    ];
    assert!(marks.windows(2).all(|w| w[0] < w[1]), "{marks:?}");
    let lines: Vec<&str> = text.lines().collect();
    for stop in ["SLIDE THE TAILSTOCK TO", "BACK THE TAILSTOCK CENTRE OFF"] {
        let k = lines.iter().position(|l| l.contains(stop)).unwrap();
        assert!(lines[k - 1].contains("M05") && lines[k - 2].contains("G00 G53 X120."));
        assert!(lines[k + 2].contains("M00"), "{:?}", &lines[k..k + 3]);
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

/// A thin shaft brings the turret so near the axis that the lugs behind the outside tools
/// meet the quill; the plan says so and stays in the chuck.
///
/// Reference: closed form with IntuiLATHE's sizes: the tool tip is 90 mm from the index axis,
/// the lugs reach 80 mm out and the quill is Ø35, so they meet below a radius of
/// 80 + 17.5 − 90 = 7.5 mm. The solids gave 0.00 mm for a Ø12 shaft.
#[test]
fn a_shaft_too_thin_for_the_turret_is_not_supported() {
    for (d, supported) in [(12.0, false), (14.0, false), (18.0, true)] {
        let plan = shaft(d, 90.0, TailstockUse::Auto).plan().unwrap().clone();
        assert_eq!(
            plan.tailstock.is_some_and(|t| t.supports),
            supported,
            "Ø{d}"
        );
        let said = |w: &str| plan.warnings.iter().any(|f| f.message.contains(w));
        assert_eq!(said("the turret disc would run into it"), !supported);
        assert!(plan
            .operations
            .iter()
            .all(|o| supported || o.centre.is_empty()));
    }
}
