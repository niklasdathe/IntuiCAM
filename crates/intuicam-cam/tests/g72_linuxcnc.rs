//! Transverse roughing compared with LinuxCNC's G72 (facing) cycle on the same profile.
//!
//! Reference: the canonical machine commands LinuxCNC's interpreter produces for a
//! G72 cycle on a stepped disc (`tests/reference/linuxcnc/g72_stepped_disc.*`, see
//! `SOURCE.md` there), made with the same `rs274` build as the G71 reference (which it
//! reproduces byte for byte). LinuxCNC moves a point; our roughing moves a CNMG 120408
//! with a 0.8 mm nose. Both leave the 0.2 mm allowance D around the profile, so their
//! passes end on the same offset profile and the material each leaves agrees, except
//! for the fillet of the nose radius in the one concave corner (hub to flange face),
//! of area `rε²(1 − π/4)` (closed form, as in `g71_linuxcnc.rs`).

use std::f64::consts::PI;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_analysis::{StockSpec, TurnProfile};
use intuicam_cam::config::{polygon, rect, ConfigSpace};
use intuicam_cam::ops::{contour_chain, contour_pass, rough_face};
use intuicam_cam::shape::{turning_outline, ARC_TOLERANCE};
use intuicam_cam::simulate::verify;
use intuicam_cam::workpiece::Workpiece;
use intuicam_cam::MoveKind;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::ToolLibrary;

const CANON: &str = include_str!("../../../tests/reference/linuxcnc/g72_stepped_disc.canon");
const D: f64 = 0.2;
const AP: f64 = 1.0;

/// Feed moves of the reference as a polyline of (z, r), arcs sampled every 1°.
fn reference_moves() -> Vec<(bool, Zr)> {
    let mut out = Vec::new();
    let mut at = Zr::new(f64::NAN, f64::NAN);
    for line in CANON.lines() {
        let args = |s: &str| -> Vec<f64> {
            s.split('(')
                .nth(1)
                .unwrap()
                .trim_end_matches(')')
                .split(',')
                .map(|v| v.trim().parse().unwrap())
                .collect()
        };
        if line.starts_with("STRAIGHT_TRAVERSE") || line.starts_with("STRAIGHT_FEED") {
            let a = args(line);
            at = Zr::new(a[2], a[0]);
            out.push((line.starts_with("STRAIGHT_FEED"), at));
        } else if line.starts_with("ARC_FEED") {
            // XZ plane: ARC_FEED(end z, end x, centre z, centre x, rotation, ...)
            let a = args(line);
            let (end, c) = (Zr::new(a[0], a[1]), Zr::new(a[2], a[3]));
            let r = (at - c).length();
            let a0 = (at.r - c.r).atan2(at.z - c.z);
            let mut a1 = (end.r - c.r).atan2(end.z - c.z);
            // the short way round (the reference arcs are fillets under 180°)
            while a1 - a0 > PI {
                a1 -= 2.0 * PI;
            }
            while a0 - a1 > PI {
                a1 += 2.0 * PI;
            }
            let n = ((a1 - a0).abs().to_degrees().ceil() as usize).max(1);
            for k in 1..=n {
                let t = a0 + (a1 - a0) * k as f64 / n as f64;
                out.push((true, Zr::new(c.z + r * t.cos(), c.r + r * t.sin())));
            }
            at = end;
        }
    }
    out
}

/// The disc of the reference program: hub r 12 for z ∈ [−4, 0], flange r 25 for
/// z ∈ [−10, −4], from a Ø64 bar.
fn disc() -> Workpiece {
    let profile = TurnProfile {
        face_recesses: Vec::new(),
        outer: [
            (0.0, 0.0),
            (0.0, 12.0),
            (-4.0, 12.0),
            (-4.0, 25.0),
            (-10.0, 25.0),
            (-10.0, 0.0),
        ]
        .iter()
        .map(|&(z, r)| Zr::new(z, r))
        .collect(),
        inner: vec![],
        length: 10.0,
        max_radius: 25.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 64.0,
        length: 40.0,
        front_allowance: 0.0,
        chuck_face_z: -25.0,
        parting_z: -10.0,
        fits_chuck: true,
        reason: String::new(),
    };
    Workpiece::new(&profile, &stock, 3.0)
}

fn roughing(wp: &Workpiece) -> (Vec<Zr>, f64, ConfigSpace, intuicam_cam::Toolpath) {
    let lib = ToolLibrary::default_lathe();
    let g = lib.get("od-rough").unwrap().geometry().unwrap();
    let rn = g.nose_radius;
    let k = turning_outline(&g);
    let cs = ConfigSpace::new(&wp.protected(D), &k);
    let path = rough_face(&cs, 32.0, 0.0, wp.remnant_start(), rn, rn, AP, 0.3);
    (k, rn, cs, path)
}

