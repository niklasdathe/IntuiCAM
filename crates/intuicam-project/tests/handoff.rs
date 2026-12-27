//! The job handed to the machine screen (issue #343).
//!
//! Reference: IntuiCAM's release gate ([`intuicam_project::release`], roadmap phase 1,
//! after ISO 12100) is the oracle: the manifest must block exactly the programs the gate
//! refuses, with the same critical findings. The SHA-256 is checked against FIPS 180-4 in
//! `intuicam-job`'s own tests; here it must be the digest of the bytes posted.

use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_geom::Zr;
use intuicam_job::{sha256_hex, Block, Gate, Manifest, Severity, Source};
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
    let m = j.manifest("collar.ngc").unwrap();
    let text = j.program().unwrap().text.clone();
    let s = m.setup_for("collar.ngc").expect("setup 1");
    assert_eq!(s.program.sha256, sha256_hex(text.as_bytes()));
    assert_eq!(s.program.bytes, text.len() as u64);
    assert!(!s.released_unverified);
    assert_eq!(s.tools.len(), j.program().unwrap().tools.len());
    assert!(m.gate("collar.ngc", text.as_bytes()).unwrap().is_clear());
    // survives the file
    assert_eq!(Manifest::from_json(&m.to_json()).unwrap(), m);
}

#[test]
fn the_manifest_blocks_what_the_release_gate_refuses() {
    // without release the program is not written, so there is nothing to hand on
    let mut refused = job(bench_with_bad_tool_change(), false);
    let oracle = match refused.program() {
        Err(JobError::NotReleased(f)) => f,
        other => panic!("expected NotReleased, got {other:?}"),
    };
    assert!(matches!(
        refused.manifest("p.ngc"),
        Err(JobError::NotReleased(_))
    ));

    // released on purpose: written, and the screen must still block it
    let mut j = job(bench_with_bad_tool_change(), true);
    let m = j.manifest("p.ngc").unwrap();
    let text = j.program().unwrap().text.clone();
    let s = m.setup_for("p.ngc").unwrap();
    assert!(s.released_unverified);
    match m.gate("p.ngc", text.as_bytes()).unwrap() {
        Gate::Blocked(blocks) => {
            let [Block::Critical(found)] = &blocks[..] else {
                panic!("{blocks:?}")
            };
            // every critical finding of the gate is in the manifest; here the plan is
            // clean and the program read back is not, so they come from the readback
            for f in &oracle {
                assert!(
                    found
                        .iter()
                        .any(|g| g.message == f.message && g.source == Source::Readback),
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
    let m = j.manifest("p.ngc").unwrap();
    let c = m.setups[0].clamping.expect("numbers");
    assert_eq!((c.diameter_mm, c.bore_mm), (32.0, 0.0));
    assert!((c.stick_out_mm - (c.front_z_mm - c.jaw_face_z_mm)).abs() < 1e-9);
    assert!(c.front_z_mm > 0.0 && c.jaw_face_z_mm < -60.0);
    assert!(c.length_mm > c.stick_out_mm);
    assert_eq!(c.stop, None);

    j.settings.bar_stop = true;
    let m = j.manifest("p.ngc").unwrap();
    let c = m.setups[0].clamping.unwrap();
    let stop = c.stop.expect("the stop");
    assert_eq!(stop.tool, 9);
    assert!(stop.loose_stick_out_mm < c.stick_out_mm);
}

// Reference: none outside, the instructions are our own (#701). With the Paulimot set the shaft
// is only parted partway and its bore stays closed: the operator has work after the run.
#[test]
fn a_finding_says_what_to_do_and_when() {
    let mut j = job(Settings::default().machine, false);
    let m = j.manifest("p.ngc").unwrap();
    let after: Vec<&str> = (m.setups[0].findings.iter())
        .filter_map(|f| f.action.as_ref())
        .filter(|a| a.when == intuicam_job::When::After)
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
    let m = Manifest::from_json(text).unwrap();
    let [bar, part] = [0, 1].map(|i| m.setups[i].clamping.unwrap());
    assert_eq!(bar.diameter_mm, 32.0);
    assert!((part.diameter_mm - 30.0).abs() < 0.01, "{part:?}");
    assert!(part.length_mm > 74.0 && part.length_mm < bar.length_mm);
    assert!((part.stick_out_mm - (part.front_z_mm - part.jaw_face_z_mm)).abs() < 1e-9);
}

// Reference: IntuiCAM's own playback of the plan, whose material the readback tests hold
// against LinuxCNC's runs: the job file alone gives the same part. The width of the parting
// blade is the caliper's (`assets/tools/solidcraft/measurements`, 3.5 mm), the bar closed form.
#[test]
fn the_job_file_shows_the_part_as_it_is_cut() {
    use geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
    use intuicam_nc::playback::{MaterialRun, Timeline, ToolShape};

    let mut j = job(Settings::default().machine, false);
    let m = Manifest::from_json(&j.manifest("p.ngc").unwrap().to_json()).unwrap();
    let s = &m.setups[0];
    let c = s.clamping.unwrap();
    let region = |outlines: &[intuicam_job::Outline]| {
        let polygon = |o: &intuicam_job::Outline| Polygon::new(LineString::from(o.clone()), vec![]);
        MultiPolygon::new(outlines.iter().map(polygon).collect())
    };
    let bar = region(&s.work_mm);
    assert!((bar.unsigned_area() - c.length_mm * c.diameter_mm / 2.0).abs() < 1e-3);

    let blade = &s.tools.iter().find(|t| t.number == 7).unwrap().outline_mm;
    let z = blade.iter().map(|p| p[0]);
    let width = z.clone().fold(f64::MIN, f64::max) - z.fold(f64::MAX, f64::min);
    assert!((width - 3.5).abs() < 1e-3, "{width}");

    let program = j.program().unwrap().clone();
    let read = intuicam_nc::read(&program.text, intuicam_nc::Dialect::LinuxCnc).unwrap();
    let timeline = Timeline::from_program(&read, &j.settings.machine);
    let tools = s.tools.iter().map(|t| ToolShape {
        number: t.number,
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
