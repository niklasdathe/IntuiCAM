//! The Intui lathe exported from its own CAD (`machine_model::exported`) moves as LinuxCNC's
//! Vismach moves it, and across its whole travel its parts touch only where they are meant to.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use intuicam_geom::distance::{prepared_distance, PreparedMesh};
use intuicam_geom::{DMat4, DVec3};
use intuicam_io::machine_model::exported::{ExportedGroup as G, ExportedMachine};
use intuicam_nc::MachineKinematics;
use serde_json::Value;

const MANIFEST: &str =
    include_str!("../../../tests/reference/linuxcnc/vismach/intui_lathe_manifest.json");
const POSES: &str =
    include_str!("../../../tests/reference/linuxcnc/vismach/intui_lathe_poses.json");

fn vec3(v: &Value) -> DVec3 {
    let [x, y, z] = [0, 1, 2].map(|i| v[i].as_f64().expect("number"));
    DVec3::new(x, y, z)
}

/// Reference: LinuxCNC's own `vismach.py` scene classes on an OpenGL matrix stack (known
/// working implementation, compared by output only): the recording of
/// `runner/vismach_poses.py --machine intui-lathe` (`tests/reference/SOURCE.md`), 20 poses of
/// the slides, the spindle and the lifting and turning turret.
#[test]
fn every_group_moves_as_in_vismach() {
    // the motion does not need the meshes: any solid stands for them
    let any = intuicam_geom::stl::write_binary(
        &intuicam_geom::mesh::box_mesh(DVec3::ZERO, DVec3::ONE),
        "",
    );
    let m = ExportedMachine::read(MANIFEST, |_| Ok(any.clone())).unwrap();
    let kin = MachineKinematics::INTUI_LATHE_SIM;
    let rec: Value = serde_json::from_str(POSES).unwrap();
    assert_eq!(rec["stock_stickout_mm"].as_f64(), Some(-kin.jaw_face_z_mm));
    let mut groups = BTreeSet::new();
    let mut worst = 0.0_f64;
    let mut poses = 0;
    for p in rec["poses"].as_array().unwrap() {
        let v = |k: &str| p[k].as_f64().unwrap_or_else(|| panic!("{k}"));
        let mut pose = kin.pose_at(v("x_pos"), v("z_pos"), v("spindle_rev"));
        // the simulated turret counts up 45° per station
        let (one, two) = (m.station_angle(1), m.station_angle(2));
        pose.turret_angle_rad = one + (two - one) * v("turret_angle") / 45.0;
        let to_m = |q: DVec3| DVec3::from(kin.to_machine(q.to_array()));
        let tip = to_m(
            m.motion(G::CrossSlideX, &pose, 0.0)
                .transform_point3(DVec3::ZERO),
        );
        worst = worst.max(tip.distance(vec3(&p["tooltip"])));
        for k in rec["markers"].as_array().unwrap() {
            let group: G = serde_json::from_value(k["group"].clone()).unwrap();
            groups.insert(group);
            let at = to_m(
                m.motion(group, &pose, v("turret_lift"))
                    .transform_point3(vec3(&k["stl_point"])),
            );
            let d = at.distance(vec3(&p["markers"][k["name"].as_str().unwrap()]));
            assert!(d < 0.01, "{}: {d} mm off Vismach at {p}", k["name"]);
            worst = worst.max(d);
        }
        poses += 1;
    }
    assert!(poses >= 20 && worst < 0.01);
    assert_eq!(groups.len(), 7, "{groups:?}");
    eprintln!("{poses} poses, at most {worst:.6} mm off");
}

struct Body {
    label: String,
    group: G,
    mesh: PreparedMesh,
}

/// Parts that run on each other are drawn with their play; the run check reports a rapid that
/// comes closer than this to a standing part (`intuicam_nc::RunCheckOptions`).
const RAPID_MARGIN_MM: f64 = 1.0;

/// The meshes stand off the CAD's surfaces by their chord (0.1 mm in the machine room), mm.
const GAP_TOLERANCE_MM: f64 = 0.1;

fn grid(r: [f64; 2], step: f64) -> Vec<f64> {
    let n = ((r[1] - r[0]) / step).ceil() as usize;
    (0..=n)
        .map(|i| (r[0] + step * i as f64).min(r[1]))
        .collect()
}

