//! Parting off as a program of its own (issue #552).
//!
//! Reference: the same job as one program ([`Job::program`]), which LinuxCNC's interpreter
//! and its simulated lathes check elsewhere: the two programs must make the same cuts and
//! leave the same material. Both run on LinuxCNC in `tests/closed_loop_part.rs`.

use geo::{Area, BooleanOps};
use intuicam_cam::plan::COLLISION_DEPTH;
use intuicam_cam::samples::{collar_shaft_mesh, threaded_sleeve_mesh};
use intuicam_cam::simulate::depth_into;
use intuicam_cam::{OperationKind, Plan};
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{Frame, Zr};
use intuicam_job::{Gate, Manifest, Step};
use intuicam_nc::{read, Dialect, Motion, MotionKind};
use intuicam_post::{tailstock_orders, Program};
use intuicam_project::part_off::split;
use intuicam_project::{Job, Settings};
use intuicam_tooling::{MachineProfile, StationAssignment, TailstockUse, ToolLibrary};

fn job(mesh: TriMesh, settings: Settings) -> Job {
    let mut j = Job::new(Settings {
        part_off_separately: true,
        ..settings
    });
    j.set_part("part", mesh);
    j
}

fn intui(tailstock: TailstockUse) -> Settings {
    Settings {
        tools: ToolLibrary::intui_standard(),
        tailstock,
        ..Settings::for_new_part()
    }
}

/// The moves of `p` that cut.
fn cuts(p: &Program) -> Vec<Motion> {
    let mut m = read(&p.text, Dialect::LinuxCnc).unwrap().motions;
    m.retain(|m| !matches!(m.kind, MotionKind::Rapid));
    m.iter_mut().for_each(|m| m.line = 0);
    m
}

/// The code of `p` without its comments.
fn code(p: &Program) -> Vec<&str> {
    let own = |l: &&str| !l.starts_with('(');
    p.text.lines().filter(own).collect()
}

#[test]
fn the_two_programs_make_the_same_cuts_as_one() {
    for (name, mesh, settings) in [
        ("collar shaft", collar_shaft_mesh(), Settings::default()),
        ("sleeve", threaded_sleeve_mesh(), Settings::default()),
        (
            "collar shaft, Intui lathe",
            collar_shaft_mesh(),
            intui(TailstockUse::Off),
        ),
    ] {
        let mut j = job(mesh, settings);
        let whole = j.program().unwrap().clone();
        let left = j.readback().unwrap().material.clone().unwrap();
        let steps = j.step_programs().unwrap();
        let [turn, cut] = &steps[..] else {
            panic!("{name}: {} programs", steps.len())
        };
        assert_eq!((turn.step, cut.step), (Step::Turning, Step::PartingOff));

        let both = [cuts(&turn.program), cuts(&cut.program)].concat();
        assert_eq!(both, cuts(&whole), "{name}");
        // simulated one after the other they leave what the one program leaves; the second
        // starts from the planned moves of the first, from which the written ones stand off
        // by the post's tolerance
        let after = cut.readback.material.clone().unwrap();
        let limit = j.settings.post.deviation() + COLLISION_DEPTH;
        for (a, b) in [(&after, &left), (&left, &after)] {
            let thick = depth_into(&a.difference(b), b);
            assert!(thick <= limit, "{name}: {thick} mm");
        }
        // after the first the part is whole and still on its bar: one piece of material,
        // from the front face to the jaws
        let on_bar = turn.readback.material.clone().unwrap();
        let on_bar: Vec<_> = on_bar.iter().filter(|p| p.unsigned_area() > 1e-3).collect();
        assert_eq!(on_bar.len(), 1, "{name}");

        // each starts by itself: its modes, a tool and a speed before the first cut
        for s in &steps {
            assert_eq!(code(&s.program)[..3], code(&whole)[..3], "{name}");
            assert!(!s.readback.findings.iter().any(|f| f.is_critical()));
            assert!(!s.plan.warnings.iter().any(|f| f.is_critical()));
        }
        // the operator's time and the way to the tool-change place count in both
        let [a, b, all] = [&turn.plan, &cut.plan, j.plan().unwrap()].map(|p| p.cycle_time_s);
        assert!((a + b - all).abs() < 15.0, "{name}: {a} + {b} for {all} s");
    }
}

// Reference: as above; off, nothing changes, and a plan without a parting cut has one program.
#[test]
fn without_the_setting_or_a_cut_there_is_one_program() {
    let mut j = job(collar_shaft_mesh(), Settings::default());
    j.settings.part_off_separately = false;
    let steps = j.step_programs().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].step, Step::Whole);
    assert_eq!(steps[0].program, *j.program().unwrap());

    j.settings.part_off_separately = true;
    let mut plan = j.plan().unwrap().clone();
    let s = &j.settings;
    assert!(split(&plan, &s.machine, &s.tools).is_some());
    plan.operations
        .retain(|o| o.kind != OperationKind::PartingOff);
    assert!(split(&plan, &s.machine, &s.tools).is_none());
}

