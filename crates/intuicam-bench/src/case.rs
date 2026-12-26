//! One bench case: a generated part taken through the whole workflow (STEP out, STEP
//! in, analysis, plan, program), every stage compared with the part's ground truth.

use std::f64::consts::PI;

use intuicam_analysis::setup::{reversed_profile, undercut_area};
use intuicam_analysis::PartAnalysis;
use intuicam_cam::Plan;
use intuicam_geom::lathe::{revolved_volume, Zr};
use intuicam_geom::{DMat4, DQuat, DVec3, TriMesh};
use intuicam_project::{Job, Settings};
use intuicam_tooling::ToolLibrary;
use serde::{Deserialize, Serialize};

use crate::check::{hausdorff, match_features, CheckResult, MatchTolerance, Status};
use crate::generate::{generate, GeneratedPart, GeneratorOptions};
use crate::rng::Rng;

/// How the section must come back from STEP and the analysis (mm).
pub const SECTION_TOLERANCE: f64 = 0.01;
/// How close the recovered volume must be to Pappus's (relative).
pub const VOLUME_TOLERANCE: f64 = 1e-4;
/// How far the detected axis may move the part's far end off the true axis (mm).
pub const AXIS_TOLERANCE: f64 = 1e-3;
/// Finished section cut away by feed moves (mm²), as in the planner's own tests.
pub const GOUGE_LIMIT: f64 = 1e-4;
/// Depth (mm) beyond which a cut into the finished section is a gouge: the accuracy of
/// a section read from a mesh (see the `section` check, 10 µm, and the axis, 1 µm).
pub const GOUGE_DEPTH: f64 = 1e-3;
/// Thickness (mm) up to which material that stays is not counted as left: the 10 µm a section
/// read from a mesh is accurate to (the `section` check).
pub const LEFT_DEPTH: f64 = 1e-2;
/// Material hit by rapid moves (mm²), as in the planner's own tests.
pub const RAPID_LIMIT: f64 = 1e-6;

/// What every case is run with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaseOptions {
    /// The parts.
    pub generator: GeneratorOptions,
    /// The tool library's id.
    pub tools: String,
    /// Turn and move half of the parts to a random place before the analysis.
    pub tilt: bool,
    /// The machine profile's id (`MachineProfile::builtin`). The corpus stays on the
    /// generic Fanuc lathe, so that a change of the app's default machine does not
    /// move every case; renders may choose another machine.
    pub machine: String,
}

impl Default for CaseOptions {
    fn default() -> Self {
        Self {
            generator: GeneratorOptions::default(),
            tools: "generic-25mm".into(),
            tilt: true,
            machine: "generic-fanuc".into(),
        }
    }
}

/// What a case found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseReport {
    /// The part's seed.
    pub seed: u64,
    /// One line about the part.
    pub part: String,
    /// `true` when the part was turned and moved before the analysis.
    pub tilted: bool,
    /// The operations planned, in order.
    pub operations: Vec<String>,
    /// Cycle time (s), when a plan was made.
    pub cycle_time_s: Option<f64>,
    /// The surface left on every face and the loads per tool, from the posted program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<crate::process::ProcessReport>,
    /// Every check.
    pub checks: Vec<CheckResult>,
}

impl CaseReport {
    /// `true` when no check failed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.checks.iter().all(|c| c.status != Status::Fail)
    }
}

/// Everything a case produced, for inspection and rendering.
#[derive(Debug, Clone)]
pub struct CaseRun {
    /// The part.
    pub part: GeneratedPart,
    /// The STEP text written for it.
    pub step: Option<String>,
    /// The analysis.
    pub analysis: Option<PartAnalysis>,
    /// The plan.
    pub plan: Option<Plan>,
    /// The posted programs read back, one per dialect.
    pub readbacks: Vec<crate::readback::DialectReadback>,
    /// The checks.
    pub report: CaseReport,
}

pub(crate) fn describe(p: &GeneratedPart) -> String {
    use intuicam_analysis::FeatureKind as K;
    let count = |k| p.features.iter().filter(|f| f.kind == k).count();
    let bore = match (p.inner.is_empty(), p.through_bore) {
        (true, _) => String::new(),
        (false, true) => format!(", through bore Ø{:.1}", 2.0 * p.inner[0].r),
        (false, false) => format!(", blind hole Ø{:.1}", 2.0 * p.inner[0].r),
    };
    let thread = p
        .thread
        .as_ref()
        .map_or(String::new(), |t| format!(", thread {}", t.designation()));
    format!(
        "Ø{:.1} × {:.1}: {} diameters, {} grooves, {} tapers, {} chamfers, {} fillets{bore}{thread}",
        p.max_diameter,
        p.length,
        p.features
            .iter()
            .filter(|f| f.kind == K::Diameter && f.side == intuicam_analysis::features::Side::Outer)
            .count(),
        count(K::Groove),
        count(K::Taper),
        count(K::Chamfer),
        count(K::Round),
    )
}

