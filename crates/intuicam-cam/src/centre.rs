//! Tailstock support of slender work (issue #332): which centre hole the front face
//! takes, and for which operations the centre stands in it.
//!
//! The order is the workshop's: face, drill the centre hole, run the centre in, turn, back
//! the centre off, part off (US Army TC 9-524, *Fundamentals of Machine Tools* (1996),
//! chapter 7, turning work between chuck and tailstock centre; the page is
//! **unverified**). No standard code moves a tailstock (ISO 6983-1 leaves the M codes to
//! the machine), so the post stops the program for the operator each time.
//!
//! The paths are planned as without a centre and then checked against it. A tool that
//! would touch it while turning means the centre does not fit; grooves and threads that
//! would are cut after it is backed off.
//!
//! On a machine whose tailstock is known ([`MachineProfile::tailstock`]) the plan also says
//! where it stands on its scale ([`Plan::tailstock`]), and the turret and the slide are
//! kept off its quill, head and column there (IntuiLATHE issue #123).

use geo::{Area, MultiPolygon};
use intuicam_geom::lathe::Zr;
use intuicam_geom::{mesh_distance_at, DMat4, TriMesh};
use intuicam_tooling::assembly::{MachineAssembly, MachinePose};
use intuicam_tooling::{
    centre_mesh, CentreHole, LiveCentre, MachineProfile, Tailstock, TailstockPlace, TailstockUse,
    Tool, ToolKind,
};

use crate::config::polygon;
use crate::finding::Finding;
use crate::grid::GridOps;
use crate::neighbours::Mounted;
use crate::plan::{Operation, OperationKind, Plan, PlanRequest};
use crate::simulate::sweep;

/// Face (mm) left around the centre hole. Regression value, no outside reference.
const FACE_AROUND_HOLE: f64 = 0.5;

/// Room (mm) kept between the slides and the centre. Regression value, no outside
/// reference.
const SLIDE_CLEARANCE: f64 = 0.5;

/// Longest step (mm) between the poses of a move at which the slides are checked.
const SLIDE_STEP: f64 = 2.0;

/// The centre drills of the library whose hole the front face takes, the largest hole
/// first: it carries the most, a smaller one leaves the tools more room.
///
/// # Errors
///
/// Why there is none.
pub(crate) fn fitting_drills<'a>(req: &PlanRequest<'a>) -> Result<Vec<&'a Tool>, String> {
    if !req.profile.inner.is_empty() || req.stock.inner_radius() > 0.0 {
        return Err("a bore opens in the front face, where the centre hole would go".into());
    }
    // the face up to its first edge, a chamfer included
    let face = req
        .profile
        .outer
        .iter()
        .filter(|p| p.z >= -1e-3)
        .map(|p| p.r)
        .fold(0.0, f64::max);
    let mut drills: Vec<(&Tool, CentreHole)> = req
        .tools
        .tools
        .iter()
        .filter_map(|t| match t.kind {
            ToolKind::CentreDrill { hole, .. } => Some((t, hole)),
            _ => None,
        })
        .collect();
    drills.sort_by(|a, b| b.1.diameter.total_cmp(&a.1.diameter));
    let Some(&(_, smallest)) = drills.last() else {
        return Err("the tool library has no centre drill".into());
    };
    drills.retain(|(_, h)| h.diameter / 2.0 + FACE_AROUND_HOLE <= face);
    if drills.is_empty() {
        return Err(format!(
            "the Ø{:.2} front face is too small for the centre hole {}",
            2.0 * face,
            smallest.designation()
        ));
    }
    Ok(drills.into_iter().map(|(t, _)| t).collect())
}

/// Whether a tool or its holder runs into `centre` anywhere on its path.
fn meets(op: &Operation, centre: &MultiPolygon<f64>) -> bool {
    op.path.segments().any(|(a, m)| {
        std::iter::once(&op.outline)
            .chain(&op.holder)
            .any(|k| centre.intersection(&sweep(k, a, m.to)).unsigned_area() > 1e-6)
    })
}

