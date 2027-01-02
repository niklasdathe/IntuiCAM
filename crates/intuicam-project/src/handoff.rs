//! The job handed to the machine screen (IntuiGUI): an [`intui_model::Job`] built from the
//! plans, the posted programs, what reading them back found (issue #343) and which line cuts
//! which surface (issue #755).
//!
//! Every finding of the plan and of the program read back goes into the job with its severity,
//! so the screen applies the same rule as [`crate::release`]: a critical finding blocks the
//! start. A program released on purpose with critical findings
//! ([`crate::Settings::release_unverified`]) is marked so, and the screen still blocks it:
//! releasing unverified is a CAM-side choice to write the file, not to run it unattended.
//!
//! Which surface a line finishes is worked out from the program read back
//! ([`intuicam_nc::surface_map`]) and compared with what the paths of the plan touch. The plan
//! only says which step a line was written for.

use std::collections::{BTreeMap, BTreeSet};

use intui_model::{
    Action, Digest, Does, Expected, Extensions, FoundBy, Frame, Holding, Id, JobOrigin, JobSurface,
    JobTool, Lines, Material, Operation, Part, Shape, Side, Stop, Surface, Tailstock, Want,
    WantedThen, When, Writer,
};
use intuicam_cam::{Finding, FitRequest, OperationKind, Plan, Severity};
use intuicam_geom::Zr;
use intuicam_nc::playback::MaterialRun;
use intuicam_nc::{CheckReport, Finished, SurfaceMap};
use intuicam_post::{Dialect, Program};
use intuicam_tooling::fits::ToleranceClass;

use crate::part_off::{part_off_file, StepProgram};
use crate::verify::tool_table;
use crate::{Job, JobError, MultiSetupPlan};

/// How far (mm) a cut may stand off the finished shape beyond what the post is allowed: the
/// chords of the section the plan was made for (0.5 µm exact, 2 µm from a mesh).
const SECTION_SAG: f64 = 0.002;

/// How many surfaces a finding names; it lists all.
const NAMED: usize = 6;

/// The model's severity for the planner's (the same four classes; a new class in
/// `intuicam_cam` must be added here, which the exhaustive match enforces).
#[must_use]
pub fn severity(s: Severity) -> intui_model::Severity {
    match s {
        Severity::Info => intui_model::Severity::Info,
        Severity::Quality => intui_model::Severity::Quality,
        Severity::Incomplete => intui_model::Severity::Incomplete,
        Severity::Critical => intui_model::Severity::Critical,
    }
}

fn finding(source: FoundBy, f: &Finding) -> intui_model::Finding {
    intui_model::Finding {
        source,
        severity: severity(f.severity),
        message: f.message.clone(),
        action: action(&f.message),
        surfaces: Vec::new(),
        steps: Vec::new(),
        extensions: Extensions::new(),
    }
}

