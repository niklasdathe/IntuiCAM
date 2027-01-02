//! Closed-loop phases C2 and C4 on bench parts run on the ModuLathe v2 in LinuxCNC
//! (docs/plans/closed-loop-verification.md): each released case of the bench corpus,
//! planned for the ModuLathe with its Paulimot set, is posted, run headless in the
//! `niklasdathe/linuxcnc-lathe-sim` ModuLathe v2 and cut from the recorded trace.
//!
//! Reference: two independent implementations of the same program, IntuiCAM's readback
//! (`intuicam_nc::check`, its own G-code reader and exact 2D removal) and LinuxCNC's
//! interpreter and trajectory planner (the servo-rate trace). Per case:
//!
//! - C2: the two final sections differ by at most `(P + s)·L`, the program's `G64 P`
//!   blend plus the trace simplification over the feed length;
//! - C4: every face of the part deviates from the model by the same amount in both,
//!   within `P + s`, and every ISO 286 / ISO 2768 size gets the same ISO 14253-1
//!   decision.
//!
//! Needs `LINUXCNC_DIR` and `LINUXCNC_LATHE_SIM_DIR` (ignored by default). Seeds:
//! `INTUICAM_C4_BENCH_SEEDS` (default `0..12` of the `paulimot-ci` generator).

use std::path::{Path, PathBuf};
use std::process::Command;

use geo::{Area, BooleanOps};
use intuicam_bench::case::{run_case, CaseOptions};
use intuicam_bench::corpus::Corpus;
use intuicam_cam::{face_deviations, polygon_section, DeviationOptions, DimensionOptions};
use intuicam_geom::lathe::Zr;
use intuicam_nc::{read, Dialect, MachineKinematics, MachineTrace, ToolTableEntry};
use intuicam_post::{post, Dialect as PostDialect, PostOptions};

fn live_env() -> (PathBuf, PathBuf) {
    let l = PathBuf::from(std::env::var_os("LINUXCNC_DIR").expect("set LINUXCNC_DIR"));
    let s = std::env::var_os("LINUXCNC_LATHE_SIM_DIR").expect("set LINUXCNC_LATHE_SIM_DIR");
    let s = PathBuf::from(s);
    assert!(l.join("scripts/linuxcnc").exists(), "LINUXCNC_DIR={l:?}");
    assert!(
        s.join("runner/run_sim.py").exists(),
        "LINUXCNC_LATHE_SIM_DIR={s:?}"
    );
    (l, s)
}

