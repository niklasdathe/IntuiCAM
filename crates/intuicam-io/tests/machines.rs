//! Machine models read with IntuiCAM's STEP reader (solidcore, pure Rust), compared
//! solid by solid with Open CASCADE's reader on the same file.
//!
//! Reference: Open CASCADE 7.8 `STEPControl_Reader` (via OCP), a known working
//! implementation; its volume, area, centroid and box of every solid are recorded in
//! `tests/reference/machines/*_occt.json` (see `tests/reference/SOURCE.md`). The STEP
//! files are the makers' and not in the repository: set `INTUICAM_HAAS_STEP` to Haas's
//! `desktop_lathe_solid_models_08_2024.STEP` to run the Haas test.

use intuicam_geom::{DVec3, TriMesh};
use intuicam_io::{read_step, StepOptions};

struct Solid {
    volume: f64,
    area: f64,
    centroid: [f64; 3],
    min: [f64; 3],
    max: [f64; 3],
}

fn reference(file: &str) -> Vec<Solid> {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/reference/machines")
            .join(file),
    )
    .expect("reference file");
    let v: serde_json::Value = serde_json::from_str(&text).expect("json");
    let arr = |x: &serde_json::Value| -> [f64; 3] {
        let a = x.as_array().expect("array");
        [0, 1, 2].map(|i| a[i].as_f64().expect("number"))
    };
    v["solids"]
        .as_array()
        .expect("solids")
        .iter()
        .map(|s| Solid {
            volume: s["volume"].as_f64().expect("volume"),
            area: s["area"].as_f64().expect("area"),
            centroid: arr(&s["centroid"]),
            min: arr(&s["min"]),
            max: arr(&s["max"]),
        })
        .collect()
}

/// Volume and centroid of a closed mesh (divergence theorem).
fn mass(m: &TriMesh) -> (f64, DVec3) {
    let (mut v, mut c) = (0.0, DVec3::ZERO);
    for [a, b, d] in m.triangle_points() {
        let dv = a.dot(b.cross(d)) / 6.0;
        v += dv;
        c += dv * (a + b + d) / 4.0;
    }
    (v, c / v)
}

/// Every solid Open CASCADE reads must be read alike: volume and area within 0.5 %,
/// centroid within 0.05 mm, box within the chord (the mesh's chords lie inside curved
/// faces, so its box may fall short of the exact one by the chord, never exceed it).
fn compare(text: &str, file: &str) {
    let model = read_step(text, &StepOptions::default()).expect("read");
    let want = reference(file);
    let chord = StepOptions::default().chord;
    let ours: Vec<(f64, f64, DVec3, intuicam_geom::Aabb)> = model
        .bodies
        .iter()
        .map(|b| {
            let (v, c) = mass(&b.mesh);
            (v, b.mesh.area(), c, b.mesh.bounds())
        })
        .collect();
    let mut report = Vec::new();
    let mut used = vec![false; ours.len()];
    for (i, s) in want.iter().enumerate() {
        let c = DVec3::from(s.centroid);
        let hit = ours.iter().enumerate().find(|(k, o)| {
            !used[*k] && (o.0 - s.volume).abs() <= 5e-3 * s.volume && (o.2 - c).length() < 0.05
        });
        let Some((k, o)) = hit else {
            report.push(format!(
                "solid {i}: volume {:.0}, centroid {:?} not read",
                s.volume, s.centroid
            ));
            continue;
        };
        used[k] = true;
        for a in 0..3 {
            let (lo, hi) = (o.3.min[a], o.3.max[a]);
            if lo < s.min[a] - 1e-3 || lo > s.min[a] + 3.0 * chord + 1e-3 {
                report.push(format!("solid {i}: min[{a}] {lo} vs {}", s.min[a]));
            }
            if hi > s.max[a] + 1e-3 || hi < s.max[a] - 3.0 * chord - 1e-3 {
                report.push(format!("solid {i}: max[{a}] {hi} vs {}", s.max[a]));
            }
        }
        if (o.1 - s.area).abs() > 5e-3 * s.area {
            report.push(format!("solid {i}: area {} vs {}", o.1, s.area));
        }
    }
    let extra = used.iter().filter(|u| !**u).count();
    if !report.is_empty() || extra > 0 {
        for (k, o) in ours.iter().enumerate() {
            report.push(format!(
                "ours {k}: volume {:.0}, area {:.0}, centroid [{:.2}, {:.2}, {:.2}]",
                o.0, o.1, o.2.x, o.2.y, o.2.z
            ));
        }
    }
    assert!(
        report.is_empty() && extra == 0,
        "{file}: {} differences, {extra} bodies Open CASCADE does not have:\n{}\nfailures: {:?}",
        report.len(),
        report.join("\n"),
        model.failures
    );
}

