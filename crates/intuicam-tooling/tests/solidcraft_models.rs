//! The SolidCraft tool models, built by SolidCraft's own CLI and measured by its kernel.
//!
//! Needs `SOLIDCRAFT_CLI` (a `solidcraft-cli` of [`SOLIDCRAFT_VERSION`]); skips without it.
//! CI fetches the release's CLI, checked against its `SHA256SUMS.txt`.
//!
//! - The insert's volume against the closed form of a drafted, corner-rounded tangential
//!   polygon (Steiner's formula for the inner parallel body), less the screw hole;
//!   reference: ISO 1832:2017 Table 1, Table A.1, Table B.1 and Table 2 for the shape,
//!   inscribed circle, thickness and clearance.
//! - The nose touches `y = 0` and, beside the corner, `x = 0` (the frame's definition).
//! - Seen from above, a left-hand holder's body lies left of its corner (`x < 0`) and a
//!   right-hand one's right of it, as on the real tool (ISO 5608 hand).
//! - The holder spans `l1` from the tip and `[-h1, h - h1]` in height, and a longer `l1`
//!   adds exactly the shank's `b·h·Δl1` (closed form).

use intuicam_tooling::iso::{InsertShape, InsertSpec};
use intuicam_tooling::solidcraft::{
    library_models, parse_measurements, tool_model_measured, ToolModel, OWNER_MODELS,
    SOLIDCRAFT_VERSION,
};
use intuicam_tooling::{Tool, ToolKind, ToolLibrary};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn cli() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("SOLIDCRAFT_CLI")?);
    let v = Command::new(&p).arg("--version").output().ok()?;
    let v = String::from_utf8_lossy(&v.stdout);
    assert!(
        v.contains(SOLIDCRAFT_VERSION),
        "SOLIDCRAFT_CLI is {v}, the scripts are written for {SOLIDCRAFT_VERSION}"
    );
    Some(p)
}

/// `solidcraft-cli eval` of a model, with parameters overridden.
fn eval(cli: &PathBuf, m: &ToolModel, params: &[(&str, &str)]) -> Value {
    let dir = std::env::temp_dir().join("intuicam-solidcraft-models");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join(format!("{}.json", m.id));
    std::fs::write(&script, m.script()).unwrap();
    let mut c = Command::new(cli);
    c.arg("eval").arg(&script);
    for (k, v) in params {
        c.arg("--param").arg(format!("{k}={v}"));
    }
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{}: {}",
        m.id,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn body<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == name)
        .unwrap_or_else(|| panic!("no body {name}"))
}

fn bbox(b: &Value) -> ([f64; 3], [f64; 3]) {
    let r = |k: &str| {
        let a = b["bbox"][k].as_array().unwrap();
        [0, 1, 2].map(|i| a[i].as_f64().unwrap())
    };
    (r("min"), r("max"))
}

/// Volume of an ISO insert: the tangential polygon of inscribed circle `ic` with
/// corner angles `corners` (deg), every corner rounded with `re`, drafted inwards by the
/// clearance `alpha` over the thickness `s`, less a through hole `d1`.
fn insert_volume(ic: f64, corners: &[f64], re: f64, s: f64, alpha: f64, d1: f64) -> f64 {
    let cot = |a: f64| 1.0 / (a / 2.0).to_radians().tan();
    let sum_cot: f64 = corners.iter().map(|&a| cot(a)).sum();
    let rho = ic / 2.0;
    let p0 = 2.0 * rho * sum_cot;
    let a0 = rho * p0 / 2.0;
    let pi = std::f64::consts::PI;
    let a = a0 - re * re * (sum_cot - pi);
    let p = p0 - 2.0 * re * sum_cot + 2.0 * pi * re;
    let t = alpha.to_radians().tan();
    // A(z) = A − P·t·z + π·(t·z)² for an inward offset no larger than re
    a * s - p * t * s * s / 2.0 + pi * t * t * s.powi(3) / 3.0 - pi * d1 * d1 / 4.0 * s
}

fn corners(shape: InsertShape) -> Vec<f64> {
    let e = shape.included_angle_deg();
    match shape {
        InsertShape::S => vec![90.0; 4],
        InsertShape::W => [e, 240.0 - e].repeat(3),
        _ => [e, 180.0 - e].repeat(2),
    }
}

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/tools/solidcraft")
}

/// The models with the committed measurement files' values, as the scripts are written.
fn measured_models() -> Vec<ToolModel> {
    ToolLibrary::paulimot_12mm()
        .tools
        .iter()
        .filter_map(|t| {
            let text = std::fs::read_to_string(
                assets().join("measurements").join(format!("{}.json", t.id)),
            )
            .ok()?;
            tool_model_measured(t, &parse_measurements(&text).unwrap()).ok()
        })
        .collect()
}

fn tool(id: &str) -> Tool {
    ToolLibrary::paulimot_12mm().get(id).unwrap().clone()
}

