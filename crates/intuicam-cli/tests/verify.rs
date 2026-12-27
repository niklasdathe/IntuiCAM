//! `intuicam verify` on recorded LinuxCNC runs of the ModuLathe v2 (closed-loop phase C5,
//! `docs/plans/closed-loop-verification.md`): the C3 sabotage corpus and the C4 deliberate
//! setup errors must be refused through the command line at the program line the
//! references give, and the clean runs must not be.
//!
//! The runs are the ones the C3 and C4 gates replay (`tests/reference/closed_loop/`, see
//! `tests/reference/SOURCE.md`). The 3D machine check needs the sim repo's meshes:
//! `LINUXCNC_LATHE_SIM_DIR` (CI fetches the pinned commit). Without them the verdict of a
//! clean run is *not verified*, which the tests check too.

use std::path::{Path, PathBuf};
use std::process::Command;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::Frame;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus() -> PathBuf {
    root().join("tests/reference/closed_loop")
}

fn sim() -> Option<PathBuf> {
    let sim = PathBuf::from(std::env::var_os("LINUXCNC_LATHE_SIM_DIR")?);
    let model = sim.join("models/step/modulathe_v2");
    assert!(model.is_dir(), "no machine model in {}", model.display());
    Some(sim)
}

fn out_dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("verify")
        .join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The C2/C3 chamfered shaft (Ø20 × 40, 2 × 45° front chamfer; `c2_part` in
/// `intuicam-nc/tests/linuxcnc_sim.rs`) as an STL, revolved the same way.
fn c2_shaft_stl() -> PathBuf {
    let section: Vec<Zr> = [
        (-40.0, 0.0),
        (-40.0, 10.0),
        (-2.0, 10.0),
        (0.0, 8.0),
        (0.0, 0.0),
    ]
    .iter()
    .map(|&(z, r)| Zr::new(z, r))
    .collect();
    let mesh = revolve(&section, 256, &Frame::default());
    // tests run in parallel and each writes the part: write under a name of this
    // thread's own and rename, so no test reads a file another is still writing (#327)
    let dir = out_dir("parts");
    let p = dir.join("c2_shaft.stl");
    let tmp = dir.join(format!("c2_shaft.{:?}.tmp", std::thread::current().id()));
    std::fs::write(&tmp, intuicam_io::write_stl("c2_shaft", &mesh)).unwrap();
    std::fs::rename(&tmp, &p).unwrap();
    p
}

/// Runs `intuicam verify` on the ModuLathe and reads its report: (exit code, report.json).
fn verify(name: &str, part: &Path, extra: &[&str]) -> (i32, Value) {
    // The recorded and live twins are of the ModuLathe v2, not of the default machine.
    verify_on("modulathe-v2", name, part, extra)
}

/// Runs `intuicam verify` on `machine` and reads its report: (exit code, report.json).
fn verify_on(machine: &str, name: &str, part: &Path, extra: &[&str]) -> (i32, Value) {
    let out = out_dir(name);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_intuicam"));
    cmd.arg("verify")
        .arg(part)
        .args(["--machine", machine])
        .args(extra)
        .arg("--out")
        .arg(&out);
    match sim() {
        Some(s) => cmd.arg("--lathe-sim").arg(s),
        None => cmd.env_remove("LINUXCNC_LATHE_SIM_DIR"),
    };
    cmd.env_remove("LINUXCNC_DIR");
    let o = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&o.stdout);
    eprintln!("== {name}\n{stdout}{}", String::from_utf8_lossy(&o.stderr));
    let report = std::fs::read_to_string(out.join("report.json"))
        .unwrap_or_else(|e| panic!("{name}: no report ({e})"));
    (
        o.status.code().unwrap(),
        serde_json::from_str(&report).unwrap(),
    )
}

fn critical(r: &Value) -> Vec<&Value> {
    r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "Critical")
        .collect()
}

/// The first line of `program` that holds `(EXPECT)`, 1-based (LinuxCNC's
/// `motion.program-line` counts the file's lines from 1).
fn expect_line(program: &str) -> i64 {
    i64::try_from(
        program
            .lines()
            .position(|l| l.contains("(EXPECT)"))
            .expect("an (EXPECT) line")
            + 1,
    )
    .unwrap()
}

