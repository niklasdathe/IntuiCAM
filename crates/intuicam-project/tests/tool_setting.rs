//! Tools with hidden offset errors are set by cutting a bar and scanning it.
//!
//! Reference: closed form. A tool whose offset in the controller is `o` and in truth is `t`
//! stands `o − t` away from where it is sent; the offsets found have to be `t`. The bar and the
//! scan are made in `setting/mod.rs` from the tools' geometry, not from the code under test.
//! With `LINUXCNC_DIR` and `LINUXCNC_LATHE_SIM_DIR` set, LinuxCNC runs the programs on the
//! virtual Intui lathe and its recorded slide positions cut the bar.

mod setting;

use std::collections::BTreeMap;

use intuicam_geom::Zr;
use intuicam_nc::trace::{MachineTrace, TraceSample};
use intuicam_nc::{read, Dialect, MotionKind};
use intuicam_project::tool_setting::{
    store_commands, HandReading, Outcome, ReadingError, Round, SettingError, SettingKind,
    SettingTool, Stub, ToolSetting,
};
use setting::{Bar, Stroke};

const BEAM: f64 = -125.317;
const TURN: SettingKind = SettingKind::Outside { nose_radius: 0.4 };
const BORE: SettingKind = SettingKind::Bar { nose_radius: 0.4 };

fn stub() -> Stub {
    Stub {
        diameter: 22.0,
        front: 0.0,
        free: 60.0,
        vc: 80.0,
        vc_drill: 20.0,
        feed: 0.05,
        feed_drill: 0.1,
        hole: None,
        max_rpm: 2500.0,
        change: Zr::new(60.0, 60.0),
    }
}

/// The seven tools of IntuiLATHE's standard set (`mechanics/params/tools.yaml`), offsets as
/// preset and in truth.
fn intui_set() -> Vec<(SettingTool, Zr)> {
    let t = |n, kind, ux: f64, uz: f64, ex: f64, ez: f64| {
        let preset = Zr::new(1.5 * f64::from(n) - 4.0, 0.7 - 0.2 * f64::from(n));
        // stick-outs of the set: centre drill 20, drill 47, boring bar 32, threading bar 29
        let out = [0.0, 0.0, 0.0, 0.0, 0.0, 20.0, 47.0, 32.0, 29.0][n as usize];
        (
            SettingTool::new(n, kind, preset, ux, uz).standing_out(out),
            Zr::new(preset.z + ez, preset.r + ex),
        )
    };
    // smallest bores; bars stand in a bore of the turret, so X is known better than for shanks
    let inside = |(t, truth): (SettingTool, Zr), bore| (t.entering(bore), truth);
    vec![
        t(1, TURN, 0.5, 0.5, -0.31, 0.0),
        t(
            3,
            SettingKind::Blade {
                width: 2.0,
                corner_radius: 0.2,
            },
            0.5,
            0.5,
            0.44,
            -0.27,
        ),
        t(4, SettingKind::Thread, 0.5, 0.5, -0.47, 0.33),
        t(
            5,
            SettingKind::Centre {
                pilot: 3.15,
                diameter: 6.7,
                depth: 5.9,
            },
            0.5,
            1.0,
            0.0,
            -0.82,
        ),
        t(
            6,
            SettingKind::Drill {
                diameter: 10.2,
                point_deg: 130.0,
            },
            0.5,
            1.0,
            0.0,
            0.91,
        ),
        inside(t(7, BORE, 0.2, 0.5, 0.17, 0.41), 10.0),
        inside(t(8, SettingKind::ThreadBar, 0.2, 0.5, -0.16, -0.36), 8.0),
    ]
}

/// The program's strokes as its readback gives them, moved by what each offset is wrong.
fn strokes(
    round: &Round,
    now: &BTreeMap<u32, SettingTool>,
    truth: &BTreeMap<u32, Zr>,
) -> Vec<Stroke> {
    // moves in machine coordinates (G53, to the tool change position) say nothing without the
    // zero point; the LinuxCNC run below has them
    let text: String = round
        .program
        .lines()
        .filter(|l| !l.starts_with("G53"))
        .map(|l| format!("{l}\n"))
        .collect();
    let nc = read(&text, Dialect::LinuxCnc).expect("the program reads back");
    nc.motions
        .iter()
        .filter_map(|m| {
            let t = m.tool?;
            let off = now[&t].offset - truth[&t];
            Some(Stroke {
                kind: now[&t].kind,
                from: m.from + off,
                to: m.to + off,
                rapid: m.kind == MotionKind::Rapid,
            })
        })
        .collect()
}

