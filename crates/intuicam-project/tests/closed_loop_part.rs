//! Closed-loop phase C4 (docs/plans/closed-loop-verification.md): the part cut from a
//! LinuxCNC run compared with the exact B-rep and the PMI of the STEP file it was planned
//! from.
//!
//! The parts are Open CASCADE-written AP242 files under `tests/reference/step/` (see its
//! SOURCE.md). The runs are the ModuLathe v2 of `niklasdathe/linuxcnc-lathe-sim` with the
//! C3 setup (plan chuck face on the twin's jaw face, `X0` on the axis). Live tests need
//! `LINUXCNC_DIR` and `LINUXCNC_LATHE_SIM_DIR` and skip without them; the recorded runs
//! under `tests/reference/closed_loop/c4_*` replay on every push. Set
//! `INTUICAM_KEEP_C4_TRACES=<dir>` on the live test to record them again.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_cam::{
    face_deviations, Decision, DeviationOptions, DeviationReport, DimensionOptions,
    DimensionalReport, FitRequest, Plan,
};
use intuicam_geom::exact::ExactSection;
use intuicam_geom::lathe::Zr;
use intuicam_nc::{read, Dialect, MachineKinematics, MachineTrace, ToolTableEntry};
use intuicam_project::{Job, Settings};

/// `X` offsets (radius, mm) the collar shaft is run with: the setup error of a wrong `G54 X`
/// (decision zones below).
const COLLAR_SHIFTS: [f64; 4] = [0.0, 0.002, 0.010, -0.005];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A job for a reference STEP file on the default machine (ModuLathe v2), with the ISO 286
/// classes its PMI gives on the faces it links them to (as the CLI does).
fn step_job(file: &str) -> Job {
    let bytes = std::fs::read(root().join("tests/reference/step").join(file)).unwrap();
    let m = intuicam_io::read_model(file, &bytes).expect("read");
    let mut j = Job::new(Settings::default());
    j.set_part_with_faces(file, m.merged(), m.faces.clone());
    let (fits, left_out, _) = FitRequest::from_linked_callouts(&m.callouts, &m.faces);
    assert!(left_out.is_empty(), "{left_out:?}");
    j.settings.fits = fits;
    j.set_callouts(m.callouts);
    j
}

/// The C3 setup: plan chuck face on the twin's jaw face, work `X0` on the axis.
fn twin_g54(p: &Plan) -> Zr {
    Zr::new(
        MachineKinematics::MODULATHE_V2_SIM.jaw_face_z_mm - p.workpiece.chuck_face,
        0.0,
    )
}

fn tools(prog: &intuicam_post::Program) -> Vec<ToolTableEntry> {
    prog.tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect()
}

/// What C4 finds on one run.
struct C4 {
    material: MultiPolygon<f64>,
    faces: DeviationReport,
    sizes: DimensionalReport,
    section: ExactSection,
    nominal: Vec<Zr>,
    /// The parting web the plan leaves (`partial_parting`): cut `z` and web radius.
    web: Option<(f64, f64)>,
}

/// Expanded uncertainty `U` (ISO 14253-1:2017 §3.13) of a diameter measured on the part cut
/// from a trace: the trace is LinuxCNC's own servo-rate position, so the simulated surface
/// stands off the executed path only by the Douglas–Peucker simplification `s` on each side.
fn trace_uncertainty() -> f64 {
    2.0 * intuicam_nc::trace::TRACE_SIMPLIFY_MM
}

