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
    std::env::var_os("LINUXCNC_LATHE_SIM_DIR")
        .map(PathBuf::from)
        .filter(|p| p.join("vismach/models/modulathe_v2").is_dir())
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

/// Runs `intuicam verify` and reads its report: (exit code, report.json).
fn verify(name: &str, part: &Path, extra: &[&str]) -> (i32, Value) {
    let out = out_dir(name);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_intuicam"));
    cmd.arg("verify")
        .arg(part)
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
// 2·dx larger than the nominal run, which the post aims at mid-zone (19.9935): dx = 0
// conforms, +3.5 µm (20.0005 at most, within USL + U) is in the uncertainty zone, +10 µm
// (20.0135) and −5 µm (19.9835) are proved out of tolerance. The command must refuse the
// last two for the h6 journals, at a program line that cuts Ø20, and pass the first two
// with findings only: the plan's own (bore not drilled, part parted partway), which its
// own simulation reports too, and for +3.5 µm the uncertainty-zone decision.
#[test]
fn collar_shaft_setup_errors_are_refused_through_the_cli() {
    let part = root().join("tests/reference/step/collar_shaft_fits_occt.step");
    let have_meshes = sim().is_some();
    for (name, refused) in [
        ("c4_collar_shaft_xp0", false),
        ("c4_collar_shaft_xp35", false),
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
                if name.ends_with("xp35") { 2 } else { 0 },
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