/// The machine's slides and toolpost or turret, as the simplified model
/// ([`MachineAssembly::from_profile`]) has them, against the centre.
struct Slides {
    assembly: MachineAssembly,
    centre: TriMesh,
}

impl Slides {
    fn new(machine: &MachineProfile, stock_radius: f64, centre: &[Vec<Zr>]) -> Self {
        Self {
            assembly: MachineAssembly::from_profile(machine, stock_radius, None),
            centre: centre_mesh(centre),
        }
    }

    /// The first group of the machine that comes closer than [`SLIDE_CLEARANCE`] to the
    /// centre anywhere on the path of `op`. The groups ride on the tool's tip.
    fn hit(&self, op: &Operation) -> Option<&'static str> {
        let a = &self.assembly;
        let target = self.centre.bounds();
        op.path.segments().find_map(|(from, m)| {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let n = (from.distance(m.to) / SLIDE_STEP).ceil().max(1.0) as u32;
            (0..=n).find_map(|i| {
                let p = from + (m.to - from) * (f64::from(i) / f64::from(n));
                let tf = a.transforms(MachinePose {
                    x: p.r - op.nose_radius,
                    z: p.z - op.nose_radius,
                    turret_angle_rad: 0.0,
                    spindle_angle_rad: 0.0,
                });
                [
                    (&a.turret_body, tf.turret, "tool block"),
                    (&a.cross_slide, tf.cross_slide, "cross slide"),
                    (&a.carriage, tf.carriage, "carriage"),
                ]
                .into_iter()
                .find(|(mesh, tf, _)| {
                    // the groups only move, so their boxes do too
                    let b = mesh.bounds();
                    let far = b.is_empty()
                        || b.max.z + tf.w_axis.z < target.min.z - SLIDE_CLEARANCE
                        || b.min.z + tf.w_axis.z > target.max.z + SLIDE_CLEARANCE
                        || b.min.x + tf.w_axis.x > target.max.x + SLIDE_CLEARANCE
                        || b.min.y + tf.w_axis.y > target.max.y + SLIDE_CLEARANCE;
                    !far && mesh_distance_at(mesh, tf, &self.centre, &DMat4::IDENTITY)
                        .is_some_and(|d| d.intersecting || d.distance < SLIDE_CLEARANCE)
                })
                .map(|(_, _, name)| name)
            })
        })
    }
}

/// The tailstock a plan is made for: the machine's own, where it may stand, and the turret
/// that must stay clear of it.
struct Slid<'a> {
    tailstock: &'a Tailstock,
    place: TailstockPlace,
    turret: Option<Mounted<'a>>,
}