/// Cuts the part from `csv` (a run of `job`'s program at the nominal setup `g54`) and
/// compares it with the B-rep and the PMI.
fn c4(job: &mut Job, csv: &str, g54: Zr) -> C4 {
    let a = job.analysis().unwrap().clone();
    let program = job.program().unwrap().clone();
    let p = job.plan().unwrap().clone();
    let nc = read(&program.text, Dialect::LinuxCnc).unwrap();
    let first_line = i32::try_from(nc.motions.first().unwrap().line).unwrap();
    let trace = MachineTrace::parse(csv).unwrap();
    assert_eq!(
        trace.dropped_samples(),
        0,
        "a run that missed servo periods"
    );
    let (_, material, cuts) =
        intuicam_nc::simulate_trace(&p, &trace, &tools(&program), g54, first_line);
    assert_eq!(cuts.unknown_tool_samples_moving, 0, "{cuts:?}");
    let section = a.exact.clone().expect("exact section");
    let nominal = a.profile.section();
    let faces = face_deviations(&material, &section, &nominal, &DeviationOptions::default());
    let fits: Vec<FitRequest> = job
        .settings
        .fits
        .iter()
        .map(|f| f.resolved(Some(&section)))
        .collect();
    let mut sizes = intuicam_cam::verify_dimensions(
        &material,
        &p.workpiece,
        &a.features,
        &fits,
        &p.thread_zones,
        job.settings.quality,
        DimensionOptions {
            uncertainty_mm: trace_uncertainty(),
            ..DimensionOptions::default()
        },
    );
    intuicam_cam::apply_feed_marks(&mut sizes, &p.operations);
    C4 {
        material,
        faces,
        sizes,
        section,
        nominal,
        web: p
            .partial_parting
            .as_ref()
            .map(|w| (w.cut_z, w.web_diameter / 2.0)),
    }
}

fn print(name: &str, r: &C4) {
    eprintln!("== {name}");
    for f in &r.faces.faces {
        eprintln!(
            "face {:2} {:4} ({:7.3},{:6.3})→({:7.3},{:6.3}) core {:4} [{:+8.4}, {:+8.4}] µm, whole [{:+9.2}, {:+9.2}] µm, beyond search {}",
            f.face_index, f.shape, f.from.z, f.from.r, f.to.z, f.to.r, f.core.stations,
            f.core.min_mm * 1e3, f.core.max_mm * 1e3, f.whole.min_mm * 1e3, f.whole.max_mm * 1e3, f.beyond_search
        );
    }
    for c in &r.sizes.checks {
        eprintln!(
            "{:28} {:?} measured [{:?}, {:?}] zone [{:.4}, {:.4}]",
            c.label,
            c.decision,
            c.measured_min_mm,
            c.measured_max_mm,
            c.zone.lower_limit(),
            c.zone.upper_limit()
        );
    }
}

/// With `INTUICAM_C4_DUMP=<dir>`, writes the cut part's section (rings of `(z, r)`), the
/// nominal section and every station to `<dir>/<name>.json`, for renders and for
/// `tests/reference/closed_loop/c4_occt_volumes.py`.
fn dump(name: &str, r: &C4) {
    let Some(dir) = std::env::var_os("INTUICAM_C4_DUMP") else {
        return;
    };
    let rings: Vec<Vec<Vec<(f64, f64)>>> = r
        .material
        .0
        .iter()
        .map(|p| {
            std::iter::once(p.exterior())
                .chain(p.interiors())
                .map(|l| l.coords().map(|c| (c.x, c.y)).collect())
                .collect()
        })
        .collect();
    let j = serde_json::json!({
        "polygons": rings,
        "nominal": r.nominal.iter().map(|p| (p.z, p.r)).collect::<Vec<_>>(),
        "stations": r.faces.stations,
        "faces": r.faces.faces,
        "sizes": r.sizes,
        "pappus_mm3": volume(&r.material),
    });
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        PathBuf::from(dir).join(format!("{name}.json")),
        j.to_string(),
    )
    .unwrap();
}

// Reference: Open CASCADE 8.0.1.1 (cadquery-ocp), `BRepPrimAPI_MakeRevol` of the same cut
// section and `BRepGProp::VolumeProperties` (tests/reference/closed_loop/c4_occt_volumes.json,
// made offline by c4_occt_volumes.py from the INTUICAM_C4_DUMP of these recorded runs).
// The plan's C2/C4 bound is 0.01 %. Open CASCADE builds a section edge that runs within a
// fraction of a µm of parallel to the axis as an exact cylinder at one radius, so its
// volume of the h6 journals (tapered by 0.35 µm over 20 mm in the cut) differs from the
// polygon's exact Pappus volume by about 1e-5 relative.
fn occt_volume_check(name: &str, r: &C4) {
    let j: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/reference/closed_loop/c4_occt_volumes.json"))
            .unwrap(),
    )
    .unwrap();
    let occt = j["volumes_mm3"][name]
        .as_f64()
        .expect("Open CASCADE volume of the run");
    let got = volume(&r.material);
    eprintln!(
        "{name}: Pappus {got:.4} mm³, Open CASCADE {occt:.4} mm³ ({:+.2e})",
        (got - occt) / occt
    );
    assert!((got - occt).abs() <= 1e-4 * occt, "{got} vs {occt}");
}

