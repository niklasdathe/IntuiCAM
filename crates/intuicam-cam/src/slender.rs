//! Thin work turned in the chuck alone (issue #556): the cuts light enough for it, and
//! whether a cut would yield it.
//!
//! The finishing force bends a thin pin away from the tool
//! ([`crate::plan::slenderness_findings`]), and a roughing pass at the depth a Ø30 bar takes
//! snaps it. Both forces fall with depth and feed (Kienzle), so before the part is refused
//! it is planned again with lighter cuts.

use intuicam_tooling::cutting::{theoretical_ra_um, CuttingData, OperationClass};
use intuicam_tooling::slenderness::second_moment;
use intuicam_tooling::{Material, Tool, ToolKind};

use crate::finding::Finding;
use crate::path::MoveKind;
use crate::plan::{kienzle_force, part_diameters, Operation, OperationKind, PASSIVE, SLENDER};
use crate::workpiece::Workpiece;

/// Upper limits of the cuts on the outside of thin work, and in its bore where its wall is thin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LightCuts {
    /// Depth (mm) and feed (mm/rev) of facing and roughing.
    pub rough: (f64, f64),
    /// Depth (mm) and feed (mm/rev) of finishing.
    pub finish: (f64, f64),
    /// Whether finishing keeps to it in the bore too: a thin wall bends under a cut from
    /// either side.
    pub in_bore: bool,
}

/// Length out of the chuck over the finished diameter up to which lighter cuts are tried.
/// Beyond it the work also sings (chatters), which the static bending does not show, so it is
/// left to a tailstock centre or a steady rest. A planning choice: the shop rule, 3
/// ([`intuicam_tooling::slenderness::MAX_UNSUPPORTED_SLENDERNESS`]), is for ordinary cuts and
/// stays a finding; no source was found for light ones.
pub(crate) const MAX_LENGTH_RATIO: f64 = 8.0;

/// The cuts tried one after the other. The lightest stays above the feed where a chip only
/// rubs ([`crate::load::MIN_FEED`]) and at a depth finishing inserts are still made for.
/// Planning choices, no standard.
pub(crate) const LIGHTER: [LightCuts; 4] = [
    LightCuts {
        rough: (1.0, 0.12),
        finish: (0.2, 0.08),
        in_bore: false,
    },
    LightCuts {
        rough: (0.6, 0.08),
        finish: (0.15, 0.06),
        in_bore: false,
    },
    LightCuts {
        rough: (0.4, 0.06),
        finish: (0.1, 0.05),
        in_bore: false,
    },
    LightCuts {
        rough: (0.25, 0.05),
        finish: (0.1, 0.05),
        in_bore: false,
    },
];

impl LightCuts {
    /// `c`, the cutting data of `tool`, no heavier than this.
    pub(crate) fn cap(
        &self,
        class: OperationClass,
        tool: &Tool,
        material: &Material,
        c: CuttingData,
    ) -> CuttingData {
        let ToolKind::Turning { internal, .. } = tool.kind else {
            return c;
        };
        let (depth, feed) = match class {
            OperationClass::Facing | OperationClass::Roughing if !internal => self.rough,
            OperationClass::Finishing if !internal || self.in_bore => self.finish,
            _ => return c,
        };
        let depth_of_cut = c.depth_of_cut.min(depth);
        let feed_per_rev = c.feed_per_rev.min(feed);
        CuttingData {
            depth_of_cut,
            feed_per_rev,
            // Kienzle: P ~ ap · f^(1 − mc)
            power_kw: c.power_kw * depth_of_cut / c.depth_of_cut.max(1e-9)
                * (feed_per_rev / c.feed_per_rev.max(1e-9)).powf(1.0 - material.mc),
            expected_ra_um: tool.geometry().map_or(c.expected_ra_um, |g| {
                Some(theoretical_ra_um(feed_per_rev, g.nose_radius))
            }),
            ..c
        }
    }
}

/// Bending stress (N/mm²) in a round section of outer diameter `d` and bore `bore` (mm)
/// under the moment `m` (N·mm): `σ = M / W`, `W = 2·I/D`.
fn bending_stress(m: f64, d: f64, bore: f64) -> f64 {
    m * d / 2.0 / second_moment(d, bore).max(1e-9)
}

/// Largest moment a force `F` moving along a beam of length `L` makes where it is clamped,
/// over `F·L`: 1 for a cantilever, and `√3/9` with the other end held in a centre
/// (`M = F·a·(L² − a²)/(2·L²)` at `a = L/√3`, Roark 7th ed., Table 8.1 case 1c).
fn lever(wp: &Workpiece) -> f64 {
    if wp.centre_hole.is_some() {
        3.0_f64.sqrt() / 9.0
    } else {
        1.0
    }
}

