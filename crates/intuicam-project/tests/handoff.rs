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