/// What the operator is to do about the finding that says `message`, and when; `None` where
/// that is for the person at the CAM, or nothing is to be done.
#[must_use]
pub fn action(message: &str) -> Option<Action> {
    let says = |part: &str| message.contains(part);
    let (when, text) = if message.starts_with("not made: ") || says("is left uncut") {
        (When::After, "Make by hand what was left out")
    } else if says("PARTIAL PARTING") {
        (
            When::After,
            "Saw the part off the bar where the web is left",
        )
    } else if says("the part is not cut off") {
        (When::After, "Saw the part off the bar")
    } else if says("left as parted off") {
        (
            When::After,
            "Break the sharp edges of the back face by hand",
        )
    } else if says("no drill in the library opens") {
        (When::After, "Make the bore on another machine")
    } else if says("the drills leave")
        || says("take it off by hand")
        || says("is to be taken off by hand")
    {
        (When::After, "Take off by hand what is left")
    } else if says("break it by hand") {
        (When::After, "Break the edge by hand")
    } else if says("only under the best conditions") || says("take a spring pass and measure") {
        (
            When::After,
            "Measure the diameter and correct the tool wear",
        )
    } else if says("cut again at the same setting") {
        (
            When::After,
            "Measure it and cut it again at the same setting if it is too large",
        )
    } else if says("finer than finish turning holds") {
        (When::After, "Grind the diameter to size")
    } else if says("jaw grip length") {
        (
            When::Before,
            "Let more of the bar into the jaws if there is room",
        )
    } else if says("workholding: VDI 3106 asks for") {
        (
            When::Before,
            "Clamp the bar firmly and stand clear at the first cuts",
        )
    } else if says("for the operator to change tools") {
        (When::During, "Change the tool at each stop of the program")
    } else if says("the program stops before operation") {
        (
            When::During,
            "Change the tool of the shared station at the stop",
        )
    } else if says("the program begins with pulling the bar out to the stop") {
        (
            When::During,
            "Pull the bar out to the stop at the first stop of the program",
        )
    } else if says("the tailstock is worked by hand") {
        (
            When::During,
            "Bring the tailstock in and back at the stops of the program",
        )
    } else {
        return None;
    };
    Some(Action {
        when,
        text: text.into(),
        extensions: Extensions::new(),
    })
}

/// How the work of `plan` stands in the chuck when its program starts.
#[must_use]
pub fn holding(plan: &Plan) -> Holding {
    let wp = &plan.workpiece;
    // work an earlier program cut is no longer as thick or as long as its bar was
    let (radius, front, length) = match &wp.initial_stock {
        None => (wp.stock_radius, wp.stock_front, wp.bar_length()),
        Some(rings) => {
            let points = || rings.iter().flatten();
            let front = points().fold(f64::MIN, |z, p| z.max(p.z));
            let back = points().fold(f64::MAX, |z, p| z.min(p.z));
            let radius = points().fold(0.0, |r: f64, p| r.max(p.r));
            (radius, front, front - back)
        }
    };
    Holding {
        diameter_mm: Some(2.0 * radius),
        bore_mm: (wp.stock_inner_radius > 0.0).then_some(2.0 * wp.stock_inner_radius),
        length_mm: Some(length),
        stick_out_mm: Some(front - wp.chuck_face),
        front_z_mm: Some(front),
        jaw_face_z_mm: Some(wp.chuck_face),
        stop: plan.bar_stop.as_ref().map(|b| Stop {
            tool: u64::from(b.stop.tool),
            loose_stick_out_mm: b.loose_stick_out(),
            extensions: Extensions::new(),
        }),
        tailstock: plan.tailstock.map(|t| Tailstock {
            reading_mm: t.reading,
            quill_out_mm: t.quill_out,
            supports: t.supports,
            extensions: Extensions::new(),
        }),
        extensions: Extensions::new(),
    }
}

/// To a tenth of a micrometre.
fn round(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// To the micrometre, the last digit of a program.
fn round_um(v: f64) -> f64 {
    (v * 1e3).round() / 1e3
}

/// `points` for the job file.
fn outline(points: impl IntoIterator<Item = Zr>) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = points
        .into_iter()
        .map(|p| [round(p.z), round(p.r)])
        .collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// The work of `plan` as its program finds it, one outline for each piece.
#[must_use]
pub fn work(plan: &Plan) -> Vec<Vec<Zr>> {
    if let Some(rings) = &plan.workpiece.initial_stock {
        return rings.clone();
    }
    let points = |p: &geo::Polygon<f64>| p.exterior().coords().map(|c| Zr::new(c.x, c.y)).collect();
    plan.workpiece.stock().iter().map(points).collect()
}

/// A program as it was posted to `file`.
#[derive(Debug, Clone)]
pub struct Posted<'a> {
    /// File name beside the job file.
    pub file: String,
    /// Where a clamping has two programs.
    pub does: Option<Does>,
    /// The plan it was posted from.
    pub plan: &'a Plan,
    /// The program.
    pub program: &'a Program,
    /// What reading it back found.
    pub readback: &'a CheckReport,
}

