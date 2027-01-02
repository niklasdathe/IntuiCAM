//! The job handed to the machine screen (issue #343).
//!
//! Reference: IntuiCAM's release gate ([`intuicam_project::release`], roadmap phase 1,
//! after ISO 12100) is the oracle: the job file must block exactly the programs the gate
//! refuses, with the same critical findings. The SHA-256 is checked against FIPS 180-4 in
//! `intui-model`'s own tests; here it must be the digest of the bytes posted.

use std::collections::{BTreeMap, BTreeSet};

use intui_model::{Block, Digest, FoundBy, Gate, Id, Operation, Severity, Shape, Side, Surface};
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::{OperationKind, Plan};
use intuicam_geom::Zr;
use intuicam_nc::CheckReport;
use intuicam_post::Program;
use intuicam_project::part_off::StepProgram;
use intuicam_project::{release, Job, JobError, Settings};
use intuicam_tooling::{LinuxCncIni, MachineProfile};

fn job(machine: MachineProfile, release_unverified: bool) -> Job {
    let mut j = Job::new(Settings {
        machine,
        release_unverified,
        ..Settings::default()
    });
    j.set_part("collar shaft", collar_shaft_mesh());
    j
}

/// How the work is held in the setup at `i`.
fn held(m: &intui_model::Job, i: usize) -> intui_model::Holding {
    m.setups[i].holding.clone().unwrap()
}

/// The bench machine of `tests/machines.rs` (a LinuxCNC INI with soft limits), with its
/// tool-change position past `[AXIS_Z] MAX_LIMIT`: the planner must find that critical.
fn bench_with_bad_tool_change() -> MachineProfile {
    let ini = LinuxCncIni::parse(
        "[EMC]\nMACHINE = Bench-MM\n[DISPLAY]\nLATHE = 1\n[TRAJ]\nCOORDINATES = X Z\n\
         LINEAR_UNITS = mm\nMAX_LINEAR_VELOCITY = 50.0\n[EMCIO]\n\
         TOOL_CHANGE_POSITION = 80.0 0.0 15.0\n[SPINDLE_0]\nMAX_FORWARD_VELOCITY = 3500\n\
         [AXIS_X]\nMIN_LIMIT = -5.0\nMAX_LIMIT = 100.0\n[AXIS_Z]\nMIN_LIMIT = -250.0\n\
         MAX_LIMIT = 20.0\n",
    )
    .unwrap();
    let mut m = ini.to_machine_profile("bench-mm", None).unwrap();
    m.tool_change_position = Some(Zr::new(40.0, 80.0));
    m
}

#[test]
fn a_clean_job_is_clear_and_names_its_program() {
    let mut j = job(Settings::default().machine, false);
    // the oracle releases it
    assert_eq!(release(j.plan().unwrap(), false), Ok(()));
    let m = j.job_file("collar.ngc").unwrap();
    let text = j.program().unwrap().text.clone();
    let (setup, s) = m.program("collar.ngc").expect("setup 1");
    assert_eq!(s.sha256, Digest::of(text.as_bytes()));
    assert_eq!(s.bytes, text.len() as u64);
    assert!(!s.released_unverified);
    assert_eq!(setup.tools.len(), j.program().unwrap().tools.len());
    assert!(m.gate("collar.ngc", text.as_bytes()).unwrap().is_clear());
    // survives the file
    assert_eq!(intui_model::Job::read(&m.write().unwrap()).unwrap(), m);
}

#[test]
fn the_job_file_blocks_what_the_release_gate_refuses() {
    // without release the program is not written, so there is nothing to hand on
    let mut refused = job(bench_with_bad_tool_change(), false);
    let oracle = match refused.program() {
        Err(JobError::NotReleased(f)) => f,
        other => panic!("expected NotReleased, got {other:?}"),
    };
    assert!(matches!(
        refused.job_file("p.ngc"),
        Err(JobError::NotReleased(_))
    ));

    // released on purpose: written, and the screen must still block it
    let mut j = job(bench_with_bad_tool_change(), true);
    let m = j.job_file("p.ngc").unwrap();
    let text = j.program().unwrap().text.clone();
    let (_, s) = m.program("p.ngc").unwrap();
    assert!(s.released_unverified);
    match m.gate("p.ngc", text.as_bytes()).unwrap() {
        Gate::Blocked(blocks) => {
            let [Block::Critical(found)] = &blocks[..] else {
                panic!("{blocks:?}")
            };
            // every critical finding of the gate is in the job file; here the plan is
            // clean and the program read back is not, so they come from the readback
            for f in &oracle {
                assert!(
                    found
                        .iter()
                        .any(|g| g.message == f.message && g.source == FoundBy::Readback),
                    "{f} missing from {found:?}"
                );
            }
            assert!(found.iter().all(|f| f.severity == Severity::Critical));
        }
        g => panic!("{g:?}"),
    }
}