// Reference: the C3 sabotage corpus (`c3_corpus` in `intuicam-nc/tests/linuxcnc_sim.rs`):
// each program carries one deliberate error whose first contact follows from the closed
// form of the twin's geometry (jaw steps, toolpost faces, tailstock plate) on the line
// marked `(EXPECT)`; the C3 gate checks the contact position against those closed forms.
// Here the whole command must refuse the run (exit 4) for that error at that line, and no
// critical finding of the run may come before it. The 3D cases need the meshes.
#[test]
fn sabotage_runs_are_refused_through_the_cli() {
    let part = c2_shaft_stl();
    let have_meshes = sim().is_some();
    if !have_meshes {
        eprintln!("3D cases skipped: set LINUXCNC_LATHE_SIM_DIR for the machine meshes");
    }
    for (name, kind, a, b, needs_meshes) in [
        (
            "toolpost_into_jaws",
            "machine_contact",
            "cross_slide_x/Toolpost60",
            "spindle/chuck_jaw",
            true,
        ),
        (
            "cross_slide_into_tailstock",
            "machine_contact",
            "cross_slide_x/TopPlateGuard",
            "tailstock/TailstockPlate",
            true,
        ),
        ("rapid_tool_into_jaw", "fixture", "T1", "chuck", false),
        (
            "rapid_into_bar",
            "rapid_into_material",
            "T1",
            "workpiece",
            false,
        ),
        (
            "feed_with_spindle_stopped",
            "cut_spindle_stopped",
            "T1",
            "workpiece",
            false,
        ),
    ] {
        if needs_meshes && !have_meshes {
            continue;
        }
        let program = corpus().join(format!("{name}.ngc"));
        let trace = corpus().join(format!("{name}.csv.gz"));
        let line = expect_line(&std::fs::read_to_string(&program).unwrap());
        let (code, r) = verify(
            name,
            &part,
            &[
                "--tools",
                "generic-25mm",
                "--edge-break",
                "0",
                "--program",
                program.to_str().unwrap(),
                "--trace",
                trace.to_str().unwrap(),
            ],
        );
        assert_eq!(r["verdict"], "refused", "{name}");
        assert_eq!(code, 4, "{name}: exit status of a refused run");
        let run_critical: Vec<&Value> = critical(&r)
            .into_iter()
            .filter(|f| f["stage"] == "machine" || f["stage"] == "run")
            .collect();
        let hit = run_critical
            .iter()
            .find(|f| {
                f["kind"] == kind
                    && f["run"]["a"].as_str().unwrap().contains(a)
                    && f["run"]["b"].as_str().unwrap().contains(b)
            })
            .unwrap_or_else(|| panic!("{name}: no {kind} of {a} / {b}: {run_critical:#?}"));
        assert_eq!(hit["line"], line, "{name}: {hit:#?}");
        assert!(
            hit["block"].as_str().unwrap().contains("(EXPECT)"),
            "{name}: the finding quotes its block: {hit:#?}"
        );
        let first = run_critical
            .iter()
            .min_by(|p, q| {
                p["t_s"]
                    .as_f64()
                    .unwrap()
                    .total_cmp(&q["t_s"].as_f64().unwrap())
            })
            .unwrap();
        assert_eq!(
            first["line"], line,
            "{name}: an earlier critical finding {first:#?}"
        );
        assert!(
            out_dir(name).join("renders").read_dir().unwrap().count() > 0,
            "{name}: a render of the finding"
        );
    }
}

// The X slide at its inner end beside the parked tailstock: the chamfered shaft's posted program
// with a last rapid from X 13 to X -35 at Z 120, run on LinuxCNC (`tests/reference/SOURCE.md`).
// On the lathe of 27 December the slide passes it closer than the 1 mm margin and touches
// nothing. No outside reference for the gap: a regression test. That a contact is refused is
// held against the simulator's tailstock in the next test.
#[test]
fn a_rapid_close_to_the_tailstock_of_the_intui_lathe_is_reported() {
    if sim().is_none() {
        eprintln!("skipped: no meshes of the Intui lathe (LINUXCNC_LATHE_SIM_DIR)");
        return;
    }
    let name = "intui_x_slide_into_tailstock";
    let program = corpus().join(format!("{name}.ngc"));
    let trace = corpus().join(format!("{name}.csv.gz"));
    let line = expect_line(&std::fs::read_to_string(&program).unwrap());
    let (_, r) = verify_on(
        "intui-lathe",
        name,
        &c2_shaft_stl(),
        &[
            "--tools",
            "paulimot-12mm",
            "--edge-break",
            "0",
            "--program",
            program.to_str().unwrap(),
            "--trace",
            trace.to_str().unwrap(),
        ],
    );
    let stage = r["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "machine")
        .unwrap();
    assert!(
        stage["summary"].as_str().unwrap().starts_with("3D:"),
        "{stage}"
    );
    let on_machine: Vec<&Value> = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["stage"] == "machine")
        .collect();
    assert_eq!(on_machine.len(), 1, "{on_machine:#?}");
    let (f, run) = (on_machine[0], &on_machine[0]["run"]);
    assert_eq!(run["kind"], "machine_clearance");
    assert_eq!(f["line"], line);
    assert_eq!(run["a"], "cross_slide_x/turret_housing");
    assert_eq!(run["b"], "tailstock/live_centre");
}