fn gunzip(path: &Path) -> String {
    let mut s = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).expect("recorded trace"))
        .read_to_string(&mut s)
        .unwrap();
    s
}

/// A program's words without its comments: what LinuxCNC executes. The header's notes may
/// change wording without changing the run.
fn words(program: &str) -> Vec<String> {
    program
        .lines()
        .map(|l| {
            let mut out = String::new();
            let mut depth = 0;
            for c in l.chars() {
                match c {
                    '(' => depth += 1,
                    ')' if depth > 0 => depth -= 1,
                    _ if depth == 0 => out.push(c),
                    _ => {}
                }
            }
            out.trim().to_string()
        })
        .filter(|l| !l.is_empty())
        .collect()
}

fn recorded(name: &str) -> (String, String) {
    let dir = root().join("tests/reference/closed_loop");
    (
        gunzip(&dir.join(format!("{name}.csv.gz"))),
        std::fs::read_to_string(dir.join(format!("{name}.ngc"))).unwrap(),
    )
}

// ---------------------------------------------------------------------------------------
// live runs
// ---------------------------------------------------------------------------------------

fn live_env() -> Option<(PathBuf, PathBuf)> {
    let l = PathBuf::from(std::env::var_os("LINUXCNC_DIR")?);
    let s = PathBuf::from(std::env::var_os("LINUXCNC_LATHE_SIM_DIR")?);
    assert!(l.join("scripts/linuxcnc").exists(), "LINUXCNC_DIR={l:?}");
    assert!(
        s.join("runner/run_sim.py").exists(),
        "LINUXCNC_LATHE_SIM_DIR={s:?}"
    );
    Some((l, s))
}

/// One LinuxCNC at a time: two instances share its real-time shared memory, and the second
/// fails with "Error buffer invalid".
static SIM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One headless run of `prog` on the sim's ModuLathe v2 with `G54 = g54` (X as a radius),
/// recorded at the servo rate; the trace CSV.
fn run_live(lcnc: &Path, sim: &Path, prog: &intuicam_post::Program, g54: Zr) -> String {
    let _guard = SIM_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let index: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(sim.join("machines.json")).unwrap()).unwrap();
    let ini = sim.join(index["machines"]["modulathe-v2"]["ini"].as_str().unwrap());
    let dir = std::env::temp_dir().join(format!("intuicam-c4-{}", std::process::id()));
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
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "run_sim.py ({e}): {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    assert!(
        json["ok"].as_bool() == Some(true) && json["errors"].as_array().is_none_or(Vec::is_empty),
        "{json}"
    );
    let text = std::fs::read_to_string(&csv).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    text
}

fn keep(name: &str, csv: &str, prog: &str) {
    let Some(dir) = std::env::var_os("INTUICAM_KEEP_C4_TRACES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut gz = flate2::write::GzEncoder::new(
        std::fs::File::create(dir.join(format!("{name}.csv.gz"))).unwrap(),
        flate2::Compression::best(),
    );
    std::io::Write::write_all(&mut gz, csv.as_bytes()).unwrap();
    gz.finish().unwrap();
    std::fs::write(dir.join(format!("{name}.ngc")), prog).unwrap();
}

fn shift_name(dx: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let um = (dx * 1e4).round() as i64;
    format!(
        "c4_collar_shaft_x{}{}",
        if um < 0 { "m" } else { "p" },
        um.abs()
    )
}

#[test]
fn collar_shaft_runs_live() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live C4 runs: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let mut j = step_job("collar_shaft_fits_occt.step");
    let prog = j.program().unwrap().clone();
    let g54 = twin_g54(j.plan().unwrap());
    let mut runs = Vec::new();
    for dx in COLLAR_SHIFTS {
        let csv = run_live(&lcnc, &sim, &prog, Zr::new(g54.z, g54.r + dx));
        keep(&shift_name(dx), &csv, &prog.text);
        runs.push((dx, c4(&mut j, &csv, g54)));
    }
    collar_gate(&runs);
}

