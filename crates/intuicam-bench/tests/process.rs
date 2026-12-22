//! The finish, size and force checks catch a program that is wrong: a sound program is
//! spoiled in one known way, and the check named for it must fail.
//!
//! Reference: closed forms. Doubling the feed makes `Ra = f²/(32·rε)` four times as
//! large; moving the tool 0.3 mm outwards leaves 0.3 mm on every cylinder; Kienzle's
//! force is proportional to `kc1.1`.

use intuicam_bench::process::{analyse, ProcessReport, Surface};
use intuicam_bench::{run_case, CaseOptions, CheckResult, Status};
use intuicam_cam::OperationKind;
use intuicam_nc::{MotionKind, NcProgram};
use intuicam_project::Settings;
use intuicam_tooling::ToolLibrary;

struct Sound {
    run: intuicam_bench::CaseRun,
    settings: Settings,
}

fn sound() -> Sound {
    let opts = CaseOptions {
        tilt: false,
        ..CaseOptions::default()
    };
    let run = run_case(1, &opts);
    let settings = Settings {
        machine: intuicam_tooling::MachineProfile::generic_fanuc(),
        tools: ToolLibrary::builtin_by_id(&opts.tools).unwrap(),
        ..Settings::default()
    };
    Sound { run, settings }
}

fn status(p: &ProcessReport, name: &str) -> CheckResult {
    p.checks().into_iter().find(|c| c.name == name).unwrap()
}

impl Sound {
    fn analyse(&self, change: impl Fn(&mut NcProgram, &mut Settings)) -> ProcessReport {
        let (nc, table) = self.run.readbacks[0].program.as_ref().unwrap();
        let (mut nc, mut settings) = (nc.clone(), self.settings.clone());
        change(&mut nc, &mut settings);
        analyse(
            &self.run.part,
            self.run.plan.as_ref().unwrap(),
            &settings,
            &nc,
            table,
        )
    }

    fn finisher(&self) -> u32 {
        let plan = self.run.plan.as_ref().unwrap();
        plan.operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishTurning)
            .unwrap()
            .tool_number
    }
}

#[test]
fn each_check_catches_the_program_spoiled_for_it() {
    let s = sound();
    let good = s.analyse(|_, _| {});
    for name in [
        "removal",
        "finish",
        "chips",
        "power",
        "chuck-torque",
        "deflection",
    ] {
        let c = status(&good, name);
        assert_eq!(c.status, Status::Pass, "{name}: {}", c.detail);
    }
    let roughest = |p: &ProcessReport| {
        p.faces
            .iter()
            .filter(|f| f.surface == Surface::Contour && f.shape == "cylinder")
            .filter_map(|f| f.ra_um)
            .fold(0.0, f64::max)
    };

    // twice the finishing feed: four times the roughness
    let finisher = s.finisher();
    let coarse = s.analyse(|nc, _| {
        for m in nc.motions.iter_mut().filter(|m| m.tool == Some(finisher)) {
            if let MotionKind::Linear { feed } | MotionKind::Arc { feed, .. } = &mut m.kind {
                *feed *= 2.0;
            }
        }
    });
    let c = status(&coarse, "finish");
    assert_eq!(c.status, Status::Fail, "{}", c.detail);
    let ratio = roughest(&coarse) / roughest(&good);
    assert!((ratio - 4.0).abs() < 0.15, "Ra grew {ratio} times");

    // the finishing tool 0.3 mm too far out: 0.3 mm left on the cylinders
    let proud = s.analyse(|nc, _| {
        for m in nc.motions.iter_mut().filter(|m| m.tool == Some(finisher)) {
            m.from.r += 0.3;
            m.to.r += 0.3;
        }
    });
    let c = status(&proud, "removal");
    assert_eq!(c.status, Status::Fail, "{}", c.detail);
    for (a, b) in proud.faces.iter().zip(&good.faces) {
        if a.surface == Surface::Contour && a.shape == "cylinder" {
            assert!((a.mean - b.mean - 0.3).abs() < 2e-3, "{}", a.describe());
        }
    }

    // a material ten times as strong: ten times the force, more than the spindle gives
    let hard = s.analyse(|_, settings| settings.material.kc11 *= 10.0);
    for (a, b) in hard.loads.iter().zip(&good.loads) {
        let ratio = a.force.cut.force / b.force.cut.force;
        assert!((ratio - 10.0).abs() < 1e-9, "T{}: {ratio}", a.tool);
    }
    for name in ["power", "chuck-torque"] {
        let c = status(&hard, name);
        assert_eq!(c.status, Status::Fail, "{name}: {}", c.detail);
    }
}