fn cut(bar: &mut Bar, strokes: &[Stroke], deepest_allowed: f64) {
    for s in strokes {
        let d = bar.cut(s);
        // a rapid may slide along what the tool has just cut
        assert!(!(s.rapid && d > 1e-3), "a rapid cuts {d} mm: {s:?}");
        // a bar that faces from the inside out cuts along z, not radially
        if s.kind.inside() && (s.to.r - s.from.r).abs() > 1e-6 {
            continue;
        }
        assert!(d <= deepest_allowed + 1e-9, "{d} mm deep: {s:?}");
    }
}

/// Sets every tool; the number of scans it took and the offsets.
fn run(
    set: &[(SettingTool, Zr)],
    mut cutter: impl FnMut(&Round, &BTreeMap<u32, SettingTool>, &BTreeMap<u32, Zr>, &mut Bar),
    mut look: impl FnMut(&mut ToolSetting, &Round, &Bar) -> Vec<Outcome>,
) -> (usize, ToolSetting) {
    let truth: BTreeMap<u32, Zr> = set.iter().map(|(t, z)| (t.number, *z)).collect();
    let mut now: BTreeMap<u32, SettingTool> =
        set.iter().map(|(t, _)| (t.number, t.clone())).collect();
    let mut s =
        ToolSetting::new(stub(), set.iter().map(|(t, _)| t.clone()).collect(), None).unwrap();
    let mut bar = Bar::new(22.0, 60.0);
    let mut scans = 0;
    while let Some(round) = s.next_round() {
        scans += 1;
        assert!(scans < 12, "does not end");
        cutter(&round, &now, &truth, &mut bar);
        for o in look(&mut s, &round, &bar) {
            match o {
                Outcome::Set(r) | Outcome::Half(r) => {
                    now.get_mut(&r.tool).unwrap().offset = r.offset
                }
                Outcome::Refused(e) => panic!("{e}"),
            }
        }
    }
    (scans, s)
}

fn offline(
    round: &Round,
    now: &BTreeMap<u32, SettingTool>,
    truth: &BTreeMap<u32, Zr>,
    bar: &mut Bar,
) {
    cut(bar, &strokes(round, now, truth), 0.75);
}

fn check(s: &ToolSetting, set: &[(SettingTool, Zr)], tol_x: f64, tol_z: f64) {
    assert!(s.complete());
    for (t, truth) in set {
        let r = s.found().find(|r| r.tool == t.number).unwrap();
        eprintln!(
            "T{}: x {:+.4} z {:+.4} from the truth, U {:?} {:?}",
            t.number,
            r.offset.r - truth.r,
            r.offset.z - truth.z,
            r.u_x,
            r.u_z
        );
        // a bar's X is read on a cone of 15 degrees, whose end is known to one sample spacing of
        // 0.05: 0.05 tan 15 = 0.0134; its Z is that spacing and half a one for the shoulder
        let (tol_x, tol_z) = if t.kind.inside() {
            (tol_x + 0.0134, tol_z + 0.025)
        } else {
            (tol_x, tol_z)
        };
        if let Some(u) = r.u_x {
            assert!((r.offset.r - truth.r).abs() <= tol_x, "T{} X", t.number);
            assert!(u > 0.0);
        } else {
            assert!((r.change.r).abs() < 1e-12);
        }
        assert!((r.offset.z - truth.z).abs() <= tol_z, "T{} Z", t.number);
    }
}

#[test]
fn every_tool_of_the_standard_set_is_set_from_scans() {
    let set = intui_set();
    let (scans, s) = run(&set, offline, |s, round, bar| {
        s.read(round, &bar.scan(0.05, BEAM, 0.0005))
    });
    // X within the scan's noise; Z within one sample spacing (half a one for the edge and
    // half a one for the first tool's shoulder) and the bar's grid of 0.005
    check(&s, &set, 0.001, 0.055);
    assert!((s.beam().unwrap() - BEAM).abs() <= 0.026);
    eprintln!("{scans} scans");
    let w = s.found().find(|r| r.tool == 3).unwrap().width.unwrap();
    assert!((w - 2.0).abs() <= 0.051, "blade {w}");
}

