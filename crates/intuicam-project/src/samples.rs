//! The setups of the app's sample parts (`assets/models/showcase_*.step`): what a user
//! would set up on each part after opening its STEP file. The ISO 286 classes are not
//! here: they come with the file, as semantic PMI. `examples/write_showcase.rs` saves
//! each part with these settings as an `.intuicam` project; the app applies them when it
//! opens a sample.
//!
//! Together the two parts use every feature of the planner: facing, turning, drawn and
//! requested chamfers, roundovers, grooves, outside and inside threads, a stepped blind
//! bore and a through bore, a second setup (`G55`) in soft jaws, parting off,
//! PMI fits (one finer than turning holds), operation edits and both post styles (arcs, straight moves only).

use intuicam_cam::OperationKind;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MetricThread, MissingTool, ToolLibrary};

use crate::{ChamferRequest, OperationOverride, RoundRequest, Settings, ThreadRequest};

fn thread(designation: &str, length: Option<f64>) -> ThreadRequest {
    ThreadRequest {
        thread: MetricThread::parse(designation, false).expect("ISO 965-1 designation"),
        length,
    }
}

fn edge(z: f64, d: f64) -> Zr {
    Zr::new(z, d / 2.0)
}

/// The Paulimot 12 mm set with its MK2/ER drills, on the machine new parts start on.
fn base() -> Settings {
    Settings {
        tools: ToolLibrary::builtin()
            .into_iter()
            .find(|l| l.id == "paulimot-12mm-drills")
            .expect("built-in library"),
        ..Settings::for_new_part()
    }
}

/// The shaft: `M24×1.5-6g` on its rear spigot (cut in setup 2), R1 roundovers on the
/// Ø30 collar, and a finer finishing feed for the `k5` bearing seat.
pub fn showcase_shaft_settings() -> Settings {
    let mut s = base();
    s.threads = vec![thread("M24x1.5-6g", None)];
    s.edges.rounds = vec![
        RoundRequest {
            corner: edge(-42.0, 30.0),
            radius: 1.0,
        },
        RoundRequest {
            corner: edge(-54.0, 30.0),
            radius: 1.0,
        },
    ];
    s.overrides.operations = vec![OperationOverride {
        kind: OperationKind::FinishTurning,
        feed_per_rev: Some(0.08),
        ..OperationOverride::default()
    }];
    s
}

/// The sleeve: `M24×1-6H` 16 mm long in the through bore, 1 × 45° chamfers on the
/// front edges and the back edge (finished in setup 2), an R0.5 roundover on the Ø30
/// shoulder, roughing cuts of 0.6 mm (1 mm would need 1.43 kW; the project file is
/// for the ModuLathe, whose spindle gives 0.88 kW), and a program of straight moves only.
pub fn showcase_sleeve_settings() -> Settings {
    let mut s = base();
    let d1 = 24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.0;
    s.threads = vec![thread("M24x1-6H", Some(16.0))];
    s.edges.chamfers = vec![
        ChamferRequest {
            corner: edge(0.0, 28.0),
            size: 1.0,
        },
        ChamferRequest {
            corner: edge(0.0, d1),
            size: 1.0,
        },
        ChamferRequest {
            corner: edge(-40.0, 29.0),
            size: 1.0,
        },
    ];
    s.edges.rounds = vec![RoundRequest {
        corner: edge(-14.0, 30.0),
        radius: 0.5,
    }];
    s.overrides.operations = vec![OperationOverride {
        kind: OperationKind::RoughTurning,
        depth_of_cut: Some(0.6),
        ..OperationOverride::default()
    }];
    s.post.arc_tolerance = 0.0;
    s
}

/// The recessed disc ([`intuicam_cam::samples::recessed_disc_mesh`]) on the default machine:
/// its tools plus the face grooving tool the plan asks for, since no built-in set has one.
pub fn recessed_disc_settings() -> Settings {
    let s = Settings::default();
    Settings {
        tools: s.tools.with_missing(MissingTool::FaceGrooving {
            width: 3.0,
            depth: 2.0,
            diameter: 30.0,
        }),
        ..s
    }
}
