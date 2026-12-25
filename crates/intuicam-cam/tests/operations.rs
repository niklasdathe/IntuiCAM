//! One test per operation. Every expected value follows from the geometry in closed
//! form, never from running the code.
//!
//! The main reference is the area a rounded cutting corner leaves in a sharp inside
//! corner. A circle of radius r tangent to two lines meeting at an interior angle α
//! leaves the region between the tangents and the arc:
//!
//! ```text
//! A(r, α) = r² · (cot(α/2) − (π − α)/2)
//! ```
//!
//! (kite of the two tangent segments, r²·cot(α/2), minus the sector of angle π − α).
//! For α = 90° this is r²·(1 − π/4).

use std::f64::consts::PI;

use geo::{Area, BooleanOps, Centroid, MultiPolygon};
use intuicam_analysis::{StockSpec, TurnProfile};
use intuicam_cam::config::{rect, union_all, ConfigSpace};
use intuicam_cam::ops::{
    contour_chain, contour_pass, drill, groove_positions, levels, part_off, plunges, rough_turn,
};
use intuicam_cam::shape::{tool_outline, turning_outline, ARC_TOLERANCE};
use intuicam_cam::simulate::verify;
use intuicam_cam::workpiece::Workpiece;
use intuicam_cam::{MoveKind, Toolpath};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::ToolLibrary;

/// Area left by a corner of radius `r` in an inside corner of interior angle `alpha_deg`.
fn corner_leftover(r: f64, alpha_deg: f64) -> f64 {
    let a = alpha_deg.to_radians();
    r * r * (1.0 / (a / 2.0).tan() - (PI - a) / 2.0)
}

fn workpiece(outer: &[(f64, f64)], inner: &[(f64, f64)], length: f64) -> Workpiece {
    let zr = |v: &[(f64, f64)]| v.iter().map(|&(z, r)| Zr::new(z, r)).collect::<Vec<_>>();
    let outer = zr(outer);
    let max_radius = outer.iter().map(|p| p.r).fold(0.0, f64::max);
    let profile = TurnProfile {
        face_recesses: Vec::new(),
        outer,
        inner: zr(inner),
        length,
        max_radius,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 32.0,
        length: length + 37.0,
        front_allowance: 1.0,
        chuck_face_z: -length - 10.0,
        parting_z: -length,
        fits_chuck: true,
        reason: String::new(),
    };
    Workpiece::new(&profile, &stock, 3.0)
}

/// Deepest (smallest r, or smallest z for drills) feed end point of a path.
fn feed_points(p: &Toolpath) -> Vec<Zr> {
    p.moves
        .iter()
        .filter(|m| matches!(m.kind, MoveKind::Feed { .. }))
        .map(|m| m.to)
        .collect()
}

/// Material left outside `keep`, as (area, centroid) per region.
fn leftovers(remaining: &MultiPolygon<f64>, keep: &MultiPolygon<f64>) -> Vec<(f64, Zr)> {
    remaining
        .difference(keep)
        .0
        .iter()
        .filter_map(|p| {
            let c = p.centroid()?;
            Some((p.unsigned_area(), Zr::new(c.x(), c.y())))
        })
        .filter(|(a, _)| *a > 1e-6)
        .collect()
}

// Reference: closed-form corner area A(rε, 90°) = rε²(1 − π/4) for the 0.4 mm nose of
// a VBMT 160404 (ISO 1832: last two digits = rε in 1/10 mm) in a sharp 90° shoulder.
#[test]
fn shoulder_keeps_nose_radius_fillet() {
    let wp = workpiece(
        &[
            (0.0, 0.0),
            (0.0, 10.0),
            (-20.0, 10.0),
            (-20.0, 13.0),
            (-40.0, 13.0),
            (-40.0, 0.0),
        ],
        &[],
        40.0,
    );
    let lib = ToolLibrary::default_lathe();
    let rough = lib.get("od-rough").unwrap().geometry().unwrap();
    let finish = lib.get("od-finish").unwrap().geometry().unwrap();
    assert!((finish.nose_radius - 0.4).abs() < 1e-12);
    let kr = turning_outline(&rough);
    let kf = turning_outline(&finish);

    let cs_r = ConfigSpace::new(&wp.protected(0.2), &kr);
    let z_limit = wp.remnant_start();
    let home = Zr::new(5.0, wp.stock_radius + 5.0);
    let mut roughing = rough_turn(
        &cs_r,
        wp.stock_radius,
        wp.stock_front,
        z_limit,
        rough.nose_radius,
        rough.nose_radius,
        2.0,
        0.3,
    );
    let chain = contour_chain(&cs_r, 5.0, z_limit + 1.0).expect("rough contour");
    roughing.append(&contour_pass(&cs_r, &chain, 0.3, home));
    let cs_f = ConfigSpace::new(&wp.protected(0.0), &kf);
    let chain = contour_chain(&cs_f, 5.0, z_limit + 1.0).expect("finish contour");
    let finishing = contour_pass(&cs_f, &chain, 0.1, home);

    // stock already faced to z = 0
    let stock = MultiPolygon(vec![rect(wp.chuck_face, 0.0, 0.0, wp.stock_radius)]);
    let keep = wp.keep_after_turning();
    let cuts = vec![(kr, roughing), (kf, finishing)];
    let (v, remaining) = verify(&stock, &wp.part(), &keep, &cuts);
    assert!(v.gouge_area < 1e-6, "{v:?}");
    assert!(v.rapid_collision_area < 1e-9, "{v:?}");

    let left = leftovers(&remaining, &keep);
    assert_eq!(left.len(), 1, "{left:?}");
    let (area, at) = left[0];
    assert!(
        (at.z + 20.0).abs() < 0.5 && (at.r - 10.0).abs() < 0.5,
        "{at:?}"
    );
    let expected = corner_leftover(0.4, 90.0);
    // the circumscribed nose polygon cuts at most ARC_TOLERANCE deeper along the arc
    let slack = ARC_TOLERANCE * 0.4 * PI / 2.0;
    assert!((area - expected).abs() <= slack, "{area} vs {expected}");
}