#[test]
fn every_error_inside_the_stated_uncertainty_is_found_without_a_crash() {
    for (i, sx) in [-1.0, -0.4, 0.0, 0.6, 1.0].iter().enumerate() {
        for sz in [-1.0, 0.0, 1.0] {
            let mut set = intui_set();
            for (k, (t, truth)) in set.iter_mut().enumerate() {
                let flip = if (k + i) % 2 == 0 { 1.0 } else { -1.0 };
                truth.r = t.offset.r
                    + if t.kind.axial() {
                        0.0
                    } else {
                        flip * sx * t.unsure_x
                    };
                truth.z = t.offset.z + if k == 0 { 0.0 } else { flip * sz * t.unsure_z };
            }
            let (_, s) = run(&set, offline, |s, round, bar| {
                s.read(round, &bar.scan(0.05, BEAM, 0.0005))
            });
            check(&s, &set, 0.001, 0.055);
        }
    }
}

#[test]
fn a_caliper_does_instead_of_the_scanner() {
    let set = intui_set();
    let (_, s) = run(&set, offline, |s, round, bar| {
        // reads the bar's own geometry, rounded as a digital caliper shows it (0.01 mm)
        let scan = bar.scan(0.01, 0.0, 0.0);
        let show = |v: f64| (v * 100.0).round() / 100.0;
        let near: Vec<(f64, f64)> = scan
            .samples
            .iter()
            .map(|s| (s.z.unwrap(), s.r_mean.unwrap()))
            .collect();
        // the ends of a cut are felt where the bar around it begins
        let edges = |z: f64, around: f64| {
            let r = bar.radius(z);
            let on = |q: &&(f64, f64)| q.1 > r - 0.02 && q.1 < around - 0.002;
            let i = near.iter().position(|q| (q.0 - z).abs() < 0.006).unwrap();
            let f = near[..i].iter().rev().take_while(on).count();
            let b = near[i..].iter().take_while(on).count();
            (near[i - f].0 + 0.005, near[i + b - 1].0 - 0.005)
        };
        let end = edges(-59.0, f64::MAX).0;
        let readings: Vec<HandReading> = round
            .marks
            .iter()
            .map(|m| {
                if m.kind.inside() {
                    // the bore's diameter, or the distance of the front face from the shoulder
                    let z = near[0].0;
                    return HandReading {
                        tool: m.tool,
                        diameter: show(2.0 * bar.hole(z - 0.5)),
                        front: Some(show(z + 0.005 - end)),
                        back: None,
                        u_diameter: 0.03,
                        u_distance: 0.03,
                    };
                }
                let z = match m.kind {
                    k if k.axial() => near[0].0,
                    SettingKind::Blade { width, .. } => (m.front + m.back + width) / 2.0,
                    SettingKind::Outside { .. } => m.back + 1.6,
                    _ => (m.front + m.back) / 2.0,
                };
                let (f, b) = if m.kind.axial() {
                    (near[0].0 + 0.005, 0.0)
                } else {
                    edges(z, m.before)
                };
                HandReading {
                    tool: m.tool,
                    diameter: show(2.0 * bar.radius(if m.kind.axial() { z - 0.5 } else { z })),
                    front: Some(show(f - end)),
                    back: Some(show(b - end)),
                    u_diameter: 0.03,
                    u_distance: 0.03,
                }
            })
            .collect();
        s.read_by_hand(round, &readings)
    });
    // half a step of the display on the diameter; two rounded distances on Z
    check(&s, &set, 0.006, 0.03);
}

#[test]
fn drill_point_lengths_match_the_standards() {
    // Reference: DIN 333 form A: a 60 degree cone, so 1.15 mm of diameter per mm of depth;
    // IS 2473:1975 cl. 2.1: A3.15 is 6.70 wide at 5.9 mm. Point of a drill: d/2 / tan(sigma/2).
    let d = SettingKind::Drill {
        diameter: 10.0,
        point_deg: 118.0,
    };
    assert!((d.point_to_rim(10.0) - 3.0043).abs() < 1e-4);
    let c = SettingKind::Centre {
        pilot: 3.15,
        diameter: 6.7,
        depth: 5.9,
    };
    assert!((c.point_to_rim(6.7) - 5.9).abs() < 1e-12);
    assert!((c.point_to_rim(5.0) - (5.9 - 0.85 * 3f64.sqrt())).abs() < 1e-9);
}

