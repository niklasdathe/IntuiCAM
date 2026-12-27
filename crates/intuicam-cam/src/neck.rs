//! A neck behind a collar, finished with a neutral tool (issue #558).
//!
//! The planner finishes with a tool that reaches square shoulders (κr ≥ 90°). Such a tool
//! can not follow the wall of a neck that faces the chuck: its trailing edge is in the way.
//! A neutral holder (ISO 5608 position 5, styles such as `N` at κr 63°) has the same angle
//! to both sides and follows both walls, where they are not too steep. It turns no square
//! shoulder, so it is taken only where the first choice leaves material and it does not. Where
//! the part has both, the first choice finishes and the neutral tool takes the rest (#703).

use intuicam_analysis::features::{FeatureKind, Side};

use crate::finding::Severity;
use crate::overrides::{OperationOverride, PlanOverrides};
use crate::plan::{OperationKind, Plan, PlanError, PlanRequest, SetupPlanOptions};

/// What the finding on material right-hand tools can not reach says.
pub(crate) const BEHIND_A_SHOULDER: &str = "behind a shoulder";

/// Whether `plan` leaves material behind a shoulder.
pub(crate) fn left(plan: &Plan) -> bool {
    plan.warnings
        .iter()
        .any(|w| w.severity >= Severity::Incomplete && w.message.contains(BEHIND_A_SHOULDER))
}

/// The findings of `plan` that say the part is not complete or not safe.
fn open_points(plan: &Plan) -> usize {
    plan.warnings
        .iter()
        .filter(|w| w.severity >= Severity::Incomplete)
        .count()
}

/// Whether `plan` leaves nothing open but a web to saw through.
pub(crate) fn whole(plan: &Plan) -> bool {
    open_points(plan) <= usize::from(plan.partial_parting.is_some())
}

/// Height (mm) from which a wall that faces the chuck rules a tool out. Lower ones, such as
/// the pieces of a rounded edge, are left to the plan. Planning choice, no standard.
const WALL: f64 = 0.5;

/// Whether a wall of the part that faces the chuck falls more steeply than `descent` degrees,
/// outside the grooves, which a blade plunges.
fn wall_steeper_than(req: &PlanRequest<'_>, descent: f64) -> bool {
    let in_groove = |z: f64| {
        req.features.iter().any(|f| {
            f.kind == FeatureKind::Groove
                && f.side == Side::Outer
                && (f.z_back - 1e-6..=f.z_front + 1e-6).contains(&z)
        })
    };
    req.profile.outer.windows(2).any(|w| {
        let (front, back) = (w[0], w[1]);
        let drop = front.r - back.r;
        // the part's own back face is parted off
        drop > WALL
            && back.z > -req.profile.length + 1e-6
            && drop.atan2((front.z - back.z).max(0.0)).to_degrees() > descent + 1e-6
            && !(in_groove(front.z) && in_groove(back.z))
    })
}

/// Plans with each neutral tool as the finishing tool, the front face still finished with
/// the first choice, then with each as the second finishing tool, and gives the first plan
/// that leaves nothing behind a shoulder.
/// `None` where there is none, or where the user has chosen the finishing tool.
pub(crate) fn finished_neutral(
    req: &PlanRequest<'_>,
    opts: &SetupPlanOptions,
    plan: impl Fn(&SetupPlanOptions) -> Result<Plan, PlanError>,
) -> Option<Plan> {
    let chosen = |kind| {
        opts.overrides
            .for_kind(kind)
            .is_some_and(|o| !o.enabled || o.tool_id.is_some())
    };
    if opts.rework || chosen(OperationKind::FinishTurning) {
        return None;
    }
    let (face, mut neutral) = crate::plan::finishing_tools(req.tools);
    let face = face?;
    // planning takes seconds, and no plan helps where the tool can not follow a wall
    neutral.retain(|id| {
        let tool = req.tools.tools.iter().find(|t| t.id == *id);
        tool.and_then(|t| t.geometry().ok())
            .is_some_and(|g| !wall_steeper_than(req, g.max_descent_deg()))
    });
    let all_of_it = neutral.iter().copied().find_map(|id| {
        let mut with = opts.clone();
        set_tool(&mut with.overrides, OperationKind::FinishTurning, id);
        if !chosen(OperationKind::FinishFacing) {
            set_tool(&mut with.overrides, OperationKind::FinishFacing, face);
        }
        let mut p = plan(&with).ok().filter(|p| !left(p))?;
        for op in &mut p.operations {
            // the planner chose the tool here, not the user
            if op.edited && opts.overrides.for_kind(op.kind).is_none() {
                op.edited = false;
                if let Some(reason) = op.reason.strip_suffix(" (edited)") {
                    op.reason = reason.to_string();
                }
            }
            if op.kind == OperationKind::FinishTurning && op.tool_id == id {
                op.reason
                    .push_str("; neutral, to follow both walls of the neck");
            }
        }
        Some(p)
    });
    // beside a square shoulder neither does it alone: the neutral one takes only what the
    // first left (#703)
    all_of_it.or_else(|| {
        neutral.into_iter().find_map(|id| {
            let with = SetupPlanOptions {
                second_finisher: Some(id.into()),
                ..opts.clone()
            };
            // back turning is another way, weighed against a second setup elsewhere
            let took_part = |p: &Plan| {
                let mut ops = p.operations.iter();
                ops.any(|o| o.tool_id == id)
                    && (p.operations.iter()).all(|o| o.kind != OperationKind::BackTurning)
            };
            plan(&with).ok().filter(|p| !left(p) && took_part(p))
        })
    })
}

/// `first`, or the plan with a neutral finishing tool where `first` leaves material behind
/// a shoulder and that one does not, and leaves no more open otherwise.
pub(crate) fn or_neutral(
    first: Plan,
    req: &PlanRequest<'_>,
    opts: &SetupPlanOptions,
    plan: impl Fn(&SetupPlanOptions) -> Result<Plan, PlanError>,
) -> Plan {
    if !left(&first) {
        return first;
    }
    finished_neutral(req, opts, plan)
        .filter(|p| open_points(p) < open_points(&first))
        .unwrap_or(first)
}

fn set_tool(ov: &mut PlanOverrides, kind: OperationKind, id: &str) {
    if let Some(o) = ov.operations.iter_mut().find(|o| o.kind == kind) {
        o.tool_id = Some(id.into());
    } else {
        ov.operations.push(OperationOverride {
            kind,
            tool_id: Some(id.into()),
            ..OperationOverride::default()
        });
    }
}
