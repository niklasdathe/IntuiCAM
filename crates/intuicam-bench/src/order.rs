//! Whether the operations come in an order an experienced turner would use (issue #184,
//! P6).
//!
//! Two views, neither of which knows how the planner orders its work:
//!
//! - **Rules** ([`judge`]): shop rules, each with the source it is taken from
//!   ([`Rule::source`]), are pairs of steps of which one must come first
//!   ([`Rule::requires`]). Each is followed, broken (with the pair) or not applicable. The
//!   fewest tool changes those pairs allow is computed exactly ([`fewest_changes`]) and
//!   compared with the changes made.
//! - **Reference programs** ([`crate::reference_jobs`]): the order of published worked
//!   examples, compared by Kendall's rank correlation ([`kendall_tau`]).
//!
//! The rules are held against the published examples too: a rule that an experienced
//! programmer's program breaks is no rule.

use std::collections::BTreeMap;

use intuicam_cam::{MoveKind, OperationKind, Plan};
use intuicam_nc::{MotionKind, NcProgram};
use serde::{Deserialize, Serialize};

use crate::check::CheckResult;

/// What a step of a process plan does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Work {
    /// Facing the front end.
    Face,
    /// A finishing pass over the front face.
    FinishFace,
    /// A centre hole, or a spot to start a drill in.
    CentreDrill,
    /// Drilling on the axis.
    Drill,
    /// Roughing the outside.
    RoughOutside,
    /// Finishing the outside.
    FinishOutside,
    /// Turning towards the tailstock behind a collar.
    BackTurn,
    /// Roughing the bore.
    RoughInside,
    /// Finishing the bore.
    FinishInside,
    /// Grooves and undercuts outside.
    GrooveOutside,
    /// Grooves and undercuts in the bore.
    GrooveInside,
    /// Outside thread.
    ThreadOutside,
    /// Inside thread.
    ThreadInside,
    /// Cutting the part off.
    PartOff,
}

impl Work {
    /// The work of a planned operation.
    #[must_use]
    pub fn of(kind: OperationKind, internal: bool) -> Self {
        match kind {
            OperationKind::Facing => Self::Face,
            OperationKind::FinishFacing => Self::FinishFace,
            OperationKind::Drilling => Self::Drill,
            OperationKind::CentreDrilling => Self::CentreDrill,
            OperationKind::RoughTurning => Self::RoughOutside,
            OperationKind::RoughBoring => Self::RoughInside,
            OperationKind::FinishTurning => Self::FinishOutside,
            OperationKind::FinishBoring | OperationKind::RestBoring => Self::FinishInside,
            OperationKind::BackTurning => Self::BackTurn,
            OperationKind::Grooving if internal => Self::GrooveInside,
            OperationKind::Grooving | OperationKind::FaceGrooving => Self::GrooveOutside,
            OperationKind::Threading if internal => Self::ThreadInside,
            OperationKind::Threading => Self::ThreadOutside,
            OperationKind::PartingOff => Self::PartOff,
        }
    }

    /// Display name.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::FinishFace => "finish the face",
            Self::CentreDrill => "centre drill",
            Self::Drill => "drill",
            Self::RoughOutside => "rough outside",
            Self::FinishOutside => "finish outside",
            Self::BackTurn => "back turn",
            Self::RoughInside => "rough bore",
            Self::FinishInside => "finish bore",
            Self::GrooveOutside => "groove outside",
            Self::GrooveInside => "groove in bore",
            Self::ThreadOutside => "thread outside",
            Self::ThreadInside => "thread in bore",
            Self::PartOff => "part off",
        }
    }
}

/// One step of a process plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderStep {
    /// What it does.
    pub work: Work,
    /// The tool, by any name that tells tools apart.
    pub tool: String,
    /// The z-range it cuts `(back, front)` (mm); `None` when not known, which is then
    /// taken to meet every other range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<(f64, f64)>,
}

impl OrderStep {
    /// Whether the two steps cut at a common z, grooves and threads that only touch
    /// included.
    fn meets(&self, other: &Self) -> bool {
        match (self.z, other.z) {
            (Some(a), Some(b)) => a.0 <= b.1 + 1e-6 && b.0 <= a.1 + 1e-6,
            _ => true,
        }
    }
}