/// A rigid motion drawn from `seed`: a rotation about a random axis and a shift.
pub(crate) fn random_motion(seed: u64) -> DMat4 {
    let mut rng = Rng::new(seed ^ 0x005E_ED0F_7117);
    let axis = loop {
        let v = DVec3::new(
            rng.range(-1.0, 1.0),
            rng.range(-1.0, 1.0),
            rng.range(-1.0, 1.0),
        );
        if v.length() > 0.1 && v.length() <= 1.0 {
            break v.normalize();
        }
    };
    let angle = rng.range(0.0, 2.0 * PI);
    let shift = DVec3::new(
        rng.range(-100.0, 100.0),
        rng.range(-100.0, 100.0),
        rng.range(-100.0, 100.0),
    );
    DMat4::from_rotation_translation(DQuat::from_axis_angle(axis, angle), shift)
}

/// Area left by a cutter of radius `r` in a corner whose open angle is `beta` (rad):
/// the kite between the corner and the tangent points less the circle's sector,
/// `r² (cot(β/2) − (π − β)/2)`.
#[must_use]
pub fn corner_leftover(r: f64, beta: f64) -> f64 {
    r * r * (1.0 / (beta / 2.0).tan() - (PI - beta) / 2.0)
}

/// The most material a cutter of radius `r` can leave on `section` (CCW, material
/// inside): the closed-form corner area summed over its concave corners.
#[must_use]
pub fn leftover_bound(section: &[Zr], r: f64) -> f64 {
    let n = section.len();
    (0..n)
        .map(|i| {
            let (a, b, c) = (section[(i + n - 1) % n], section[i], section[(i + 1) % n]);
            let (u, v) = ((b - a).normalized(), (c - b).normalized());
            let turn = u.cross(v).atan2(u.dot(v));
            // a right turn on a CCW boundary is a concave corner; the air side opens π − |turn|
            if turn < -1e-9 && b.r > 1e-9 {
                corner_leftover(r, PI - turn.abs())
            } else {
                0.0
            }
        })
        .sum()
}