/// Reference: the travel and the intended contacts stated by the lathe's own CAD
/// (`manifest.json`, IntuiLATHE `mechanics/design/sim_model.py`), whose overlap check
/// (`design.fit`) finds no other contact. Inside its travel the machine has to move freely,
/// the lid shut. The slides against the chuck and the tailstock are left out: how close
/// they may come depends on the program and the setup. Needs a `linuxcnc-lathe-sim`
/// checkout (`LINUXCNC_LATHE_SIM_DIR`) with the lathe's meshes; skips otherwise.
#[test]
fn only_designed_contacts_across_the_travel() {
    let Some(sim) = std::env::var_os("LINUXCNC_LATHE_SIM_DIR") else {
        eprintln!("skipped: set LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let Some(m) = ExportedMachine::from_sim(std::path::Path::new(&sim), "intui-lathe").unwrap()
    else {
        eprintln!("skipped: this checkout has no meshes of the Intui lathe");
        return;
    };
    let started = std::time::Instant::now();
    let bodies: Vec<Body> = m
        .parts
        .iter()
        .filter(|p| !matches!(p.group, G::Spindle | G::Tailstock))
        .map(|p| Body {
            label: p.label(),
            group: p.group,
            mesh: PreparedMesh::new(&p.mesh),
        })
        .collect();
    // what moves as one body
    let moves = |g: G| match g {
        G::Static | G::Lid | G::Tailstock | G::Spindle => 0,
        G::CarriageZ => 1,
        G::CrossSlideX => 2,
        G::TurretDisc | G::TurretTools => 3,
    };
    let designed = |a: &str, b: &str| {
        m.contacts
            .iter()
            .any(|c| (c.a == a && c.b == b) || (c.a == b && c.b == a))
    };
    let gap = |a: &str, b: &str| {
        m.running_gaps
            .iter()
            .find(|c| (c.a == a && c.b == b) || (c.a == b && c.b == a))
            .map(|c| c.gap)
    };
    let mut pairs = Vec::new();
    for (i, a) in bodies.iter().enumerate() {
        for b in &bodies[i + 1..] {
            // the disc turns and seats on the housing: its fits are the turret's own check
            let on_the_turret = moves(a.group) + moves(b.group) == 5;
            if moves(a.group) != moves(b.group) && !on_the_turret {
                pairs.push((a, b));
            }
        }
    }
    let (xs, zs) = (grid(m.travel.0, 5.0), grid(m.travel.1, 5.0));
    let next = AtomicUsize::new(0);
    let faults = Mutex::new(Vec::new());
    let touched = Mutex::new(BTreeSet::new());
    let near = Mutex::new(BTreeSet::new());
    let queries = AtomicUsize::new(0);
    let walk = || {
        while let Some((a, b)) = pairs.get(next.fetch_add(1, Ordering::Relaxed)) {
            let meant = designed(&a.label, &b.label);
            let turns = moves(a.group) == 3 || moves(b.group) == 3;
            'pair: for station in 1..=if turns { 8 } else { 1 } {
                // two parts `d` apart stay apart for any shift shorter than `d`
                let mut last: Option<(DVec3, f64)> = None;
                for &x in &xs {
                    for &z in &zs {
                        let pose = intuicam_tooling::assembly::MachinePose {
                            x,
                            z,
                            turret_angle_rad: m.station_angle(station),
                            spindle_angle_rad: 0.0,
                        };
                        let place = |g: G| -> DMat4 { m.motion(g, &pose, 0.0) };
                        let (ma, mb) = (place(a.group), place(b.group));
                        let rel = (ma.w_axis - mb.w_axis).truncate();
                        if last.is_some_and(|(at, d)| at.distance(rel) < d - RAPID_MARGIN_MM) {
                            continue;
                        }
                        queries.fetch_add(1, Ordering::Relaxed);
                        let d = prepared_distance(&a.mesh, &ma, &b.mesh, &mb)
                            .expect("no empty mesh")
                            .distance;
                        last = Some((rel, d));
                        if meant && d < RAPID_MARGIN_MM {
                            touched
                                .lock()
                                .unwrap()
                                .extend([a.label.clone(), b.label.clone()]);
                            break 'pair;
                        }
                        // a slide may not pass a standing part closer than the margin of
                        // the run check, unless the CAD says how close it runs
                        let standing = moves(a.group) == 0 || moves(b.group) == 0;
                        let least = match gap(&a.label, &b.label) {
                            Some(g) => {
                                near.lock().unwrap().insert(a.label.clone());
                                g - GAP_TOLERANCE_MM
                            }
                            None if standing => RAPID_MARGIN_MM,
                            None => f64::MIN_POSITIVE,
                        };
                        if d < least && !meant {
                            faults.lock().unwrap().push(format!(
                                "{} comes within {d:.3} mm of {} at X {x} Z {z}, station {station}",
                                a.label, b.label
                            ));
                            break 'pair;
                        }
                    }
                }
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(walk);
        }
    });
    eprintln!(
        "{} pairs, {} positions, {} distances, {:.1} s",
        pairs.len(),
        xs.len() * zs.len(),
        queries.load(Ordering::Relaxed),
        started.elapsed().as_secs_f64()
    );
    let faults = faults.into_inner().unwrap();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    // parts that never come close to each other have no place in the list
    let touched = touched.into_inner().unwrap();
    for c in &m.contacts {
        assert!(
            touched.contains(&c.a) && touched.contains(&c.b),
            "never close: {} and {}",
            c.a,
            c.b
        );
    }
    assert_eq!(near.into_inner().unwrap().len(), m.running_gaps.len());
}

/// The outlines the planner carries are the ones of the exported model.
/// Reference: the manifest written with the meshes (`tests/reference/SOURCE.md`).
#[test]
fn the_planner_has_the_outlines_of_this_model() {
    let m: Value = serde_json::from_str(MANIFEST).unwrap();
    let own: Value = serde_json::from_str(include_str!(
        "../../../assets/machines/intui-lathe-clearance.json"
    ))
    .unwrap();
    assert!(
        m["clearance"] == own,
        "copy `clearance` of the manifest to assets/machines"
    );
}