// The tailstock moved by the operator at a stop (issue #543). Reference: linuxcnc-lathe-sim's
// own tailstock (`hal/tailstock.py`), which switched the machine off in this recorded run, and
// its closed form for the place: the back of the disc stands 38 mm behind the tool plane, which
// reads Z + 100 + 74.5 on the scale of the rail; it meets the head at 274 at Z 61.5. The same
// rapid before the stop, with the tailstock parked, is free, and so is all of it with the
// tailstock told to stand at 290 (contact at Z 77.5, the rapids end at Z 70 or before).
#[test]
fn a_crash_into_the_tailstock_where_the_operator_put_it_is_refused() {
    if sim().is_none() {
        eprintln!("skipped: no model of the Intui lathe (LINUXCNC_LATHE_SIM_DIR)");
        return;
    }
    let name = "intui_turret_into_tailstock";
    let trace = corpus().join(format!("{name}.csv.gz"));
    let text = std::fs::read_to_string(corpus().join(format!("{name}.ngc"))).unwrap();
    let contacts = |name: &str, text: &str| -> Vec<Value> {
        let program = out_dir(name).join("moved.ngc");
        std::fs::write(&program, text).unwrap();
        let (_, r) = verify_on(
            "intui-lathe",
            name,
            &c2_shaft_stl(),
            &[
                "--tools",
                "paulimot-12mm",
                "--edge-break",
                "0",
                "--program",
                program.to_str().unwrap(),
                "--trace",
                trace.to_str().unwrap(),
            ],
        );
        let machine = r["stages"].as_array().unwrap().iter();
        let mut machine = machine.filter(|s| s["id"] == "machine");
        let summary = machine.next().unwrap()["summary"].as_str().unwrap();
        assert!(summary.starts_with("3D:"), "{summary}");
        critical(&r)
            .into_iter()
            .filter(|f| f["run"]["kind"] == "machine_contact")
            .cloned()
            .collect()
    };
    let hit = contacts(name, &text);
    assert_eq!(hit.len(), 1, "{hit:#?}");
    assert_eq!(hit[0]["line"], expect_line(&text));
    let run = &hit[0]["run"];
    assert_eq!(run["a"], "turret_disc/turret_disc");
    assert_eq!(run["b"], "tailstock/tailstock");
    let z = run["z_mm"].as_f64().unwrap();
    assert!((z - 61.5).abs() < 0.01, "contact at Z {z}");

    let farther = text.replace("TAILSTOCK TO 274.", "TAILSTOCK TO 290.");
    assert_ne!(farther, text);
    let hit = contacts("intui_turret_beside_tailstock", &farther);
    assert!(hit.is_empty(), "{hit:#?}");
}

// Reference: differential with the 2D plan check. The clean program of the C3 corpus
// (posted for the chamfered shaft) has no critical finding in its readback (the plan's
// simulation) and none on the twin (C3, issue #234): the command must not refuse it.
// With the meshes every stage runs and the verdict is proven (with the plan's own
// findings at most); without them the 3D check cannot run and the verdict says so.
#[test]
fn the_clean_corpus_run_is_not_refused() {
    let part = c2_shaft_stl();
    let name = "chamfered_shaft_twin_setup";
    let program = corpus().join(format!("{name}.ngc"));
    let trace = corpus().join(format!("{name}.csv.gz"));
    let (code, r) = verify(
        name,
        &part,
        &[
            "--tools",
            "generic-25mm",
            "--edge-break",
            "0",
            "--program",
            program.to_str().unwrap(),
            "--trace",
            trace.to_str().unwrap(),
        ],
    );
    assert!(critical(&r).is_empty(), "{:#?}", critical(&r));
    if sim().is_some() {
        assert!(
            r["verdict"] == "proven" || r["verdict"] == "proven_with_findings",
            "{}",
            r["verdict"]
        );
        assert_eq!(code, 0);
    } else {
        assert_eq!(r["verdict"], "not_verified");
        assert_eq!(code, 3);
    }
}

/// Ø20 h6 (ISO 286-2:2010 Table 6 (h) with Table 1 IT6 over 18 up to 30 mm = 13 µm):
/// 20 −0.013 / 0.
const H6_20: (f64, f64) = (19.987, 20.0);