// Reference: ISO 1832 (insert code ..04 = corner radius 0.4) and DIN 333 through the library.
#[test]
fn library_tools_know_how_they_are_set() {
    let lib = intuicam_tooling::ToolLibrary::paulimot_12mm_with_drills();
    let kinds: Vec<_> = lib.tools.iter().filter_map(SettingKind::of).collect();
    assert!(kinds
        .iter()
        .any(|k| matches!(k, SettingKind::Outside { nose_radius } if *nose_radius > 0.0)));
    assert!(kinds.iter().any(|k| matches!(k, SettingKind::Bar { .. })));
    assert!(kinds.iter().any(|k| matches!(k, SettingKind::Drill { .. })));
    assert!(kinds.contains(&SettingKind::Thread) && kinds.contains(&SettingKind::ThreadBar));

    // Reference: ISO 5608:2012, the holder code's hand and tool style: a left-hand holder cuts
    // away from the chuck, styles N (63 degrees) and S (45 degrees) leave no square shoulder
    for t in &lib.tools {
        let intuicam_tooling::ToolKind::Turning { holder, .. } = &t.kind else {
            continue;
        };
        if ["SDNCN", "SSSCR", "SCLCL"]
            .iter()
            .any(|h| holder.starts_with(h))
        {
            assert_eq!(SettingKind::of(t), None, "{holder}");
        }
        if holder.starts_with("SCLCR") || holder.starts_with("SDJCR") {
            assert!(SettingKind::of(t).is_some(), "{holder}");
        }
    }
}

// Reference: the bars' smallest bores, Paulimot article 2285 (17 mm) and the owner's model of
// LN12R-04 (22.6 mm). No outside reference for the drills: regression only, they have to stand
// out further than they cut.
#[test]
fn library_tools_bring_what_setting_them_needs() {
    let lib = intuicam_tooling::ToolLibrary::paulimot_12mm_with_drills();
    let offset = Zr::new(1.0, -2.0);
    let of = |n: u32| {
        let t = lib.tools.iter().find(|t| t.number == n).unwrap();
        SettingTool::of(t, offset).unwrap()
    };
    assert_eq!((of(6).min_bore, of(9).min_bore), (Some(17.0), Some(22.6)));
    assert!(of(6).reach.is_some() && of(9).reach.is_some());
    assert_eq!(
        (of(1).number, of(1).offset, of(1).min_bore),
        (1, offset, None)
    );
    // a drill is set along Z only and needs its length
    let drills = lib.tools.iter().filter_map(|t| SettingTool::of(t, offset));
    for d in drills.filter(|t| t.kind.axial()) {
        assert!(d.reach.is_some_and(|r| r > d.max_depth), "{d:?}");
        assert!(d.unsure_z >= 1.0, "{d:?}");
    }
    // the set's turning, parting and threading tools together make a plan
    let tools = vec![of(1), of(2), of(7), of(8)];
    assert!(ToolSetting::new(stub(), tools, None).is_ok());
}

// No outside reference: what is refused is a choice of this module.
#[test]
fn what_cannot_be_right_is_refused() {
    let t = |n, k| {
        SettingTool::new(n, k, Zr::new(0.0, 0.0), 0.5, 0.5)
            .standing_out(47.0)
            .entering(8.0)
    };
    let new = |v| ToolSetting::new(stub(), v, None).err();
    assert_eq!(new(vec![t(7, BORE)]), Some(SettingError::NoTurningTool));
    assert_eq!(
        new(vec![t(1, TURN), t(1, BORE)]),
        Some(SettingError::Twice(1))
    );
    let thin = Stub {
        diameter: 4.0,
        ..stub()
    };
    assert!(matches!(
        ToolSetting::new(thin, vec![t(1, TURN), t(7, BORE)], None),
        Err(SettingError::TooThin(_))
    ));
    let short = Stub {
        free: 5.0,
        ..stub()
    };
    assert!(matches!(
        ToolSetting::new(short, vec![t(1, TURN)], None),
        Err(SettingError::TooShort { .. })
    ));

    // bars need a hole they enter: from a drill in the list or in the bar already
    let hole = |d| Stub { hole: d, ..stub() };
    let bars = |h, reach: f64| {
        let m3 = SettingTool::new(8, SettingKind::ThreadBar, Zr::new(0.0, 0.0), 0.1, 0.2);
        let list = vec![t(1, TURN), m3.standing_out(reach).entering(2.1)];
        ToolSetting::new(hole(h), list, None).err()
    };
    assert!(matches!(
        bars(None, 11.0),
        Some(SettingError::NoHole { tool: 8, .. })
    ));
    assert_eq!(bars(Some(2.5), 11.0), None);
    assert!(matches!(
        bars(Some(2.5), 3.0),
        Some(SettingError::TooShortTool { tool: 8, .. })
    ));
    let mut unknown = t(7, BORE);
    unknown.reach = None;
    assert_eq!(
        ToolSetting::new(hole(Some(12.0)), vec![t(1, TURN), unknown], None).err(),
        Some(SettingError::NoReach(7))
    );

    // a tool that is missing never cuts, and the search ends
    let mut s = ToolSetting::new(stub(), vec![t(1, TURN)], None).unwrap();
    let bar = Bar::new(22.0, 60.0);
    let mut last = Vec::new();
    for _ in 0..10 {
        let Some(round) = s.next_round() else { break };
        last = s.read(&round, &bar.scan(0.05, BEAM, 0.0005));
    }
    assert_eq!(last, vec![Outcome::Refused(ReadingError::NeverCut(1))]);
    assert!(s.next_round().is_none());
}

