//! Closed-loop phase C1, second gate: across the whole travel the machine twin's parts only
//! touch where they touch by design.
//!
//! Reference: the ModuLathe v2 soft limits of the sim's ini (`[AXIS_X]`, `[AXIS_Z]` of
//! `configs/modulathe_v2/machine.inc`: X −5…131, Z −385…15 mm). Inside them the real
//! machine moves freely, so any pair of parts of groups that move against each other that
//! comes to zero distance is either a designed contact (a bearing block on its rail, the
//! spindle in its bearings ...) or a fault in the geometry or the limits
//! (`docs/plans/closed-loop-verification.md`, C1 gate). The designed contacts are listed
//! in `tests/reference/machines/modulathe_v2/contacts.json`, each with the reason; pairs
//! that overlap because of a geometry fault with an open issue are listed there under
//! `known_faults`, printed on every run and checked to still occur.
//!
//! Meshes: the sim repo's Vismach STLs (`LINUXCNC_LATHE_SIM_DIR`, as the LinuxCNC CI job
//! fetches it; decision 2 of the plan's §8), placed by `MachineKinematics` and
//! `group_motion` at every 5 mm grid point. Skips without the sim.

use std::collections::BTreeMap;

use intuicam_geom::distance::{aabb_aabb_distance_sq, prepared_distance, PreparedMesh};
use intuicam_geom::{Aabb, DMat4, DVec3};
use intuicam_io::machine_model::full::{group_motion, Group};
use intuicam_io::stl::read_stl;
use intuicam_nc::MachineKinematics;
use intuicam_tooling::assembly::MachinePose;

const GROUPS: [Group; 5] = [
    Group::Static,
    Group::Tailstock,
    Group::Spindle,
    Group::CarriageZ,
    Group::CrossSlideX,
];

struct Part {
    label: String,
    group: Group,
    mesh: PreparedMesh,
    bounds: Aabb,
}

fn load(sim: &std::path::Path) -> Vec<Part> {
    let mut parts = Vec::new();
    for g in GROUPS {
        let dir = sim.join("vismach/models/modulathe_v2").join(g.name());
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "stl"))
            .collect();
        files.sort();
        for f in files {
            let mesh = PreparedMesh::new(&read_stl(&std::fs::read(&f).unwrap()).unwrap());
            let bounds = mesh.bounds();
            parts.push(Part {
                label: f.file_stem().unwrap().to_string_lossy().into_owned(),
                group: g,
                mesh,
                bounds,
            });
        }
    }
    parts
}

fn to_dmat(m: &[[f64; 4]; 4]) -> DMat4 {
    // row-vector rows (images of the axes, then translation) are glam's columns
    DMat4::from_cols_array_2d(m)
}

fn moved_bounds(b: Aabb, m: &DMat4) -> Aabb {
    let mut o = Aabb::EMPTY;
    for i in 0..8 {
        let p = DVec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        );
        o.extend(m.transform_point3(p));
    }
    o
}

/// Whether two groups move against each other.
fn relative(a: Group, b: Group) -> bool {
    let fixed = |g: Group| matches!(g, Group::Static | Group::Tailstock);
    a != b && !(fixed(a) && fixed(b))
}

fn grid(lo: f64, hi: f64, step: f64) -> Vec<f64> {
    let mut v = Vec::new();
    let mut x = lo;
    while x < hi - 1e-9 {
        v.push(x);
        x += step;
    }
    v.push(hi);
    v
}

/// A pair of parts, `group/label` each.
type Pair = (String, String);
/// Machine `X`, `Z`, spindle revolutions.
type Pose = (f64, f64, f64);
/// Poses touched, then the `X` and `Z` ranges (min, max) they span.
type Spread = (usize, f64, f64, f64, f64);

#[derive(Default, Debug)]
struct Seen {
    min_distance: f64,
    touching_poses: usize,
}

