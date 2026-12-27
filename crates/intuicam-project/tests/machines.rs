//! Whole jobs on the two validation machines: the Haas Desktop Lathe (six-station drum
//! turret, about 70 × 70 mm of travel, Ø19 largest cutting diameter) and ModuLathe v2
//! (one tool block changed by hand).
//!
//! References: the machines' published figures (Haas: unverified, see
//! `MachineProfile::haas_desktop_lathe`; ModuLathe: its README), ISO 6983-1 for `M00`
//! and `M05`, and closed forms: a bar fits a machine when its diameter does not exceed
//! the largest turning diameter; a tool's moves fit the slides when their span along
//! each axis does not exceed the stroke.

use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_geom::{mesh::revolve, Frame, Zr};
use intuicam_project::{Job, JobError, Settings};
use intuicam_tooling::MachineProfile;

fn job(machine: MachineProfile, name: &str, mesh: intuicam_geom::TriMesh) -> Job {
    let mut j = Job::new(Settings {
        machine,
        ..Settings::default()
    });
    j.set_part(name, mesh);
    j
}

/// A Ø12 × 25 pin with a Ø8 × 8 spigot and 0.5 mm chamfers: small enough for the Haas.
fn pin() -> intuicam_geom::TriMesh {
    let section: Vec<Zr> = [
        (-25.0, 0.0),
        (-25.0, 5.5),
        (-24.5, 6.0),
        (-8.0, 6.0),
        (-8.0, 4.0),
        (-0.5, 4.0),
        (0.0, 3.5),
        (0.0, 0.0),
    ]
    .iter()
    .map(|&(z, r)| Zr::new(z, r))
    .collect();
    revolve(&section, 128, &Frame::default())
}

#[test]
fn modulathe_stops_for_every_tool_change() {
    let mut j = job(
        MachineProfile::modulathe_v2(),
        "collar shaft",
        collar_shaft_mesh(),
    );
    let plan = j.plan().unwrap().clone();
    let mut changes = 0;
    let mut last = None;
    for o in &plan.operations {
        if last != Some(o.tool_number) {
            changes += 1;
        }
        last = Some(o.tool_number);
    }
    let text = j.program().unwrap().text.clone();
    let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('(')).collect();
    let t_lines: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].starts_with('T'))
        .collect();
    assert_eq!(t_lines.len(), changes);
    for i in t_lines {
        assert_eq!(&lines[i - 2..i], ["M05", "M00"], "{text}");
    }
    let r = j.readback().unwrap();
    assert!(
        r.findings.iter().all(|f| !f.is_critical()),
        "{:?}",
        r.findings
    );
    assert!(plan
        .warnings
        .iter()
        .any(|f| f.contains(&format!("stops the program {changes} times"))));
}

#[test]
fn the_haas_refuses_a_bar_it_cannot_swing() {
    // the collar shaft is turned from a Ø32 bar; the Haas cuts up to Ø19.05 (its
    // largest turning diameter, 0.75 in): refused before planning (#295)
    let mut j = job(
        MachineProfile::haas_desktop_lathe(),
        "collar shaft",
        collar_shaft_mesh(),
    );
    let d = j.analysis().unwrap().stock.diameter;
    assert!(d > 0.75 * 25.4);
    match j.plan() {
        Err(e) => assert!(e.to_string().contains("largest turning diameter"), "{e}"),
        Ok(p) => panic!("planned: {:?}", p.warnings),
    }
    assert!(matches!(j.program(), Err(JobError::Plan(_))));
}

#[test]
fn a_pin_runs_within_the_haas_strokes() {
    let machine = MachineProfile::haas_desktop_lathe();
    let travel = machine.travel.unwrap();
    let mut j = job(machine, "pin", pin());
    let p = j.plan().unwrap().clone();
    assert!(
        2.0 * p.workpiece.stock_radius <= 0.75 * 25.4,
        "{}",
        p.workpiece.stock_radius
    );
    let crit: Vec<_> = p.warnings.iter().filter(|f| f.is_critical()).collect();
    assert!(crit.is_empty(), "{crit:?}");
    // every tool's planned moves span less than the strokes
    for o in &p.operations {
        let pts: Vec<Zr> = std::iter::once(o.path.start)
            .chain(o.path.moves.iter().map(|m| m.to))
            .collect();
        let span = |f: fn(&Zr) -> f64| {
            pts.iter().map(f).fold(f64::NEG_INFINITY, f64::max)
                - pts.iter().map(f).fold(f64::INFINITY, f64::min)
        };
        assert!(
            span(|q| q.r) <= travel.x,
            "{} X {}",
            o.kind.label(),
            span(|q| q.r)
        );
        assert!(
            span(|q| q.z) <= travel.z,
            "{} Z {}",
            o.kind.label(),
            span(|q| q.z)
        );
    }
    let r = j.readback().unwrap().clone();
    assert!(
        r.findings.iter().all(|f| !f.is_critical()),
        "{:?}",
        r.findings
    );
    j.program().unwrap();
}