/// Puts the centre into the operations it holds the work for, the tailstock standing where
/// `req.machine` can have it ([`MachineProfile::tailstock`]) and `at` allows.
///
/// # Errors
///
/// Why the work cannot be held in it.
pub(crate) fn hold(plan: Plan, req: &PlanRequest<'_>, at: TailstockUse) -> Result<Plan, String> {
    let Some(tailstock) = &req.machine.tailstock else {
        return support(plan, req, None);
    };
    let Some(hole) = plan.workpiece.centre_hole else {
        return Err("no centre hole".into());
    };
    let jaws = plan.workpiece.chuck_face;
    let readings = match at {
        TailstockUse::At(mm) => vec![mm],
        _ => tailstock.readings(&hole, jaws),
    };
    if readings.is_empty() {
        return Err(format!(
            "it slides only to {:.0} on its scale, so the work stands too near to the jaws \
             ({:.0} mm) for its centre to reach",
            tailstock.travel[0], -jaws
        ));
    }
    let stations = crate::stations::plan_stations(&plan.operations, req.tools, req.machine);
    let mut why = String::new();
    // farther back the quill stands out more and leaves the disc more room
    for mm in readings {
        let held = tailstock.holding(mm, &hole, jaws).and_then(|place| {
            let turret = Mounted::new(&plan.operations, req.tools, req.machine, &stations);
            let slid = Slid {
                tailstock,
                place,
                turret,
            };
            support(plan.clone(), req, Some(&slid))
        });
        match held {
            Ok(p) => return Ok(p),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// Says where the tailstock stands while it holds nothing, and checks the turret against it
/// there: parked, or where `at` has it when the work does not need it.
pub(crate) fn stand(plan: &mut Plan, req: &PlanRequest<'_>, at: TailstockUse) {
    let Some(tailstock) = &req.machine.tailstock else {
        return;
    };
    let jaws = plan.workpiece.chuck_face;
    let reading = match at {
        TailstockUse::At(mm) if plan.tailstock.is_none() => mm,
        _ => tailstock.parked,
    };
    let place = tailstock.standing(reading, jaws);
    if plan.tailstock.is_none() {
        plan.tailstock = Some(place);
    }
    let [near, far] = tailstock.travel;
    if !(near..=far).contains(&reading) {
        plan.warnings.push(Finding::critical(format!(
            "the tailstock slides from {near:.0} to {far:.0} on its scale: it cannot stand at \
             {reading:.0}"
        )));
    }
    // the bar and what is turned of it, against the quill pulled back
    let front = plan.workpiece.stock_front;
    let point = tailstock.point(&place);
    let tip = point.iter().flatten().map(|p| p.z);
    if tip.fold(f64::INFINITY, f64::min) < front {
        plan.warnings.push(Finding::critical(format!(
            "the bar reaches into the tailstock at {reading:.0} on its scale: slide it back to \
             {:.0}",
            tailstock.parked
        )));
        return;
    }
    let centre = MultiPolygon(
        point
            .iter()
            .chain(&tailstock.body(&place))
            .map(|p| polygon(p))
            .collect(),
    );
    let stations = crate::stations::plan_stations(&plan.operations, req.tools, req.machine);
    let turret = Mounted::new(&plan.operations, req.tools, req.machine, &stations);
    let hits: Vec<(usize, String)> = plan
        .operations
        .iter()
        .enumerate()
        .filter(|(_, op)| op.centre.is_empty())
        .filter_map(|(i, op)| {
            let what = if meets(op, &centre) {
                Some(op.tool_name.clone())
            } else {
                turret
                    .as_ref()
                    .and_then(|t| t.meets_tailstock(op, i, tailstock, &place))
            };
            what.map(|w| (i, w))
        })
        .collect();
    for (i, what) in hits {
        let op = &plan.operations[i];
        let advice = if reading < tailstock.parked {
            format!("slide it back to {:.0}", tailstock.parked)
        } else {
            "let the work stand less far out of the chuck, or take a shorter tool".into()
        };
        plan.warnings.push(Finding::critical(format!(
            "{} (T{}): {what} runs into the tailstock, which stands at {reading:.0} on its \
             scale; {advice}",
            op.kind.label(),
            op.tool_number,
        )));
    }
}

/// What cutting `op` without the centre costs: how much larger its diameter comes out
/// ([`crate::plan::unsupported_growth`]), against the pitch diameter's tolerance of a thread
/// (ISO 965-1) or the general tolerance of a groove (#634).
fn backed_off_finding(plan: &Plan, req: &PlanRequest<'_>, op: &Operation) -> Finding {
    let name = op.kind.label();
    let growth = crate::plan::unsupported_growth(&plan.workpiece, req.material, req.tools, op);
    let limit = match &op.thread {
        Some(cycle) => (req.threads.iter())
            .find(|t| {
                (t.thread.pitch - cycle.pitch).abs() < 1e-6
                    && (t.thread.diameter / 2.0 - cycle.crest_r).abs() < cycle.pitch
            })
            .and_then(|t| t.thread.pitch_diameter_tolerance()),
        None => (op.path.moves.iter().map(|m| m.to.r))
            .min_by(f64::total_cmp)
            .map(|r| 2.0 * req.quality.tolerance_at(2.0 * (r - op.nose_radius))),
    };
    let (Some((push, larger)), Some(limit)) = (growth, limit) else {
        return Finding::quality(format!(
            "{name} is cut with the tailstock centre backed off, which would be in its way: the \
             slender part is not held there"
        ));
    };
    if larger <= limit / 2.0 {
        Finding::info(format!(
            "{name} is cut with the tailstock centre backed off, which would be in its way: \
             pushed with {push:.0} N the part gives way, and the diameter comes out up to \
             {larger:.3} mm larger, less than half its {limit:.3} mm tolerance"
        ))
    } else {
        Finding::quality(format!(
            "{name} is cut with the tailstock centre backed off, which would be in its way: \
             pushed with {push:.0} N the part gives way, and the diameter comes out up to \
             {larger:.3} mm larger, of a tolerance of {limit:.3} mm; measure it and cut again \
             at the same setting, or let the part stand out less"
        ))
    }
}

/// Puts the centre into the operations it holds the work for: from the centre hole to the
/// first groove or thread it is in the way of, at the latest to parting off.
///
/// # Errors
///
/// Which turning operation leaves it no room.
fn support(mut plan: Plan, req: &PlanRequest<'_>, slid: Option<&Slid<'_>>) -> Result<Plan, String> {
    let Some(hole) = plan.workpiece.centre_hole else {
        return Err("no centre hole".into());
    };
    let Some(drilled) = plan
        .operations
        .iter()
        .position(|o| o.kind == OperationKind::CentreDrilling)
    else {
        return Err("the centre hole is left out by override".into());
    };
    let parts = match slid {
        Some(s) => {
            let mut parts = s.tailstock.point(&s.place);
            parts.extend(s.tailstock.body(&s.place));
            parts
        }
        None => LiveCentre::default().placed(&hole),
    };
    let region = MultiPolygon(parts.iter().map(|p| polygon(p)).collect());
    let slides =
        (slid.is_none()).then(|| Slides::new(req.machine, plan.workpiece.stock_radius, &parts));
    let blocked = |op: &Operation, i: usize| match (slid, &slides) {
        (Some(s), _) => s
            .turret
            .as_ref()?
            .meets_tailstock(op, i, s.tailstock, &s.place),
        (None, Some(s)) => s.hit(op).map(|g| format!("the {g}")),
        (None, None) => None,
    };
    let mut free: Vec<usize> = Vec::new();
    let mut backed_off = false;
    for (i, op) in plan.operations.iter_mut().enumerate().skip(drilled + 1) {
        let turning = matches!(
            op.kind,
            OperationKind::RoughTurning | OperationKind::FinishTurning | OperationKind::BackTurning
        );
        if op.kind == OperationKind::PartingOff {
            backed_off = true;
        } else if turning && (backed_off || meets(op, &region)) {
            return Err(format!(
                "it leaves no room for {} with {}",
                op.kind.label().to_lowercase(),
                op.tool_name
            ));
        } else if let Some(group) = blocked(op, i).filter(|_| turning) {
            return Err(format!(
                "{group} would run into it at {} with {}",
                op.kind.label().to_lowercase(),
                op.tool_name
            ));
        } else if !turning && (backed_off || meets(op, &region) || blocked(op, i).is_some()) {
            backed_off = true;
            free.push(i);
        }
        if !backed_off {
            op.centre.clone_from(&parts);
        }
    }
    plan.warnings.push(Finding::quality(format!(
        "the centre hole {} for the tailstock centre stays in the front face; the model does \
         not have it, so check that the drawing allows it",
        hole.designation()
    )));
    for i in free {
        let finding = backed_off_finding(&plan, req, &plan.operations[i]);
        plan.warnings.push(finding);
    }
    plan.warnings.push(Finding::info(match slid {
        None => "the tailstock is worked by hand: the program stops to run its centre in and \
                 to back it off; tools, holders and the simplified model of the slides are \
                 checked against the centre, the tailstock's own body is not"
            .into(),
        Some(s) => format!(
            "the tailstock is worked by hand: it starts parked at {:.0} on its scale, and the \
             program stops to bring it to {:.0} (quill {:.1} mm out) and to push it back; tools, \
             turret and slide are checked against it at both places",
            s.tailstock.parked, s.place.reading, s.place.quill_out
        ),
    }));
    plan.tailstock = slid.map(|s| s.place);
    Ok(plan)
}