/// The steps of a plan, in its order.
#[must_use]
pub fn steps_of_plan(plan: &Plan) -> Vec<OrderStep> {
    plan.operations
        .iter()
        .map(|o| {
            let z = o
                .path
                .segments()
                .filter(|(_, m)| !matches!(m.kind, MoveKind::Rapid))
                .flat_map(|(a, m)| [a.z, m.to.z])
                .fold(None, |r: Option<(f64, f64)>, z| {
                    Some(r.map_or((z, z), |(lo, hi)| (lo.min(z), hi.max(z))))
                });
            // the path is that of one corner of a blade: the groove is a blade wider
            let blade = if o.kind == OperationKind::Grooving {
                o.outline
                    .iter()
                    .fold((0.0_f64, 0.0_f64), |(lo, hi), p| (lo.min(p.z), hi.max(p.z)))
            } else {
                (0.0, 0.0)
            };
            // thin work turned in sections: each is finished before the next is roughed, so
            // the rules hold section by section, and neighbours do not meet
            let z = match o.section {
                Some([front, back]) => Some((back + 1e-3, front - 1e-3)),
                None => z.map(|(lo, hi)| (lo + blade.0, hi + blade.1)),
            };
            OrderStep {
                work: Work::of(o.kind, o.internal),
                tool: format!("T{}", o.tool_number),
                z,
            }
        })
        .collect()
}

/// A rule for the order of operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rule {
    /// The front end is faced before anything else is cut.
    FaceFirst,
    /// A surface is roughed before it is finished.
    RoughBeforeFinish,
    /// A hole is drilled before it is bored.
    DrillBeforeBoring,
    /// A diameter is finished before a groove is cut into it.
    FinishBeforeGroove,
    /// A diameter is finished before it is threaded.
    FinishBeforeThread,
    /// The undercut a thread runs into is cut before the thread.
    UndercutBeforeThread,
    /// A thin-walled part is drilled and bored rough before its outside is finished.
    ThinWallInsideFirst,
    /// The part is cut off last.
    PartOffLast,
}

impl Rule {
    /// Every rule.
    pub const ALL: [Self; 8] = [
        Self::FaceFirst,
        Self::RoughBeforeFinish,
        Self::DrillBeforeBoring,
        Self::FinishBeforeGroove,
        Self::FinishBeforeThread,
        Self::UndercutBeforeThread,
        Self::ThinWallInsideFirst,
        Self::PartOffLast,
    ];

