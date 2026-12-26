//! Turning thin work in sections (issue #578): each stretch is roughed and finished before
//! the bar behind it is turned.
//!
//! A pin turned over its whole length bends away from the tool as soon as it is thin: the
//! bend grows with the cube of its length (Euler–Bernoulli, `δ = F·L³/(3·E·I)`). Finished
//! from the front in short stretches, only the stretch being cut is thin. Behind it stands
//! the full bar, and nothing pushes on the finished pin in front of the tool.

use intuicam_geom::lathe::Zr;
use intuicam_tooling::slenderness::{youngs_modulus, Beam, Support, MAX_UNSUPPORTED_SLENDERNESS};
use intuicam_tooling::{Material, Quality};

use crate::finding::Finding;
use crate::plan::{part_diameters, FitZone, SLENDER};
use crate::workpiece::Workpiece;

/// Longest stretch in finished diameters. A planning choice, no standard: at 2 the stretch
/// itself bends `F·(2d)³/(3·E·I) = 54·F/(E·d)`, 11 µm for 42 N on Ø1 steel.
const LENGTH_RATIO: f64 = 2.0;

/// Shortest stretch (mm): shorter ones leave more marks than they gain stiffness. A planning
/// choice, no standard.
const SHORTEST: f64 = 1.0;

/// How close (mm) behind the end of a stretch a shoulder may stand to become its end.
const NEAR_SHOULDER: f64 = 0.5;

/// The stretches `[front, back]` the outside is turned in, front to back. The last ends
/// just behind the part, where a nose of radius `nose` has left its back edge: the blade
/// that cuts it off starts from the full bar, which holds it while the rear is turned.
pub(crate) fn stretches(wp: &Workpiece, nose: f64) -> Vec<[f64; 2]> {
    // on an edge that falls off towards the back the nose stands up to its radius further
    // behind the point it touches
    let radius = |z: f64| part_diameters(wp, z).0;
    let falls = radius(-wp.length + 0.01) < radius(-wp.length + nose) - 0.01;
    let behind = nose * if falls { 2.0 } else { 1.0 } + 0.1;
    let end = (-wp.length - behind).max(wp.remnant_start());
    let neck = rear_neck(wp);
    let mut out = Vec::new();
    let mut front = 0.0;
    while front > end {
        // as long as the thinnest place in it allows
        let mut back = front;
        let mut thinnest = f64::INFINITY;
        while back > end {
            let next = back - 0.1;
            thinnest = thinnest.min(diameters_in(wp, neck, end, next).0);
            if front - next > (LENGTH_RATIO * thinnest).max(SHORTEST) {
                break;
            }
            back = next;
        }
        if let Some(z) = shoulder(&wp.section, back) {
            if front - z > SHORTEST / 2.0 {
                back = z;
            }
        }
        if back - SHORTEST < -wp.length {
            back = end;
        }
        out.push([front, back]);
        front = back;
    }
    out
}

/// Radius the rear end keeps until it is cut off, over the radius in front of it. A planning
/// choice, no standard.
const REAR_NECK: f64 = 0.7;

/// Length (mm) of the rear end that is looked at for it. A planning choice, no standard.
const REAR_END: f64 = 2.0;

/// `(z, r)`: behind `z` the work keeps the radius `r` until it is cut off. A rear end that is
/// rounded or pointed would otherwise be turned down to a neck that carries nothing, with
/// the whole part in front of it. `None` when the rear end is no such neck.
pub(crate) fn rear_neck(wp: &Workpiece) -> Option<Zr> {
    let radius = |i: u32| {
        let z = -wp.length + REAR_END.min(wp.length) * f64::from(i) / 200.0;
        Zr::new(z, part_diameters(wp, z).0 / 2.0)
    };
    let keep = REAR_NECK * (1..=200).map(|i| radius(i).r).fold(0.0, f64::max);
    if radius(1).r >= keep {
        return None;
    }
    (1..=200)
        .map(radius)
        .find(|q| q.r >= keep)
        .map(|q| Zr::new(q.z, keep))
}

/// The neck of [`rear_neck`] and what to say about the material that stays there.
pub(crate) fn neck_finding(wp: &Workpiece) -> Option<(Zr, Finding)> {
    let n = rear_neck(wp)?;
    let finding = Finding::incomplete(format!(
        "thin part: its rear end keeps Ø{:.2} from z {:.2} to {:.2}, so that it carries the part \
         until it is cut off; what stays there is to be taken off by hand or in a second setup",
        2.0 * n.r,
        n.z,
        -wp.length
    ));
    Some((n, finding))
}

