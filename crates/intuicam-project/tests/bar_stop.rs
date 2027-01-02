//! Pulling the bar out against a stop in the turret before machining (issue #615).
//!
//! No standard and no other CAM program's output is at hand for the sequence. What is checked
//! has a closed form: where the front of the bar and the jaws are, and how far the stop reaches.

use geo::{Area, BooleanOps};
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::Plan;
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{DVec3, Frame, Zr};
use intuicam_nc::{read, Dialect, MotionKind, NcProgram, StopKind};
use intuicam_project::{read_back, Job, Settings};
use intuicam_tooling::workholding::StockForm;
use intuicam_tooling::{MachineProfile, TailstockUse, ToolLibrary};

fn job(mesh: TriMesh, bar_stop: bool) -> Job {
    let mut j = Job::new(Settings {
        tools: ToolLibrary::intui_standard(),
        bar_stop,
        ..Settings::for_new_part()
    });
    j.set_part("part", mesh);
    j
}

fn cylinder(d: f64, length: f64) -> TriMesh {
    let p = Zr::new;
    let section = [
        p(0.0, 0.0),
        p(0.0, d / 2.0),
        p(-length, d / 2.0),
        p(-length, 0.0),
    ];
    let frame = Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X);
    revolve(&section, 96, &frame)
}

fn nc(text: &str) -> NcProgram {
    read(text, Dialect::LinuxCnc).unwrap()
}

fn says(p: &Plan, what: &str) -> bool {
    p.warnings.iter().any(|w| w.message.contains(what))
}

/// The motions before the program first calls the tool of its first operation.
fn before_the_first_cut(j: &mut Job) -> (Plan, NcProgram) {
    let plan = j.plan().unwrap().clone();
    let mut p = nc(&j.program().unwrap().text);
    let first = p
        .motions
        .iter()
        .position(|m| m.tool == Some(plan.operations[0].tool_number))
        .unwrap();
    p.motions.truncate(first);
    p.stops.retain(|s| s.after_motions <= first);
    (plan, p)
}

// Reference: ISO 6983-1 (M00 program stop, M02 end of program; G00), issue #704 (an open lid
// ends the program) and closed form: the bar's front is the face
// allowance in front of the work zero, and the bar stands out of the jaws from there to the
// jaws' face.
#[test]
fn the_program_waits_with_the_stop_at_the_front_of_the_bar() {
    let mut j = job(collar_shaft_mesh(), true);
    let (plan, p) = before_the_first_cut(&mut j);
    let wp = &plan.workpiece;
    // a stop before anything moves, and an end at the bar's front, at rest on the spindle axis
    let [check, pull] = p.stops[..] else {
        panic!("{:?}", p.stops);
    };
    assert_eq!((check.after_motions, check.kind), (0, StopKind::Program));
    assert_eq!(pull.kind, StopKind::StartAgain);
    let at = p.motions[pull.after_motions - 1];
    assert_eq!(at.tool, Some(9));
    assert!(at.to.distance(Zr::new(wp.stock_front, 0.0)) < 1e-3);
    // it comes in and leaves along Z only, with the spindle off
    let next = p.motions[pull.after_motions];
    assert!(at.from.r.abs() < 1e-9 && next.to.r.abs() < 1e-9);
    assert!(at.from.z > at.to.z && next.to.z > next.from.z);
    assert!(p.motions.iter().all(|m| !m.spindle.running));
    assert!(p
        .motions
        .iter()
        .all(|m| matches!(m.kind, MotionKind::Rapid)));
    let out = wp.stock_front - wp.chuck_face;
    let text = &j.program().unwrap().text;
    let said = format!("IT THEN STANDS {out:.0} MM OUT OF THE JAWS");
    assert!(text.contains(&said), "{said}\n{text}");
}

// Reference: the same job without the stop, whose programs LinuxCNC runs elsewhere: from the
// first operation's tool on, the two are the same.
#[test]
fn the_rest_of_the_program_is_the_one_without_the_stop() {
    let tail = |stop| {
        let mut j = job(collar_shaft_mesh(), stop);
        let text = j.program().unwrap().text.clone();
        let code: Vec<String> = text
            .lines()
            // but for what keeps the step the program has reached
            .filter(|l| !l.starts_with(['(', 'O', '#']))
            .map(str::to_string)
            .collect();
        let at = code.iter().position(|l| l.starts_with("T1 ")).unwrap();
        code[at..].to_vec()
    };
    assert_eq!(tail(true), tail(false));
}

// Reference: closed form: a stop that goes 1 mm too far takes 1 mm of the bar under its face,
// 13 mm across: a rapid through material. The readback is the independent reader.
#[test]
fn a_stop_that_runs_into_the_bar_is_critical() {
    let mut j = job(collar_shaft_mesh(), true);
    let plan = j.plan().unwrap().clone();
    let mut program = j.program().unwrap().clone();
    let machine = MachineProfile::intui_lathe();
    let bad = |p: &intuicam_post::Program| {
        read_back(&plan, p, &machine, 0.004)
            .findings
            .iter()
            .any(|f| f.is_critical())
    };
    assert!(!bad(&program));
    let front = plan.workpiece.stock_front;
    let brought = format!("\nZ{front:.0}.\n");
    let compared = format!("[#5422 - [{front:.0}.]]");
    assert!(program.text.contains(&brought) && program.text.contains(&compared));
    program.text = (program.text)
        .replacen(&brought, "\nZ0.\n", 1)
        .replacen(&compared, "[#5422]", 1);
    assert!(nc(&program.text).motions.len() > 3);
    assert!(bad(&program));
}