    /// The rule in words.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::FaceFirst => "face the end first",
            Self::RoughBeforeFinish => "rough before finishing",
            Self::DrillBeforeBoring => "drill before boring",
            Self::FinishBeforeGroove => "finish a diameter before grooving it",
            Self::FinishBeforeThread => "finish a diameter before threading it",
            Self::UndercutBeforeThread => "cut a thread's undercut before the thread",
            Self::ThinWallInsideFirst => "rough the bore of a thin wall before finishing outside",
            Self::PartOffLast => "part off last",
        }
    }

    /// Where the rule is taken from.
    #[must_use]
    pub fn source(self) -> &'static str {
        match self {
            Self::FaceFirst => "US Army TC 9-524 (1996) p. 7-22 (the end is machined flat before it is centre-drilled); first step of every reference job",
            Self::RoughBeforeFinish => "US Army TC 9-524 (1996) p. 7-29 (a roughing cut followed by a finishing cut)",
            Self::DrillBeforeBoring => "Virasak, Manufacturing Processes 4-5, unit 4 (boring, step 2: face, spot and drill the hole)",
            Self::FinishBeforeGroove => "reference jobs (Siemens SCE 700-010 and 700-020: grooving after finishing); no standard",
            Self::FinishBeforeThread => "reference jobs (IHK PAL example 3, Siemens SCE 700-010 and 700-020: threading after finishing); no standard",
            Self::UndercutBeforeThread => "US Army TC 9-524 (1996) p. 7-32 (a groove gives the tool room to run out in later threading)",
            Self::ThinWallInsideFirst => "unverified: shop practice named in issue #184, no source found yet",
            Self::PartOffLast => "US Army TC 9-524 (1996) p. 7-33 (parting after the other operations have been completed)",
        }
    }

    /// Whether this rule puts step `a` before step `b`.
    #[must_use]
    pub fn requires(self, a: &OrderStep, b: &OrderStep, part: &PartFacts) -> bool {
        use Work as W;
        match self {
            Self::FaceFirst => a.work == W::Face && b.work != W::Face,
            Self::RoughBeforeFinish => {
                matches!(
                    (a.work, b.work),
                    (W::Face, W::FinishFace)
                        | (W::RoughOutside, W::FinishOutside)
                        | (W::RoughInside, W::FinishInside)
                ) && a.meets(b)
            }
            Self::DrillBeforeBoring => {
                a.work == W::Drill
                    && matches!(
                        b.work,
                        W::RoughInside | W::FinishInside | W::GrooveInside | W::ThreadInside
                    )
            }
            Self::FinishBeforeGroove => {
                matches!(
                    (a.work, b.work),
                    (W::FinishOutside, W::GrooveOutside) | (W::FinishInside, W::GrooveInside)
                ) && a.meets(b)
            }
            Self::FinishBeforeThread => {
                matches!(
                    (a.work, b.work),
                    (W::FinishOutside, W::ThreadOutside) | (W::FinishInside, W::ThreadInside)
                ) && a.meets(b)
            }
            Self::UndercutBeforeThread => {
                matches!(
                    (a.work, b.work),
                    (W::GrooveOutside, W::ThreadOutside) | (W::GrooveInside, W::ThreadInside)
                ) && a.z.is_some()
                    && b.z.is_some()
                    && a.meets(b)
            }
            Self::ThinWallInsideFirst => {
                part.thin_wall && a.work == W::RoughInside && b.work == W::FinishOutside
            }
            Self::PartOffLast => a.work != W::PartOff && b.work == W::PartOff,
        }
    }
}

/// Wall over outer diameter below which a bored part counts as thin-walled. No standard
/// gives a limit: **unverified** shop rule.
pub const THIN_WALL: f64 = 0.1;

/// What the rules must know about the part.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PartFacts {
    /// The thinnest wall is under [`THIN_WALL`] times the outer diameter.
    pub thin_wall: bool,
}

impl PartFacts {
    /// The facts of a part with this outside and bore (front to back).
    #[must_use]
    pub fn of(outer: &[intuicam_geom::lathe::Zr], inner: &[intuicam_geom::lathe::Zr]) -> Self {
        let r = outer.iter().map(|p| p.r).fold(0.0, f64::max);
        let wall = inner
            .iter()
            .filter(|p| p.r > 1e-6)
            .filter_map(|p| {
                // the outside at this z, the smaller where a shoulder stands
                outer
                    .windows(2)
                    .filter(|w| {
                        (w[0].z.min(w[1].z)..=w[0].z.max(w[1].z)).contains(&p.z)
                            && (w[0].z - w[1].z).abs() > 1e-9
                    })
                    .map(|w| {
                        let t = (p.z - w[0].z) / (w[1].z - w[0].z);
                        w[0].r + t * (w[1].r - w[0].r)
                    })
                    .reduce(f64::min)
                    .map(|o| o - p.r)
            })
            .fold(f64::INFINITY, f64::min);
        Self {
            thin_wall: wall < THIN_WALL * 2.0 * r,
        }
    }
}

/// How a rule fared on a process plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Every pair it orders comes in its order.
    Followed,
    /// A pair comes the wrong way round.
    Broken(String),
    /// The plan has no pair it orders.
    NotApplicable,
}

/// Scores every rule on `steps`.
#[must_use]
pub fn judge(steps: &[OrderStep], part: &PartFacts) -> Vec<(Rule, Verdict)> {
    Rule::ALL
        .into_iter()
        .map(|rule| {
            let mut applies = false;
            for (i, a) in steps.iter().enumerate() {
                for (j, b) in steps.iter().enumerate() {
                    if i == j || !rule.requires(a, b, part) {
                        continue;
                    }
                    applies = true;
                    if i > j {
                        return (
                            rule,
                            Verdict::Broken(format!(
                                "step {} ({}) comes before step {} ({})",
                                j + 1,
                                b.work.label(),
                                i + 1,
                                a.work.label()
                            )),
                        );
                    }
                }
            }
            (
                rule,
                if applies {
                    Verdict::Followed
                } else {
                    Verdict::NotApplicable
                },
            )
        })
        .collect()
}

