//! Closed-loop phase C1 gate: the machine twin follows LinuxCNC's Vismach.
//!
//! Reference: LinuxCNC's Vismach (known working implementation, CLAUDE.md rule 1 item 3),
//! compared by output only. `runner/vismach_poses.py` of `niklasdathe/linuxcnc-lathe-sim`
//! runs LinuxCNC's own `vismach.py` scene classes (LinuxCNC f6d2c4e) on the sim's
//! ModuLathe v2 scene and an OpenGL matrix stack (Mesa), and writes, for 20 poses over the
//! soft-limit grid and 25 rows of a recorded servo-rate trace, where the tool tip and three
//! marked corners per group end up in the LinuxCNC machine frame. The recording is
//! `tests/reference/linuxcnc/vismach/modulathe_v2_poses.json` (see `SOURCE.md` there).
//!
//! IntuiCAM finds the same corners independently, from the Open CASCADE boxes of the
//! assembly manifest (`tests/reference/machines/modulathe_v2/full_assembly_occt.json`, at
//! the model pose), drives them with `MachineKinematics` (trace row → pose) and
//! `group_motion` (pose → group transform), and must agree within 0.01 mm
//! (`docs/plans/closed-loop-verification.md`, C1 gate).
//!
//! For the spindle group the gate adds Vismach's own single-precision angle resolution
//! (`vismach_angle_resolution_mm`): a live run reaches over 1,000 revolutions, where `f32`
//! keeps the angle to about 0.06° (one unit in the last place of 8,500 rad).
//!
//! `INTUICAM_VISMACH_POSES` points the test at another recording, e.g. one made live in CI
//! from a fresh LinuxCNC run.

use intuicam_io::machine_model::full::{group_motion, transform_point, Group, Manifest};
use intuicam_nc::{MachineKinematics, MachineTrace};
use serde_json::Value;

const TOLERANCE_MM: f64 = 0.01;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn group(name: &str) -> Group {
    match name {
        "static" => Group::Static,
        "spindle" => Group::Spindle,
        "carriage_z" => Group::CarriageZ,
        "cross_slide_x" => Group::CrossSlideX,
        "tailstock" => Group::Tailstock,
        other => panic!("unknown group {other}"),
    }
}

fn vec3(v: &Value) -> [f64; 3] {
    let a = v.as_array().expect("array");
    [0, 1, 2].map(|i| a[i].as_f64().expect("number"))
}

/// Vismach's own resolution of the spindle angle at a marker of radius `r`: `glRotatef`
/// takes the angle as a single-precision float and Mesa turns it into a rotation in single
/// precision, so after many revolutions the angle is only known to about one unit in the
/// last place of `θ` (radians) in `f32`, which is allowed; this is the reference's
/// limit, not the twin's (whose angle is `f64`).
fn vismach_angle_resolution_mm(r: f64, theta_rad: f64) -> f64 {
    let t = theta_rad.abs().max(1.0);
    let ulp = 2f64.powi(t.log2().floor() as i32 - 23);
    ulp * r
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn check(recording: &str) {
    let manifest = Manifest::parse(
        &std::fs::read_to_string(
            root().join("tests/reference/machines/modulathe_v2/full_assembly_occt.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let model_pose = manifest.model_pose().unwrap();
    let rec: Value = serde_json::from_str(recording).unwrap();
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    assert_eq!(
        rec["stock_stickout_mm"].as_f64(),
        Some(-kin.jaw_face_z_mm),
        "the sim's stock stick-out is the jaw face's machine Z"
    );

    // the marked corners in the twin's model frame, from the OCCT boxes of the manifest
    let markers: Vec<(String, Group, [f64; 3])> = rec["markers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let part = m["part"].as_str().unwrap();
            let inst = manifest
                .instances
                .iter()
                .find(|i| i.label == part)
                .unwrap_or_else(|| panic!("{part} not in the manifest"));
            let g = group(m["group"].as_str().unwrap());
            assert_eq!(inst.group, g, "{part}: group differs from the manifest");
            let corner = m["corner"].as_array().unwrap();
            let p = [0, 1, 2].map(|j| match corner[j].as_str().unwrap() {
                "min" => inst.min[j],
                "max" => inst.max[j],
                c => panic!("corner {c}"),
            });
            (m["name"].as_str().unwrap().to_string(), g, p)
        })
        .collect();

    let header = rec["trace"]["header"].as_str().unwrap_or("");
    let mut worst: std::collections::BTreeMap<&'static str, f64> = Default::default();
    let mut poses = 0;
    for pose in rec["poses"].as_array().unwrap() {
        let twin_pose = if pose["kind"] == "trace" {
            // drive the twin from the CSV row itself, through the trace reader
            let row = pose["csv"].as_str().unwrap();
            let t = MachineTrace::parse(&format!("{header}\n{row}\n")).unwrap();
            kin.pose(&t.samples[0])
        } else {
            kin.pose_at(
                pose["x_pos"].as_f64().unwrap(),
                pose["z_pos"].as_f64().unwrap(),
                pose["spindle_rev"].as_f64().unwrap(),
            )
        };
        poses += 1;
        let tip = kin.to_machine([twin_pose.x, 0.0, twin_pose.z]);
        let d = dist(tip, vec3(&pose["tooltip"]));
        let w = worst.entry("tool tip").or_default();
        *w = w.max(d);
        assert!(
            d <= TOLERANCE_MM,
            "tool tip {tip:?} vs Vismach {:?} at {pose}",
            pose["tooltip"]
        );
        for (name, g, p) in &markers {
            let placed = kin.to_machine(transform_point(
                &group_motion(*g, &model_pose, &twin_pose),
                *p,
            ));
            let vis = vec3(&pose["markers"][name.as_str()]);
            let d = dist(placed, vis);
            let w = worst.entry(g.name()).or_default();
            *w = w.max(d);
            let tol = if *g == Group::Spindle {
                TOLERANCE_MM
                    + vismach_angle_resolution_mm(p[0].hypot(p[1]), twin_pose.spindle_angle_rad)
            } else {
                TOLERANCE_MM
            };
            assert!(
                d <= tol,
                "{name} ({}): twin {placed:?} vs Vismach {vis:?}, {d:.5} mm, at x {} z {} revs {}",
                g.name(),
                pose["x_pos"],
                pose["z_pos"],
                pose["spindle_rev"]
            );
        }
    }
    assert!(poses >= 20, "only {poses} poses recorded");
    eprintln!("twin vs Vismach, {poses} poses, worst distance per group (mm): {worst:?}");
}

#[test]
fn twin_follows_vismach_on_the_recorded_poses() {
    let path = root().join("tests/reference/linuxcnc/vismach/modulathe_v2_poses.json");
    check(&std::fs::read_to_string(path).unwrap());
}

#[test]
fn twin_follows_vismach_on_a_live_recording() {
    let Ok(path) = std::env::var("INTUICAM_VISMACH_POSES") else {
        eprintln!("skipped live Vismach comparison: set INTUICAM_VISMACH_POSES");
        return;
    };
    check(&std::fs::read_to_string(path).unwrap());
}
