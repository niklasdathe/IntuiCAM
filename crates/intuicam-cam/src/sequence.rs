//! The order of the operations of one setup, with the fewest tool changes (issue #525).
//!
//! The outside and the bore are cut in two chains, each of which was planned step on step
//! (the material one operation leaves is what the next one meets), so a chain keeps its
//! order. How the chains are merged is free but for a few pairs ([`must_precede`]): the
//! end is faced first, the part is cut off last, and a thin wall is bored rough before its
//! outside is finished, because roughing heats and bends it most. Of the merges left, the one
//! with the fewest tool changes is taken; among equals one that roughs the bore before it
//! finishes the outside, then one that finishes the face before the bore, so that the bar does not also cut what stands on the face, and then the one nearest
//! the order the operations came in. That is exact: both chains are walked at once, and every state (how
//! much of each chain is done, and which was cut last) is visited once.
//!
//! No standard gives an order of operations. The pairs are those of the machining textbooks
//! named at [`must_precede`].

use crate::plan::{Operation, OperationKind};

/// Wall over outer diameter below which a bored part counts as thin-walled. No standard
/// gives a limit: **unverified** shop rule.
pub(crate) const THIN_WALL: f64 = 0.1;

/// What ties the outside and the bore of a part together.
pub(crate) struct Ties {
    /// Numbers of the spotting drills, which break the edge on the finished face.
    pub spotting: Vec<u32>,
    /// The outside is finished before the hole is drilled.
    pub drill_last: bool,
    /// The thinnest wall is under [`THIN_WALL`] times the outer diameter.
    pub thin_wall: bool,
}

/// Whether the operation belongs to the bore.
fn inside(o: &Operation) -> bool {
    o.internal || o.kind == OperationKind::Drilling
}

/// Whether `a` of one chain must come before `b` of the other.
///
/// - Facing first: US Army TC 9-524 (1996) p. 7-22. Cutting off last: p. 7-33.
/// - `thin_wall`: the bore is roughed before the outside is finished: shop practice,
///   **unverified**.
/// - The face is finished before a spotting drill breaks the edge on it, so that the edge
///   keeps its size.
/// - `drill_last`: the hole is drilled after the outside, whose cut would bend the wall.
fn must_precede(a: &Operation, b: &Operation, ties: &Ties) -> bool {
    use OperationKind as K;
    if a.kind == K::Facing || b.kind == K::PartingOff {
        return true;
    }
    if a.kind == K::PartingOff {
        return false;
    }
    if ties.thin_wall && a.kind == K::RoughBoring && !inside(b) {
        return matches!(
            b.kind,
            K::FinishTurning | K::BackTurning | K::Grooving | K::FaceGrooving | K::Threading
        );
    }
    if b.kind == K::Drilling && !inside(a) {
        return ties.drill_last
            || (a.kind == K::FinishFacing && ties.spotting.contains(&b.tool_number));
    }
    false
}

/// Tool changes, whether the bore is roughed after the outside is finished, whether the face
/// is finished after the bore, pairs turned round.
type Cost = (usize, bool, bool, usize);

/// The order (indices into `operations`) with the fewest tool changes.
pub(crate) fn fewest_tool_changes(operations: &[Operation], ties: &Ties) -> Vec<usize> {
    if operations.is_empty() {
        return Vec::new();
    }
    let (bore, outside): (Vec<usize>, Vec<usize>) =
        (0..operations.len()).partition(|&i| inside(&operations[i]));
    let chains = [&outside, &bore];
    // cost of the best way to each state, and the chain cut before; a state is (done outside, done inside, chain cut last)
    let width = bore.len() + 1;
    let at = |done: [usize; 2], last: usize| (done[0] * width + done[1]) * 2 + last;
    let mut best: Vec<Option<(Cost, usize)>> = vec![None; (outside.len() + 1) * width * 2];
    let allowed = |done: [usize; 2], chain: usize| {
        let next = &operations[chains[chain][done[chain]]];
        // nothing still to do in the other chain has to come first
        !chains[1 - chain][done[1 - chain]..]
            .iter()
            .any(|&i| must_precede(&operations[i], next, ties))
    };
    for o in 0..=outside.len() {
        for b in 0..=bore.len() {
            for last in 0..2 {
                let done = [o, b];
                let start = o + b == 0;
                let cost = match best[at(done, last)] {
                    Some((c, _)) => c,
                    None if start && last == 0 => (0, false, false, 0),
                    None => continue,
                };
                for chain in 0..2 {
                    if done[chain] == chains[chain].len() || !allowed(done, chain) {
                        continue;
                    }
                    let i = chains[chain][done[chain]];
                    let change = !start && {
                        let before = chains[last][done[last] - 1];
                        operations[before].tool_number != operations[i].tool_number
                    };
                    let turned = chains[1 - chain][done[1 - chain]..]
                        .iter()
                        .filter(|&&j| j < i)
                        .count();
                    let kind = operations[i].kind;
                    let done_kind = |chain: &[usize], k: OperationKind| {
                        chain.iter().any(|&j| operations[j].kind == k)
                    };
                    let rough_late = kind == OperationKind::RoughBoring
                        && done_kind(&outside[..o], OperationKind::FinishTurning);
                    let face_late = kind == OperationKind::FinishFacing
                        && done_kind(&bore[..b], OperationKind::FinishBoring);
                    let c = (
                        cost.0 + usize::from(change),
                        cost.1 || rough_late,
                        cost.2 || face_late,
                        cost.3 + turned,
                    );
                    let mut to = done;
                    to[chain] += 1;
                    let slot = &mut best[at(to, chain)];
                    if slot.is_none_or(|(old, _)| c < old) {
                        *slot = Some((c, last));
                    }
                }
            }
        }
    }
    let mut done = [outside.len(), bore.len()];
    let Some(mut last) = (0..2)
        .filter(|&l| best[at(done, l)].is_some())
        .min_by_key(|&l| best[at(done, l)])
    else {
        debug_assert!(false, "the pairs contradict each other");
        return (0..operations.len()).collect();
    };
    let mut order = Vec::with_capacity(operations.len());
    while done != [0, 0] {
        let (_, before) = best[at(done, last)].expect("a state on the best way");
        done[last] -= 1;
        order.push(chains[last][done[last]]);
        last = before;
    }
    order.reverse();
    order
}