#[test]
fn a_tool_further_off_than_stated_is_refused() {
    let mut set = intui_set();
    set.truncate(1);
    // stands 0.6 mm too far in, stated 0.5
    set[0].1.r = set[0].0.offset.r + 0.6;
    let truth = BTreeMap::from([(1, set[0].1)]);
    let now = BTreeMap::from([(1, set[0].0.clone())]);
    let mut s = ToolSetting::new(stub(), vec![set[0].0.clone()], None).unwrap();
    let mut bar = Bar::new(22.0, 60.0);
    let round = s.next_round().unwrap();
    for k in strokes(&round, &now, &truth) {
        bar.cut(&k);
    }
    let o = s.read(&round, &bar.scan(0.05, BEAM, 0.0005));
    assert!(
        matches!(
            o[..],
            [Outcome::Refused(ReadingError::TooFar { tool: 1, .. })]
        ),
        "{o:?}"
    );
}

#[test]
fn stored_with_g10_l1_as_radii() {
    let set = &intui_set()[..1];
    let (_, s) = run(set, offline, |s, round, bar| {
        s.read(round, &bar.scan(0.05, BEAM, 0.0005))
    });
    let text = store_commands(s.found());
    assert!(text.starts_with("G21 G8\nG10 L1 P1 X0."), "{text}");
    assert!(text.ends_with("G7\n"));
}

