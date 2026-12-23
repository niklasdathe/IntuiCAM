//! Tools with hidden offset errors are set on a cup in the chuck.
//!
//! Reference: closed form. A tool whose offset in the controller is `o` and in truth is `t` shows
//! `p = c + t − o` when its tip stands at `c`; the offsets found have to be `t`. Where a tip
//! stands when it touches is plane geometry, written out in [`report`]. With `LINUXCNC_DIR` and
//! `LINUXCNC_LATHE_SIM_DIR` set, LinuxCNC runs the program on the virtual Intui lathe, whose
//! simulated switch (`hal/touch_cup_sim.py` there) is a second model of the same contact.

use intuicam_geom::Zr;
use intuicam_project::tool_setting::{SettingKind, SettingTool};
use intuicam_project::touch_setter::{Cup, TouchError, TouchSetting};

/// The cup of IntuiLATHE `mechanics/turret/reach.py`.
fn cup() -> Cup {
    Cup {
        outside: 26.0,
        bore: 18.0,
        depth: 10.0,
        free: 23.0,
        front: 0.0,
        unsure: 0.5,
        u_diameter: 0.004,
        u_touch: 0.01,
    }
}

const CHANGE: Zr = Zr { z: 60.0, r: 60.0 };

/// The seven tools of the Intui set (IntuiLATHE `mechanics/params/tools.yaml`): preset and true
/// offsets, and the shape for the simulated switch.
fn intui_set() -> Vec<(SettingTool, Zr, serde_json::Value)> {
    let t = |n: u32, kind, reach: f64, ux, uz, ex: f64, ez: f64, shape| {
        let preset = Zr::new(1.5 * f64::from(n) - 4.0, 0.7 - 0.2 * f64::from(n));
        let tool = SettingTool::new(n, kind, preset, ux, uz).standing_out(reach);
        (tool, Zr::new(preset.z + ez, preset.r + ex), shape)
    };
    let blade = SettingKind::Blade {
        width: 2.0,
        corner_radius: 0.2,
    };
    let centre = SettingKind::Centre {
        pilot: 3.15,
        diameter: 6.7,
        depth: 5.9,
    };
    let drill = SettingKind::Drill {
        diameter: 10.2,
        point_deg: 130.0,
    };
    let turn = SettingKind::Outside { nose_radius: 0.4 };
    let bar = SettingKind::Bar { nose_radius: 0.4 };
    let j = |s: &str| serde_json::from_str(s).unwrap();
    let mut v = vec![
        t(
            3,
            blade,
            14.0,
            0.5,
            0.5,
            0.44,
            -0.27,
            j(r#"["blade", 2.0]"#),
        ),
        t(1, turn, 0.0, 0.5, 0.5, -0.31, 0.0, j(r#"["outside"]"#)),
        t(
            4,
            SettingKind::Thread,
            0.0,
            0.5,
            0.5,
            -0.47,
            0.33,
            j(r#"["thread"]"#),
        ),
        t(
            5,
            centre,
            20.0,
            0.5,
            1.0,
            0.0,
            -0.82,
            j(r#"["drill", 3.15, 118.0]"#),
        ),
        t(
            6,
            drill,
            47.0,
            0.5,
            1.0,
            0.21,
            0.71,
            j(r#"["drill", 10.2, 130.0]"#),
        ),
        t(7, bar, 32.0, 0.2, 0.5, -0.17, 0.41, j(r#"["bar", 10.0]"#)),
        t(
            8,
            SettingKind::ThreadBar,
            29.0,
            0.2,
            0.5,
            0.14,
            -0.38,
            j(r#"["thread_bar", 8.0, 1.35, 1.6]"#),
        ),
    ];
    v[5].0.min_bore = Some(10.0);
    v[6].0.min_bore = Some(8.0);
    v
}

fn setting() -> TouchSetting {
    let tools = intui_set().into_iter().map(|(t, ..)| t).collect();
    TouchSetting::new(cup(), tools, CHANGE).unwrap()
}

/// What the controller shows when each tool touches a cup that sits `e` beside the axis and
/// whose rim is at `front`.
fn report(e: f64, front: f64) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    let tan30 = 1.0 / 3f64.sqrt();
    for (t, truth, _) in intui_set() {
        let n = t.number;
        let off = truth - t.offset;
        // radii of the tip on the true cup: walls at 13 and 9, a drill of 10.2 beside the wall;
        // a tooth 0.3 past the edge touches 0.3 tan 30 early
        let (side, lead) = match n {
            4 => (Some(13.0), 0.3 * tan30),
            5 => (None, 0.0),
            6 => (Some(18.1), 0.0),
            7 => (Some(9.0), 0.0),
            8 => (Some(9.0), 0.3 * tan30),
            _ => (Some(13.0), 0.0),
        };
        if let Some(r) = side {
            let _ = writeln!(s, "TOUCH T{n} X1 {:.6}", r + e + off.r);
            let _ = writeln!(s, "TOUCH T{n} X2 {:.6}", r - e + off.r);
        }
        let _ = writeln!(s, "TOUCH T{n} Z {:.6}", front + lead + off.z);
    }
    s
}

fn check(messages: &str, tol: f64) {
    let found = setting().read(messages).unwrap();
    assert_eq!(found.len(), 7);
    assert_eq!(found[0].tool, 1, "the turning tool is the reference");
    for (t, truth, _) in intui_set() {
        let f = found.iter().find(|f| f.tool == t.number).unwrap();
        assert!((f.offset.z - truth.z).abs() < tol, "{f:?} {truth:?}");
        assert!((f.offset.r - truth.r).abs() < tol, "{f:?} {truth:?}");
        assert_eq!(f.u_x.is_none(), t.number == 5);
        assert_eq!(f.u_z.is_none(), t.number == 1);
    }
}

#[test]
fn offsets_follow_from_the_touches_wherever_the_cup_sits() {
    for (e, front) in [(0.0, 0.0), (0.12, 0.3), (-0.4, -0.45)] {
        check(&report(e, front), 1e-5);
    }
    // the last run counts when the program ran twice
    check(&format!("{}{}", report(0.3, 0.4), report(0.1, 0.0)), 1e-5);
}

#[test]
fn a_bad_report_is_refused() {
    // No outside reference: what must not become an offset.
    let s = setting();
    let all = report(0.1, 0.0);
    let cut = all.lines().filter(|l| !l.contains("T7 X2"));
    let cut = cut.collect::<Vec<_>>().join("\n");
    assert_eq!(s.read(&cut), Err(TouchError::Missing(7)));
    assert!(matches!(
        s.read(&report(0.6, 0.0)),
        Err(TouchError::Crooked { .. })
    ));
}

#[test]
fn tools_and_cups_that_do_not_fit_are_refused() {
    // Reference: plane geometry. A bar of smallest bore 16 needs 16 + 0.5 + 2·(0.2 + 0.5) = 17.9.
    let tools = || intui_set().into_iter().map(|(t, ..)| t).collect::<Vec<_>>();
    let new = |c: Cup, t| TouchSetting::new(c, t, CHANGE).map(|_| ());
    let mut wide = tools();
    wide[5].min_bore = Some(16.0);
    assert_eq!(new(cup(), wide.clone()), Ok(()));
    match new(
        Cup {
            bore: 17.0,
            ..cup()
        },
        wide,
    ) {
        Err(TouchError::Narrow { tool: 7, need }) => assert!((need - 17.9).abs() < 1e-9),
        e => panic!("{e:?}"),
    }
    let mut short = tools();
    short[4].reach = Some(5.0);
    assert!(matches!(
        new(cup(), short),
        Err(TouchError::Short { tool: 6, .. })
    ));
    let flat = Cup {
        depth: 2.0,
        ..cup()
    };
    assert!(matches!(
        new(flat, tools()),
        Err(TouchError::Short { tool: 7, .. })
    ));
    let thin = Cup {
        bore: 25.0,
        ..cup()
    };
    assert!(matches!(new(thin, tools()), Err(TouchError::ThinRim(_))));
    let mut none = tools();
    none.remove(1);
    assert_eq!(new(cup(), none), Err(TouchError::NoTurningTool));
    let mut twice = tools();
    twice[0].number = 4;
    assert_eq!(new(cup(), twice), Err(TouchError::Twice(4)));
}

#[test]
fn the_spindle_never_starts() {
    // Reference: LinuxCNC G-code manual: M3 and M4 start the spindle, M0 stops the program.
    let p = setting().program();
    assert!(
        !p.lines().any(|l| l.contains("M3") || l.contains("M4")),
        "{p}"
    );
    assert_eq!(p.lines().filter(|l| *l == "M0").count(), 1);
}

/// Reference: LinuxCNC runs the program with the preset offsets; the simulated switch knows the
/// true ones. The cup sits 0.12 mm beside the axis and its rim 0.3 mm in front of where it
/// should be.
#[test]
fn seven_tools_are_set_on_linuxcnc() {
    let (Some(lcnc), Some(sim)) = (
        std::env::var_os("LINUXCNC_DIR"),
        std::env::var_os("LINUXCNC_LATHE_SIM_DIR"),
    ) else {
        eprintln!("skipped: LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR are not set");
        return;
    };
    let sim = std::path::PathBuf::from(sim);
    if !sim.join("hal/touch_cup_sim.py").exists() {
        eprintln!("skipped: this linuxcnc-lathe-sim has no touch switch");
        return;
    }
    let dir = std::env::temp_dir().join(format!("intuicam-touch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = setting().program();
    let turn = 1 + program.lines().position(|l| l == "M0").unwrap();
    let mut table = String::new();
    let mut tools = serde_json::Map::new();
    for (t, truth, shape) in intui_set() {
        let n = t.number;
        table += &format!(
            "T{n} P{n} X{:.6} Z{:.6} D0.8 Q2 ;\n",
            t.offset.r, t.offset.z
        );
        tools.insert(
            n.to_string(),
            serde_json::json!({"x": truth.r, "z": truth.z, "shape": shape}),
        );
    }
    let c = cup();
    let cfg = serde_json::json!({
        "zero": [0.0, -40.0], "beside": 0.12, "turn_line": turn, "tools": tools,
        "cup": {"outside": c.outside, "bore": c.bore, "depth": c.depth, "free": c.free, "front": 0.3},
    });
    std::fs::write(dir.join("p.ngc"), &program).unwrap();
    std::fs::write(dir.join("tool.tbl"), table).unwrap();
    std::fs::write(dir.join("cup.json"), cfg.to_string()).unwrap();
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
        .arg("--touch-cup")
        .arg(dir.join("cup.json"))
        .args(["--g54-x", "0", "--g54-z", "-40"])
        .args(["--feed-override", "1", "--timeout", "400"])
        .output()
        .expect("run run_sim.py");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    assert!(json["ok"] == true, "{json}\n{program}");
    let said: Vec<&str> = json["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.as_str())
        .collect();
    // 15 mm/min and a few milliseconds of polling: 1 to 2 µm; the rest is LinuxCNC's print-out
    check(&said.join("\n"), 0.005);
    let _ = std::fs::remove_dir_all(&dir);
}