#[test]
fn fillet_head_runs_live() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live C4 runs: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let mut j = step_job("fillet_head_occt.step");
    let prog = j.program().unwrap().clone();
    let g54 = twin_g54(j.plan().unwrap());
    let csv = run_live(&lcnc, &sim, &prog, g54);
    keep("c4_fillet_head", &csv, &prog.text);
    let r = c4(&mut j, &csv, g54);
    fillet_gate(&r);
}

// Issue #552: parting off as a program of its own. The turning program and the parting
// program, run one after the other on LinuxCNC, cut the same part as the one program.
// Reference: LinuxCNC's servo-rate positions of both ways (output only). Each run stands
// off its program by at most the path tolerance and the trace's simplification, so the two
// parts may differ by twice that anywhere on the surface.
#[test]
fn parting_off_on_its_own_cuts_the_same_part_live() {
    let Some((lcnc, sim)) = live_env() else {
        eprintln!("skipped live C4 runs: set LINUXCNC_DIR and LINUXCNC_LATHE_SIM_DIR");
        return;
    };
    let mut j = step_job("collar_shaft_fits_occt.step");
    j.settings.part_off_separately = true;
    let plan = j.plan().unwrap().clone();
    let g54 = twin_g54(&plan);
    let cut = |plan: &Plan, prog: &intuicam_post::Program| {
        let trace = MachineTrace::parse(&run_live(&lcnc, &sim, prog, g54)).unwrap();
        let nc = read(&prog.text, Dialect::LinuxCnc).unwrap();
        let first = i32::try_from(nc.motions.first().unwrap().line).unwrap();
        let (v, left, cuts) = intuicam_nc::simulate_trace(plan, &trace, &tools(prog), g54, first);
        assert_eq!(cuts.unknown_tool_samples_moving, 0, "{cuts:?}");
        assert!(v.gouge_depth < 0.005, "{v:?}");
        left
    };
    let whole = cut(&plan, &j.program().unwrap().clone());

    let steps = j.step_programs().unwrap();
    let on_bar = cut(&steps[0].plan, &steps[0].program);
    let mut second = steps[1].plan.clone();
    second.workpiece.initial_stock =
        Some(intuicam_cam::multi_setup::multipolygon_to_rings(&on_bar));
    let parted = cut(&second, &steps[1].program);

    let off = 2.0 * (intuicam_post::LINUXCNC_PATH_TOLERANCE_MM * 2f64.sqrt() + trace_uncertainty());
    for (a, b) in [(&whole, &parted), (&parted, &whole)] {
        let thick = intuicam_cam::simulate::depth_into(&a.difference(b), b);
        eprintln!("the parts differ by up to {thick:.5} mm (limit {off:.5})");
        assert!(thick <= off, "{thick} mm");
    }
    let (one, two) = (volume(&whole), volume(&parted));
    eprintln!("left standing: {one:.3} mm³ and {two:.3} mm³");
    // the web under the groove is there after both, the bar is whole before it
    assert!(volume(&on_bar) > one + 1.0);
}

// ---------------------------------------------------------------------------------------
// recorded runs
// ---------------------------------------------------------------------------------------

#[test]
fn collar_shaft_recorded_runs() {
    let mut j = step_job("collar_shaft_fits_occt.step");
    let g54 = twin_g54(j.plan().unwrap());
    let mut runs = Vec::new();
    for dx in COLLAR_SHIFTS {
        let (csv, ngc) = recorded(&shift_name(dx));
        assert_eq!(
            words(&ngc),
            words(&j.program().unwrap().text),
            "the recorded program is the one posted today"
        );
        let r = c4(&mut j, &csv, g54);
        dump(&shift_name(dx), &r);
        occt_volume_check(&shift_name(dx), &r);
        runs.push((dx, r));
    }
    collar_gate(&runs);
}

#[test]
fn fillet_head_recorded_run() {
    let mut j = step_job("fillet_head_occt.step");
    let g54 = twin_g54(j.plan().unwrap());
    let (csv, ngc) = recorded("c4_fillet_head");
    assert_eq!(
        words(&ngc),
        words(&j.program().unwrap().text),
        "the recorded program is the one posted today"
    );
    let r = c4(&mut j, &csv, g54);
    dump("c4_fillet_head", &r);
    occt_volume_check("c4_fillet_head", &r);
    fillet_gate(&r);
}