// Reference: the blade corner radius rc leaves A(rc, 90°) in each of the groove's two
// bottom corners, and the reference point (centre of the −z corner) reaches the groove
// bottom plus rc.
#[test]
fn groove_is_plunged_to_depth() {
    let (z_back, z_front, r_bottom) = (-23.5, -20.0, 8.0);
    let wp = workpiece(
        &[
            (0.0, 0.0),
            (0.0, 10.0),
            (z_front, 10.0),
            (z_front, r_bottom),
            (z_back, r_bottom),
            (z_back, 10.0),
            (-40.0, 10.0),
            (-40.0, 0.0),
        ],
        &[],
        40.0,
    );
    let lib = ToolLibrary::default_lathe();
    let tool = lib.get("od-groove-3").unwrap();
    let k = tool_outline(tool).unwrap();
    let (width, rc) = (3.0, 0.2);
    let cs = ConfigSpace::new(&wp.protected(0.0), &k);
    let positions = groove_positions(z_back, z_front, width, rc);
    assert_eq!(positions.len(), 2, "{positions:?}");
    let path = plunges(&cs, &positions, 11.0, 0.05);

    let bottoms = feed_points(&path);
    // two plunges, then back along the floor (a plunged floor keeps a step until the blade
    // has stood on it for a whole turn: closed form, it advances the feed per turn)
    assert_eq!(bottoms.len(), 3);
    assert_eq!(bottoms[2].z, bottoms[0].z);
    let dwell = path.moves.iter().find_map(|m| match m.kind {
        intuicam_cam::MoveKind::Dwell { revs } => Some(revs),
        _ => None,
    });
    assert!(dwell.is_some_and(|revs| revs >= 1.0), "{dwell:?}");
    for b in &bottoms {
        let e = b.r - (r_bottom + rc);
        assert!((-1e-9..=ARC_TOLERANCE + 1e-9).contains(&e), "{b:?}");
    }

    let turned = union_all(vec![
        rect(-40.0, 0.0, 0.0, 10.0),
        rect(-60.0, -40.0, 0.0, wp.stock_radius),
    ]);
    let keep = wp.keep_after_turning();
    let (v, remaining) = verify(&turned, &wp.part(), &keep, &[(k, path)]);
    assert!(v.gouge_area < 1e-6, "{v:?}");
    assert!(v.rapid_collision_area < 1e-9, "{v:?}");
    // one corner in each half of the groove (the film of CONTACT_CLEARANCE the planner keeps
    // over the floor may join them into one polygon)
    let mid = (z_front + z_back) / 2.0;
    let left: Vec<(f64, Zr)> = [rect(-40.0, mid, 0.0, 10.0), rect(mid, 0.0, 0.0, 10.0)]
        .into_iter()
        .flat_map(|half| leftovers(&remaining.intersection(&MultiPolygon(vec![half])), &keep))
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    let expected = corner_leftover(rc, 90.0);
    let slack = ARC_TOLERANCE * rc * PI / 2.0;
    for (area, at) in left {
        assert!((at.r - r_bottom).abs() < 0.3, "{at:?}");
        assert!((area - expected).abs() <= slack, "{area} vs {expected}");
    }
}

