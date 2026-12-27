//! Tool shapes in the lathe half-plane, relative to the tool's reference point.
//!
//! Shapes are convex polygons (counter-clockwise in (z, r)). Arcs are *circumscribed*:
//! the polygon contains the true circle, so collision tests built on it are
//! conservative, and the excess is bounded by [`ARC_TOLERANCE`].

use intuicam_geom::lathe::Zr;
use intuicam_tooling::tool::{CuttingGeometry, Tool, ToolKind};
use intuicam_tooling::CentreHole;

/// Largest distance (mm) between a circumscribed arc polygon and the true arc.
pub const ARC_TOLERANCE: f64 = 5e-4;

/// Extra angle (degrees) added on both sides of turning inserts so that the cutting
/// edges never rub along the finished surface: the minor edge keeps this clearance from
/// any surface the tool descends, the major edge from any it climbs.
pub const EDGE_CLEARANCE_DEG: f64 = 2.0;

/// Points of an arc of radius `r` about `c` from `a0` to `a1` (degrees, CCW), with
/// vertices pushed out so that the polygon circumscribes the arc.
fn circumscribed_arc(c: Zr, r: f64, a0: f64, a1: f64) -> Vec<Zr> {
    if r <= 0.0 {
        return vec![c];
    }
    let sweep = (a1 - a0).max(0.0);
    // segment angle θ with r·(1/cos(θ/2) − 1) ≤ tol
    let half = (r / (r + ARC_TOLERANCE)).acos();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((sweep.to_radians() / (2.0 * half)).ceil() as usize).max(1);
    #[allow(clippy::cast_precision_loss)]
    let step = sweep / n as f64;
    let rr = r / (step.to_radians() / 2.0).cos();
    let mut pts = Vec::with_capacity(n + 2);
    // end points on the circle, intermediate vertices on the circumscribed polygon
    let at = |a: f64, rad: f64| {
        Zr::new(
            c.z + rad * a.to_radians().cos(),
            c.r + rad * a.to_radians().sin(),
        )
    };
    pts.push(at(a0, r));
    for k in 0..n {
        #[allow(clippy::cast_precision_loss)]
        let mid = a0 + step * (k as f64 + 0.5);
        pts.push(at(mid, rr));
    }
    pts.push(at(a1, r));
    pts
}

/// Outline of an external turning insert about its nose centre: the nose arc and the two
/// cutting edges, opened by [`EDGE_CLEARANCE_DEG`] on each side.
#[must_use]
pub fn turning_outline(g: &CuttingGeometry) -> Vec<Zr> {
    insert_outline(g, EDGE_CLEARANCE_DEG)
}

/// [`turning_outline`] with the cutting edges at their real angles: what stands in the
/// chip, for the cutting force.
#[must_use]
pub fn cutting_outline(g: &CuttingGeometry) -> Vec<Zr> {
    insert_outline(g, 0.0)
}

/// The outline of a turning insert with its cutting edges at their real angles. The
/// planner's outline opens each edge by [`EDGE_CLEARANCE_DEG`] so that its paths keep the
/// edges off the finished surface; a cutting edge that steep would meet a shoulder over
/// nearly its whole height at once, and the force there would be far too large. Each
/// straight edge is turned back about the nose centre, which keeps it tangent to the nose.
#[must_use]
pub fn real_insert(outline: &[Zr], nose_radius: f64) -> Vec<Zr> {
    let n = outline.len();
    let near = |p: Zr| p.length() <= nose_radius + 2.0 * ARC_TOLERANCE;
    // the first point of the nose arc, counter-clockwise
    let Some(first) = (0..n).find(|&i| near(outline[i]) && !near(outline[(i + n - 1) % n])) else {
        return outline.to_vec();
    };
    let turned: Vec<Zr> = (0..n).map(|k| outline[(first + k) % n]).collect();
    let count = turned.iter().take_while(|p| near(**p)).count();
    if n - count != 2 {
        return outline.to_vec();
    }
    let turn = |p: Zr, deg: f64| {
        let (s, c) = deg.to_radians().sin_cos();
        Zr::new(c * p.z - s * p.r, s * p.z + c * p.r)
    };
    let d = EDGE_CLEARANCE_DEG;
    let mut out = vec![turn(turned[0], -d)];
    out.extend_from_slice(&turned[..count]);
    out.push(turn(turned[count - 1], d));
    out.push(turn(turned[count], d));
    out.push(turn(turned[count + 1], -d));
    out
}