// Reference: closed form: the wall of a tube has its middle between the two radii.
#[test]
fn a_tube_meets_the_stop_with_its_wall() {
    let mut j = job(collar_shaft_mesh(), true);
    j.settings.analysis.stock.form = StockForm::Tube {
        inner_diameter: 20.0,
    };
    let p = j.plan().unwrap();
    let (ri, ro) = (p.workpiece.stock_inner_radius, p.workpiece.stock_radius);
    let b = p.bar_stop.as_ref().expect("a stop");
    assert!(ri == 10.0 && (b.at.r - (ri + ro) / 2.0).abs() < 1e-9);
}

// Reference: IntuiLATHE `mechanics/design/motion.json`: the slide stands at most at Z 160.5,
// the jaws are at -100, the stop reaches 46 mm in front of the slide's tool plane.
#[test]
fn a_bar_too_long_for_the_slide_is_set_by_measuring() {
    let far = MachineProfile::intui_lathe().bar_stop.unwrap();
    assert!((far.max_stick_out - (160.5 + 100.0 - 46.0 - 5.0)).abs() < 1e-9);
    let mut j = job(cylinder(40.0, 215.0), true);
    let p = j.plan().unwrap();
    assert!(p.bar_stop.is_none() && says(p, "bar stop: not used"));
}

// Reference: IntuiLATHE `mechanics/params/tailstock.yaml` and its solids: the turret's housing
// stands behind the stop and comes to the parked tailstock's head (440 on the scale) when the
// bar stands far out. No outside value for the length at which it does: regression test.
#[test]
fn a_long_bar_would_bring_the_turret_into_the_tailstock() {
    let mut j = job(cylinder(40.0, 170.0), true);
    assert!(j.plan().unwrap().bar_stop.is_some());
    let mut j = job(cylinder(40.0, 200.0), true);
    let p = j.plan().unwrap();
    assert!(p.bar_stop.is_none() && says(p, "would run into the tailstock"));
}

// Reference: LinuxCNC tool table: `P` is the station an automatic turret turns to.
#[test]
fn the_tool_table_names_the_station_of_the_stop() {
    let mut j = job(collar_shaft_mesh(), true);
    let table = j.program().unwrap().linuxcnc_tool_table();
    assert!(table.contains("T9 P5 "), "{table}");
}

// Reference: the machine profiles: only the Intui lathe has a stop.
#[test]
fn a_machine_without_a_stop_says_so() {
    let mut j = job(collar_shaft_mesh(), true);
    j.settings.machine = MachineProfile::modulathe_v2();
    j.settings.tools = ToolLibrary::builtin().remove(0);
    let p = j.plan().unwrap();
    assert!(p.bar_stop.is_none() && says(p, "has none"));
}

// Reference: the setting's meaning: the bar is clamped once, for the first program only.
#[test]
fn only_the_first_program_pulls_the_bar() {
    let mut j = job(collar_shaft_mesh(), true);
    j.settings.part_off_separately = true;
    let steps = j.step_programs().unwrap();
    let calls = |t: &str| nc(t).selected_tools.iter().any(|t| t.1 == 9);
    assert_eq!(
        steps
            .iter()
            .map(|s| calls(&s.program.text))
            .collect::<Vec<_>>(),
        [true, false]
    );
}

// Reference: IntuiLATHE `params/tools.yaml`: the neutral holder T2 has station 5, which the
// stop needs first.
#[test]
fn a_tool_of_the_same_station_goes_in_after_the_bar_is_clamped() {
    let mut j = job(collar_shaft_mesh(), true);
    let mut plan = j.plan().unwrap().clone();
    let machine = j.settings.machine.clone();
    plan.bar_stop = None;
    for o in &mut plan.operations {
        if o.tool_number == 1 {
            o.tool_number = 2;
        }
    }
    plan.pull_bar_to_stop(&machine, &j.settings.tools);
    let b = plan.bar_stop.as_ref().unwrap();
    assert!(b.take_out && b.put_in.as_ref().unwrap().0 == 2);
    let text = intuicam_post::post(
        &plan,
        &machine,
        intuicam_post::Dialect::LinuxCnc,
        &intuicam_post::PostOptions::default(),
    )
    .text;
    // it ends for the lid twice, the second time with the stop clear of the bar
    let p = nc(&text);
    let ends: Vec<_> = (p.stops.iter())
        .filter(|s| s.kind == StopKind::StartAgain)
        .map(|s| p.motions[s.after_motions - 1].to.r)
        .collect();
    assert_eq!(ends, [0.0, machine.tool_change_position.unwrap().r]);
    let said = "(MSG, STATION 5: TAKE OUT T9 ";
    assert!(text.find(said).unwrap() < text.find("T2 M06").unwrap());
}

// Reference: closed form: the stop only touches the bar, so it takes nothing off it, and the
// plan leaves the material it leaves without the stop.
#[test]
fn the_stop_leaves_the_bar_whole() {
    let left = |stop| {
        let mut j = job(collar_shaft_mesh(), stop);
        j.readback().unwrap().material.clone().unwrap()
    };
    assert!(left(true).xor(&left(false)).unsigned_area() < 1e-9);
}

// Reference: IntuiLATHE `mechanics/params/tailstock.yaml`: parked, its head is 365.5 mm from
// the jaws; the shaft's centre goes in only after the bar is clamped.
#[test]
fn a_shaft_for_the_tailstock_is_pulled_out_first() {
    let mut j = job(cylinder(20.0, 120.0), true);
    j.settings.tailstock = TailstockUse::Auto;
    let (plan, p) = before_the_first_cut(&mut j);
    assert!(plan.tailstock.is_some_and(|t| t.supports));
    assert_eq!(p.stops.len(), 2);
    assert!(plan.bar_stop.is_some());
}