// Reference: closed form. A Ø32 bar for the 60 mm shaft: 1 mm to face off, 60 mm of part, the
// parting cut and the room before the jaws stand out, and what stands out and the clamped end
// make up the bar. That a program for the bar stop has no front end to touch is IntuiLATHE's
// `docs` on its stop (#705).
#[test]
fn the_clamping_is_given_in_numbers() {
    let mut j = job(Settings::default().machine, false);
    j.settings.choose_machine(MachineProfile::intui_lathe());
    let m = j.job_file("p.ngc").unwrap();
    let c = held(&m, 0);
    assert_eq!((c.diameter_mm, c.bore_mm), (Some(32.0), None));
    let (out, front) = (c.stick_out_mm.unwrap(), c.front_z_mm.unwrap());
    assert!((out - (front - c.jaw_face_z_mm.unwrap())).abs() < 1e-9);
    assert!(front > 0.0 && c.jaw_face_z_mm.unwrap() < -60.0);
    assert!(c.length_mm.unwrap() > out);
    assert_eq!(c.stop, None);

    j.settings.bar_stop = true;
    let m = j.job_file("p.ngc").unwrap();
    let c = held(&m, 0);
    let stop = c.stop.expect("the stop");
    assert_eq!(stop.tool, 9);
    assert!(stop.loose_stick_out_mm < c.stick_out_mm.unwrap());
}

// Reference: none outside, the instructions are our own (#701). With the Paulimot set the shaft
// is only parted partway and its bore stays closed: the operator has work after the run.
#[test]
fn a_finding_says_what_to_do_and_when() {
    let mut j = job(Settings::default().machine, false);
    let m = j.job_file("p.ngc").unwrap();
    let after: Vec<&str> = (m.setups[0].programs[0].findings.iter())
        .filter_map(|f| f.action.as_ref())
        .filter(|a| a.when == intui_model::When::After)
        .map(|a| a.text.as_str())
        .collect();
    assert!(after.contains(&"Saw the part off the bar where the web is left"));
    assert!(after.contains(&"Make the bore on another machine"));
    assert_eq!(intuicam_project::handoff::action("cycle time 3 s"), None);
}

// Reference: closed form, the sample shaft: its largest diameter is 30 mm, so setup 2 starts
// from a part of Ø30, which stands out by what the jaws do not hold of it.
#[test]
fn the_second_setup_starts_from_the_part_not_the_bar() {
    let step = include_bytes!("../../../assets/models/showcase_shaft.step");
    let model = intuicam_io::read_model("shaft.step", step).unwrap();
    let mut j = Job::new(intuicam_project::samples::showcase_shaft_settings());
    j.set_part_with_faces("shaft", model.merged(), model.faces.clone());
    let files = j.machine_files("shaft").unwrap();
    let text = &files
        .iter()
        .find(|(f, _)| f.ends_with(".intuijob"))
        .unwrap()
        .1;
    let m = intui_model::Job::read(text.as_bytes()).unwrap();
    let [bar, part] = [0, 1].map(|i| held(&m, i));
    assert_eq!(bar.diameter_mm, Some(32.0));
    assert!((part.diameter_mm.unwrap() - 30.0).abs() < 0.01, "{part:?}");
    assert!(part.length_mm.unwrap() > 74.0 && part.length_mm < bar.length_mm);
    let front = part.front_z_mm.unwrap();
    assert!((part.stick_out_mm.unwrap() - (front - part.jaw_face_z_mm.unwrap())).abs() < 1e-9);
}