/// Directions (degrees from `+z` towards `+r`) of the two real cutting edges of the insert
/// whose planner's outline is `outline`, counter-clockwise: for an outside right-hand tool
/// the edge that leads along `z`, `180° − κr`, then the one that trails, `κr'`
/// ([`CuttingGeometry::lead_direction_deg`], [`CuttingGeometry::trail_direction_deg`]).
/// `None` for an outline that is not a turning or threading insert's.
#[must_use]
pub fn edge_directions(outline: &[Zr], nose_radius: f64) -> Option<[f64; 2]> {
    let real = real_insert(outline, nose_radius);
    if real.len() != outline.len() + 2 {
        return None;
    }
    // the ends of the nose arc, then of the trailing and of the leading edge
    let n = real.len();
    let direction = |from: Zr, to: Zr| (to.r - from.r).atan2(to.z - from.z).to_degrees();
    Some([
        direction(real[0], real[n - 1]),
        direction(real[n - 3], real[n - 2]),
    ])
}

fn insert_outline(g: &CuttingGeometry, clearance_deg: f64) -> Vec<Zr> {
    let rn = g.nose_radius.max(0.0);
    let lead = g.lead_direction_deg() + clearance_deg;
    let trail = g.trail_direction_deg() - clearance_deg;
    let len = g.edge_length.max(2.0 * rn + 0.2);
    // The nose arc runs between the outward normals of the two edges, through −r.
    let n_lead = lead + 90.0;
    let n_trail = trail - 90.0 + 360.0;
    let mut pts = circumscribed_arc(Zr::new(0.0, 0.0), rn, n_lead, n_trail);
    let dir = |a: f64| Zr::new(a.to_radians().cos(), a.to_radians().sin());
    let t_end = *pts.last().unwrap_or(&Zr::new(0.0, 0.0)) + dir(trail) * len;
    let l_end = pts[0] + dir(lead) * len;
    pts.push(t_end);
    pts.push(l_end);
    pts
}

/// How far `outline` extends towards −z from its reference point (mm): the reference
/// point of a facing tool runs this far in front of the face it cuts.
#[must_use]
pub fn front_reach(outline: &[Zr]) -> f64 {
    -outline.iter().map(|q| q.z).fold(f64::INFINITY, f64::min)
}

/// Outline of a grooving or parting blade of `width` with corner radius `rc` about the
/// centre of its −z corner: the blade extends towards +z and +r.
#[must_use]
pub fn blade_outline(width: f64, rc: f64, height: f64) -> Vec<Zr> {
    let rc = rc.clamp(0.0, width / 2.0);
    let mut pts = circumscribed_arc(Zr::new(0.0, 0.0), rc, 180.0, 270.0);
    pts.extend(circumscribed_arc(
        Zr::new(width - 2.0 * rc, 0.0),
        rc,
        270.0,
        360.0,
    ));
    pts.push(Zr::new(width - rc, height));
    pts.push(Zr::new(-rc, height));
    pts
}

/// Outline of a face grooving blade about the centre of its corner nearest the chuck and the
/// axis: [`blade_outline`] with `z` and `r` exchanged, its body towards +z.
#[must_use]
pub fn face_blade_outline(width: f64, rc: f64, height: f64) -> Vec<Zr> {
    // the exchange turns the outline round: back to counter-clockwise
    blade_outline(width, rc, height)
        .into_iter()
        .rev()
        .map(|p| Zr::new(p.r, p.z))
        .collect()
}

/// Section of a twist drill about its tip: the point cone and the body, both sides of
/// the axis.
#[must_use]
pub fn drill_outline(diameter: f64, point_angle_deg: f64, length: f64) -> Vec<Zr> {
    let r = diameter / 2.0;
    let h = r / (point_angle_deg.to_radians() / 2.0).tan();
    vec![
        Zr::new(0.0, 0.0),
        Zr::new(h, -r),
        Zr::new(length, -r),
        Zr::new(length, r),
        Zr::new(h, r),
    ]
}