/// One headless run on the sim's ModuLathe v2; `None` with LinuxCNC's errors when the run
/// did not finish.
fn run_live(
    lcnc: &Path,
    sim: &Path,
    prog: &intuicam_post::Program,
    g54: Zr,
) -> Result<String, String> {
    let index: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sim.join("machines.json")).unwrap()).unwrap();
    let ini = sim.join(index["machines"]["modulathe-v2"]["ini"].as_str().unwrap());
    let dir = std::env::temp_dir().join(format!("intuicam-c4-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (ngc, tbl, csv) = (
        dir.join("prog.ngc"),
        dir.join("tool.tbl"),
        dir.join("trace.csv"),
    );
    std::fs::write(&ngc, &prog.text).unwrap();
    std::fs::write(&tbl, prog.linuxcnc_tool_table()).unwrap();
    let out = Command::new("python3")
        .arg(sim.join("runner/run_sim.py"))
        .args(["--linuxcnc-dir".as_ref(), lcnc.as_os_str()])
        .args(["--ini".as_ref(), ini.as_os_str()])
        .args(["--ngc".as_ref(), ngc.as_os_str()])
        .args(["--tool-table".as_ref(), tbl.as_os_str()])
        .args([
            "--g54-x",
            &format!("{:.6}", g54.r),
            "--g54-z",
            &format!("{:.6}", g54.z),
        ])
        .args(["--feed-override", "100", "--timeout", "600"])
        .args(["--trace".as_ref(), csv.as_os_str()])
        .output()
        .expect("run_sim.py");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| {
        format!(
            "run_sim.py ({e}): {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })?;
    let res = if json["ok"].as_bool() == Some(true)
        && json["errors"].as_array().is_none_or(Vec::is_empty)
    {
        Ok(std::fs::read_to_string(&csv).unwrap())
    } else {
        Err(json.to_string())
    };
    let _ = std::fs::remove_dir_all(&dir);
    res
}

fn seeds() -> Vec<u64> {
    let text = std::env::var("INTUICAM_C4_BENCH_SEEDS").unwrap_or_else(|_| "0..12".into());
    if let Some((a, b)) = text.split_once("..") {
        (a.parse().unwrap()..b.parse().unwrap()).collect()
    } else {
        text.split(',').map(|s| s.trim().parse().unwrap()).collect()
    }
}

#[test]
#[ignore = "needs LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR"]
fn bench_parts_cut_in_linuxcnc_match_the_readback_face_by_face() {
    let (lcnc, sim) = live_env();
    let corpus = Corpus::builtin();
    let opts = CaseOptions {
        machine: "modulathe-v2".into(),
        ..corpus.profile("paulimot-ci").unwrap().case_options()
    };
    let machine = intuicam_tooling::MachineProfile::modulathe_v2();
    let s = intuicam_nc::trace::TRACE_SIMPLIFY_MM;
    let (mut ran, mut skipped, mut failures) = (0, Vec::new(), Vec::new());
    for seed in seeds() {
        let run = run_case(seed, &opts);
        let (Some(plan), Some(analysis)) = (run.plan.as_ref(), run.analysis.as_ref()) else {
            skipped.push(format!("seed {seed}: no plan"));
            continue;
        };
        if !run
            .readbacks
            .iter()
            .any(|r| r.dialect.contains("linuxcnc") && r.released)
        {
            skipped.push(format!("seed {seed}: the program is not released"));
            continue;
        }
        let prog = post(
            plan,
            &machine,
            PostDialect::LinuxCnc,
            &PostOptions::default(),
        );
        let tools: Vec<ToolTableEntry> = prog
            .tools
            .iter()
            .map(|t| ToolTableEntry {
                number: t.number,
                nose_radius: t.nose_radius,
                orientation: t.orientation,
            })
            .collect();
        let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
        let p_tol = nc.path_tolerance_mm.expect("the post sets G64 P");
        let readback =
            intuicam_nc::check(plan, &prog.text, Dialect::LinuxCnc, &machine, &tools, 0.0);
        let rb_left = readback.material.clone().expect("readback material");
        let g54 = Zr::new(
            MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm - plan.workpiece.chuck_face,
            0.0,
        );
        let csv = match run_live(&lcnc, &sim, &prog, g54) {
            Ok(c) => c,
            Err(e) => {
                failures.push(format!("seed {seed}: LinuxCNC run failed: {e}"));
                continue;
            }
        };
        ran += 1;
        let trace = MachineTrace::parse(&csv).unwrap();
        let first_line = i32::try_from(nc.motions.first().unwrap().line).unwrap();
        let (_, left, cuts) = intuicam_nc::simulate_trace(plan, &trace, &tools, g54, first_line);
        let mut fail = |m: String| failures.push(format!("seed {seed}: {m}"));
        if trace.dropped_samples() != 0 {
            fail(format!("{} dropped servo samples", trace.dropped_samples()));
        }
        // C2: trace vs readback
        let feed_len: f64 = cuts
            .cuts
            .iter()
            .flat_map(|c| {
                c.path
                    .segments()
                    .filter(|(_, m)| m.kind.cuts())
                    .map(|(a, m)| a.distance(m.to))
            })
            .sum();
        let diff = left.xor(&rb_left).unsigned_area();
        let bound = (p_tol + s) * feed_len;
        if diff > bound {
            fail(format!(
                "trace vs readback {diff:.5} mm² > (P + s)·L = {bound:.5} mm²"
            ));
        }
        // C4: faces, against the analysed section (the mesh's profile the plan aims at)
        let nominal = analysis.profile.section();
        let sec = polygon_section(&nominal);
        let dopt = DeviationOptions::default();
        let (dt, dr) = (
            face_deviations(&left, &sec, &nominal, &dopt),
            face_deviations(&rb_left, &sec, &nominal, &dopt),
        );
        // Station by station, away from the face ends (corner zone) and from the parting web
        // the plan leaves (partial parting): there the simulated surface runs almost along
        // the nominal normal, so a sub-µm difference in plunge depth reads as tens of µm.
        let tol = p_tol + s + 1e-6;
        let web = plan
            .partial_parting
            .as_ref()
            .map(|w| (w.cut_z, w.web_diameter / 2.0));
        // The bound P + s holds normal to the cut surfaces; a station measures along the
        // nominal normal, which crosses a cut surface tilted by θ (a thread flank, a plunge
        // side) over (P + s)/cos θ (closed form: a band of normal width w met at θ). tan θ
        // is the slope of the readback's deviation along the face (neighbour stations),
        // so the station's bound is tol·√(1 + slope²) (issue #311).
        let slope = |k: usize| -> f64 {
            let st = &dr.stations;
            let d = |i: usize| st[i].deviation_mm;
            let mut m = 0.0f64;
            for j in [k.wrapping_sub(1), k + 1] {
                if j < st.len() && st[j].face_index == st[k].face_index {
                    if let (Some(x), Some(y)) = (d(j), d(k)) {
                        let ds = st[j].at.distance(st[k].at);
                        if ds > 0.0 {
                            m = m.max((x - y).abs() / ds);
                        }
                    }
                }
            }
            m
        };
        let mut worst = 0.0f64;
        let mut compared = 0usize;
        for (k, (a, b)) in dt.stations.iter().zip(&dr.stations).enumerate() {
            assert_eq!((a.face_index, a.at), (b.face_index, b.at));
            let f = dt.face(a.face_index).unwrap();
            let end = a.at.distance(f.from).min(a.at.distance(f.to));
            let at_web = web.is_some_and(|(z, r)| {
                (a.at.z - z).abs() < 1e-3 && a.at.r < r + dopt.corner_zone_mm
            });
            if end < dopt.corner_zone_mm || at_web {
                continue;
            }
            match (a.deviation_mm, b.deviation_mm) {
                (Some(x), Some(y)) => {
                    compared += 1;
                    worst = worst.max((x - y).abs());
                    let tol = tol * slope(k).hypot(1.0);
                    if (x - y).abs() > tol {
                        fail(format!(
                            "face {} at ({:.3}, {:.3}): trace {x:.5} vs readback {y:.5} mm",
                            a.face_index, a.at.z, a.at.r
                        ));
                    }
                }
                (None, None) => {}
                (x, y) => fail(format!(
                    "face {} at ({:.3}, {:.3}): trace {x:?} vs readback {y:?}",
                    a.face_index, a.at.z, a.at.r
                )),
            }
        }
        // C4: sizes
        let u = 2.0 * s;
        let sizes = |m: &geo::MultiPolygon<f64>| {
            intuicam_cam::verify_dimensions(
                m,
                &plan.workpiece,
                &analysis.features,
                &[],
                &plan.thread_zones,
                intuicam_tooling::Quality::default(),
                DimensionOptions {
                    uncertainty_mm: u,
                    ..DimensionOptions::default()
                },
            )
        };
        let (st, sr) = (sizes(&left), sizes(&rb_left));
        for (ct, cr) in st.checks.iter().zip(&sr.checks) {
            if ct.decision != cr.decision {
                fail(format!(
                    "{}: {:?} from the trace, {:?} from the readback",
                    ct.label, ct.decision, cr.decision
                ));
            }
        }
        eprintln!(
            "seed {seed}: {} | {} cuts, trace vs readback {diff:.5} mm² (bound {bound:.5}), faces {} ({compared} stations, worst difference {:.3} µm), sizes {} ({} conform)",
            run.report.part,
            cuts.cuts.len(),
            dt.faces.len(),
            worst * 1e3,
            st.checks.len(),
            st.checks.iter().filter(|c| c.decision == intuicam_cam::Decision::Conform).count()
        );
    }
    for s in &skipped {
        eprintln!("left out: {s}");
    }
    eprintln!(
        "{ran} runs, {} skipped, {} failures",
        skipped.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(ran > 0, "no case ran");
}