// Reference: IntuiCAM's own playback of the plan, whose material the readback tests hold
// against LinuxCNC's runs: the job file alone gives the same part. The width of the parting
// blade is the caliper's (`assets/tools/solidcraft/measurements`, 3.5 mm), the bar closed form.
#[test]
fn the_job_file_shows_the_part_as_it_is_cut() {
    use geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
    use intuicam_nc::playback::{MaterialRun, Timeline, ToolShape};

    let mut j = job(Settings::default().machine, false);
    let m = j.job_file("p.ngc").unwrap();
    let m = intui_model::Job::read(&m.write().unwrap()).unwrap();
    let s = &m.setups[0];
    let c = held(&m, 0);
    let region = |outlines: &[Vec<[f64; 2]>]| {
        let polygon = |o: &Vec<[f64; 2]>| Polygon::new(LineString::from(o.clone()), vec![]);
        MultiPolygon::new(outlines.iter().map(polygon).collect())
    };
    let bar = region(&s.work_mm);
    assert!(
        (bar.unsigned_area() - c.length_mm.unwrap() * c.diameter_mm.unwrap() / 2.0).abs() < 1e-3
    );

    let blade = &s.tools.iter().find(|t| t.number == 7).unwrap().outline_mm;
    let z = blade.iter().map(|p| p[0]);
    let width = z.clone().fold(f64::MIN, f64::max) - z.fold(f64::MAX, f64::min);
    assert!((width - 3.5).abs() < 1e-3, "{width}");

    let program = j.program().unwrap().clone();
    let read = intuicam_nc::read(&program.text, intuicam_nc::Dialect::LinuxCnc).unwrap();
    let timeline = Timeline::from_program(&read, &j.settings.machine);
    let tools = s.tools.iter().map(|t| ToolShape {
        number: t.number as u32,
        outline: t.outline_mm.iter().map(|p| Zr::new(p[0], p[1])).collect(),
        offset: Zr::new(0.0, 0.0),
    });
    let mut from_file = MaterialRun::new(bar, tools.collect());
    let table = intuicam_project::verify::tool_table(&program);
    let mut planned = MaterialRun::from_plan(j.plan().unwrap(), &table);
    for part in [0.3, 0.7, 1.0] {
        let t = part * timeline.total_s();
        let (a, b) = (from_file.at(&timeline, t), planned.at(&timeline, t));
        let off = a.xor(&b).unsigned_area();
        assert!(off < 0.05, "{off} mm² at {part}");
    }
}

/// The surfaces a program's lines finish, and by how many of them each.
fn finished(p: &intui_model::Program) -> BTreeMap<Id<Surface>, usize> {
    let mut out = BTreeMap::new();
    for id in p.lines.iter().flat_map(|l| &l.finishes) {
        *out.entry(*id).or_default() += 1;
    }
    out
}

/// The collar shaft with Ø20 h6 asked for, posted, and the record of it.
fn posted() -> (Job, Program, CheckReport, Plan) {
    let mut j = job(Settings::default().machine, true);
    j.settings.fits = vec![intuicam_cam::FitRequest::parse("Ø20 h6").unwrap()];
    let p = j.step_programs().unwrap().remove(0);
    (j, p.program, p.readback, p.plan)
}

/// Surfaces the job file says are not finished.
fn unfinished(m: &intui_model::Job) -> BTreeSet<Id<Surface>> {
    m.findings.iter().flat_map(|f| f.surfaces.clone()).collect()
}

// Reference: the drawing of the sample part. The Paulimot set has no drill for the bore, and a
// right-hand tool cannot cut the wall at z -21, which faces the chuck: geometry, and the plan
// says both. Everything else is made. ISO 286-2
// Table 4: h6 over 18 up to 30 mm is 0/-13 µm; its middle is 19.9935, and the program runs at
// the micrometre below (nose compensation is checked against LinuxCNC elsewhere).
#[test]
fn every_surface_has_its_lines_and_every_line_its_step() {
    let (mut j, program, readback, plan) = posted();
    let steps = [StepProgram {
        does: None,
        plan: plan.clone(),
        program: program.clone(),
        readback,
    }];
    let m = j.steps_job_file("p.ngc", &steps).unwrap();
    let p = &m.setups[0].programs[0];
    assert_eq!(p.steps.len(), plan.operations.len());
    let by_line = finished(p);
    let missing = unfinished(&m);
    assert_eq!(missing.len(), 3);
    for (id, s) in &m.surfaces {
        assert_eq!(by_line.contains_key(id), !missing.contains(id), "{s:?}");
        let expected = match s.shape {
            Some(
                Shape::Cylinder {
                    side: Side::Inner, ..
                }
                | Shape::Cone {
                    side: Side::Inner, ..
                },
            ) => true,
            Some(Shape::Face { z_mm, .. }) => (z_mm + 21.0).abs() < 1e-6,
            _ => false,
        };
        assert_eq!(missing.contains(id), expected, "{s:?}");
    }
    // a line belongs to the step whose comment stands above it
    let text: Vec<&str> = program.text.lines().collect();
    for l in &p.lines {
        let step = p.steps.iter().position(|s| Some(s.id) == l.step).unwrap();
        let above = text[..l.last as usize].iter().rev();
        let heading = above.filter(|t| t.starts_with("(OP")).next().unwrap();
        assert!(
            heading.starts_with(&format!("(OP{} ", step + 1)),
            "{heading}"
        );
        assert!(!l.finishes.iter().any(|f| l.roughs.contains(f)));
    }
    let seat = m.surfaces.values().find(|s| {
        matches!(s.shape, Some(Shape::Cylinder { z_front_mm, .. }) if (z_front_mm + 1.0).abs() < 1e-6)
    });
    let d = seat.unwrap().expected[0].value_mm;
    assert!((19.987..=20.0).contains(&d), "{d}");
}