/// `[AXIS_X]` and `[AXIS_Z]` `MIN_LIMIT` / `MAX_LIMIT` of the sim's ModuLathe `machine.inc`.
fn soft_limits(sim: &std::path::Path) -> ((f64, f64), (f64, f64)) {
    let text = std::fs::read_to_string(sim.join("configs/modulathe_v2/machine.inc")).unwrap();
    let mut section = String::new();
    let mut v: BTreeMap<String, f64> = BTreeMap::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_string();
        } else if let Some((k, val)) = line.split_once('=') {
            if let Ok(x) = val.trim().parse::<f64>() {
                v.insert(format!("{section}{}", k.trim()), x);
            }
        }
    }
    let g = |k: &str| *v.get(k).unwrap_or_else(|| panic!("{k} not in machine.inc"));
    (
        (g("[AXIS_X]MIN_LIMIT"), g("[AXIS_X]MAX_LIMIT")),
        (g("[AXIS_Z]MIN_LIMIT"), g("[AXIS_Z]MAX_LIMIT")),
    )
}

/// Contacts that depend on the setup, not on the machine: the slides against the spindle
/// group (chuck, jaws, spindle) and the tailstock, which the operator places. Soft limits
/// cannot exclude them (a tool must reach close to the chuck); phase C3 checks them per
/// program with the setup's chuck and tailstock.
fn setup_dependent(a: Group, b: Group) -> bool {
    let slide = |g: Group| matches!(g, Group::CarriageZ | Group::CrossSlideX);
    let setup = |g: Group| matches!(g, Group::Spindle | Group::Tailstock);
    (slide(a) && setup(b)) || (setup(a) && slide(b))
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn only_designed_contacts_touch_across_the_travel() {
    let Ok(sim) = std::env::var("LINUXCNC_LATHE_SIM_DIR") else {
        eprintln!("skipped twin contact check: set LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let sim = std::path::Path::new(&sim);
    let parts = load(sim);
    let ((x_min, x_max), (z_min, z_max)) = soft_limits(sim);
    let decl: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root().join("tests/reference/machines/modulathe_v2/contacts.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let pairs = |key: &str| -> std::collections::BTreeSet<(String, String)> {
        decl[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["a"].as_str().unwrap().to_string(),
                    c["b"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    // faults with an open issue: reported on every run, kept out of the failure below,
    // and the test fails once one stops touching (the entry is then stale)
    let known = pairs("known_faults");
    let mut designed = pairs("contacts");
    designed.extend(known.iter().cloned());
    let kin = MachineKinematics::MODULATHE_V2_SIM;
    let zero = MachinePose::default(); // the STLs are exported at pose zero
    let margin: f64 = 0.5; // mm: pairs closer than this get the exact mesh distance
    let mut seen: BTreeMap<(String, String), Seen> = BTreeMap::new();
    // undeclared contacts per pose
    let mut faults: Vec<(Pose, Vec<Pair>)> = Vec::new();

    // (X, Z, spindle revs): the 5 mm grid over the ini soft limits at spindle angle 0, and
    // the spindle turned in 15° steps at the grid's corners
    let mut poses = Vec::new();
    for x in grid(x_min, x_max, 5.0) {
        for z in grid(z_min, z_max, 5.0) {
            poses.push((x, z, 0.0));
        }
    }
    for k in 1..24 {
        for (x, z) in [(x_min, z_min), (x_max, z_max)] {
            poses.push((x, z, f64::from(k) / 24.0));
        }
    }
    if let Ok(only) = std::env::var("TWIN_POSES") {
        poses = only
            .split(';')
            .map(|t| {
                let v: Vec<f64> = t.split(',').map(|x| x.parse().unwrap()).collect();
                (v[0], v[1], v[2])
            })
            .collect();
    }
    let started = std::time::Instant::now();
    let gi = |g: Group| GROUPS.iter().position(|&h| h == g).unwrap();
    for &(x, z, revs) in &poses {
        let pose = kin.pose_at(x, z, revs);
        let mats: Vec<DMat4> = GROUPS
            .iter()
            .map(|&g| to_dmat(&group_motion(g, &zero, &pose)))
            .collect();
        let placed: Vec<Aabb> = parts
            .iter()
            .map(|p| moved_bounds(p.bounds, &mats[gi(p.group)]))
            .collect();
        let mut here = Vec::new();
        for i in 0..parts.len() {
            for j in (i + 1)..parts.len() {
                let (a, b) = (&parts[i], &parts[j]);
                if !relative(a.group, b.group)
                    || aabb_aabb_distance_sq(placed[i], placed[j]) > margin * margin
                {
                    continue;
                }
                let d = prepared_distance(&a.mesh, &mats[gi(a.group)], &b.mesh, &mats[gi(b.group)])
                    .unwrap()
                    .distance;
                let key = (
                    format!("{}/{}", a.group.name(), a.label),
                    format!("{}/{}", b.group.name(), b.label),
                );
                let e = seen.entry(key.clone()).or_insert(Seen {
                    min_distance: f64::INFINITY,
                    ..Seen::default()
                });
                e.min_distance = e.min_distance.min(d);
                if d == 0.0 {
                    e.touching_poses += 1;
                    if !designed.contains(&key) && !setup_dependent(a.group, b.group) {
                        here.push(key);
                    }
                }
            }
        }
        if !here.is_empty() {
            faults.push(((x, z, revs), here));
        }
    }
    eprintln!(
        "{} poses, {} pairs within {margin} mm, {:.1} s",
        poses.len(),
        seen.len(),
        started.elapsed().as_secs_f64()
    );
    // every declared contact must really touch (else the list is stale)
    if std::env::var("TWIN_POSES").is_err() {
        for key in &designed {
            let s = seen.get(key).map_or(0, |s| s.touching_poses);
            assert!(s > 0, "declared contact {key:?} never touches");
        }
    }
    for c in decl["known_faults"].as_array().unwrap() {
        let key = (
            c["a"].as_str().unwrap().to_string(),
            c["b"].as_str().unwrap().to_string(),
        );
        let n = seen.get(&key).map_or(0, |s| s.touching_poses);
        eprintln!(
            "KNOWN FAULT (issue #{}) {} / {}: {n} poses: {}",
            c["issue"],
            key.0,
            key.1,
            c["why"].as_str().unwrap()
        );
    }

    // flush pairs (zero gap upstream, a fraction of a micrometre in the f32 STLs) stay
    // below 1 µm somewhere on the grid, else the list is stale
    if std::env::var("TWIN_POSES").is_err() {
        for c in decl["flush"].as_array().unwrap() {
            let key = (
                c["a"].as_str().unwrap().to_string(),
                c["b"].as_str().unwrap().to_string(),
            );
            let d = seen.get(&key).map_or(f64::INFINITY, |s| s.min_distance);
            assert!(
                d < 1e-3,
                "flush pair {key:?} is {d} mm apart at the closest"
            );
        }
    }

    // setup-dependent contacts, for the record (C3 checks them per program)
    for ((a, b), v) in &seen {
        let g = |k: &str| k.split('/').next().unwrap().to_string();
        let (ga, gb) = (g(a), g(b));
        let setup = ["spindle", "tailstock"];
        let slide = ["carriage_z", "cross_slide_x"];
        let dep = (setup.contains(&ga.as_str()) && slide.contains(&gb.as_str()))
            || (slide.contains(&ga.as_str()) && setup.contains(&gb.as_str()));
        if dep && v.touching_poses > 0 {
            eprintln!(
                "setup-dependent contact (checked per program in C3): {a} / {b}, {} poses",
                v.touching_poses
            );
        }
    }
    // undeclared machine contacts: per pair, the poses and the X/Z range
    let mut per_pair: BTreeMap<&Pair, Spread> = BTreeMap::new();
    for ((x, z, _), keys) in &faults {
        for k in keys {
            let e = per_pair.entry(k).or_insert((
                0,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ));
            e.0 += 1;
            e.1 = e.1.min(*x);
            e.2 = e.2.max(*x);
            e.3 = e.3.min(*z);
            e.4 = e.4.max(*z);
        }
    }
    for ((a, b), (n, x0, x1, z0, z1)) in &per_pair {
        eprintln!("UNDECLARED CONTACT {a} / {b}: {n} poses, X {x0}..{x1}, Z {z0}..{z1}");
    }
    assert!(
        per_pair.is_empty(),
        "{} undeclared machine contacts inside the soft limits X {x_min}..{x_max}, Z {z_min}..{z_max} (list above)",
        per_pair.len()
    );
}