/// Runs the case of `seed`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn run_case(seed: u64, opts: &CaseOptions) -> CaseRun {
    let part = generate(seed, &opts.generator);
    if part.unmakeable.is_some() {
        return crate::refusal::run(seed, opts, part);
    }
    let tilted = opts.tilt && seed % 2 == 1;
    let mut report = CaseReport {
        seed,
        part: describe(&part),
        tilted,
        operations: Vec::new(),
        cycle_time_s: None,
        process: None,
        checks: Vec::new(),
    };
    let mut run = CaseRun {
        part: part.clone(),
        step: None,
        analysis: None,
        plan: None,
        readbacks: Vec::new(),
        report: report.clone(),
    };
    let finish = |mut run: CaseRun, report: CaseReport| {
        run.report = report;
        run
    };
    let checks = &mut report.checks;
    const CONSTRUCTION: &str = "construction of the generated part (ISO 14649-12 features)";

    // 1. STEP out and back in
    let name = format!("bench-{seed}");
    let step = match intuicam_io::revolved_section_step(&part.section, &name, &part_summary(&part))
    {
        Ok(s) => s,
        Err(e) => {
            checks.push(CheckResult::outcome(
                "step-write",
                "solidcore kernel",
                false,
                e.to_string(),
            ));
            return finish(run, report);
        }
    };
    run.step = Some(step.clone());
    let model = match intuicam_io::read_model(&format!("{name}.step"), step.as_bytes()) {
        Ok(m) => m,
        Err(e) => {
            checks.push(CheckResult::outcome(
                "step-read",
                "ISO 10303-21 file written by solidcore-step",
                false,
                e.to_string(),
            ));
            return finish(run, report);
        }
    };
    checks.push(CheckResult::outcome(
        "step-read",
        "ISO 10303-21 file written by solidcore-step",
        model.bodies.len() == 1 && model.warnings.is_empty(),
        format!(
            "{} bodies, warnings: {:?}",
            model.bodies.len(),
            model.warnings
        ),
    ));
    let mut mesh: TriMesh = model.merged();
    let motion = if tilted {
        random_motion(seed)
    } else {
        DMat4::IDENTITY
    };
    mesh.transform(&motion);

    // 2. analysis
    // The bench is pinned to the generic Fanuc lathe unless the options name another
    // machine, so that a change of the app's default machine does not move every case.
    let mut settings = Settings {
        machine: intuicam_tooling::MachineProfile::builtin()
            .into_iter()
            .find(|m| m.id == opts.machine)
            .unwrap_or_else(intuicam_tooling::MachineProfile::generic_fanuc),
        ..Settings::default()
    };
    match ToolLibrary::builtin_by_id(&opts.tools) {
        Some(lib) => settings.tools = lib,
        None => {
            checks.push(CheckResult::outcome(
                "tools",
                "",
                false,
                format!("unknown tool library {}", opts.tools),
            ));
            return finish(run, report);
        }
    }
    let mut job = Job::new(settings);
    crate::threads::request(&part, &mut job);
    job.settings.fits = crate::fits::choose(&part, opts.generator.fit_probability);
    let thread_requested = !job.settings.threads.is_empty();
    job.set_part(name.clone(), mesh);
    let analysis = match job.analysis() {
        Ok(a) => a.clone(),
        Err(e) => {
            checks.push(CheckResult::outcome(
                "analysis",
                CONSTRUCTION,
                false,
                e.to_string(),
            ));
            return finish(run, report);
        }
    };
    let true_axis = motion.transform_vector3(DVec3::Z);
    let axis_error = analysis
        .axis
        .direction
        .angle_between(true_axis)
        .min(analysis.axis.direction.angle_between(-true_axis));
    checks.push(CheckResult::measured(
        "axis",
        "the revolution axis the part was built about (tilt × part size, mm)",
        axis_error * part.length.max(part.max_diameter),
        AXIS_TOLERANCE,
        format!("{axis_error:.2e} rad"),
    ));
    // the front must be where it was built, unless the part is as good either way round
    let as_built = analysis.setup.frame.z.dot(true_axis) > 0.0;
    let here = undercut_area(&part.outer, part.length);
    let there = undercut_area(&reversed_profile(&part.outer, part.length), part.length);
    let alike = (here - there).abs() <= 0.01 * here.max(there) + 1e-6;
    let truth = match (as_built, alike) {
        (true, _) => Some(part.clone()),
        (false, true) => part.reversed(),
        (false, false) => None,
    };
    checks.push(CheckResult::outcome(
        "orientation",
        "shoulders face the tailstock, so a tool cutting towards the chuck (κr ≤ 95°, ISO 3002-1) reaches them",
        truth.is_some(),
        format!(
            "{}; hidden area {here:.2} mm² as built, {there:.2} mm² reversed",
            analysis.setup.reason
        ),
    ));
    let part = truth.unwrap_or(part);
    let section = analysis.profile.finished_section();
    let h = hausdorff(&section, &part.section, 0.05);
    checks.push(CheckResult::measured(
        "section",
        "the constructed (z, r) section (Hausdorff distance, mm)",
        h,
        SECTION_TOLERANCE,
        String::new(),
    ));
    let v = revolved_volume(&section);
    checks.push(CheckResult::measured(
        "volume",
        "Pappus's second theorem on the constructed section",
        (v - part.volume).abs() / part.volume,
        VOLUME_TOLERANCE,
        format!("{v:.3} mm³ against {:.3} mm³", part.volume),
    ));
    let (missed, extra) = match_features(
        &part.features,
        &analysis.features,
        MatchTolerance {
            position: 0.01,
            size: 0.02,
        },
    );
    let mut detail = String::new();
    for &i in &missed {
        let f = &part.features[i];
        detail += &format!(
            "missed {:?} {:?} z {:.3}..{:.3} Ø{:.3}..{:.3}; ",
            f.side, f.kind, f.z_front, f.z_back, f.d_min, f.d_max
        );
    }
    for &j in &extra {
        let f = &analysis.features[j];
        detail += &format!("extra {:?} {}; ", f.side, f.describe());
    }
    #[allow(clippy::cast_precision_loss)]
    let wrong = (missed.len() + extra.len()) as f64;
    checks.push(CheckResult::measured(
        "features",
        CONSTRUCTION,
        wrong,
        0.0,
        detail,
    ));
    checks.push(CheckResult::outcome(
        "stock",
        "EN 10060 bar no smaller than the part",
        analysis.stock.diameter >= part.max_diameter - 1e-9,
        format!(
            "Ø{} bar for Ø{:.2}",
            analysis.stock.diameter, part.max_diameter
        ),
    ));
    run.analysis = Some(analysis);
    judge_plan(&mut job, part, run, report, thread_requested)
}