// ---------------------------------------------------------------------------------------
// gates
// ---------------------------------------------------------------------------------------

/// The collar shaft's `h6` journals: `(lsl, usl)` of Ø20 h6.
// Reference: ISO 286-2:2010 Table 6 (h), Table 1 IT6 over 18 up to 30 mm = 13 µm:
// Ø20 h6 = 20 −0.013 / 0.
const H6_20: (f64, f64) = (19.987, 20.0);

// C4 gate, deliberate errors with closed-form outcomes (plan §C4): the collar shaft run with
// its work offset off by `dx` on the radius. The diameter LinuxCNC cuts grows by exactly 2·dx
// (closed form), and the ISO 14253-1:2017 §5 decision on Ø20 h6 (ISO 286-2) moves from
// conformance (dx = 0, the surface centred in the zone) through the uncertainty zone
// (+2 µm: the feed marks' crests, a third of the zone above their valleys, reach
// 19.9957 + 0.004 = 19.9997, within USL ± U) to non-conformance (+10 µm over USL, −5 µm under LSL).
fn collar_gate(runs: &[(f64, C4)]) {
    let u = trace_uncertainty();
    let h6 = |r: &C4| -> Vec<(f64, f64, Decision)> {
        r.sizes
            .checks
            .iter()
            .filter(|c| c.label.contains("h6"))
            .map(|c| {
                (
                    c.measured_min_mm.unwrap(),
                    c.measured_max_mm.unwrap(),
                    c.decision,
                )
            })
            .collect()
    };
    for (dx, r) in runs {
        print(&format!("collar shaft, G54 X {dx:+.4}"), r);
    }
    let (dx0, base) = &runs[0];
    assert_eq!(*dx0, 0.0);
    let base_h6 = h6(base);
    assert_eq!(base_h6.len(), 2, "both Ø20 h6 journals measured");
    // nominal run: mid-zone aim within the post's word rounding and the uncertainty
    let mid = 0.5 * (H6_20.0 + H6_20.1);
    for &(lo, hi, d) in &base_h6 {
        assert!((0.5 * (lo + hi) - mid).abs() <= 0.001 + u, "{lo} {hi}");
        assert_eq!(d, Decision::Conform);
    }
    // per face: the h6 journals' cores (the tool path's valleys) stand off nominal by the
    // mid-zone aim less half the feed marks, a sixth of the zone on the diameter (#448)
    for f in base
        .faces
        .faces
        .iter()
        .filter(|f| f.core.stations > 0 && f.shape == "line")
    {
        if (f.from.r - 10.0).abs() < 1e-6 && (f.to.r - 10.0).abs() < 1e-6 {
            let want = (mid - (H6_20.1 - H6_20.0) / 6.0 - 20.0) / 2.0;
            assert!(
                (f.core.min_mm - want).abs() <= 0.0005 + u
                    && (f.core.max_mm - want).abs() <= 0.0005 + u,
                "face {} core {:?} vs {want}",
                f.face_index,
                f.core
            );
        }
    }
    let want = [
        Decision::Conform,
        Decision::Indeterminate,
        Decision::NonConform,
        Decision::NonConform,
    ];
    for ((dx, r), want) in runs.iter().zip(want) {
        for (&(lo, hi, d), &(lo0, hi0, _)) in h6(r).iter().zip(&base_h6) {
            assert!(
                (lo - lo0 - 2.0 * dx).abs() <= u && (hi - hi0 - 2.0 * dx).abs() <= u,
                "G54 X {dx:+}: Ø[{lo}, {hi}] vs Ø[{lo0}, {hi0}] + 2·{dx}"
            );
            assert_eq!(d, want, "G54 X {dx:+}: Ø[{lo}, {hi}]");
        }
    }
    // the Ø12 H7 bore is not drilled with the default tools (the plan says so): the model
    // comparison finds it unmachined too, not conforming
    let bore = base
        .sizes
        .checks
        .iter()
        .find(|c| c.label.contains("H7"))
        .unwrap();
    assert_ne!(bore.decision, Decision::Conform);
    let bore_face = base
        .faces
        .faces
        .iter()
        .find(|f| (f.from.r - 6.0).abs() < 1e-6 && (f.to.r - 6.0).abs() < 1e-6)
        .unwrap();
    assert_eq!(bore_face.whole.stations, 0, "{bore_face:?}");
}