// Reference: closed form. Without the lines of one step nothing else cuts to the surfaces that
// only it finishes.
#[test]
fn a_surface_no_line_reaches_is_found() {
    let (mut j, program, readback, plan) = posted();
    let step = |program: &Program| {
        [StepProgram {
            does: None,
            plan: plan.clone(),
            program: program.clone(),
            readback: readback.clone(),
        }]
    };
    let whole = j.steps_job_file("p.ngc", &step(&program)).unwrap();
    let k = (plan.operations.iter())
        .position(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    let p = &whole.setups[0].programs[0];
    let of_step = |mine: bool| -> BTreeSet<Id<Surface>> {
        let lines = p.lines.iter();
        lines
            .filter(|l| (l.step == Some(p.steps[k].id)) == mine)
            .flat_map(|l| l.finishes.iter().copied())
            .collect()
    };
    let only: BTreeSet<_> = &of_step(true) - &of_step(false);
    assert!(only.len() > 3);

    let mut cut = program.clone();
    let at = cut.steps[k];
    let lines = program.text.lines().enumerate().map(|(i, l)| {
        let moves = l.starts_with(['X', 'Z']) || l.contains("G01") || l.contains("G03");
        if (at.first..=at.last).contains(&(i + 1)) && moves {
            "()"
        } else {
            l
        }
    });
    cut.text = lines.map(|l| format!("{l}\n")).collect();
    let m = j.steps_job_file("p.ngc", &step(&cut)).unwrap();
    let found: Vec<_> = m
        .findings
        .iter()
        .filter(|f| !f.surfaces.is_empty())
        .collect();
    let [f] = &found[..] else { panic!("{found:?}") };
    assert_eq!(f.severity, Severity::Incomplete);
    assert_eq!(unfinished(&m), &unfinished(&whole) | &only);
}

// Reference: closed form. Lines said to belong to another step than the one they were planned
// in finish what that step was not to finish.
#[test]
fn a_line_that_finishes_another_steps_surface_is_found() {
    let (mut j, mut program, readback, plan) = posted();
    let of = |kind| plan.operations.iter().position(|o| o.kind == kind).unwrap();
    let (rough, finish) = (
        of(OperationKind::RoughTurning),
        of(OperationKind::FinishTurning),
    );
    program.steps[rough].operation = finish;
    program.steps[finish].operation = rough;
    let steps = [StepProgram {
        does: None,
        plan: plan.clone(),
        program,
        readback,
    }];
    let m = j.steps_job_file("p.ngc", &steps).unwrap();
    let p = &m.setups[0].programs[0];
    let wrong: Vec<_> = p.findings.iter().filter(|f| !f.steps.is_empty()).collect();
    assert!(wrong.len() > 3, "{wrong:?}");
    for f in wrong {
        let s = p.steps.iter().find(|s| s.id == f.steps[0]).unwrap();
        assert_eq!(s.operation, Operation::from_word("contouring_rough"));
        assert_eq!(f.severity, Severity::Quality);
    }
}

// Reference: none outside. The same job gives the same file, IDs included, and another program
// another one.
#[test]
fn the_same_job_gives_the_same_file() {
    let file = |fit: &str| {
        let mut j = job(Settings::default().machine, false);
        j.settings.fits = vec![intuicam_cam::FitRequest::parse(fit).unwrap()];
        j.job_file("p.ngc").unwrap()
    };
    let (a, b, c) = (file("Ø20 h6"), file("Ø20 h6"), file("Ø20 g6"));
    assert_eq!(a.write().unwrap(), b.write().unwrap());
    assert_ne!(a.id, c.id);
}