/// Tool changes of a plan: how often a step uses another tool than the one before.
#[must_use]
pub fn changes(steps: &[OrderStep]) -> usize {
    steps.windows(2).filter(|w| w[0].tool != w[1].tool).count()
}

/// Longest plan [`fewest_changes`] solves (it visits every subset of the steps).
const MAX_STEPS: usize = 16;

/// The fewest tool changes any order of `steps` that keeps every rule needs, and one such
/// order: exact, by dynamic programming over the sets of steps already done. `None` for
/// more than 16 steps, or when the rules contradict each other.
#[must_use]
pub fn fewest_changes(steps: &[OrderStep], part: &PartFacts) -> Option<(usize, Vec<usize>)> {
    let n = steps.len();
    if n > MAX_STEPS {
        return None;
    }
    if n == 0 {
        return Some((0, Vec::new()));
    }
    let before: Vec<u32> = (0..n)
        .map(|j| {
            (0..n)
                .filter(|&i| {
                    i != j
                        && Rule::ALL
                            .iter()
                            .any(|r| r.requires(&steps[i], &steps[j], part))
                })
                .fold(0, |m, i| m | 1 << i)
        })
        .collect();
    // least changes to have done `mask` ending with step `last`, and the step before it
    let full = (1_usize << n) - 1;
    let mut best: Vec<Vec<Option<(usize, usize)>>> = vec![vec![None; n]; full + 1];
    for j in (0..n).filter(|&j| before[j] == 0) {
        best[1 << j][j] = Some((0, j));
    }
    for mask in 1..=full {
        for last in 0..n {
            let Some((c, _)) = best[mask][last] else {
                continue;
            };
            for j in (0..n).filter(|&j| mask & 1 << j == 0) {
                if before[j] as usize & !mask != 0 {
                    continue;
                }
                let c = c + usize::from(steps[j].tool != steps[last].tool);
                let slot = &mut best[mask | 1 << j][j];
                if slot.is_none_or(|(old, _)| c < old) {
                    *slot = Some((c, last));
                }
            }
        }
    }
    let mut last = (0..n)
        .filter(|&j| best[full][j].is_some())
        .min_by_key(|&j| best[full][j])?;
    let least = best[full][last]?.0;
    let (mut mask, mut order) = (full, vec![last]);
    while mask.count_ones() > 1 {
        let (_, prev) = best[mask][last]?;
        mask &= !(1 << last);
        last = prev;
        order.push(last);
    }
    order.reverse();
    Some((least, order))
}

/// Kendall's rank correlation τ of two orders of the same `n` items without ties:
/// `(concordant − discordant) / (n·(n − 1)/2)`; 1 for the same order, −1 for the reverse
/// (M. G. Kendall, *Biometrika* 30 (1938) 81–93). Items only one order has are left out.
/// Returns τ and the pairs `(a, b)` that `ours` has the other way round than `theirs`;
/// `None` when fewer than two items are common.
#[must_use]
pub fn kendall_tau<T: Copy + PartialEq>(ours: &[T], theirs: &[T]) -> Option<(f64, Vec<(T, T)>)> {
    let place = |x: T| ours.iter().position(|&y| y == x);
    let common: Vec<(T, usize)> = theirs
        .iter()
        .filter_map(|&x| place(x).map(|i| (x, i)))
        .collect();
    let n = common.len();
    if n < 2 {
        return None;
    }
    let mut swapped = Vec::new();
    for (i, a) in common.iter().enumerate() {
        for b in &common[i + 1..] {
            if a.1 > b.1 {
                swapped.push((a.0, b.0));
            }
        }
    }
    #[allow(clippy::cast_precision_loss)]
    let tau = 1.0 - 2.0 * swapped.len() as f64 / (n * (n - 1) / 2) as f64;
    Some((tau, swapped))
}

/// The kinds of work of `steps`, each where it first comes.
#[must_use]
pub fn first_works(steps: &[OrderStep]) -> Vec<Work> {
    let mut out = Vec::new();
    for s in steps {
        if !out.contains(&s.work) {
            out.push(s.work);
        }
    }
    out
}