/// Section of a centre drill about its tip: pilot, 60° cone and shank. Not convex.
#[must_use]
pub fn centre_drill_outline(hole: &CentreHole, shank_diameter: f64, length: f64) -> Vec<Zr> {
    // the wall it leaves, seen from its tip, the cone carried on up to the shank
    let mut side: Vec<Zr> = hole
        .wall()
        .iter()
        .rev()
        .map(|p| Zr::new(p.z + hole.depth, p.r))
        .collect();
    let mouth = side[side.len() - 1];
    let (a, rs) = (side[side.len() - 2], shank_diameter / 2.0);
    if rs > mouth.r {
        let slope = (mouth.z - a.z) / (mouth.r - a.r);
        side.push(Zr::new(mouth.z + (rs - mouth.r) * slope, rs));
    }
    let r = side[side.len() - 1].r;
    side.push(Zr::new(length, r));
    // below the axis from the tip, then back above it: counter-clockwise
    let mut out: Vec<Zr> = side.iter().map(|p| Zr::new(p.z, -p.r)).collect();
    out.extend(side.iter().skip(1).rev());
    out
}

/// The outline of any tool about its reference point, oriented for the outside of the
/// part (internal tools are handled by mirroring the problem, see [`crate::config`]).
#[must_use]
pub fn tool_outline(tool: &Tool) -> Option<Vec<Zr>> {
    let g = tool.geometry().ok()?;
    Some(match &tool.kind {
        ToolKind::Turning { .. } | ToolKind::Threading { .. } => turning_outline(&g),
        ToolKind::Grooving {
            width,
            corner_radius,
            max_depth,
            ..
        } => blade_outline(*width, *corner_radius, max_depth + 5.0),
        ToolKind::FaceGrooving {
            width,
            corner_radius,
            max_depth,
            ..
        } => face_blade_outline(*width, *corner_radius, max_depth + 5.0),
        ToolKind::Parting {
            width, max_depth, ..
        } => blade_outline(*width, 0.1, max_depth + 5.0),
        ToolKind::Drill {
            diameter,
            point_angle_deg,
            flute_length,
            holder,
            ..
        } => {
            let stickout = holder
                .as_ref()
                .map_or(*flute_length, |h| h.effective_stickout(*flute_length));
            drill_outline(*diameter, *point_angle_deg, stickout)
        }
        ToolKind::CentreDrill {
            hole,
            shank_diameter,
            stickout,
            holder,
        } => {
            let stickout = holder
                .as_ref()
                .map_or(*stickout, |h| h.effective_stickout(*stickout));
            centre_drill_outline(hole, *shank_diameter, stickout)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::lathe::polygon_area;

    // Reference: circumscribed regular polygon — every edge is tangent to the circle
    // (distance from the centre to each edge equals r) and the vertices lie at
    // r / cos(θ/2), at most ARC_TOLERANCE beyond the circle.
    #[test]
    fn arc_is_circumscribed() {
        let r = 0.8;
        let pts = circumscribed_arc(Zr::new(0.0, 0.0), r, 0.0, 180.0);
        for p in &pts[1..pts.len() - 1] {
            let d = p.length();
            assert!(d >= r && d - r <= ARC_TOLERANCE + 1e-12, "{d}");
        }
        for w in pts.windows(2) {
            let dist = intuicam_geom::lathe::point_segment_distance(Zr::new(0.0, 0.0), w[0], w[1]);
            assert!((dist - r).abs() < 1e-9 || dist > r - 1e-9, "edge at {dist}");
        }
    }

    #[test]
    fn outlines_are_convex_and_ccw() {
        use intuicam_tooling::library::ToolLibrary;
        for t in &ToolLibrary::default_lathe().tools {
            let o = tool_outline(t).unwrap();
            let n = o.len();
            assert!(polygon_area(&o) > 0.0, "{} not CCW", t.id);
            if matches!(t.kind, ToolKind::CentreDrill { .. }) {
                continue; // a pilot in front of a cone: not convex by its form (DIN 333)
            }
            for i in 0..n {
                let (a, b, c) = (o[i], o[(i + 1) % n], o[(i + 2) % n]);
                assert!((b - a).cross(c - b) >= -1e-9, "{} not convex at {i}", t.id);
            }
        }
    }
}