/// One clamping with its programs, in the order they run.
#[derive(Debug, Clone)]
pub struct Clamped<'a> {
    /// 1 for the first.
    pub number: u8,
    /// Where the part lies in the coordinates of its programs.
    pub part_frame: Frame,
    /// Work offset the programs select (ISO 6983-1 `G54` … `G59`).
    pub work_offset: Option<&'a str>,
    /// Its programs; at least one.
    pub programs: Vec<Posted<'a>>,
}

/// What holds for every program of a job.
#[derive(Debug, Clone, Copy)]
pub struct Common<'a> {
    /// The record of the part: its surfaces, and what a step is made from.
    pub part: &'a Part,
    /// Findings about the job as a whole.
    pub findings: &'a [Finding],
    /// How far (mm) the post may stand off the plan by design
    /// ([`intuicam_post::PostOptions::deviation`]).
    pub deviation: f64,
    /// [`crate::Settings::release_unverified`].
    pub release_unverified: bool,
}

/// The frame of a part that was turned round and is `length` long: z of the program counts from
/// its other end.
#[must_use]
pub fn turned_round(length: f64) -> Frame {
    Frame {
        origin_mm: [0.0, 0.0, -length],
        z_axis: [0.0, 0.0, -1.0],
        ..Frame::default()
    }
}

/// The job file of `setups`.
///
/// # Errors
///
/// [`JobError::JobFile`] when the record or the job does not hold together.
pub fn job_file(common: Common<'_>, setups: &[Clamped<'_>]) -> Result<intui_model::Job, JobError> {
    let bad = |e: intui_model::Refused| JobError::JobFile(e.to_string());
    let facts = &common.part.facts;
    let view = common.part.view().map_err(bad)?;
    // IDs from what is in the job, so that the same job has the same ones: first any, then those
    // of its fingerprint
    let mut job = draft(&common, &view, setups, &[0; 32]);
    let seed = Digest::of(&job.write().map_err(bad)?);
    job = draft(&common, &view, setups, &seed.0);
    debug_assert_eq!(job.record, Some(facts.id));
    job.write().map_err(bad)?;
    Ok(job)
}