/// The tools of the cutting moves of a program read back, in order, repeats left out.
#[must_use]
pub fn posted_tools(nc: &NcProgram) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for m in &nc.motions {
        if let (Some(t), false) = (m.tool, matches!(m.kind, MotionKind::Rapid)) {
            if out.last() != Some(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// The checks of a plan's order: `order-posted` (the program cuts with the tools in the
/// plan's order), one per rule that applies (`order-<rule>`), and `order-changes`.
#[must_use]
pub fn checks(plan: &Plan, posted: Option<&NcProgram>, part: &PartFacts) -> Vec<CheckResult> {
    let steps = steps_of_plan(plan);
    let mut out = Vec::new();
    if let Some(nc) = posted {
        let mut planned: Vec<u32> = plan.operations.iter().map(|o| o.tool_number).collect();
        planned.dedup();
        let cut = posted_tools(nc);
        out.push(CheckResult::outcome(
            "order-posted",
            "the program as the independent ISO 6983 reader reads it",
            planned == cut,
            format!("planned {planned:?}, posted {cut:?}"),
        ));
    }
    for (rule, verdict) in judge(&steps, part) {
        let name = format!("order-{}", rule_name(rule));
        match verdict {
            Verdict::NotApplicable => {}
            Verdict::Followed => out.push(CheckResult::outcome(
                &name,
                rule.source(),
                true,
                rule.text().into(),
            )),
            Verdict::Broken(why) => out.push(CheckResult::outcome(
                &name,
                rule.source(),
                false,
                format!("{}: {why}", rule.text()),
            )),
        }
    }
    if let Some((least, order)) = fewest_changes(&steps, part) {
        let made = changes(&steps);
        let mut detail = format!("{made} tool changes, {least} needed");
        if made > least {
            let order: Vec<String> = order
                .iter()
                .map(|&i| format!("{} {}", steps[i].tool, steps[i].work.label()))
                .collect();
            detail += &format!(", e.g. {}", order.join(", "));
        }
        #[allow(clippy::cast_precision_loss)]
        out.push(CheckResult::measured(
            "order-changes",
            "closed form: the least tool changes over every order that keeps the rules",
            made as f64,
            least as f64,
            detail,
        ));
    }
    out
}

/// The rule's name in check names and JSON.
#[must_use]
pub fn rule_name(rule: Rule) -> &'static str {
    match rule {
        Rule::FaceFirst => "face-first",
        Rule::RoughBeforeFinish => "rough-before-finish",
        Rule::DrillBeforeBoring => "drill-before-boring",
        Rule::FinishBeforeGroove => "finish-before-groove",
        Rule::FinishBeforeThread => "finish-before-thread",
        Rule::UndercutBeforeThread => "undercut-before-thread",
        Rule::ThinWallInsideFirst => "thin-wall-inside-first",
        Rule::PartOffLast => "part-off-last",
    }
}

/// Counts of verdicts per rule over many plans: `(followed, broken, not applicable)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleTally(pub BTreeMap<Rule, (usize, usize, usize)>);

impl RuleTally {
    /// Adds the verdicts of one plan.
    pub fn add(&mut self, verdicts: &[(Rule, Verdict)]) {
        for (r, v) in verdicts {
            let c = self.0.entry(*r).or_default();
            match v {
                Verdict::Followed => c.0 += 1,
                Verdict::Broken(_) => c.1 += 1,
                Verdict::NotApplicable => c.2 += 1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::Zr;

    fn step(work: Work, tool: &str, z: Option<(f64, f64)>) -> OrderStep {
        OrderStep {
            work,
            tool: tool.into(),
            z,
        }
    }

    // Reference: Kendall's definition: 1 for equal orders, −1 for reversed ones, and one
    // exchanged neighbour pair of n = 4 leaves (5 − 1)/6 = 2/3.
    #[test]
    fn tau_follows_its_definition() {
        let a = [1, 2, 3, 4];
        assert_eq!(kendall_tau(&a, &a).unwrap().0, 1.0);
        assert_eq!(kendall_tau(&a, &[4, 3, 2, 1]).unwrap().0, -1.0);
        let (tau, swapped) = kendall_tau(&a, &[1, 3, 2, 4]).unwrap();
        assert!((tau - 2.0 / 3.0).abs() < 1e-12);
        assert_eq!(swapped, [(3, 2)]);
        // items only one side has do not count
        assert_eq!(kendall_tau(&a, &[9, 1, 4]).unwrap().0, 1.0);
        assert!(kendall_tau(&a, &[9, 1]).is_none());
    }

    // Reference: the rules' own wording: each pair is spoiled in turn.
    #[test]
    fn each_rule_catches_its_pair_the_wrong_way_round() {
        use Work as W;
        let thin = PartFacts { thin_wall: true };
        let near = Some((-10.0, 0.0));
        for (rule, first, second) in [
            (Rule::FaceFirst, W::Face, W::Drill),
            (Rule::RoughBeforeFinish, W::RoughOutside, W::FinishOutside),
            (Rule::RoughBeforeFinish, W::RoughInside, W::FinishInside),
            (Rule::DrillBeforeBoring, W::Drill, W::RoughInside),
            (Rule::FinishBeforeGroove, W::FinishOutside, W::GrooveOutside),
            (Rule::FinishBeforeThread, W::FinishInside, W::ThreadInside),
            (
                Rule::UndercutBeforeThread,
                W::GrooveOutside,
                W::ThreadOutside,
            ),
            (Rule::ThinWallInsideFirst, W::RoughInside, W::FinishOutside),
            (Rule::PartOffLast, W::ThreadOutside, W::PartOff),
        ] {
            let verdict = |steps: &[OrderStep]| {
                judge(steps, &thin)
                    .into_iter()
                    .find(|(r, _)| *r == rule)
                    .unwrap()
                    .1
            };
            let (a, b) = (step(first, "A", near), step(second, "B", near));
            assert_eq!(verdict(&[a.clone(), b.clone()]), Verdict::Followed);
            assert!(matches!(verdict(&[b, a.clone()]), Verdict::Broken(_)));
            assert_eq!(verdict(&[a]), Verdict::NotApplicable);
        }
        // a groove elsewhere on the part is no undercut of the thread
        let far = [
            step(W::ThreadOutside, "A", near),
            step(W::GrooveOutside, "B", Some((-40.0, -30.0))),
        ];
        assert!(judge(&far, &thin)
            .iter()
            .all(|(_, v)| !matches!(v, Verdict::Broken(_))));
    }

    // Reference: counted by hand. Two tools that each rough and finish need one change
    // when each tool may do its work in one go, and two when the finish of the first has
    // to wait for the second.
    #[test]
    fn the_fewest_changes_are_exact() {
        use Work as W;
        let part = PartFacts::default();
        let steps = [
            step(W::RoughOutside, "A", None),
            step(W::RoughInside, "B", None),
            step(W::FinishOutside, "A", None),
            step(W::FinishInside, "B", None),
        ];
        assert_eq!(changes(&steps), 3);
        let (least, order) = fewest_changes(&steps, &part).unwrap();
        assert_eq!(least, 1);
        let ordered: Vec<OrderStep> = order.iter().map(|&i| steps[i].clone()).collect();
        assert_eq!(changes(&ordered), 1);
        let thin = PartFacts { thin_wall: true };
        assert_eq!(fewest_changes(&steps, &thin).unwrap().0, 1, "B first");
        let cut_off = [
            step(W::GrooveOutside, "P", None),
            step(W::ThreadOutside, "T", None),
            step(W::PartOff, "P", None),
        ];
        assert_eq!(fewest_changes(&cut_off, &part).unwrap().0, 1);
    }

    // Reference: arithmetic: a Ø20 tube with a Ø17 bore has a 1.5 mm wall, 7.5 % of its
    // diameter; with a Ø10 bore 25 %.
    #[test]
    fn thin_walls() {
        let outer = [Zr::new(0.0, 0.0), Zr::new(0.0, 10.0), Zr::new(-30.0, 10.0)];
        let bore = |r| [Zr::new(0.0, r), Zr::new(-30.0, r)];
        assert!(PartFacts::of(&outer, &bore(8.5)).thin_wall);
        assert!(!PartFacts::of(&outer, &bore(5.0)).thin_wall);
        assert!(!PartFacts::of(&outer, &[]).thin_wall);
    }
}
