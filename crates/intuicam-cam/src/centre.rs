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

use geo::{Area, MultiPolygon};
use intuicam_geom::lathe::Zr;
use intuicam_geom::{mesh_distance_at, DMat4, TriMesh};
use intuicam_tooling::assembly::{MachineAssembly, MachinePose};
use intuicam_tooling::{centre_mesh, CentreHole, LiveCentre, MachineProfile, Tool, ToolKind};

use crate::config::polygon;
use crate::finding::Finding;
use crate::grid::GridOps;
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

/// Puts the centre into the operations it holds the work for: from the centre hole to the
/// first groove or thread it is in the way of, at the latest to parting off.
///
/// # Errors
///
/// Which turning operation leaves it no room.
pub(crate) fn support(mut plan: Plan, machine: &MachineProfile) -> Result<Plan, String> {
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
    let parts = LiveCentre::default().placed(&hole);
    let region = MultiPolygon(parts.iter().map(|p| polygon(p)).collect());
    let slides = Slides::new(machine, plan.workpiece.stock_radius, &parts);
    let mut free: Vec<&'static str> = Vec::new();
    let mut backed_off = false;
    for op in &mut plan.operations[drilled + 1..] {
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
        } else if let Some(group) = slides.hit(op).filter(|_| turning) {
            return Err(format!(
                "the {group} would run into it at {} with {}",
                op.kind.label().to_lowercase(),
                op.tool_name
            ));
        } else if !turning && (backed_off || meets(op, &region) || slides.hit(op).is_some()) {
            backed_off = true;
            free.push(op.kind.label());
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
    if !free.is_empty() {
        free.dedup();
        plan.warnings.push(Finding::quality(format!(
            "{} is cut with the tailstock centre backed off, which would be in its way: the \
             slender part is not held there",
            free.join(" and ").to_lowercase()
        )));
    }
    plan.warnings.push(Finding::info(
        "the tailstock is worked by hand: the program stops to run its centre in and to back it \
         off; tools, holders and the simplified model of the slides are checked against the centre, \
         the tailstock's own body is not",
    ));
    Ok(plan)
}