/// The z of a shoulder of the section near `z`.
fn shoulder(section: &[Zr], z: f64) -> Option<f64> {
    section
        .windows(2)
        .filter(|w| (w[0].z - w[1].z).abs() < 1e-3 && (w[0].r - w[1].r).abs() > 0.05)
        .map(|w| w[0].z)
        .filter(|q| (q - z).abs() <= NEAR_SHOULDER)
        .min_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs()))
}

/// Outer diameter and bore (mm) at `z` while the stretch that ends at `back` is finished:
/// the finished part in front of it, the bar behind.
pub(crate) fn diameters_in(wp: &Workpiece, neck: Option<Zr>, back: f64, z: f64) -> (f64, f64) {
    let (d, bore) = part_diameters(wp, z);
    if z < back {
        (2.0 * wp.stock_radius, bore)
    } else if z < -wp.length {
        // the little that is turned behind the part
        let r = part_diameters(wp, -wp.length + 0.01).0 / 2.0;
        (2.0 * neck.map_or(r, |n| n.r.max(r)), bore)
    } else if let Some(n) = neck.filter(|n| z < n.z) {
        (d.max(2.0 * n.r), bore)
    } else {
        (d, bore)
    }
}

/// The slenderness findings of a part finished in sections: each of `cuts` is a stretch and
/// its finishing force (N). The work is a stepped beam clamped at the jaws; the force acts
/// at the front of the stretch, where it bends it most. Nothing cuts further out.
pub(crate) fn findings(
    wp: &Workpiece,
    material: &Material,
    quality: &Quality,
    fits: &[FitZone],
    cuts: &[([f64; 2], f64)],
) -> Vec<Finding> {
    let (e, _) = youngs_modulus(material);
    let reach = -wp.chuck_face;
    let neck = rear_neck(wp);
    let mut out = Vec::new();
    // bend, share of the tolerance, front, force, tolerance, diameter
    let mut worst = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let mut fit_bends = vec![0.0_f64; fits.len()];
    for &([front, back], force) in cuts {
        let beam = Beam::sample(reach, e, 800, |x| {
            diameters_in(wp, neck, back, wp.chuck_face + x)
        });
        let bend_at = |z: f64| beam.deflection_at(force, z - wp.chuck_face, Support::ChuckOnly);
        let bend = bend_at(front);
        let d = (1..=20)
            .map(|i| front + (back.max(-wp.length) - front) * f64::from(i) / 20.0)
            .map(|z| diameters_in(wp, neck, back, z).0)
            .fold(2.0 * wp.stock_radius, f64::min)
            .max(0.1);
        let tol = quality.tolerance_at(d);
        if 2.0 * bend / tol > worst.1 {
            worst = (bend, 2.0 * bend / tol, front, force, tol, d);
        }
        for (fit, most) in fits.iter().zip(&mut fit_bends) {
            let at = fit.z_front.min(front);
            if at > fit.z_back.max(back) {
                *most = most.max(bend_at(at));
            }
        }
    }
    let (bend, share, front, force, tol, d) = worst;
    let what = format!(
        "{SLENDER}turned in {} sections from the front, each finished while the bar behind it is \
         still Ø{:.1}; under the {force:.0} N finishing force it bends {bend:.3} mm at most, at \
         z {front:.1}",
        cuts.len(),
        2.0 * wp.stock_radius,
    );
    if share > 1.0 {
        out.push(Finding::critical(format!(
            "{what}: Ø{d:.1} grows by {:.3} mm, more than its ±{tol:.3} mm tolerance; take a \
             thicker bar",
            2.0 * bend
        )));
        return out;
    }
    out.push(Finding::info(format!(
        "{what}. A fine mark can stay where two sections meet"
    )));
    for (fit, bend) in fits.iter().zip(fit_bends) {
        if 2.0 * bend > fit.width / 2.0 {
            out.push(Finding::quality(format!(
                "{}: under the finishing force the part can bend {bend:.4} mm away from the \
                 tool, so the diameter grows by up to {:.4} mm of its {:.4} mm zone; take a \
                 thicker bar, or a spring pass and measure",
                fit.name,
                2.0 * bend,
                fit.width
            )));
        }
    }
    let overhang = wp.stock_front - wp.chuck_face;
    let ratio = overhang / (2.0 * wp.stock_radius);
    if ratio > MAX_UNSUPPORTED_SLENDERNESS {
        out.push(Finding::quality(format!(
            "{SLENDER}the bar stands {overhang:.0} mm out of the chuck, {ratio:.1} times its \
             Ø{:.1}; beyond {MAX_UNSUPPORTED_SLENDERNESS:.0} times it needs a tailstock centre or \
             a steady rest (US Army TC 9-524, p. 7-30), which this plan does not set up",
            2.0 * wp.stock_radius
        )));
    }
    out
}