#[test]
fn every_model_builds_inserts_match_iso_and_the_frame_holds() {
    let Some(cli) = cli() else {
        eprintln!("SOLIDCRAFT_CLI not set: skipped");
        return;
    };
    let lib = ToolLibrary::paulimot_12mm();
    let generated = lib.tools.len() - OWNER_MODELS.len();
    let mut models = library_models(&lib);
    assert_eq!(models.len(), generated);
    models.extend(measured_models());
    assert_eq!(models.len(), 2 * generated);
    for m in &models {
        let v = eval(&cli, m, &[]);
        let (imin, imax) = bbox(body(&v, "Insert"));
        let (hmin, hmax) = bbox(body(&v, "Holder"));
        let p = |n: &str| m.param(n).unwrap().value;
        // the tip on y = 0, the shank towards −y
        assert!(imax[1].abs() < 1e-4, "{}: tip at y {}", m.id, imax[1]);
        assert!(
            imax[2].abs() < 1e-6,
            "{}: insert top at z {}",
            m.id,
            imax[2]
        );
        // a tilted parting insert (ins_low measured) reaches the measured heights: its
        // lowest point ins_low over the underside, its back end ins_l behind the tip.
        // Reference: the caliper values themselves; the tilt solves
        // ins_l·tan t + s·cos t = h1 − ins_low (closed form for the side view)
        if let Some(low) = m.param("ins_low") {
            assert!(
                (imin[2] - (low.value - p("h1"))).abs() < 1e-4,
                "{}: insert low point {}",
                m.id,
                imin[2]
            );
            // a stepped-down cutting land (0.3 mm unless measured) puts the rest of the
            // top h above the line through the tip
            let h = if m.param("ins_step_at").is_some() {
                m.param("ins_step_h").map_or(0.3, |q| q.value)
            } else {
                0.0
            };
            // the tilt t, by bisection on ins_l·tan t + s·cos t = h1 − ins_low + h
            let (mut lo, mut hi) = (0.0_f64, 0.7_f64);
            for _ in 0..60 {
                let t = (lo + hi) / 2.0;
                if p("ins_l") * t.tan() + p("s") * t.cos() < p("h1") - low.value + h {
                    lo = t;
                } else {
                    hi = t;
                }
            }
            let back = p("ins_l");
            assert!(
                (imin[1] + back).abs() < 1e-4,
                "{}: insert back {}",
                m.id,
                imin[1]
            );
            assert!(
                (imax[0] - imin[0] - p("w")).abs() < 1e-6,
                "{}: insert width",
                m.id
            );
        }
        // beside the corner, the corner on x = 0
        let t = tool(&m.id);
        if let ToolKind::Turning { holder, .. } = &t.kind {
            let spec = InsertSpec::parse(match &t.kind {
                ToolKind::Turning { insert, .. } => insert,
                _ => unreachable!(),
            })
            .unwrap();
            let hs = intuicam_tooling::iso::HolderSpec::parse(holder).unwrap();
            if hs.entering_angle_deg >= 90.0 {
                let x = if hs.hand == intuicam_tooling::iso::Hand::Left {
                    imax[0]
                } else {
                    imin[0]
                };
                assert!(x.abs() < 1e-4, "{}: corner at x {x}", m.id);
            }
            // Reference: ISO 1832:2017 (shape, d, s, rε, αn); hole d1 as the model's
            let d1 = if spec.ic < 8.0 { 2.8 } else { 4.4 };
            let want = insert_volume(
                spec.ic,
                &corners(spec.shape),
                spec.nose_radius,
                spec.thickness,
                spec.clearance_deg,
                d1,
            );
            let got = body(&v, "Insert")["volume_mm3"].as_f64().unwrap();
            assert!(
                (got - want).abs() / want < 1e-4,
                "{}: insert volume {got}, closed form {want}",
                m.id
            );
            assert!((imin[2] + spec.thickness).abs() < 1e-6, "{}", m.id);
        }
        // seen from above, tip up (+y), the body on its hand's side
        if let ToolKind::Turning { holder, .. } = &t.kind {
            let hs = intuicam_tooling::iso::HolderSpec::parse(holder).unwrap();
            match hs.hand {
                intuicam_tooling::iso::Hand::Left => assert!(hmax[0] < 0.5, "{}", m.id),
                intuicam_tooling::iso::Hand::Right => {
                    assert!(hmin[0] > -7.0 && hmax[0] > 9.0, "{}", m.id)
                }
                _ => {}
            }
        }
        // the holder: l1 from the tip, [-h1, h - h1] high; a deeper blade head
        // (head_d) hangs below the underside to h - h1 - head_d
        let bottom = m
            .params
            .iter()
            .find(|q| q.name == "head_d")
            .map_or(-p("h1"), |q| p("h") - p("h1") - q.value);
        assert!((hmin[1] + p("l1")).abs() < 1e-6, "{}: l1", m.id);
        assert!((hmin[2] - bottom).abs() < 1e-6, "{}: underside", m.id);
        assert!((hmax[2] - (p("h") - p("h1"))).abs() < 1e-6, "{}: top", m.id);
    }
}

