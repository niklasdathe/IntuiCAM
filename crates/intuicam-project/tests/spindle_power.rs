//! No turning cut of the showcase shaft asks more of the spindle than it stands (issue #524).

use intuicam_cam::load::{Load, STEP};
use intuicam_cam::path::MoveKind;
use intuicam_cam::shape::cutting_outline;
use intuicam_cam::simulate::remove;
use intuicam_cam::{OperationKind, Plan, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_project::samples::showcase_shaft_settings;
use intuicam_project::{FitRequest, Job, Project, Settings};
use intuicam_tooling::material::builtin_material;
use intuicam_tooling::ToolLibrary;

fn showcase_shaft() -> Job {
    let path = format!(
        "{}/../../assets/models/showcase_shaft.step",
        env!("CARGO_MANIFEST_DIR")
    );
    let model =
        intuicam_io::read_model("showcase_shaft.step", &std::fs::read(path).unwrap()).unwrap();
    let (fits, _, _) = FitRequest::from_linked_callouts(&model.callouts, &model.faces);
    let mut job = Job::new(Settings {
        fits,
        ..showcase_shaft_settings()
    });
    job.set_part_with_faces("showcase_shaft.step", model.merged(), model.faces.clone());
    job.set_callouts(model.callouts.clone());
    job
}

/// The shaft from Ø36 bar of 42CrMo4 with the plain Paulimot set and Ra 0.8 (issue #572).
fn showcase_shaft_in_42crmo4() -> Job {
    let mut job = showcase_shaft();
    let mut settings = Settings {
        material: builtin_material("42crmo4").unwrap(),
        tools: ToolLibrary::builtin_by_id("paulimot-12mm").unwrap(),
        threads: showcase_shaft_settings().threads,
        fits: job.settings.fits.clone(),
        ..Settings::for_new_part()
    };
    settings.analysis.stock.diameter = Some(36.0);
    settings.quality.roughness_ra_um = 0.8;
    job.settings = settings;
    job
}

fn showcase_project() -> Job {
    let path = format!(
        "{}/../../assets/models/showcase_shaft.intuicam",
        env!("CARGO_MANIFEST_DIR")
    );
    let project = Project::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    Job::from_project(project)
}

/// Power over the spindle's net power that an overload must stay below, and how long (s) a
/// larger one may last: what the check of a recorded run allows ([`intuicam_nc::spindle`]).
const MOMENTARY: f64 = intuicam_nc::spindle::STALL;
const INERTIA_S: f64 = intuicam_nc::spindle::INERTIA_S;

/// The turning moves of `plan` that need more than [`MOMENTARY`] times the spindle's net
/// power for longer than [`INERTIA_S`]: operation, end of the move, power ratio, time.
fn overloads(plan: &Plan, settings: &Settings) -> Vec<(OperationKind, Zr, f64, f64)> {
    let mut standing = plan.workpiece.stock();
    let mut out = Vec::new();
    for op in &plan.operations {
        let turns = matches!(
            op.kind,
            OperationKind::RoughTurning | OperationKind::FinishTurning
        );
        if !turns {
            standing = remove(&standing, &[(op.outline.clone(), op.path.clone())]);
            continue;
        }
        let tool = settings.tools.get(&op.tool_id).unwrap();
        let edges = cutting_outline(&tool.geometry().unwrap());
        let load = Load {
            edges: &edges,
            material: &settings.material,
            machine: &settings.machine,
            spindle: op.spindle,
            held: &|_, _| true,
            lips: 1.0,
        };
        for (from, m) in op.path.segments() {
            if let MoveKind::Feed { feed } = m.kind {
                let length = from.distance(m.to);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let n = (length / STEP).ceil().max(4.0) as usize;
                let (mut worst, mut time) = (0.0_f64, 0.0);
                for (k, kw) in load
                    .powers_kw(from, m.to, feed, n, &standing)
                    .windows(2)
                    .map(|w| w[0].min(w[1]))
                    .enumerate()
                {
                    #[allow(clippy::cast_precision_loss)]
                    let (at, step) = ((k as f64 + 0.5) / n as f64, length / n as f64);
                    let rpm = op.spindle.rpm_at(from.lerp(m.to, at).r);
                    let ratio = kw / settings.machine.available_power_kw(rpm);
                    if ratio > MOMENTARY {
                        time += step / (feed * rpm / 60.0);
                        worst = worst.max(ratio);
                    }
                }
                if time > INERTIA_S {
                    out.push((op.kind, m.to, worst, time));
                }
            }
            let step = Toolpath {
                start: from,
                moves: vec![*m],
            };
            standing = remove(&standing, &[(edges.clone(), step)]);
        }
    }
    out
}

// Reference: O. Kienzle, VDI-Z 94 (1952), Fc = kc1.1·b·h^(1−mc), and P = 2π·n·M against the
// net power of the machine's spindle; IEC 60034-1 (momentary excess torque 1.6 times the
// rated one, quoted, **unverified** against the text).
#[test]
fn no_turning_cut_of_the_showcase_shaft_slows_the_spindle_down() {
    // its STEP file with the drawing's fits, and the project file, whose Ø20 lies elsewhere
    for (name, mut job) in [
        ("model", showcase_shaft()),
        ("project", showcase_project()),
        ("42CrMo4", showcase_shaft_in_42crmo4()),
    ] {
        let settings = job.settings.clone();
        let setups = job.setups().unwrap().clone();
        let back = setups.op2.expect("two setups");
        for setup in [&setups.op1, &back] {
            let over = overloads(&setup.plan, &settings);
            assert!(
                over.is_empty(),
                "{name}, setup {}: {over:#?}",
                setup.setup_number
            );
        }
    }
}

// Regression test, no outside reference: no published program exists for this shaft. The
// plan's own simulation must find no holder and no rapid in the material: a ramp that left
// material under the roughing holder had the program refused (issue #572).
#[test]
fn a_ramp_leaves_the_holder_room() {
    let mut job = showcase_shaft_in_42crmo4();
    let setups = job.setups().unwrap().clone();
    let back = setups.op2.expect("two setups");
    for setup in [&setups.op1, &back] {
        let critical: Vec<&str> = setup
            .plan
            .warnings
            .iter()
            .filter(|w| w.is_critical())
            .map(|w| w.message.as_str())
            .collect();
        assert!(
            critical.is_empty(),
            "setup {}: {critical:#?}",
            setup.setup_number
        );
    }
}