// Reference: the C4 deliberate errors (closed form, ISO 286-2, ISO 14253-1:2017 §5). The
// collar shaft run with its work offset off by dx on the radius cuts its Ø20 h6 journals
// 2·dx larger than the nominal run, which centres in the zone (valleys to crests of the feed
// marks, mean 19.9935): dx = 0 conforms, +2 µm (crests at 20.0005 at most, within USL + U)
// is in the uncertainty zone, +10 µm
// (20.0135) and −5 µm (19.9835) are proved out of tolerance. The command must refuse the
// last two for the h6 journals, at a program line that cuts Ø20, and pass the first two
// with findings only: the plan's own (bore not drilled, part parted partway), which its
// own simulation reports too, and for +2 µm the uncertainty-zone decision.
#[test]
fn collar_shaft_setup_errors_are_refused_through_the_cli() {
    let part = root().join("tests/reference/step/collar_shaft_fits_occt.step");
    let have_meshes = sim().is_some();
    for (name, refused) in [
        ("c4_collar_shaft_xp0", false),
        ("c4_collar_shaft_xp20", false),
        ("c4_collar_shaft_xp100", true),
        ("c4_collar_shaft_xm50", true),
    ] {
        let trace = corpus().join(format!("{name}.csv.gz"));
        // the program that was run: its header names the plan's findings of the day, so
        // a program posted now can differ from it in line count alone
        let program = corpus().join(format!("{name}.ngc"));
        let (code, r) = verify(
            name,
            &part,
            &[
                "--trace",
                trace.to_str().unwrap(),
                "--program",
                program.to_str().unwrap(),
            ],
        );
        let crit = critical(&r);
        if refused {
            assert_eq!(r["verdict"], "refused", "{name}");
            assert_eq!(code, 4);
            assert_eq!(crit.len(), 2, "{name}: both journals: {crit:#?}");
            for f in &crit {
                assert_eq!(f["kind"], "size");
                let msg = f["message"].as_str().unwrap();
                assert!(msg.contains("h6"), "{msg}");
                let lo: f64 = msg
                    .split("measured ")
                    .nth(1)
                    .unwrap()
                    .split('…')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                assert!(lo > H6_20.1 || lo < H6_20.0, "{msg}");
                // located on a cut along Ø20: the block's X word, or the tool there
                let x = f["machine_xz"][0].as_f64().unwrap();
                assert!((x - 10.0).abs() < 0.05, "{f:#?}");
                assert!(f["line"].as_i64().unwrap() > 0);
            }
        } else {
            assert!(crit.is_empty(), "{name}: {crit:#?}");
            let want = if have_meshes {
                "proven_with_findings"
            } else {
                "not_verified"
            };
            assert_eq!(r["verdict"], want, "{name}");
            assert_eq!(code, if have_meshes { 0 } else { 3 });
            let quality_h6 = r["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["kind"] == "size" && f["severity"] == "Quality")
                .count();
            assert_eq!(
                quality_h6,
                if name.ends_with("xp20") { 2 } else { 0 },
                "{name}"
            );
        }
    }
}

fn live() -> Option<(PathBuf, PathBuf)> {
    let l = PathBuf::from(std::env::var_os("LINUXCNC_DIR")?);
    let s = sim()?;
    assert!(l.join("scripts/linuxcnc").exists(), "LINUXCNC_DIR={l:?}");
    Some((l, s))
}

/// One LinuxCNC at a time: two instances share their real-time shared memory.
static LIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

// The whole loop live: plan and post the R2 fillet head (C4's reference part, an Open
// CASCADE-written AP242 file), run it on the ModuLathe v2 in LinuxCNC and verify. Reference:
// the C4 fillet gate (closed form of the fillet's solid, the post's deviation) passes on
// this part's run, the C3 check of the clean shaft finds no contact (issue #234), and the
// plan's own simulation reports its findings (the partial parting web): the verdict is
// proven with those findings at most, never refused, with the run complete.
#[test]
fn fillet_head_is_proven_live() {
    let Some((lcnc, sim)) = live() else {
        eprintln!("skipped live verify: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _one = LIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let part = root().join("tests/reference/step/fillet_head_occt.step");
    let out = out_dir("live_fillet_head");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .arg("verify")
        .arg(&part)
        .args(["--machine", "modulathe-v2"])
        .arg("--linuxcnc")
        .arg(&lcnc)
        .arg("--lathe-sim")
        .arg(&sim)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    eprintln!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let r: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert!(critical(&r).is_empty(), "{:#?}", critical(&r));
    assert!(
        r["verdict"] == "proven" || r["verdict"] == "proven_with_findings",
        "{}",
        r["verdict"]
    );
    assert!(r["samples"].as_u64().unwrap() > 1000);
    assert!(out.join("trace.csv").exists());
}

// Live sabotage: the C3 corpus's rapid into the bar, run on LinuxCNC now rather than
// replayed. Reference: as `sabotage_runs_are_refused_through_the_cli` (the `(EXPECT)` line).
#[test]
fn rapid_into_the_bar_is_refused_live() {
    let Some((lcnc, sim)) = live() else {
        eprintln!("skipped live verify: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _one = LIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let part = c2_shaft_stl();
    let program = corpus().join("rapid_into_bar.ngc");
    let line = expect_line(&std::fs::read_to_string(&program).unwrap());
    let out = out_dir("live_rapid_into_bar");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .arg("verify")
        .arg(&part)
        .args(["--machine", "modulathe-v2"])
        .args(["--tools", "generic-25mm", "--edge-break", "0", "--program"])
        .arg(&program)
        .arg("--linuxcnc")
        .arg(&lcnc)
        .arg("--lathe-sim")
        .arg(&sim)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    eprintln!("{}", String::from_utf8_lossy(&o.stdout));
    assert_eq!(o.status.code(), Some(4));
    let r: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    let hit = critical(&r)
        .into_iter()
        .find(|f| f["kind"] == "rapid_into_material")
        .expect("the rapid into the bar");
    assert_eq!(hit["line"], line);
}

/// Turns the Ø30 bar of [`c2_shaft_stl`] at the programmed feed on the simulated Intui lathe with `cut` and reads
/// the report: (exit code, report.json).
fn turn_on_the_intui_lathe(name: &str, cut: &str) -> Option<(Option<i32>, Value)> {
    let (lcnc, sim) = live()?;
    let _one = LIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let out = out_dir(name);
    let program = out.join("turn.ngc");
    let head = "%\nG7 G18 G21 G40 G80 G90 G94\nG64 P0.001\nG53 G0 X120.\nT1 M06 G43\n";
    std::fs::write(&program, format!("{head}{cut}G0 X40.\nM5\nM2\n%\n")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .arg("verify")
        .arg(c2_shaft_stl())
        .args(["--machine", "intui-lathe", "--material", "c45"])
        .args(["--stock-diameter", "30", "--edge-break", "0"])
        .args(["--feed-override", "1", "--program"])
        .arg(&program)
        .arg("--linuxcnc")
        .arg(&lcnc)
        .arg("--lathe-sim")
        .arg(&sim)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    eprintln!(
        "== {name}\n{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let report = std::fs::read_to_string(out.join("report.json")).unwrap();
    Some((o.status.code(), serde_json::from_str(&report).unwrap()))
}

// The other side of the recorded crash: a Ø20 x 120 shaft held in the tailstock centre runs as
// planned. Reference: linuxcnc-lathe-sim's own tailstock, which would switch the machine off
// (an error of the run) when the turret meets it, stands at the same places and does not. The
// lugs of the turret's disc pass the quill by their hollow only, so the disc counts as it
// stands, not as the solid it sweeps when it turns.
#[test]
fn a_shaft_in_the_tailstock_centre_is_not_refused_live() {
    let Some((lcnc, sim)) = live() else {
        eprintln!("skipped live tailstock: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let _one = LIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let out = out_dir("live_tailstock");
    let section =
        [(-120.0, 0.0), (-120.0, 10.0), (0.0, 10.0), (0.0, 0.0)].map(|(z, r)| Zr::new(z, r));
    let part = out.join("shaft.stl");
    let mesh = revolve(&section, 160, &Frame::default());
    std::fs::write(&part, intuicam_io::write_stl("shaft", &mesh)).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .arg("verify")
        .arg(&part)
        .args(["--machine", "intui-lathe", "--material", "c45"])
        .args(["--edge-break", "0", "--tools", "intui-standard"])
        .arg("--tailstock")
        .arg("--linuxcnc")
        .arg(&lcnc)
        .arg("--lathe-sim")
        .arg(&sim)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    eprintln!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let program = std::fs::read_to_string(out.join("program.ngc")).unwrap();
    assert!(program.contains("SLIDE THE TAILSTOCK TO"), "{program}");
    let report = std::fs::read_to_string(out.join("report.json")).unwrap();
    let r: Value = serde_json::from_str(&report).unwrap();
    assert!(critical(&r).is_empty(), "{:#?}", critical(&r));
    assert_eq!(o.status.code(), Some(0));
}

// The run check knows the bar (issue #554): a pass 1 mm deep at 0.1 mm per turn along the
// Ø30 bar. Reference: O. Kienzle, VDI-Z 94 (1952): M = kc1.1·ap·f^(1−mc)·r with C45 (group 2
// of VDI 3323: kc1.1 1500 N/mm², mc 0.22) at the middle of the chip, r = 14.5 mm, against the
// 6.13 Nm the Intui lathe's motor holds at the spindle up to 2000 rpm.
#[test]
fn the_simulator_reports_the_spindle_load_of_the_bar_live() {
    let cut = "G97 S1000 M03\nG0 X28. Z2.\nG1 Z-10. F100.\n";
    let Some((_, r)) = turn_on_the_intui_lathe("live_load", cut) else {
        eprintln!("skipped live load: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let want = 100.0 * 1500.0 * 0.1_f64.powf(1.0 - 0.22) * 14.5e-3 / 6.13;
    let got = r["spindle_load_peak_percent"].as_f64().expect("a load");
    assert!((got / want - 1.0).abs() < 0.05, "{got} % against {want} %");
}

// A slope down of 20° at 0.1 mm per turn, from the bar's Ø30 to 3 mm deep (issue #724: such cuts
// read 354 %). Reference: Kienzle as above; the chip is as deep as the bar stands over the tip and
// f·cos 20° wide, so M = kc1.1·f^−mc·ap·f·cos 20°·(R − ap/2) at the end of the slope. This check
// and the simulator must agree.
#[test]
fn the_simulator_and_the_check_agree_on_a_slope_live() {
    let end = -3.0 / 20.0_f64.to_radians().tan();
    let cut = format!("G97 S1000 M03\nG0 X30. Z0.\nG1 X24. Z{end:.4} F100.\n");
    let Some((_, r)) = turn_on_the_intui_lathe("live_slope", &cut) else {
        eprintln!("skipped live slope: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let section = 3.0 * 0.1 * 20.0_f64.to_radians().cos();
    let want = 100.0 * 1500.0 * 0.1_f64.powf(-0.22) * section * 13.5e-3 / 6.13;
    let got = r["spindle_load_peak_percent"].as_f64().expect("a load");
    assert!((got / want - 1.0).abs() < 0.06, "{got} % against {want} %");
    let summary = r["stages"].to_string();
    let own = summary.split("spindle load up to ").nth(1).expect(&summary);
    let own: f64 = own.split(' ').next().unwrap().parse().unwrap();
    assert!((own / want - 1.0).abs() < 0.1, "{own} % against {want} %");
}

// 3 mm deep at 0.25 mm per turn asks for 3.4 times what the motor holds, over 40 mm. Reference:
// Kienzle's law as above (the ratio), and LinuxCNC's motion component documentation: an external
// drive fault (`spindle.N.amp-fault-in`) stops the run, so it can not be proven.
#[test]
fn a_cut_that_overloads_the_spindle_is_refused_live() {
    let cut = "G97 S1000 M03\nG0 X24. Z2.\nG1 Z-35. F250.\n";
    let Some((code, r)) = turn_on_the_intui_lathe("live_overload", cut) else {
        eprintln!("skipped live overload: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    assert_eq!(code, Some(4));
    assert!(
        critical(&r)
            .iter()
            .any(|f| f["message"].as_str().unwrap().contains("overload")),
        "{:#?}",
        critical(&r)
    );
}

// Reference: LinuxCNC's recorded run of the R2 fillet head (the C4 fillet gate holds on it:
// every face's core within the post's deviation + P + s, the fillet solid within its
// closed-form volume) and the plan's readback, which finds no collision. The run check
// must agree: no critical finding, the parting blade's retract from its own groove
// included (issue #286: the trace's labels lead its positions by 3 servo periods).
#[test]
fn fillet_head_recorded_run_is_not_refused() {
    let part = root().join("tests/reference/step/fillet_head_occt.step");
    let trace = corpus().join("c4_fillet_head.csv.gz");
    let (_, r) = verify(
        "c4_fillet_head",
        &part,
        &["--trace", trace.to_str().unwrap()],
    );
    assert!(critical(&r).is_empty(), "{:#?}", critical(&r));
    let want = if sim().is_some() {
        "proven_with_findings"
    } else {
        "not_verified"
    };
    assert_eq!(r["verdict"], want);
}

fn sim_supports_g55(sim: &Path) -> bool {
    std::fs::read_to_string(sim.join("runner/run_sim.py")).is_ok_and(|t| t.contains("--g55-x"))
}

fn arc_samples(a: Zr, b: Zr, c: Zr, clockwise: bool) -> Vec<Zr> {
    use std::f64::consts::TAU;
    let ang = |p: Zr| (p.r - c.r).atan2(p.z - c.z);
    let (a0, a1) = (ang(a), ang(b));
    let mut sweep = if clockwise {
        -(a0 - a1).rem_euclid(TAU)
    } else {
        (a1 - a0).rem_euclid(TAU)
    };
    if sweep.abs() < 1e-12 {
        sweep = if clockwise { -TAU } else { TAU };
    }
    let r = a.distance(c).max(b.distance(c));
    let sag = 1e-4;
    let step = if r > sag {
        2.0 * (1.0 - sag / r).acos()
    } else {
        TAU
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((sweep.abs() / step).ceil() as usize).clamp(4, 2000);
    (1..=n)
        .map(|i| {
            if i == n {
                b
            } else {
                #[allow(clippy::cast_precision_loss)]
                let t = a0 + sweep * (i as f64 / n as f64);
                Zr::new(c.z + r * t.cos(), c.r + r * t.sin())
            }
        })
        .collect()
}

fn synthetic_trace(program: &intuicam_post::Program, actual_work_zero: Zr) -> String {
    use intuicam_cam::ThreadCycle;
    use intuicam_nc::read::{read, Dialect, MotionKind, SpindleSpeed};
    use std::f64::consts::PI;
    use std::fmt::Write as _;

    let nc = read(&program.text, Dialect::LinuxCnc).expect("read LinuxCNC program");
    let mut out = String::from(
        "sample,t_s,x_mm,z_mm,spindle_revs,spindle_rpm,vel_mm_s,tool,line,motion_type,in_position\n",
    );
    let mut sample: u64 = 0;
    let mut t_s: f64 = 0.0;
    let mut revs: f64 = 0.0;
    let mut prev_tool: i32 = -1;
    let mut last_pos = Zr::new(0.0, 0.0);
    let mut last_line: i32 = 1;
    let mut last_mtype: i32 = 1;
    let mut last_rpm: f64 = 0.0;

    let emit = |out: &mut String,
                sample: &mut u64,
                t_s: f64,
                pos: Zr,
                revs: f64,
                rpm: f64,
                tool: i32,
                line: i32,
                mtype: i32,
                in_pos: bool| {
        let x = actual_work_zero.r + pos.r;
        let z = actual_work_zero.z + pos.z;
        let in_p = i32::from(in_pos);
        let _ = writeln!(
            out,
            "{},{t_s:.6},{x:.6},{z:.6},{revs:.6},{rpm:.3},0.0,{tool},{line},{mtype},{in_p}",
            *sample
        );
        *sample += 1;
    };

    for (idx, m) in nc.motions.iter().enumerate() {
        let tool = i32::try_from(m.tool.unwrap_or(0)).unwrap_or(0);
        let line = i32::try_from(m.line).unwrap_or(1);
        let rpm_at = |r: f64| -> f64 {
            if !m.spindle.running {
                return 0.0;
            }
            let mag = match m.spindle.speed {
                Some(SpindleSpeed::Rpm(s)) => s,
                Some(SpindleSpeed::Css { vc, max_rpm }) => {
                    let d = (2.0 * r.abs()).max(1.0);
                    let raw = (vc * 1000.0) / (PI * d);
                    max_rpm.map_or(raw, |cap| raw.min(cap))
                }
                None => 0.0,
            };
            if m.spindle.clockwise {
                mag
            } else {
                -mag
            }
        };

        if idx == 0 {
            let rpm = rpm_at(m.to.r);
            emit(
                &mut out,
                &mut sample,
                t_s,
                m.to,
                revs,
                rpm,
                tool,
                line,
                1,
                false,
            );
            prev_tool = tool;
            last_pos = m.to;
            last_line = line;
            last_mtype = 1;
            last_rpm = rpm;
            continue;
        }

        let mut segs: Vec<(Zr, Zr, i32, f64)> = Vec::new();
        match m.kind {
            MotionKind::Rapid => segs.push((m.from, m.to, 1, 20.0)),
            MotionKind::Linear { feed } => {
                let speed = (feed * rpm_at(m.to.r).abs() / 60.0).max(2.0);
                segs.push((m.from, m.to, 2, speed));
            }
            MotionKind::Thread { lead } => {
                let speed = (lead * rpm_at(m.to.r).abs() / 60.0).max(5.0);
                segs.push((m.from, m.to, 2, speed));
            }
            MotionKind::Arc {
                clockwise,
                centre,
                feed,
            } => {
                let speed = (feed * rpm_at(m.to.r).abs() / 60.0).max(2.0);
                let mut cur = m.from;
                for q in arc_samples(m.from, m.to, centre, clockwise) {
                    segs.push((cur, q, 3, speed));
                    cur = q;
                }
            }
            MotionKind::ThreadCycle(c) => {
                let cycle = ThreadCycle {
                    pitch: c.pitch,
                    z_start: m.from.z,
                    z_end: c.z_end,
                    drive_r: m.from.r,
                    crest_r: m.from.r + c.crest_offset,
                    depth: c.depth,
                    first_depth: c.first_depth,
                    degression: c.degression,
                    compound_deg: c.compound_deg,
                    spring_passes: c.spring_passes,
                };
                let mut cur = m.from;
                for mv in &cycle.path().moves {
                    let (mtype, speed) = match mv.kind {
                        intuicam_cam::MoveKind::Rapid => (1, 20.0),
                        intuicam_cam::MoveKind::Dwell { .. } => continue,
                        intuicam_cam::MoveKind::Feed { feed } => (2, (feed * 10.0).max(2.0)),
                        intuicam_cam::MoveKind::Thread { lead } => (2, (lead * 10.0).max(5.0)),
                    };
                    segs.push((cur, mv.to, mtype, speed));
                    cur = mv.to;
                }
            }
        }

        if tool != prev_tool {
            let start_p = segs.first().map_or(m.from, |s| s.0);
            let rpm = rpm_at(start_p.r);
            t_s += 0.005;
            revs += (rpm / 60.0) * 0.005;
            emit(
                &mut out,
                &mut sample,
                t_s,
                start_p,
                revs,
                rpm,
                tool,
                line,
                segs.first().map_or(1, |s| s.2),
                false,
            );
            prev_tool = tool;
        }

        for (a, b, mtype, speed) in segs {
            let dist = a.distance(b);
            if mtype == 3 {
                let dt = (dist / speed).max(0.001);
                let rpm = rpm_at(b.r);
                t_s += dt;
                revs += (rpm / 60.0) * dt;
                emit(
                    &mut out,
                    &mut sample,
                    t_s,
                    b,
                    revs,
                    rpm,
                    tool,
                    line,
                    mtype,
                    false,
                );
                last_pos = b;
                last_line = line;
                last_mtype = mtype;
                last_rpm = rpm;
                continue;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let steps = ((dist / 1.5).ceil() as usize).clamp(4, 120);
            let step_dt = (dist / speed / steps as f64).max(0.002);
            for k in 1..=steps {
                #[allow(clippy::cast_precision_loss)]
                let frac = k as f64 / steps as f64;
                let p = a + (b - a) * frac;
                let rpm = rpm_at(p.r);
                t_s += step_dt;
                revs += (rpm / 60.0) * step_dt;
                emit(
                    &mut out,
                    &mut sample,
                    t_s,
                    p,
                    revs,
                    rpm,
                    tool,
                    line,
                    mtype,
                    false,
                );
                last_pos = p;
                last_line = line;
                last_mtype = mtype;
                last_rpm = rpm;
            }
        }
    }

    t_s += 0.005;
    emit(
        &mut out,
        &mut sample,
        t_s,
        last_pos,
        revs,
        last_rpm,
        prev_tool.max(0),
        last_line,
        last_mtype,
        true,
    );
    out
}

// Reference: `assets/models/showcase_shaft.intuicam` (two setups: G54 + G55, rear M24×1.5-6g
// thread per ISO 965-1, Ø20 k5 bearing seat per ISO 286-2 Table 22, ISO 2768-1 class m,
// ISO 14253-1:2017 §5). Without traces -> exit 3; with clean Op1+Op2 traces -> 0 critical
// findings (exit 0 with twin meshes, exit 3 without) + report.json/report.md; with Op2 G55 Z
// shifted −0.5 mm -> exit 4 (refused) with setup 2 face finding and render.
#[test]
fn showcase_shaft_multi_setup_through_the_cli() {
    let part = root().join("assets/models/showcase_shaft.intuicam");

    // 1. No traces -> exit 3 (not_verified).
    let (code_none, r_none) = verify("multi_showcase_none", &part, &["--multi-setup", "auto"]);
    assert_eq!(code_none, 3);
    assert_eq!(r_none["verdict"], "not_verified");
    assert_eq!(r_none["setups"], 2);
    let md_none =
        std::fs::read_to_string(out_dir("multi_showcase_none").join("report.md")).unwrap();
    assert!(
        md_none.contains("G54") && md_none.contains("G55"),
        "{md_none}"
    );

    // Prepare programs and synthetic traces from the project.
    let project_json = std::fs::read_to_string(&part).unwrap();
    let mut job = intuicam_project::Job::from_project(
        intuicam_project::Project::from_json(&project_json).unwrap(),
    );
    let notes = job.analysis().unwrap().warnings.clone();
    let multi = job
        .multi_setup_plan(intuicam_project::MultiSetupOptions {
            strategy: intuicam_project::SetupStrategy::Auto,
            ..Default::default()
        })
        .unwrap();
    let s2 = multi.op2.as_ref().unwrap();
    let (prog1, _) = intuicam_project::post_setup(&multi, 1, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let (prog2, _) = intuicam_project::post_setup(&multi, 2, &job.settings, &notes)
        .unwrap()
        .unwrap();
    let kin = intuicam_nc::MachineKinematics::MODULATHE_V2_SIM;
    let g54 = intuicam_project::verify::twin_work_zero(&kin, multi.op1.plan.workpiece.chuck_face);
    let g55 = intuicam_project::verify::twin_work_zero(&kin, s2.plan.workpiece.chuck_face);

    let traces_dir = out_dir("multi_showcase_traces");
    let tr1 = traces_dir.join("op1.csv");
    let tr2 = traces_dir.join("op2.csv");
    let tr2_bad = traces_dir.join("op2_bad.csv");
    std::fs::write(&tr1, synthetic_trace(&prog1, g54)).unwrap();
    std::fs::write(&tr2, synthetic_trace(&prog2, g55)).unwrap();
    std::fs::write(
        &tr2_bad,
        synthetic_trace(&prog2, Zr::new(g55.z - 0.5, g55.r)),
    )
    .unwrap();

    // 2. Clean Op1 + Op2 traces -> exit 0 (with twin meshes) and report.json / report.md.
    let (code_ok, r_ok) = verify(
        "multi_showcase_ok",
        &part,
        &[
            "--multi-setup",
            "auto",
            "--trace",
            tr1.to_str().unwrap(),
            "--trace-op2",
            tr2.to_str().unwrap(),
        ],
    );
    assert!(critical(&r_ok).is_empty(), "{:#?}", critical(&r_ok));
    assert_eq!(r_ok["setups"], 2);
    if sim().is_some() {
        assert!(
            r_ok["verdict"] == "proven" || r_ok["verdict"] == "proven_with_findings",
            "{}",
            r_ok["verdict"]
        );
        assert_eq!(code_ok, 0);
    } else {
        assert_eq!(r_ok["verdict"], "not_verified");
        assert_eq!(code_ok, 3);
    }
    let out_ok = out_dir("multi_showcase_ok");
    assert!(out_ok.join("report.json").exists());
    let md_ok = std::fs::read_to_string(out_ok.join("report.md")).unwrap();
    assert!(md_ok.contains("G54") && md_ok.contains("G55"), "{md_ok}");

    // 3. Sabotaged Op2 trace -> exit 4 (refused) with setup == 2 finding and render.
    let (code_bad, r_bad) = verify(
        "multi_showcase_bad",
        &part,
        &[
            "--multi-setup",
            "auto",
            "--trace",
            tr1.to_str().unwrap(),
            "--trace-op2",
            tr2_bad.to_str().unwrap(),
        ],
    );
    assert_eq!(code_bad, 4);
    assert_eq!(r_bad["verdict"], "refused");
    assert!(
        critical(&r_bad)
            .iter()
            .any(|f| f["setup"] == 2 && f["stage"] == "part" && f["kind"] == "face"),
        "{:#?}",
        critical(&r_bad)
    );
    let md_bad = std::fs::read_to_string(out_dir("multi_showcase_bad").join("report.md")).unwrap();
    assert!(md_bad.contains("setup 2"), "{md_bad}");
    let has_op2_svg = std::fs::read_dir(out_dir("multi_showcase_bad").join("renders"))
        .unwrap()
        .flatten()
        .any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.contains("op2-") && e.path().extension().is_some_and(|x| x == "svg")
        });
    assert!(has_op2_svg, "expected op2 SVG render");
}

// Reference: live LinuxCNC multi-setup run of showcase_shaft using runner/run_sim.py --g55-x /
// --g55-z (niklasdathe/linuxcnc-lathe-sim#30); gated on both live() and run_sim.py supporting
// --g55-x so older pinned CI checkouts skip cleanly.
#[test]
fn showcase_shaft_multi_setup_is_proven_live() {
    let Some((lcnc, sim)) = live() else {
        eprintln!("skipped live multi-setup verify: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    if !sim_supports_g55(&sim) {
        eprintln!(
            "skipped live multi-setup verify: {}/runner/run_sim.py lacks --g55-x",
            sim.display()
        );
        return;
    }
    let _one = LIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let part = root().join("assets/models/showcase_shaft.intuicam");
    let out = out_dir("live_showcase_shaft");
    let o = Command::new(env!("CARGO_BIN_EXE_intuicam"))
        .arg("verify")
        .arg(&part)
        .args(["--multi-setup", "auto"])
        .arg("--linuxcnc")
        .arg(&lcnc)
        .arg("--lathe-sim")
        .arg(&sim)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    eprintln!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let r: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert!(critical(&r).is_empty(), "{:#?}", critical(&r));
    assert!(
        r["verdict"] == "proven" || r["verdict"] == "proven_with_findings",
        "{}",
        r["verdict"]
    );
    assert_eq!(r["setups"], 2);
    assert!(out.join("trace.csv").exists());
    assert!(out.join("trace_op2.csv").exists());
}