#[test]
fn passes_run_towards_the_axis_and_end_on_the_same_offset_profile() {
    // Reference passes (x falling at constant z) and where they end.
    let reference = reference_moves();
    let ref_end = |z: f64| -> Option<f64> {
        reference
            .windows(2)
            .find(|w| {
                w[1].0
                    && (w[0].1.z - z).abs() < 1e-9
                    && (w[1].1.z - z).abs() < 1e-9
                    && w[1].1.r < w[0].1.r
            })
            .map(|w| w[1].1.r)
    };
    assert_eq!(ref_end(-2.0), Some(12.2)); // a pass that meets the hub
    assert_eq!(ref_end(-6.0), Some(25.2)); // a pass that meets the flange

    let wp = disc();
    let (_, rn, _, path) = roughing(&wp);
    // our passes run the nose centre at z = level + rε; the point a G72 programs is the
    // imaginary tip at (z − rε, r − rε)
    let (mut hub, mut flange) = (0, 0);
    for (a, m) in path.segments() {
        if !matches!(m.kind, MoveKind::Feed { .. }) || (a.z - m.to.z).abs() > 1e-12 {
            continue;
        }
        if m.to.r >= a.r {
            continue; // a lift-off
        }
        let (tip_z, tip_r) = (m.to.z - rn, m.to.r - rn);
        // every pass is a transverse one: away from the corners, it ends on the
        // offset profile LinuxCNC's passes end on
        if tip_z > -3.8 + 1e-6 && tip_z < -rn - 1e-6 {
            assert!(
                (tip_r - 12.2).abs() < 2.0 * ARC_TOLERANCE,
                "hub {tip_z}: {tip_r}"
            );
            hub += 1;
        } else if tip_z > -9.8 + 1e-6 && tip_z < -4.0 - rn - 1e-6 {
            assert!(
                (tip_r - 25.2).abs() < 2.0 * ARC_TOLERANCE,
                "flange {tip_z}: {tip_r}"
            );
            flange += 1;
        }
    }
    assert!(hub >= 1 && flange >= 3, "hub {hub}, flange {flange}");
    // the levels step by no more than I through the 10 mm of the part
    let levels: Vec<f64> = path
        .segments()
        .filter(|(a, m)| {
            matches!(m.kind, MoveKind::Feed { .. }) && (a.z - m.to.z).abs() < 1e-12 && m.to.r < a.r
        })
        .map(|(_, m)| m.to.z)
        .collect();
    for w in levels.windows(2) {
        assert!(w[0] > w[1] && w[0] - w[1] <= AP + 1e-9, "{w:?}");
    }
}

#[test]
fn material_left_matches_linuxcnc_plus_the_nose_fillet() {
    let reference = reference_moves();
    // the region LinuxCNC leaves in the window z ∈ [−9.8, 0]: under its final contour
    // pass, which starts where the last pass ends (on the flange at z = −9.8)
    let last_pass_end = reference
        .iter()
        .rposition(|(f, p)| *f && (p.z - -9.8).abs() < 1e-9 && (p.r - 25.2).abs() < 1e-9)
        .expect("contour start");
    let mut ring: Vec<Zr> = reference[last_pass_end..].iter().map(|(_, p)| *p).collect();
    ring.push(Zr::new(2.0, -1.0));
    ring.push(Zr::new(-9.8, -1.0));
    let window = MultiPolygon(vec![rect(-9.8, 0.0, 0.0, 33.0)]);
    let ref_left = MultiPolygon(vec![polygon(&ring)])
        .intersection(&window)
        .unsigned_area();

    let wp = disc();
    let (k, rn, cs, mut path) = roughing(&wp);
    let chain = contour_chain(&cs, 5.0, wp.remnant_start() + 1.0).unwrap();
    path.append(&contour_pass(&cs, &chain, 0.3, Zr::new(5.0, 40.0)));
    let stock = MultiPolygon(vec![rect(wp.chuck_face, 0.0, 0.0, 32.0)]);
    let (v, left) = verify(&stock, &wp.part(), &wp.part(), &[(k, path)]);
    assert!(
        v.gouge_area < 1e-9 && v.rapid_collision_area < 1e-9,
        "{v:?}"
    );
    let ours = left.intersection(&window).unsigned_area();

    let fillet = rn * rn * (1.0 - PI / 4.0);
    eprintln!(
        "ours {ours:.6}, LinuxCNC {ref_left:.6}, fillet {fillet:.6}, diff {:.2e}",
        ours - ref_left - fillet
    );
    // polygonal arcs: the 0.2 mm allowance arc (geo buffer) and the circumscribed nose
    let slack = ARC_TOLERANCE * (rn * PI / 2.0) + 2e-4;
    assert!(
        (ours - (ref_left + fillet)).abs() < slack,
        "ours {ours}, LinuxCNC {ref_left} + fillet {fillet}"
    );
}