// Reference: drill point geometry (ISO 5419 point angle σ): a point of σ = 118° on a
// drill of radius r is r / tan(σ/2) long. A Ø10 drill in a Ø10.2 bore with a 118°
// bottom reaches the bottom's apex and leaves exactly the 0.1 mm wall strip and the
// strip along the cone.
#[test]
fn drill_reaches_the_cone_apex() {
    let (rb, depth) = (5.1, 12.0);
    let half = 59f64.to_radians();
    let apex = -depth - rb / half.tan();
    let wp = workpiece(
        &[(0.0, 0.0), (0.0, 15.0), (-40.0, 15.0), (-40.0, 0.0)],
        &[(0.0, rb), (-depth, rb), (apex, 0.0)],
        40.0,
    );
    let lib = ToolLibrary::default_lathe();
    let tool = lib.get("drill-10").unwrap();
    let k = tool_outline(tool).unwrap();
    let cs = ConfigSpace::new(&wp.protected_for_drilling(), &k);
    let path = drill(&cs, 0.0, -40.0, -1e3, 15.0, 0.15, false);

    let deepest = feed_points(&path)
        .iter()
        .map(|p| p.z)
        .fold(f64::INFINITY, f64::min);
    assert!((deepest - apex).abs() < 1e-6, "{deepest} vs {apex}");
    assert_eq!(feed_points(&path).len(), 2, "peck 15 over 15 mm: two pecks");

    // the turned blank (outer already at size) with the bore still solid
    let turned = MultiPolygon(vec![rect(-40.0, 0.0, 0.0, 15.0)]);
    let (v, remaining) = verify(&turned, &wp.part(), &wp.part(), &[(k, path)]);
    assert!(v.gouge_area < 1e-6, "{v:?}");
    assert!(v.rapid_collision_area < 1e-9, "{v:?}");

    // bore section minus drill section, both in closed form
    let rd = 5.0;
    let bore = rb * depth + 0.5 * rb * (rb / half.tan());
    let drill_cone = rd / half.tan();
    let drilled = rd * (-(apex + drill_cone)) + 0.5 * rd * drill_cone;
    let expected = bore - drilled;
    // the depth is checked to 1e-6 above; over the Ø10 that is 1e-5 mm²
    assert!(
        (v.leftover_area - expected).abs() < 1e-5,
        "{} vs {expected}",
        v.leftover_area
    );
    let _ = remaining;
}

// Reference: parting off (Sandvik Coromant, parting and grooving application guide):
// the kerf is the blade width, the blade's +z face runs along the part's back face and
// the cut runs through the centre so that the part separates.
#[test]
fn parting_separates_the_part() {
    let wp = workpiece(
        &[(0.0, 0.0), (0.0, 10.0), (-40.0, 10.0), (-40.0, 0.0)],
        &[],
        40.0,
    );
    let lib = ToolLibrary::default_lathe();
    let k = tool_outline(lib.get("parting-3").unwrap()).unwrap();
    let rc = 0.1;
    let path = part_off(-40.0, 3.0, rc, 12.0, -rc - 0.2, 0.08, 2.0);
    let cs = ConfigSpace::new(&wp.protected_for_parting(), &k);
    for (a, m) in path.segments() {
        assert!(cs.segment_is_free(a, m.to), "{a:?} → {:?}", m.to);
    }

    let turned = union_all(vec![
        rect(-40.0, 0.0, 0.0, 10.0),
        rect(wp.chuck_face, -40.0, 0.0, 10.0),
    ]);
    let (v, remaining) = verify(&turned, &wp.part(), &turned, &[(k, path)]);
    assert!(v.gouge_area < 1e-9, "{v:?}");
    assert!(v.rapid_collision_area < 1e-9, "{v:?}");
    // nothing joins the part to the bar: the kerf is empty over its full width
    let c = intuicam_cam::ops::CONTACT_CLEARANCE;
    let kerf = MultiPolygon(vec![rect(-43.0 - c + 1e-7, -40.0 - c - 1e-7, -1.0, 11.0)]);
    assert!(remaining.intersection(&kerf).unsigned_area() < 1e-9);
    // and the part is whole
    let part_left = remaining.intersection(&wp.part()).unsigned_area();
    assert!((part_left - 400.0).abs() < 1e-9, "{part_left}");
    // kerf width: 3 mm × r 10 removed
    let removed = turned.unsigned_area() - remaining.unsigned_area();
    assert!((removed - 30.0).abs() < 1e-9, "{removed}");
}

// Reference: closed form — n = ⌈Δ/ap⌉ equal steps never exceed ap (our design choice;
// LinuxCNC's G71 steps by exactly I instead, see tests/g71_linuxcnc.rs).
#[test]
fn levels_never_exceed_the_depth_of_cut() {
    for (from, to, ap) in [(16.0, 10.2, 2.0), (16.0, 15.9, 2.0), (30.0, 0.0, 1.5)] {
        let l = levels(from, to, ap);
        let mut prev = from;
        for x in &l {
            assert!(prev - x <= ap + 1e-12 && prev - x > 0.0);
            prev = *x;
        }
        assert!((prev - to).abs() < 1e-12);
    }
}