// C4 gate on the R2 fillet (carried from C2). Reference: closed form of the fillet's solid,
// z ∈ [−2, 0] under r(z) = 8 + √(4 − (z + 2)²) (Open CASCADE section of fillet_head_occt.step,
// circle centre (−2, 8) R2): V = π·∫₀² (8 + √(4 − u²))² du = π·(136 + 16π − 8/3). The cut
// part may stand off it by the post's deviation (arc tolerance + rounding), the program's
// G64 P blend and the simplification s, each over the fillet's lateral area.
fn fillet_gate(r: &C4) {
    print("fillet head", r);
    let opts = intuicam_post::PostOptions::default();
    let bound = opts.deviation() + 0.001 + intuicam_nc::trace::TRACE_SIMPLIFY_MM;
    for f in r.faces.faces.iter().filter(|f| f.core.stations > 0) {
        if let Some((z, web)) = r
            .web
            .filter(|(z, _)| (f.from.z - z).abs() < 1e-6 && (f.to.z - z).abs() < 1e-6)
        {
            // the parted face: the plan leaves a web of radius `web` to be cut off by hand
            // (its incomplete finding), and the blade's corner rounds the web's root
            let opts = DeviationOptions::default();
            for s in r
                .faces
                .stations
                .iter()
                .filter(|s| s.face_index == f.face_index)
            {
                if s.at.r > web + opts.corner_zone_mm {
                    let d = s.deviation_mm.expect("measured");
                    assert!(d.abs() <= bound, "parted face at r {}: {d}", s.at.r);
                } else if s.at.r < web {
                    assert!(
                        s.deviation_mm.is_none_or(|d| d > 0.0),
                        "the web is material left: {s:?}"
                    );
                }
            }
            eprintln!(
                "face {}: parted at z {z}, web r {web} left as planned",
                f.face_index
            );
            continue;
        }
        assert!(
            f.core.min_mm >= -bound && f.core.max_mm <= bound,
            "face {} core {:?} beyond ±{bound}",
            f.face_index,
            f.core
        );
    }
    let fillet = r
        .faces
        .faces
        .iter()
        .find(|f| f.shape == "arc")
        .expect("fillet face");
    assert!(
        fillet.whole.min_mm >= -bound && fillet.whole.max_mm <= bound,
        "{fillet:?}"
    );
    let pi = std::f64::consts::PI;
    let want = pi * (136.0 + 16.0 * pi - 8.0 / 3.0);
    // the fillet head may be set up either way round
    let front_at_zero = r
        .nominal
        .iter()
        .any(|p| p.z.abs() < 1e-9 && (p.r - 8.0).abs() < 1e-9);
    let (z0, z1) = if front_at_zero {
        (-2.0, 0.0)
    } else {
        (-20.0, -18.0)
    };
    let got = volume(&window(&r.material, z0, z1, 12.0));
    let lateral = fillet.area_mm2;
    eprintln!(
        "fillet solid z {z0}..{z1}: {got:.4} mm³, closed form {want:.4} mm³, bound {:.4}",
        lateral * bound
    );
    assert!((got - want).abs() <= lateral * bound, "{got} vs {want}");
    let _ = &r.section;
}

fn window(m: &MultiPolygon<f64>, z0: f64, z1: f64, r: f64) -> MultiPolygon<f64> {
    let rect = geo::Rect::new(geo::coord! {x: z0, y: 0.0}, geo::coord! {x: z1, y: r});
    m.intersection(&MultiPolygon(vec![rect.to_polygon()]))
}

/// Pappus: `2π · r̄ · A`.
fn volume(m: &MultiPolygon<f64>) -> f64 {
    use geo::Centroid;
    let a = m.unsigned_area();
    if a == 0.0 {
        return 0.0;
    }
    std::f64::consts::TAU * m.centroid().map_or(0.0, |c| c.y()) * a
}
