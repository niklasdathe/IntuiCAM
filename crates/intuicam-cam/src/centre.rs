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
use intuicam_tooling::{CentreHole, LiveCentre, Tool, ToolKind};

use crate::config::polygon;
use crate::finding::Finding;
use crate::grid::GridOps;
use crate::plan::{Operation, OperationKind, Plan, PlanRequest};
use crate::simulate::sweep;

/// Face (mm) left around the centre hole. Regression value, no outside reference.
const FACE_AROUND_HOLE: f64 = 0.5;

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

/// Puts the centre into the operations it holds the work for: from the centre hole to the
/// first groove or thread it is in the way of, at the latest to parting off.
///
/// # Errors
///
/// Which turning operation leaves it no room.
pub(crate) fn support(mut plan: Plan) -> Result<Plan, String> {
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
        } else if backed_off || meets(op, &region) {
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
         off; tools and holders are checked against the centre, the slides and turret are not",
    ));
    Ok(plan)
}