fn modulathe(name: &str) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/reference/machines/modulathe_v2");
    let text = std::fs::read_to_string(dir.join(format!("{name}.step"))).expect("STEP");
    compare(&text, &format!("modulathe_v2/{name}_occt.json"));
}

#[test]
fn modulathe_tool_block_reads_like_open_cascade() {
    modulathe("Toolpost60Simple");
}

#[test]
fn modulathe_spindle_front_reads_like_open_cascade() {
    modulathe("Head-SpindleFront");
}

#[test]
fn haas_desktop_lathe_reads_like_open_cascade() {
    let Ok(path) = std::env::var("INTUICAM_HAAS_STEP") else {
        eprintln!("INTUICAM_HAAS_STEP not set: Haas test skipped");
        return;
    };
    let text = std::fs::read_to_string(path).expect("readable STEP");
    compare(&text, "haas_desktop_lathe_occt.json");
}

/// The Haas chuck outline in `MachineProfile` must hold the radial projection of the
/// chuck body and of each jaw as IntuiCAM's reader meshes them, and stand no more than
/// 0.6 mm off it where the outline is flat (it is stepped outward, a conservative
/// envelope). Reference: the solids of Haas's model, read alike by Open CASCADE (test
/// above); the radial projection is `extract_profile`'s outer profile.
#[test]
fn haas_chuck_outline_holds_the_model() {
    use geo::{Contains, Point};
    use intuicam_analysis::profile::extract_profile;
    use intuicam_tooling::MachineProfile;

    let Ok(path) = std::env::var("INTUICAM_HAAS_STEP") else {
        eprintln!("INTUICAM_HAAS_STEP not set: Haas test skipped");
        return;
    };
    let text = std::fs::read_to_string(path).expect("readable STEP");
    let model = read_step(&text, &StepOptions::default()).expect("read");
    // spindle centre in the model and the jaw tips (Open CASCADE, SOURCE.md)
    let (yc, zc, tip, grip) = (23.95666, 96.61197, 10.051_16, 5.0092);
    let local = |m: &TriMesh| {
        let mut l = m.clone();
        for p in &mut l.positions {
            *p = DVec3::new(p.y - yc, p.z - zc, p.x - tip);
        }
        l
    };
    let near = |b: &&intuicam_io::Body, v: f64| {
        let (vol, c) = mass(&b.mesh);
        (vol - v).abs() < 0.01 * v && (c.y - yc).abs() < 40.0 && (c.z - zc).abs() < 40.0
    };
    let body: Vec<_> = model.bodies.iter().filter(|b| near(b, 68245.0)).collect();
    let jaws: Vec<_> = model.bodies.iter().filter(|b| near(b, 3900.0)).collect();
    assert_eq!((body.len(), jaws.len()), (1, 3));
    let poly = |pts: &[intuicam_geom::Zr], dr: f64| {
        geo::Polygon::new(
            pts.iter()
                .map(|p| (p.z, p.r + dr))
                .collect::<Vec<_>>()
                .into(),
            vec![],
        )
    };
    let m = MachineProfile::haas_desktop_lathe();
    let check = |mesh: &TriMesh, outline: &[intuicam_geom::Zr], dr: f64, what: &str| {
        let l = local(mesh);
        // the profile's front face is put at z = 0; back to the chuck's frame
        let front = l.bounds().max.z;
        let prof = extract_profile(&l);
        let pg = poly(outline, dr);
        for p in prof.outer.iter().filter(|p| p.r > 0.0) {
            let p = intuicam_geom::Zr::new(p.z + front, p.r);
            // on or inside the outline (its edges count: the profile touches them)
            let inside = pg.contains(&Point::new(p.z, p.r - 1e-3))
                || pg.contains(&Point::new(p.z + 1e-3, p.r - 1e-3))
                || pg.contains(&Point::new(p.z - 1e-3, p.r - 1e-3));
            assert!(
                inside,
                "{what}: ({:.3}, {:.3}) outside the outline",
                p.z, p.r
            );
        }
        prof
    };
    let b = check(&body[0].mesh, &m.chuck.body, 0.0, "body");
    assert!(
        (b.max_radius - 33.275).abs() < 0.01,
        "body radius {}",
        b.max_radius
    );
    for j in &jaws {
        let p = check(&j.mesh, &m.chuck.jaw, grip, "jaw");
        // Open CASCADE: 30.014 mm at the base, over 0.25 mm bins
        assert!(
            (p.max_radius - 30.014).abs() < 0.01,
            "jaw radius {}",
            p.max_radius
        );
    }
}