/// The finding when a cut on the outside bends the work beyond the strength of the
/// material: it stays bent or breaks off.
///
/// While a roughing pass runs, the work behind the tool has the diameter the pass before
/// left it, back to where that pass ended, and the full bar from there to the jaws. A
/// finishing pass finds the finished part and its allowance behind the tool. The cut
/// presses with Kienzle's force and the passive force VDI 3106 takes beside it. The work is
/// a beam clamped at the jaws (Euler–Bernoulli, `σ = M/W`).
pub(crate) fn snap_finding(
    wp: &Workpiece,
    material: &Material,
    operations: &[Operation],
) -> Option<Finding> {
    let strength = material.yield_strength?;
    let force = |ap: f64, op: &Operation| {
        let mut c = op.cutting;
        c.depth_of_cut = c.depth_of_cut.min(ap);
        kienzle_force(material, &c) * 1.0_f64.hypot(PASSIVE)
    };
    let bore = |z: f64| part_diameters(wp, z.max(-wp.length)).1;
    let (bar, hole) = (2.0 * wp.stock_radius, 2.0 * wp.stock_inner_radius);
    let overhang = wp.stock_front - wp.chuck_face;
    // force, stress, diameter, operation
    let mut worst: Option<(f64, f64, f64, OperationKind)> = None;
    let mut note = |f: f64, stress: f64, d: f64, op: &Operation| {
        if worst.is_none_or(|w| stress > w.1) {
            worst = Some((f, stress, d, op.kind));
        }
    };
    let share = lever(wp);
    let neck = crate::sections::rear_neck(wp);
    let in_sections = operations.iter().any(|o| o.section.is_some());
    for op in operations.iter().filter(|o| !o.internal) {
        // how far in front of the jaws the turning tool cuts at most
        let front = op.section.map_or(0.0, |s| s[0]);
        let overhang = op.section.map_or(overhang, |s| s[0] - wp.chuck_face);
        match op.kind {
            OperationKind::Facing => {
                let f = force(wp.stock_front, op);
                note(f, bending_stress(f * overhang, bar, hole), bar, op);
            }
            OperationKind::RoughTurning => {
                // radius left and where the pass ends, outermost first
                let mut passes: Vec<(f64, f64)> = op
                    .path
                    .segments()
                    .filter(|(a, m)| {
                        matches!(m.kind, MoveKind::Feed { .. })
                            && (m.to.r - a.r).abs() < 1e-6
                            && m.to.z < a.z - 1e-6
                            && m.to.z < -op.nose_radius // not the way in to the face
                    })
                    .map(|(a, m)| (a.r - op.nose_radius, m.to.z))
                    .filter(|p| p.0 < wp.stock_radius - 1e-6)
                    .collect();
                passes.sort_by(|a, b| b.0.total_cmp(&a.0));
                let (mut r, mut back) = (wp.stock_radius, wp.chuck_face);
                for (to, end) in passes {
                    if to < r - 1e-6 {
                        let f = force(r - to, op);
                        let (d, b) = (2.0 * r, bore(back).max(hole));
                        note(f, bending_stress(f * share * (front - back), d, b), d, op);
                        note(f, bending_stress(f * share * overhang, bar, hole), bar, op);
                        (r, back) = (to, end);
                    } else {
                        back = back.min(end);
                    }
                }
            }
            OperationKind::FinishTurning => {
                let f = force(f64::INFINITY, op);
                let allowance = 2.0 * op.cutting.depth_of_cut;
                for i in 1..=200 {
                    // sections also run on behind the part, to where it is cut off
                    let end = op.section.map_or(-wp.length, |s| s[1].min(-wp.length));
                    let z = end * f64::from(i) / 200.0;
                    if op.section.is_some_and(|s| !(s[1]..s[0]).contains(&z)) {
                        continue;
                    }
                    let (d, b) = match op.section {
                        Some(s) => crate::sections::diameters_in(wp, neck, s[1], z),
                        None => part_diameters(wp, z),
                    };
                    let d = (d + allowance).min(bar);
                    note(f, bending_stress(f * share * (front - z), d, b), d, op);
                }
                note(f, bending_stress(f * share * overhang, bar, hole), bar, op);
            }
            // cut last, when all of the thin work stands free
            OperationKind::Grooving | OperationKind::Threading | OperationKind::BackTurning
                if in_sections =>
            {
                let f = force(f64::INFINITY, op);
                let thin = |z: f64| crate::sections::diameters_in(wp, neck, f64::NEG_INFINITY, z).0;
                let at = |cut: f64| {
                    (1..=200)
                        .map(|i| -wp.length * f64::from(i) / 200.0)
                        .filter(|z| *z < cut)
                        .map(|z| (bending_stress(f * (cut - z), thin(z), bore(z)), z))
                        .fold((0.0, 0.0), |a: (f64, f64), b| if b.0 > a.0 { b } else { a })
                };
                let cut = op
                    .path
                    .segments()
                    .filter(|(_, m)| m.kind.cuts() && m.to.r < wp.stock_radius)
                    .map(|(_, m)| m.to.z)
                    .fold(f64::NEG_INFINITY, f64::max)
                    .min(0.0);
                let (stress, z) = at(cut);
                note(f, stress, thin(z), op);
            }
            _ => {}
        }
    }
    let (f, stress, d, kind) = worst.filter(|w| w.1 >= strength)?;
    Some(Finding::critical(format!(
        "{SLENDER}{} with {f:.0} N bends it to {stress:.0} N/mm² where it is Ø{d:.1}, above the \
         strength of {}, {strength:.0} N/mm² (M/W, beam clamped at the jaws): it stays bent or \
         breaks off",
        kind.label().to_lowercase(),
        material.id.to_uppercase()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: σ = 32·M/(π·d³) for a solid round bar, and Roark 7th ed., Table 8.1: a
    // propped cantilever under a moving force has its largest clamping moment, 0.1925·F·L,
    // with the force at 0.577·L.
    #[test]
    fn bending_stress_and_lever_follow_the_closed_forms() {
        let s = bending_stress(1000.0, 10.0, 0.0);
        assert!((s - 32_000.0 / (std::f64::consts::PI * 1000.0)).abs() < 1e-9);
        assert!((3.0_f64.sqrt() / 9.0 - 0.1925).abs() < 1e-4);
    }
}