fn draft(
    common: &Common<'_>,
    view: &intui_model::View<'_>,
    setups: &[Clamped<'_>],
    seed: &[u8; 32],
) -> intui_model::Job {
    let facts = &common.part.facts;
    let mut surfaces: BTreeMap<Id<Surface>, JobSurface> = view
        .surfaces()
        .map(|(id, shape, _)| {
            let surface = JobSurface {
                name: facts.surfaces.get(&id).and_then(|s| s.name.clone()),
                shape: Some(shape.clone()),
                wanted: wanted(view, id, shape),
                ..JobSurface::default()
            };
            (id, surface)
        })
        .collect();
    let mut findings: Vec<_> = (common.findings.iter())
        .map(|f| finding(FoundBy::Setup, f))
        .collect();
    let unsure: Vec<_> = view.to_check().collect();
    for id in &unsure {
        // a surface to check is not among those of the design
        let name = facts.surfaces.get(id).and_then(|s| s.name.as_deref());
        findings.push(finding(
            FoundBy::Setup,
            &Finding::critical(format!(
                "{}: which surface of the drawing this is has to be said first",
                name.unwrap_or("a surface")
            )),
        ));
    }

    let mut reached: BTreeSet<Id<Surface>> = BTreeSet::new();
    let mut planned: BTreeSet<Id<Surface>> = BTreeSet::new();
    let mut out = Vec::new();
    for c in setups {
        let mut programs = Vec::new();
        let mut tools: Vec<JobTool> = Vec::new();
        for (k, p) in c.programs.iter().enumerate() {
            let (program, cuts) = program(common, view, c, p, &surfaces, seed);
            for (id, diameter) in cuts.diameters {
                if let Some(s) = surfaces.get_mut(&id) {
                    s.expected = vec![Expected {
                        characteristic: "diameter".into(),
                        value_mm: diameter,
                        extensions: Extensions::new(),
                    }];
                }
            }
            reached.extend(cuts.finished);
            planned.extend(cuts.planned);
            if out.is_empty() && k == 0 {
                reached.extend(cuts.there);
            }
            programs.push(program);
            for t in job_tools(p) {
                if !tools.iter().any(|o| o.number == t.number) {
                    tools.push(t);
                }
            }
        }
        let first = c.programs.first().map(|p| p.plan);
        out.push(intui_model::Setup {
            number: u64::from(c.number),
            part_frame: c.part_frame.clone(),
            programs,
            holding: first.map(holding),
            work_mm: first.map_or_else(Vec::new, |plan| {
                work(plan).into_iter().map(outline).collect()
            }),
            tools,
            extensions: Extensions::new(),
        });
    }
    // nobody turns a surface of another kind, so no plan has one
    let other = |s: &JobSurface| matches!(s.shape, Some(Shape::Other(_)));
    let (left, gone): (Vec<_>, Vec<_>) = (surfaces.iter())
        .filter(|(id, _)| !reached.contains(id))
        .partition(|(id, s)| planned.contains(id) || other(s));
    let named = |missing: Vec<(&Id<Surface>, &JobSurface)>, f: fn(String) -> Finding, text| {
        let names: Vec<String> = missing.iter().take(NAMED).map(|(_, s)| called(s)).collect();
        let more = match missing.len() - names.len() {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        (!missing.is_empty()).then(|| intui_model::Finding {
            surfaces: missing.iter().map(|(id, _)| **id).collect(),
            ..finding(
                FoundBy::Readback,
                &f(format!("{text}: {}{more}", names.join("; "))),
            )
        })
    };
    findings.extend(named(
        left,
        Finding::incomplete,
        "no line of the program gives its final shape to",
    ));
    findings.extend(named(
        gone,
        Finding::quality,
        "the shape the program was planned for does not have this surface of the part, as where \
         broken edges meet",
    ));
    intui_model::Job {
        id: Id::of_import(seed, "job"),
        writer: Writer {
            name: "IntuiCAM".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            extensions: Extensions::new(),
        },
        part: facts.name.clone(),
        origin: JobOrigin::Planned,
        record: Some(facts.id),
        design: view.design(),
        machine: facts.making.machine.clone(),
        material: facts.material.clone(),
        surfaces,
        setups: out,
        findings,
        extensions: Extensions::new(),
    }
}

/// What a program does to the surfaces.
struct Cuts {
    /// Given their final shape.
    finished: BTreeSet<Id<Surface>>,
    /// On the shape it was planned for.
    planned: Vec<Id<Surface>>,
    /// The work has them before the program starts.
    there: Vec<Id<Surface>>,
    /// What the last cut over each cylinder leaves (mm).
    diameters: BTreeMap<Id<Surface>, f64>,
}

fn program(
    common: &Common<'_>,
    view: &intui_model::View<'_>,
    setup: &Clamped<'_>,
    p: &Posted<'_>,
    surfaces: &BTreeMap<Id<Surface>, JobSurface>,
    seed: &[u8; 32],
) -> (intui_model::Program, Cuts) {
    let tolerance = common.deviation + SECTION_SAG;
    let shapes = surfaces
        .iter()
        .filter_map(|(id, s)| Some((*id, s.shape.as_ref()?)));
    let finished = Finished::planned(&p.plan.workpiece.section, shapes, &setup.part_frame);
    let (dialect, word) = match p.program.dialect {
        Dialect::LinuxCnc => (intuicam_nc::Dialect::LinuxCnc, "linuxcnc"),
        Dialect::Fanuc => (intuicam_nc::Dialect::Fanuc, "fanuc"),
    };
    let shapes = MaterialRun::from_plan(p.plan, &tool_table(p.program));
    // a program that does not read back has a critical finding already
    let map = intuicam_nc::read(&p.program.text, dialect).map_or_else(
        |_| SurfaceMap::default(),
        |nc| SurfaceMap::of(&nc, shapes.tools(), &finished, tolerance),
    );

    let mut findings: Vec<intui_model::Finding> = (p.plan.warnings.iter())
        .map(|f| finding(FoundBy::Plan, f))
        .chain((p.readback.findings.iter()).map(|f| finding(FoundBy::Readback, f)))
        .collect();
    let mut steps = Vec::new();
    let mut lines: Vec<Lines> = Vec::new();
    for s in &p.program.steps {
        let op = &p.plan.operations[s.operation];
        let id = Id::of_import(seed, &format!("{}/{}", p.file, s.operation + 1));
        let operation = operation(op.kind);
        let cut = || map.lines.range(s.first..=s.last);
        let done: BTreeSet<_> = cut()
            .flat_map(|(_, l)| l.finishes.keys().copied())
            .collect();
        let meant = SurfaceMap::of_path(&op.outline, &op.path, &finished, tolerance);
        let mut said = BTreeSet::new();
        let mut serves = BTreeSet::new();
        for n in s.first..=s.last {
            let (finishes, roughs) = map.lines.get(&n).map_or_else(Default::default, |l| {
                // what the step finishes it does not rough as well
                let near = l.near.iter().filter(|s| !done.contains(s));
                (
                    l.finishes.keys().copied().collect::<Vec<_>>(),
                    near.copied().collect::<Vec<_>>(),
                )
            });
            for surface in &finishes {
                if !meant.finishes.contains_key(surface) && said.insert(*surface) {
                    let mut f = finding(
                        FoundBy::Readback,
                        &Finding::quality(format!(
                            "{}: cut to its final shape by operation {} ({}), which was not \
                             planned to (line {n})",
                            surfaces.get(surface).map_or_else(String::new, called),
                            s.operation + 1,
                            op.kind.label()
                        )),
                    );
                    f.surfaces.push(*surface);
                    f.steps.push(id);
                    findings.push(f);
                }
            }
            serves.extend(finishes.iter().chain(&roughs).copied());
            let n = n as u64;
            match lines.last_mut() {
                Some(l)
                    if l.step == Some(id)
                        && l.last + 1 == n
                        && l.finishes == finishes
                        && l.roughs == roughs =>
                {
                    l.last = n;
                }
                _ => lines.push(Lines {
                    first: n,
                    last: n,
                    step: Some(id),
                    finishes,
                    roughs,
                    extensions: Extensions::new(),
                }),
            }
        }
        steps.push(intui_model::Step {
            id,
            made_from: view.made_from(&operation, &serves),
            operation,
            side: Some(if op.internal {
                Side::Inner
            } else {
                Side::Outer
            }),
            tool: Some(u64::from(op.tool_number)),
            time_s: Some(round(op.time_s)),
            extensions: Extensions::new(),
        });
    }

    let threads: BTreeSet<usize> = (p.program.steps.iter())
        .filter(|s| p.plan.operations[s.operation].kind == OperationKind::Threading)
        .flat_map(|s| s.first..=s.last)
        .collect();
    let mut diameters = BTreeMap::new();
    for l in map.lines.iter().filter(|(n, _)| !threads.contains(n)) {
        for (id, height) in &l.1.finishes {
            let shape = surfaces.get(id).and_then(|s| s.shape.as_ref());
            let (Some(Shape::Cylinder { side, .. }), Some(aim)) = (shape, finished.diameter(*id))
            else {
                continue;
            };
            let out = if *side == Side::Outer { 2.0 } else { -2.0 };
            diameters.insert(*id, round_um(aim + out * height));
        }
    }
    let work = work(p.plan);
    let cuts = Cuts {
        finished: map.finished(),
        planned: finished.surfaces().collect(),
        there: (finished.surfaces())
            .filter(|s| finished.is_on(*s, &work))
            .collect(),
        diameters,
    };
    let critical = |f: &intui_model::Finding| f.severity == intui_model::Severity::Critical;
    let program = intui_model::Program {
        file: p.file.clone(),
        sha256: Digest::of(p.program.text.as_bytes()),
        bytes: p.program.text.len() as u64,
        dialect: word.into(),
        does: p.does,
        work_offset: setup.work_offset.map(str::to_string),
        steps,
        lines,
        cycle_time_s: Some(round(p.plan.cycle_time_s)),
        released_unverified: common.release_unverified && findings.iter().any(critical),
        findings,
        extensions: Extensions::new(),
    };
    (program, cuts)
}

/// In the words of ISO 14649-12 and -11, and of the extension `turning` where they have none.
fn operation(kind: OperationKind) -> Operation {
    Operation::from_word(match kind {
        OperationKind::BackTurning => "turning:back_turning",
        OperationKind::RestBoring => "turning:rest_boring",
        OperationKind::FaceGrooving => "turning:face_grooving",
        other => other.iso_14649_name(),
    })
}

/// The tools `p` calls.
fn job_tools(p: &Posted<'_>) -> Vec<JobTool> {
    let shapes = MaterialRun::from_plan(p.plan, &tool_table(p.program));
    let cuts = |number: u32| {
        let shape = shapes.tools().iter().find(|t| t.number == number);
        shape.map_or_else(Vec::new, |t| {
            // about the programmed point, where the plan has it about its reference point
            outline(t.outline.iter().map(|q| *q + t.offset))
        })
    };
    (p.program.tools.iter())
        .map(|t| JobTool {
            number: u64::from(t.number),
            name: t.name.clone(),
            nose_radius_mm: t.nose_radius,
            // LinuxCNC user manual, "Tool Orientation": the ones the post writes
            programmed_point: match t.orientation {
                0 | 9 => Some([0, 0]),
                1 => Some([1, -1]),
                2 => Some([-1, -1]),
                3 => Some([-1, 1]),
                _ => None,
            },
            outline_mm: cuts(t.number),
            extensions: Extensions::new(),
        })
        .collect()
}

/// A surface in words for people: its name, or what it looks like.
fn called(s: &JobSurface) -> String {
    if let Some(name) = &s.name {
        return name.clone();
    }
    match &s.shape {
        Some(Shape::Cylinder {
            diameter_mm,
            z_front_mm,
            z_back_mm,
            ..
        }) => format!("Ø{diameter_mm:.3} at z {z_front_mm:.2}…{z_back_mm:.2}"),
        Some(Shape::Face { z_mm, .. }) => format!("face at z {z_mm:.2}"),
        Some(
            Shape::Cone { front, back, .. }
            | Shape::Round { front, back, .. }
            | Shape::Contour { front, back, .. },
        ) => format!("surface at z {:.2}…{:.2}", front.z_mm, back.z_mm),
        Some(Shape::Other(u)) => format!("surface of the kind {}", u.kind),
        None => "a surface".into(),
    }
}

/// What is wanted of a surface, with the limits worked out.
fn wanted(view: &intui_model::View<'_>, id: Id<Surface>, shape: &Shape) -> Vec<WantedThen> {
    let diameter = match shape {
        Shape::Cylinder { diameter_mm, .. } => Some(*diameter_mm),
        _ => None,
    };
    (view.wanted(id).own.into_iter())
        .map(|(requirement, r)| {
            let mut limits = None;
            let text = match &r.want {
                Want::Size {
                    characteristic: intui_model::SizeKind::Diameter,
                    tolerance,
                    nominal_mm,
                    ..
                } => {
                    let d = nominal_mm.or(diameter);
                    match (tolerance, d) {
                        (intui_model::Tolerance::Class { class, .. }, Some(d)) => {
                            limits = ToleranceClass::parse(class)
                                .and_then(|c| FitRequest::new(d, c))
                                .and_then(|f| f.limits())
                                .map(|(lo, hi)| (d + lo, d + hi));
                            format!("Ø{d} {class}")
                        }
                        (
                            intui_model::Tolerance::Limits {
                                lower_mm, upper_mm, ..
                            },
                            Some(d),
                        ) => {
                            limits = Some((d + lower_mm, d + upper_mm));
                            format!("Ø{d} {lower_mm:+}/{upper_mm:+}")
                        }
                        _ => "diameter".into(),
                    }
                }
                Want::Thread { designation, .. } => designation.clone(),
                Want::Finish { parameter, max_um } => format!("{} {max_um}", parameter.word()),
                other => other.kind().replace('_', " "),
            };
            WantedThen {
                requirement,
                text: r.as_written.clone().unwrap_or(text),
                lower_mm: limits.map(|l| round(l.0)),
                upper_mm: limits.map(|l| round(l.1)),
                extensions: Extensions::new(),
            }
        })
        .collect()
}

/// What a plan starts from, for people: the bar and the part's length.
#[must_use]
pub fn bar_blank(plan: &Plan) -> String {
    format!(
        "Ø{:.1} mm bar, part {:.1} mm long",
        2.0 * plan.workpiece.stock_radius,
        plan.workpiece.length
    )
}

/// The material as the record has it.
#[must_use]
pub fn material(m: &intuicam_tooling::Material) -> Material {
    Material {
        name: m.name.clone(),
        ..Material::default()
    }
}

impl Job {
    /// The job file of the single-setup job, its program written to `file` (a file name beside
    /// it), and the one that parts it off to [`part_off_file`] when that is a program of its own
    /// ([`Job::step_programs`]).
    ///
    /// # Errors
    ///
    /// Those of [`Job::program`]: a program that is not released is not handed on. Those of
    /// [`job_file`].
    pub fn job_file(&mut self, file: &str) -> Result<intui_model::Job, JobError> {
        let programs = self.step_programs()?;
        self.steps_job_file(file, &programs)
    }

    /// [`Job::job_file`] of `programs`, from [`Job::step_programs`].
    ///
    /// # Errors
    ///
    /// Those of [`job_file`].
    pub fn steps_job_file(
        &mut self,
        file: &str,
        programs: &[StepProgram],
    ) -> Result<intui_model::Job, JobError> {
        let part = self.stand_in()?;
        let programs = programs
            .iter()
            .map(|p| Posted {
                file: match p.does {
                    Some(Does::PartingOff) => part_off_file(file),
                    _ => file.to_string(),
                },
                does: p.does,
                plan: &p.plan,
                program: &p.program,
                readback: &p.readback,
            })
            .collect();
        job_file(
            self.common(&part, &[]),
            &[Clamped {
                number: 1,
                part_frame: Frame::default(),
                work_offset: self.settings.post.work_offset.map(|w| w.g_code()),
                programs,
            }],
        )
    }

    fn common<'a>(&self, part: &'a Part, findings: &'a [Finding]) -> Common<'a> {
        Common {
            part,
            findings,
            deviation: self.settings.post.deviation(),
            release_unverified: self.settings.release_unverified,
        }
    }

    /// The job file of a multi-setup job: `programs` holds, per setup of `multi` in order, the
    /// file name it was written to, the program and its read-back (as [`crate::post_setup`]
    /// returns them). Findings of [`MultiSetupPlan::warnings`] that no setup's plan holds
    /// concern the job as a whole.
    ///
    /// # Errors
    ///
    /// Those of [`job_file`].
    pub fn multi_setup_job_file(
        &mut self,
        multi: &MultiSetupPlan,
        programs: &[(String, Program, CheckReport)],
    ) -> Result<intui_model::Job, JobError> {
        let part = self.stand_in()?;
        let setups = || std::iter::once(&multi.op1).chain(multi.op2.as_ref());
        // `warnings` repeats each setup's plan findings; keep only what is not in a setup
        let in_setup = |f: &&Finding| setups().any(|s| s.plan.warnings.contains(f));
        let job_wide: Vec<Finding> = multi
            .warnings
            .iter()
            .filter(|f| !in_setup(f))
            .cloned()
            .collect();
        let clamped: Vec<Clamped<'_>> = setups()
            .zip(programs)
            .map(|(s, (file, program, readback))| Clamped {
                number: s.setup_number,
                part_frame: if s.setup_number == 1 {
                    Frame::default()
                } else {
                    turned_round(multi.op1.plan.workpiece.length)
                },
                work_offset: Some(s.work_offset.g_code()),
                programs: vec![Posted {
                    file: file.clone(),
                    does: None,
                    plan: &s.plan,
                    program,
                    readback,
                }],
            })
            .collect();
        job_file(self.common(&part, &job_wide), &clamped)
    }

    /// Everything the machine needs, named after `stem`: the program of each setup the
    /// part is made in (`<stem>.ngc`, and `<stem>_op2.ngc` for a second setup; `.nc`
    /// for Fanuc), `<stem>_part_off.ngc` when parting off is a program of its own
    /// ([`crate::Settings::part_off_separately`]), and the job file `<stem>.intuijob` naming them (issue #353). The
    /// files are meant to be written into one folder, as the job file names its
    /// programs by file name.
    ///
    /// These are the files the CLI writes with `plan --output <stem>.ngc --job
    /// <stem>.intuijob`, with `--multi-setup auto` when [`Job::has_second_setup`] and
    /// `off` otherwise.
    ///
    /// # Errors
    ///
    /// Those of [`Job::program`] or [`Job::setup_program`]: a program that is not
    /// released is not handed on.
    pub fn machine_files(&mut self, stem: &str) -> Result<Vec<(String, String)>, JobError> {
        let ext = match self.settings.dialect() {
            Dialect::Fanuc => "nc",
            Dialect::LinuxCnc => "ngc",
        };
        let first = format!("{stem}.{ext}");
        let (programs, job) = if self.has_second_setup() {
            let mut posted = Vec::new();
            for (n, file) in [(1u8, first), (2, format!("{stem}_op2.{ext}"))] {
                let program = self.setup_program(n)?.clone();
                let readback = self.setup_readback(n)?.clone();
                posted.push((file, program, readback));
            }
            let multi = self.setups()?.clone();
            let m = self.multi_setup_job_file(&multi, &posted)?;
            (
                posted
                    .into_iter()
                    .map(|(f, p, _)| (f, p.text))
                    .collect::<Vec<_>>(),
                m,
            )
        } else {
            let steps = self.step_programs()?;
            let m = self.steps_job_file(&first, &steps)?;
            let programs = m.setups.iter().flat_map(|s| &s.programs);
            let files: Vec<String> = programs.map(|p| p.file.clone()).collect();
            let texts = steps.into_iter().map(|s| s.program.text);
            (files.into_iter().zip(texts).collect(), m)
        };
        let mut files = programs;
        files.push((format!("{stem}.{}", intui_model::EXTENSION), text(&job)?));
        Ok(files)
    }
}

/// `job` as it is written to a file.
///
/// # Errors
///
/// [`JobError::JobFile`] when it does not hold together.
pub fn text(job: &intui_model::Job) -> Result<String, JobError> {
    let bytes = job.write().map_err(|e| JobError::JobFile(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| JobError::JobFile(e.to_string()))
}