#[test]
fn a_measured_length_moves_only_the_shank_end() {
    let Some(cli) = cli() else {
        eprintln!("SOLIDCRAFT_CLI not set: skipped");
        return;
    };
    let m = library_models(&ToolLibrary::paulimot_12mm())
        .into_iter()
        .find(|m| m.id == "sclcl-1212")
        .unwrap();
    // 10 mm longer than the library's (caliper-measured, #277) length
    let l1 = m.param("l1").unwrap().value + 10.0;
    let a = eval(&cli, &m, &[]);
    let c = eval(&cli, &m, &[("l1", &format!("{l1} mm"))]);
    let va = body(&a, "Holder")["volume_mm3"].as_f64().unwrap();
    let vc = body(&c, "Holder")["volume_mm3"].as_f64().unwrap();
    let b = m.param("b").unwrap().value;
    let h = m.param("h").unwrap().value;
    // Closed form: only the shank's prism b·h grows, by Δl1 = 10 mm
    assert!(((vc - va) - b * h * 10.0).abs() < 1e-3, "Δl1: {}", vc - va);
    let (min, _) = bbox(body(&c, "Holder"));
    assert!((min[1] + l1).abs() < 1e-6);
    // the insert does not move
    assert_eq!(bbox(body(&a, "Insert")), bbox(body(&c, "Insert")));
}

// The committed scripts are the generator's output (regression: rerun
// `cargo run -p intuicam-tooling --example solidcraft_models` after a change), each
// measurement file names exactly its script's parameters, and owner-modelled tools
// (`OWNER_MODELS`, e.g. `owner/ln12r-04.sc` for `ln-12`, #373) carry their `.sc` model
// with no stale generated script or measurement sheet.
#[test]
fn committed_scripts_and_measurement_files_are_current() {
    let models = measured_models();
    assert_eq!(
        models.len() + OWNER_MODELS.len(),
        ToolLibrary::paulimot_12mm().tools.len()
    );
    for &(id, rel) in OWNER_MODELS {
        assert!(assets().join(rel).is_file(), "missing owner model {rel}");
        assert!(
            !assets().join(format!("{id}.json")).exists(),
            "stale generated script {id}.json superseded by {rel}"
        );
        assert!(
            !assets()
                .join("measurements")
                .join(format!("{id}.json"))
                .exists(),
            "stale measurement file measurements/{id}.json superseded by {rel}"
        );
    }
    for m in models {
        let script = std::fs::read_to_string(assets().join(format!("{}.json", m.id))).unwrap();
        assert_eq!(script, m.script(), "{}.json is stale", m.id);
        let sheet: serde_json::Map<String, Value> = serde_json::from_str(
            &std::fs::read_to_string(assets().join("measurements").join(format!("{}.json", m.id)))
                .unwrap(),
        )
        .unwrap();
        let mut keys: Vec<&str> = sheet.keys().map(String::as_str).collect();
        let mut want: Vec<&str> = m.params.iter().map(|p| p.name.as_str()).collect();
        keys.sort_unstable();
        want.sort_unstable();
        assert_eq!(keys, want, "measurements/{}.json", m.id);
    }
}

/// The measurement files and owner `.sc` assemblies build too (with the owner's values).
/// Reference: owner's caliper-measured SolidCraft assemblies (`OWNER_MODELS`, #373) and
/// the tool corner frame (`y_tip = 0`, `z_top = 0`, holder body matching `library.rs`).
#[test]
fn measurement_files_build() {
    let Some(cli) = cli() else {
        eprintln!("SOLIDCRAFT_CLI not set: skipped");
        return;
    };
    for m in library_models(&ToolLibrary::paulimot_12mm()) {
        let out = Command::new(&cli)
            .arg("eval")
            .arg(assets().join(format!("{}.json", m.id)))
            .arg("--params-file")
            .arg(assets().join("measurements").join(format!("{}.json", m.id)))
            .arg("--quiet")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}: {}",
            m.id,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    for &(id, rel) in OWNER_MODELS {
        let out = Command::new(&cli)
            .arg("eval")
            .arg("--in")
            .arg(assets().join(rel))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{id} ({rel}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let (imin, imax) = bbox(body(&v, "Insert"));
        let (hmin, hmax) = bbox(body(&v, "Holder"));
        assert!(imax[1].abs() < 0.05, "{id}: insert tip y {}", imax[1]);
        assert!(imax[2].abs() < 0.05, "{id}: insert top z {}", imax[2]);
        assert!(imin[1] < 0.0, "{id}: insert length {}", imin[1]);
        let owner_tool = tool(id);
        let want = owner_tool.body().expect("library body");
        assert!(
            (hmax[2] - hmin[2] - want.h).abs() < 0.1,
            "{id}: holder height {} vs {}",
            hmax[2] - hmin[2],
            want.h
        );
        assert!(
            hmax[1] - hmin[1] >= want.l1 - 0.5,
            "{id}: holder length {} vs l1 {}",
            hmax[1] - hmin[1],
            want.l1
        );
    }
}