/// Plans the part of `job`, posts it, and holds the plan and the program to `part`: the
/// second half of a case, the same for generated and real parts.
#[allow(clippy::too_many_lines)]
pub(crate) fn judge_plan(
    job: &mut Job,
    part: GeneratedPart,
    mut run: CaseRun,
    mut report: CaseReport,
    thread_requested: bool,
) -> CaseRun {
    const CONSTRUCTION: &str = "construction of the generated part (ISO 14649-12 features)";
    let finish = |mut run: CaseRun, report: CaseReport| {
        run.report = report;
        run
    };
    let checks = &mut report.checks;
    // 3. plan
    let plan = match job.plan() {
        Ok(p) => p.clone(),
        Err(e) => {
            checks.push(CheckResult::outcome(
                "plan",
                CONSTRUCTION,
                false,
                e.to_string(),
            ));
            return finish(run, report);
        }
    };
    report.operations = plan
        .operations
        .iter()
        .map(|o| format!("{:?} T{}", o.kind, o.tool_number))
        .collect();
    report.cycle_time_s = Some(plan.cycle_time_s);
    let checks = &mut report.checks;
    let v = &plan.verification;
    // a gouge is a cut deeper than the model is accurate (1 µm); below that, a tool of
    // the hole's own size cutting a model a few µm under size is no gouge
    let gouged = v.gouge_area > GOUGE_LIMIT && v.gouge_depth > GOUGE_DEPTH;
    checks.push(CheckResult::outcome(
        "gouge",
        "the constructed section: no feed move may cut into it",
        !gouged,
        format!("{:.2e} mm², {:.4} mm deep", v.gouge_area, v.gouge_depth),
    ));
    let crashed = v.rapid_collision_area > RAPID_LIMIT && v.rapid_collision_depth > GOUGE_DEPTH;
    checks.push(CheckResult::outcome(
        "rapid-collision",
        "the material standing at each rapid move",
        !crashed,
        format!(
            "{:.2e} mm², {:.4} mm deep",
            v.rapid_collision_area, v.rapid_collision_depth
        ),
    ));
    let nose = plan
        .operations
        .iter()
        .map(|o| o.nose_radius)
        .fold(0.0, f64::max);
    let bound = leftover_bound(&part.section, nose) + 1e-3;
    // A library without a drill cannot open a bore, and the plan says so: then the bore
    // is held to that word (it is left whole) and the rest of the part to the bound.
    let undrilled = plan
        .warnings
        .iter()
        .any(|w| w.starts_with("no drill in the library opens"));
    let bore_left = undrilled && !part.inner.is_empty();
    // An external groove no blade reaches is left uncut, and the plan says so (#207):
    // then its box is held to that word (left whole) too, like an undrilled bore.
    for g in &plan.uncut_grooves {
        checks.push(CheckResult::skipped(
            "groove",
            "the plan's own Incomplete finding",
            format!(
                "groove z {:.2}…{:.2} down to r {:.2} left uncut: no blade reaches it, as the plan says",
                g[0], g[1], g[2]
            ),
        ));
    }
    let (left_area, left_depth) = if bore_left || !plan.uncut_grooves.is_empty() {
        let mut excused = Vec::new();
        if bore_left {
            let z_min = part.inner.iter().map(|q| q.z).fold(f64::INFINITY, f64::min);
            let r_max = part.inner.iter().map(|q| q.r).fold(0.0, f64::max);
            excused.push(intuicam_cam::config::rect(
                z_min - 0.01,
                1.0,
                0.0,
                r_max + 1e-3,
            ));
        }
        for g in &plan.uncut_grooves {
            // a little past each wall and the rim: the material the blade would have
            // taken there stands in the corners the turning tool cannot reach either
            excused.push(intuicam_cam::config::rect(
                g[0] - 0.01,
                g[1] + 0.01,
                g[2] - 1e-3,
                g[3] + 1e-3,
            ));
        }
        let wp = &plan.workpiece;
        let keep = intuicam_cam::config::union_all(
            wp.keep_after_turning()
                .0
                .into_iter()
                .chain(excused)
                .collect(),
        );
        let cuts: Vec<_> = plan
            .operations
            .iter()
            .map(|o| (o.outline.clone(), o.path.clone()))
            .collect();
        let (again, _) = intuicam_cam::simulate::verify(&wp.stock(), &wp.part(), &keep, &cuts);
        if bore_left {
            checks.push(CheckResult::skipped(
                "bore",
                "the plan's own warning",
                "no drill in the library: the bore is left whole, as the plan says".into(),
            ));
        }
        (again.leftover_area, again.leftover_depth)
    } else {
        (v.leftover_area, v.leftover_depth)
    };
    // A blade shorter than the bar's radius parts partway and the plan says so (an
    // incomplete finding, `Plan::partial_parting`): the web lies in the bar's remnant, so
    // the leftover check does not see it. Stated here as a skipped check, not a pass.
    if let Some(pp) = &plan.partial_parting {
        checks.push(CheckResult::skipped(
            "parting",
            "the plan's own PARTIAL PARTING finding",
            format!(
                "blade {} reaches {:.1} mm of {:.1} mm: a web of D{:.1} is left to cut off by hand, as the plan says",
                pp.tool_id, pp.reach, pp.needed, pp.web_diameter
            ),
        ));
    }
    let mut left = CheckResult::measured(
        "leftover",
        "closed-form corner area r²(cot(β/2) − (π − β)/2) of the largest nose radius in each concave corner",
        left_area,
        bound,
        format!("largest nose radius {nose}, {left_depth:.4} mm thick at most"),
    );
    // as for gouges: material is left only where it stands thicker than the model is
    // accurate; a sliver of a few nm along the whole outline is rounding
    if left_depth <= LEFT_DEPTH {
        left.status = Status::Pass;
    }
    checks.push(left);

    // 4. program
    match job.program() {
        Ok(p) => checks.push(CheckResult::outcome(
            "program",
            "ISO 6983-1 program structure: ends with M02 or M30",
            p.text
                .lines()
                .any(|l| matches!(l.trim_start().get(..3), Some("M30" | "M02"))),
            format!("{} lines", p.text.lines().count()),
        )),
        Err(e) => checks.push(CheckResult::outcome(
            "program",
            "ISO 6983-1",
            false,
            e.to_string(),
        )),
    }
    if let Some(c) = crate::threads::check(job, thread_requested, part.thread.as_ref()) {
        report.checks.push(c);
    }
    // 5. the program in both dialects, read back
    let notes: Vec<String> = run
        .analysis
        .as_ref()
        .map(|a| a.warnings.clone())
        .unwrap_or_default();
    run.readbacks = crate::readback::read_back_both(&plan, &job.settings, &notes);
    for r in &run.readbacks {
        report.checks.extend(r.checks());
    }
    // 6. what that program does to the part and the machine
    if let Some((nc, table)) = run.readbacks.iter().find_map(|r| r.program.as_ref()) {
        let process = crate::process::analyse(&part, &plan, &job.settings, nc, table);
        report.checks.extend(process.checks());
        report.process = Some(process);
    }
    // 7. whether its operations come in an order a turner would use
    let posted = run
        .readbacks
        .iter()
        .find_map(|r| r.program.as_ref())
        .map(|(nc, _)| nc);
    let facts = crate::order::PartFacts::of(&part.outer, &part.inner);
    report
        .checks
        .extend(crate::order::checks(&plan, posted, &facts));
    run.plan = Some(plan);
    finish(run, report)
}

/// A one-line description of a generated part, for the STEP header and reports.
#[must_use]
pub fn part_summary(p: &GeneratedPart) -> String {
    format!("IntuiCAM bench part, seed {}: {}", p.seed, describe(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: the classical closed form for a right-angled corner,
    // A = r² (1 − π/4).
    #[test]
    fn right_corner_leftover() {
        let a = corner_leftover(0.8, PI / 2.0);
        assert!((a - 0.64 * (1.0 - PI / 4.0)).abs() < 1e-12);
        // a step: one concave right-angle corner on this CCW section
        let s = [
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 5.0),
            Zr::new(-10.0, 5.0),
            Zr::new(-10.0, 8.0),
            Zr::new(-20.0, 8.0),
            Zr::new(-20.0, 0.0),
        ];
        assert!((leftover_bound(&s, 0.8) - a).abs() < 1e-12);
    }
}
