//! Roughing compared with LinuxCNC's G71 cycle on the same profile.
//!
//! Reference: the canonical machine commands LinuxCNC's interpreter produces for a
//! G71 cycle on a stepped shaft (`tests/reference/linuxcnc/`, see `SOURCE.md` there).
//! LinuxCNC moves a point (its tool table has no nose radius here); our roughing moves
//! a CNMG 120408 with a 0.8 mm nose. Both leave the 0.2 mm allowance D around the
//! profile, so the material each leaves must agree, except that the round nose also
//! leaves a fillet of its radius in the concave shoulder corner, of area
//! `A(rε, 90°) = rε²(1 − π/4)` (closed form, see `tests/operations.rs`).

use std::f64::consts::PI;

use geo::{Area, BooleanOps, MultiPolygon};
use intuicam_analysis::{StockSpec, TurnProfile};
use intuicam_cam::config::{polygon, rect, ConfigSpace};
use intuicam_cam::ops::{contour_chain, contour_pass, rough_turn};
use intuicam_cam::shape::{turning_outline, ARC_TOLERANCE};
use intuicam_cam::simulate::verify;
use intuicam_cam::workpiece::Workpiece;
use intuicam_cam::MoveKind;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::ToolLibrary;

const CANON: &str = include_str!("../../../tests/reference/linuxcnc/g71_stepped_shaft.canon");
const D: f64 = 0.2;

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

fn shaft() -> Workpiece {
    let profile = TurnProfile {
        face_recesses: Vec::new(),
        outer: [
            (0.0, 0.0),
            (0.0, 10.0),
            (-20.0, 10.0),
            (-20.0, 13.0),
            (-40.0, 13.0),
            (-40.0, 0.0),
        ]
        .iter()
        .map(|&(z, r)| Zr::new(z, r))
        .collect(),
        inner: vec![],
        length: 40.0,
        max_radius: 13.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 32.0,
        length: 77.0,
        front_allowance: 0.0,
        chuck_face_z: -50.0,
        parting_z: -40.0,
        fits_chuck: true,
        reason: String::new(),
    };
    Workpiece::new(&profile, &stock, 3.0)
}

#[test]
fn passes_end_on_the_same_offset_profile() {
    // Reference passes (z along, r constant) and where they end.
    let reference = reference_moves();
    let ref_end = |r: f64| -> Option<f64> {
        reference
            .windows(2)
            .find(|w| w[1].0 && (w[0].1.r - r).abs() < 1e-9 && (w[1].1.r - r).abs() < 1e-9)
            .map(|w| w[1].1.z)
    };
    assert_eq!(ref_end(12.0), Some(-19.8)); // a pass that meets the shoulder

    let wp = shaft();
    let lib = ToolLibrary::default_lathe();
    let g = lib.get("od-rough").unwrap().geometry().unwrap();
    let rn = g.nose_radius;
    let k = turning_outline(&g);
    let cs = ConfigSpace::new(&wp.protected(D), &k);
    let path = rough_turn(&cs, 16.0, 0.0, wp.remnant_start(), rn, rn, 2.0, 0.3);
    // our passes run the nose centre at r = level + rε; the point a G71 programs is
    // the imaginary tip at (z − rε, r − rε)
    let mut checked = 0;
    for (a, m) in path.segments() {
        if !matches!(m.kind, MoveKind::Feed { .. }) || (a.r - m.to.r).abs() > 1e-12 {
            continue;
        }
        let tip_r = m.to.r - rn;
        let tip_z = m.to.z - rn;
        if tip_r > 10.2 + 1e-6 && tip_r < 13.2 - 1e-6 {
            // LinuxCNC's offset profile is the vertical line z = −19.8 here
            assert!((tip_z - -19.8).abs() < 2.0 * ARC_TOLERANCE, "{tip_z}");
            checked += 1;
        }
    }
    assert!(checked >= 1);
}

#[test]
fn material_left_matches_linuxcnc_plus_the_nose_fillet() {
    let reference = reference_moves();
    // the region LinuxCNC leaves in the window z ∈ [−39.8, 0]: under its final contour
    // pass, which starts at the last traverse before the descent to r = 10.2
    let start = reference
        .iter()
        .position(|(f, p)| !f && (p.r - 10.2).abs() < 1e-9)
        .expect("contour start");
    let mut ring: Vec<Zr> = reference[start..].iter().map(|(_, p)| *p).collect();
    ring.push(Zr::new(-39.8, 0.0));
    ring.push(Zr::new(2.0, 0.0));
    let window = MultiPolygon(vec![rect(-39.8, 0.0, -1.0, 17.0)]);
    let ref_left = MultiPolygon(vec![polygon(&ring)])
        .intersection(&window)
        .unsigned_area();

    let wp = shaft();
    let lib = ToolLibrary::default_lathe();
    let g = lib.get("od-rough").unwrap().geometry().unwrap();
    let rn = g.nose_radius;
    let k = turning_outline(&g);
    let cs = ConfigSpace::new(&wp.protected(D), &k);
    let mut path = rough_turn(&cs, 16.0, 0.0, wp.remnant_start(), rn, rn, 2.0, 0.3);
    let chain = contour_chain(&cs, 5.0, wp.remnant_start() + 1.0).unwrap();
    path.append(&contour_pass(&cs, &chain, 0.3, Zr::new(5.0, 25.0)));
    let stock = MultiPolygon(vec![rect(wp.chuck_face, 0.0, 0.0, 16.0)]);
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