// Reference: LinuxCNC INI configuration (`[TRAJ] LINEAR_UNITS = mm`, `[AXIS_X]` / `[AXIS_Z]`
// `MIN_LIMIT` / `MAX_LIMIT`, `[EMCIO] TOOL_CHANGE_POSITION`) and DIN 6350 / ISO 3442 chuck
// speed rating.
#[test]
fn linuxcnc_ini_and_chuck_rpm_enforced_in_job() {
    let ini = intuicam_tooling::LinuxCncIni::parse(
        r#"
[EMC]
MACHINE = Bench-MM
[DISPLAY]
LATHE = 1
[TRAJ]
COORDINATES = X Z
LINEAR_UNITS = mm
MAX_LINEAR_VELOCITY = 50.0
[EMCIO]
TOOL_CHANGE_POSITION = 80.0 0.0 15.0
[SPINDLE_0]
MAX_FORWARD_VELOCITY = 3500
[AXIS_X]
MIN_LIMIT = -5.0
MAX_LIMIT = 100.0
[AXIS_Z]
MIN_LIMIT = -250.0
MAX_LIMIT = 20.0
"#,
    )
    .unwrap();
    let mut machine = ini.to_machine_profile("bench-mm", None).unwrap();
    machine.chuck_max_rpm = Some(1800.0);

    let mut j = job(machine.clone(), "pin", pin());
    let prog = j.program().unwrap().clone();
    let r = j.readback().unwrap();
    assert!(
        r.findings.iter().all(|f| !f.is_critical()),
        "{:?}",
        r.findings
    );
    // Every spindle speed clamp or fixed speed in the posted program stays within 1800 rpm.
    let nc = intuicam_nc::read(&prog.text, intuicam_nc::Dialect::LinuxCnc).unwrap();
    let lim = intuicam_nc::check_limits(&nc, &machine, None);
    assert!(lim.findings.is_empty(), "{:?}", lim.findings);
    assert!(lim.feasible_x_zero.is_some() && lim.feasible_z_zero.is_some());

    // Moving the tool-change position past Z MAX_LIMIT (20 mm) must block release.
    let mut bad = machine;
    bad.tool_change_position = Some(Zr::new(40.0, 80.0));
    let mut j_bad = job(bad, "pin", pin());
    match j_bad.program() {
        Err(JobError::NotReleased(f)) => {
            assert!(
                f.iter()
                    .any(|f| f.is_critical() && f.contains("tool-change position")),
                "{f:?}"
            );
        }
        other => panic!("expected NotReleased, got {other:?}"),
    }
}

// Reference: IntuiLATHE's `mechanics/params/tools.yaml`, the tools its turret is built for. That
// a machine brings its tools along, and leaves the user's own alone, is our choice (#673).
#[test]
fn a_machine_brings_its_tools() {
    let mut s = intuicam_project::Settings::for_new_part();
    assert_eq!(s.tools.id, "intui-standard");
    s.choose_machine(MachineProfile::modulathe_v2());
    assert_eq!(s.tools.id, "paulimot-12mm");
    s.choose_machine(MachineProfile::intui_lathe());
    assert_eq!(s.tools.id, "intui-standard");
    s.tools.tools.pop();
    let own = s.tools.clone();
    s.choose_machine(MachineProfile::modulathe_v2());
    assert_eq!(s.tools, own);
}

// Reference: the maker's datasheet of the spindle motor A6M100-1500H2A1-M17 (1500 W,
// 4.78 N·m), 10 % less for its oil seal (A6-RS servo drive manual §10.6), behind the
// owner's belt (1.5:1, 5 % loss assumed): 1.28 kW, 6.13 N·m.
#[test]
fn a_new_part_starts_on_the_lathe_with_the_owners_motor() {
    let machine = intuicam_project::Settings::for_new_part().machine;
    assert_eq!(machine.id, "intui-lathe");
    assert!((machine.available_power_kw(3000.0) - 0.9 * 1.5 * 0.95).abs() < 1e-9);
    assert!((machine.available_torque_nm(1000.0) - 0.9 * 4.78 * 1.5 * 0.95).abs() < 0.01);
    // the app opens on a sample, and a file opened next keeps the sample's machine
    for sample in [
        intuicam_project::samples::showcase_shaft_settings(),
        intuicam_project::samples::showcase_sleeve_settings(),
    ] {
        assert_eq!(sample.machine, machine);
    }
}

/// No outside reference: our choice for the lathe the scanner is built for (#678). The command
/// line keeps writing one program.
#[test]
fn a_part_for_a_lathe_with_a_scanner_is_measured_before_it_is_cut_off() {
    use intuicam_project::Settings;
    let on_screen = Settings::for_new_part_on_screen();
    assert!(on_screen.machine.scanner && on_screen.part_off_separately);
    assert!(!Settings::for_new_part().part_off_separately);
    assert!(!MachineProfile::modulathe_v2().scanner);
}