/// Runs a program on the virtual Intui lathe with the offsets the controller has now; the
/// runner's report and its trace.
fn linuxcnc(
    program: &str,
    now: &BTreeMap<u32, SettingTool>,
    zero: Zr,
) -> Option<(serde_json::Value, MachineTrace)> {
    let lcnc = std::env::var_os("LINUXCNC_DIR")?;
    let sim = std::path::PathBuf::from(std::env::var_os("LINUXCNC_LATHE_SIM_DIR")?);
    let dir = std::env::temp_dir().join(format!("intuicam-setting-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let table: String = now
        .values()
        .map(|t| {
            let n = t.number;
            format!(
                "T{n} P{n} X{:.6} Z{:.6} D0.8 Q2 ;\n",
                t.offset.r, t.offset.z
            )
        })
        .collect();
    std::fs::write(dir.join("p.ngc"), program).unwrap();
    std::fs::write(dir.join("tool.tbl"), table).unwrap();
    let python = std::env::var_os("LINUXCNC_PYTHON").unwrap_or_else(|| "python3".into());
    let out = std::process::Command::new(python)
        .arg(sim.join("runner/run_sim.py"))
        .arg("--linuxcnc-dir")
        .arg(&lcnc)
        .arg("--ini")
        .arg(sim.join("configs/intui_lathe/intui_lathe_headless.ini"))
        .arg("--ngc")
        .arg(dir.join("p.ngc"))
        .arg("--tool-table")
        .arg(dir.join("tool.tbl"))
        .args([
            "--g54-x",
            &zero.r.to_string(),
            "--g54-z",
            &zero.z.to_string(),
        ])
        // fast, but the slides still move no further than 5 µm between two samples
        .args(["--feed-override", "5", "--timeout", "240", "--trace"])
        .arg(dir.join("run.csv"))
        .output()
        .expect("run run_sim.py");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!("{e}: {}", String::from_utf8_lossy(&out.stderr));
    });
    assert!(
        json["ok"] == true && json["errors"].as_array().is_some_and(Vec::is_empty),
        "{json}\n{program}"
    );
    let trace =
        MachineTrace::parse(&std::fs::read_to_string(dir.join("run.csv")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    Some((json, trace))
}

/// Reference: LinuxCNC. It interprets the programs, applies the (wrong) offsets and moves the
/// slides of the virtual Intui lathe; where the slides really were, less the true offsets, is
/// where the tips cut. Afterwards LinuxCNC itself reports the offsets that `G10 L1` stored.
#[test]
fn the_standard_set_is_set_on_linuxcnc() {
    if std::env::var_os("LINUXCNC_DIR").is_none()
        || std::env::var_os("LINUXCNC_LATHE_SIM_DIR").is_none()
    {
        eprintln!("skipped: LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR are not set");
        return;
    }
    // the bar stands 60 mm out of the jaws, whose face is at machine Z -100
    let zero = Zr::new(-40.0, 0.0);
    let set = intui_set();
    let mut kept = Vec::new();
    let live = |round: &Round,
                now: &BTreeMap<u32, SettingTool>,
                truth: &BTreeMap<u32, Zr>,
                bar: &mut Bar| {
        let (_, trace) = linuxcnc(&round.program, now, zero).unwrap();
        let mut path = Vec::new();
        for w in trace.samples.windows(2) {
            if w[0].tool != w[1].tool {
                continue;
            }
            let tool = u32::try_from(w[1].tool).unwrap_or(0);
            let Some(kind) = now.get(&tool).map(|t| t.kind) else {
                continue;
            };
            let tip = |s: &TraceSample| Zr::new(s.z_mm, s.x_mm) - zero - truth[&tool];
            path.push(Stroke {
                kind,
                from: tip(&w[0]),
                to: tip(&w[1]),
                // motion type 1 is a traverse. The step in which the type changes still ends the
                // feed before it: at 2000 mm/s² that is a·dt² = 2 µm in one 1 ms cycle
                rapid: w[0].motion_type == 1 && w[1].motion_type == 1,
            });
        }
        assert!(path.len() > 1000);
        cut(bar, &path, 0.75);
        kept.push(serde_json::json!({
            "round": round.number,
            "path": path.iter().step_by(20).map(|s| (s.kind, s.to.z, s.to.r)).collect::<Vec<_>>(),
            "bar": (0..5900).map(|i| { let z = -0.005 - 0.01 * f64::from(i); (z, bar.radius(z), bar.hole(z)) }).collect::<Vec<_>>(),
        }));
    };
    let (_, s) = run(&set, live, |s, round, bar| {
        s.read(round, &bar.scan(0.05, BEAM, 0.0005))
    });
    // the program tolerance G64 P0.001 comes on top of the scan's noise
    check(&s, &set, 0.003, 0.057);

    let mut text = store_commands(s.found());
    for (t, _) in &set {
        text += &format!(
            "T{} M6\nG43\nG8\n(DEBUG,SET {} #5401 #5403)\n",
            t.number, t.number
        );
    }
    text += "M2\n";
    let now = set.iter().map(|(t, _)| (t.number, t.clone())).collect();
    let text = format!("G53 G0 X60 Z60\n{text}");
    let (json, _) = linuxcnc(&text, &now, zero).unwrap();
    let said = json["messages"].to_string();
    for r in s.found() {
        let line = said
            .split("SET ")
            .find_map(|l| l.strip_prefix(&format!("{} ", r.tool)))
            .unwrap_or_else(|| panic!("T{}: {said}", r.tool));
        let v: Vec<f64> = line
            .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .filter_map(|w| w.parse().ok())
            .take(2)
            .collect();
        assert!(
            (v[0] - r.offset.r).abs() < 1e-3 && (v[1] - r.offset.z).abs() < 1e-3,
            "{r:?} {v:?}"
        );
    }
    if let Some(keep) = std::env::var_os("INTUICAM_KEEP_SETTING") {
        let found: Vec<_> = s.found().collect();
        let truth: BTreeMap<u32, (f64, f64)> =
            set.iter().map(|(t, z)| (t.number, (z.z, z.r))).collect();
        let preset: BTreeMap<u32, (f64, f64)> = set
            .iter()
            .map(|(t, _)| (t.number, (t.offset.z, t.offset.r)))
            .collect();
        let all =
            serde_json::json!({"rounds": kept, "found": found, "truth": truth, "preset": preset});
        std::fs::write(keep, all.to_string()).unwrap();
    }
}