// Reference: the one program, which names the web the short blade leaves at its parting cut
// (issue #552: the scan needs the part on its whole bar, so that belongs to the second).
#[test]
fn the_web_a_short_blade_leaves_belongs_to_the_parting_program() {
    let mut j = job(collar_shaft_mesh(), Settings::default());
    assert!(j.plan().unwrap().partial_parting.is_some());
    let steps = j.step_programs().unwrap();
    let says = |i: usize| steps[i].program.text.contains("PARTIAL PARTING");
    assert_eq!((says(0), says(1)), (false, true));
}

// Reference: ISO 6983-1 M00 and the tailstock's orders as the one program gives them: the
// centre is backed off before the blade comes (roadmap, IntuiLATHE #123). Alone, the first
// program has to do that at its end, and the second must not run with the centre in.
#[test]
fn the_tailstock_is_back_before_the_scan() {
    let section = [(0.0, 0.0), (0.0, 10.0), (-120.0, 10.0), (-120.0, 0.0)];
    let section: Vec<Zr> = section.iter().map(|&(z, r)| Zr::new(z, r)).collect();
    let mut j = job(
        revolve(&section, 160, &Frame::WORLD),
        intui(TailstockUse::Auto),
    );
    let parked = MachineProfile::intui_lathe().tailstock.unwrap().parked;
    assert!(j.plan().unwrap().tailstock.is_some_and(|t| t.supports));
    let steps = j.step_programs().unwrap();
    let orders = |i: usize| tailstock_orders(&steps[i].program.text);
    assert!(orders(0).iter().any(|o| o.centre_in));
    let last = *orders(0).last().unwrap();
    assert_eq!((last.reading, last.centre_in), (parked, false));
    let [only] = orders(1)[..] else {
        panic!("{:?}", orders(1))
    };
    assert_eq!((only.reading, only.centre_in), (parked, false));
}

// Reference: the one program's stops for a shared station (ISO 6983-1 M00; IntuiCAM #434
// asks for the tool before the first move). The first program leaves the other tool in it,
// so the second has to ask for the blade.
#[test]
fn a_blade_that_shares_its_station_is_asked_for() {
    let mut j = job(collar_shaft_mesh(), Settings::default());
    let mut plan: Plan = j.plan().unwrap().clone();
    let first = plan.operations[0].tool_number;
    let blade = plan.operations.last().unwrap().tool_number;
    assert_ne!(first, blade);
    let at = |tool| StationAssignment { tool, pocket: 3 };
    plan.shared_stations = vec![at(first), at(blade)];
    assert_eq!(plan.hand_changes().len(), 1);
    let s = &j.settings;
    let (turn, cut) = split(&plan, &s.machine, &s.tools).unwrap();
    assert!(turn.hand_changes().is_empty() && cut.hand_changes().is_empty());
    assert_eq!(turn.check_at_start(), [at(first)]);
    assert_eq!(cut.check_at_start(), [at(blade)]);
}

// Reference: docs/job-handoff.md, and RFC 8259 for the file. The programs are named in the
// order they run, each with the digest of its own text; a reader from before finds the
// fields it knows.
#[test]
fn the_job_file_names_both_programs_in_order() {
    let mut j = job(collar_shaft_mesh(), Settings::default());
    let files = j.machine_files("shaft").unwrap();
    let names: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(names, ["shaft.ngc", "shaft_part_off.ngc", "shaft.intuijob"]);
    let m = Manifest::from_json(&files[2].1).unwrap();
    assert_eq!(m, j.manifest("shaft.ngc").unwrap());
    let steps: Vec<Step> = m.setups.iter().map(|s| s.step).collect();
    assert_eq!(steps, [Step::Turning, Step::PartingOff]);
    for (file, text) in &files[..2] {
        assert!(matches!(
            m.gate(file, text.as_bytes()),
            Some(Gate::Clear(_))
        ));
    }
    let name = |s: Option<&intuicam_job::Setup>| s.map(|s| s.program.file.clone());
    let (turn, cut) = ("shaft.ngc", "shaft_part_off.ngc");
    assert_eq!(name(m.runs_after(cut)).as_deref(), Some(turn));
    assert_eq!(name(m.parted_off_by(turn)).as_deref(), Some(cut));
    assert!(m.runs_after(turn).is_none() && m.parted_off_by(cut).is_none());

    // one program: the file is as it was before there were steps
    j.settings.part_off_separately = false;
    let one = j.manifest("shaft.ngc").unwrap();
    assert!(!one.to_json().contains("\"step\""));
    assert_eq!(Manifest::from_json(&one.to_json()).unwrap(), one);
}
