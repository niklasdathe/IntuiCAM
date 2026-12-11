//! Bore intervals and the drill envelope inside them.
//!
//! A stepped bore is a list of cylindrical wall intervals ([`BoreSection`]) joined by
//! shoulders, chamfers and grooves. Drilling and boring are planned and reported per
//! interval instead of for one collapsed diameter.
//!
//! The drill point is the 118° (or other) cone of ISO 5419 / DIN 1412 twist drills; its
//! height follows from the closed form `h = (D/2) / tan(σ/2)`, σ the point angle.

use intuicam_analysis::TurnProfile;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::Tool;

/// How closely sizes read from a model agree with what they stand for (mm).
const MODEL_TOL: f64 = 1e-3;

/// A cylindrical wall interval of the bore: constant radius `radius` between `z_back` and
/// `z_front` (`z_back < z_front`, front face at `z = 0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoreSection {
    /// Front end of the wall (mm).
    pub z_front: f64,
    /// Back end of the wall (mm).
    pub z_back: f64,
    /// Wall radius (mm).
    pub radius: f64,
}

impl BoreSection {
    /// Diameter (mm).
    #[must_use]
    pub fn diameter(&self) -> f64 {
        2.0 * self.radius
    }
}

/// The cylindrical wall intervals of `profile.inner`, front to back: consecutive points
/// of equal radius `r > 0` (within 1 µm) at distinct `z`.
#[must_use]
pub fn bore_sections(profile: &TurnProfile) -> Vec<BoreSection> {
    profile
        .inner
        .windows(2)
        .filter(|w| {
            w[0].r > MODEL_TOL
                && (w[0].r - w[1].r).abs() < MODEL_TOL
                && (w[0].z - w[1].z).abs() > MODEL_TOL
        })
        .map(|w| BoreSection {
            z_front: w[0].z.max(w[1].z),
            z_back: w[0].z.min(w[1].z),
            radius: 0.5 * (w[0].r + w[1].r),
        })
        .collect()
}

/// Height of a drill's point cone, `h = (D/2) / tan(σ/2)` (mm).
#[must_use]
pub fn drill_point_height(diameter: f64, point_angle_deg: f64) -> f64 {
    diameter / 2.0 / (point_angle_deg.to_radians() / 2.0).tan()
}

/// Wall radius of the bore at `z`: the smallest radius of the inner profile's segments
/// covering `z` (at a shoulder the narrower side governs). `None` outside the profile.
#[must_use]
pub fn wall_radius_at(inner: &[Zr], z: f64) -> Option<f64> {
    inner
        .windows(2)
        .filter(|w| z <= w[0].z.max(w[1].z) + 1e-12 && z >= w[0].z.min(w[1].z) - 1e-12)
        .map(|w| {
            let dz = w[1].z - w[0].z;
            if dz.abs() < 1e-12 {
                w[0].r.min(w[1].r)
            } else {
                w[0].r + (w[1].r - w[0].r) * (z - w[0].z) / dz
            }
        })
        .reduce(f64::min)
}

/// Where a boring bar's envelope meets the bore wall.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarConflict {
    /// Tip (nose centre) position `z` at which it happens (mm).
    pub z_tip: f64,
    /// Position `z` of the contact along the bar (mm).
    pub z_at: f64,
    /// Radius of the bar's envelope there (mm).
    pub bar_radius: f64,
    /// Wall radius there (mm).
    pub wall_radius: f64,
}

/// Largest radius of a bar part (`(z, r − r_tip)` polygon, as
/// `intuicam_tooling::Tool::boring_bar_parts` returns it) at offset `dz` from the tip, as
/// an absolute radius; `None` when `dz` is outside the part.
fn part_radius_at(part: &[Zr], r_tip: f64, dz: f64) -> Option<f64> {
    let mut best: Option<f64> = None;
    for i in 0..part.len() {
        let (a, b) = (part[i], part[(i + 1) % part.len()]);
        let (lo, hi) = (a.z.min(b.z), a.z.max(b.z));
        if dz < lo - 1e-9 || dz > hi + 1e-9 {
            continue;
        }
        let r = if (b.z - a.z).abs() < 1e-12 {
            a.r.max(b.r)
        } else {
            a.r + (b.r - a.r) * (dz - a.z) / (b.z - a.z)
        };
        best = Some(best.map_or(r, |m| m.max(r)));
    }
    best.map(|r| r + r_tip)
}

/// First place where a bar's radial envelope `parts` (nose centre at radius `r_tip`,
/// tip at `z_tip`; the polygons' `z` is measured from the tip) reaches beyond the bore
/// wall `inner`: the envelope's radius, a piecewise linear function of `z`, is compared
/// with the wall radius ([`wall_radius_at`], the narrower side at a shoulder) at every
/// vertex of either, where the difference of the two has its extremes. `None` when the
/// bar clears the wall, or lies outside the profile.
#[must_use]
pub fn bar_wall_conflict(
    inner: &[Zr],
    parts: &[Vec<Zr>],
    r_tip: f64,
    z_tip: f64,
) -> Option<BarConflict> {
    let mut worst: Option<(f64, BarConflict)> = None;
    for part in parts.iter().filter(|p| p.len() >= 3) {
        let (zmin, zmax) = part
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| {
                (m.0.min(p.z), m.1.max(p.z))
            });
        let mut at: Vec<f64> = part.iter().map(|p| z_tip + p.z).collect();
        at.extend(
            inner
                .iter()
                .map(|q| q.z)
                .filter(|&z| z > z_tip + zmin && z < z_tip + zmax),
        );
        for z in at {
            let (Some(w), Some(bar)) = (
                wall_radius_at(inner, z),
                part_radius_at(part, r_tip, z - z_tip),
            ) else {
                continue;
            };
            let excess = bar - w;
            if excess > 1e-9 && worst.is_none_or(|(e, _)| excess > e) {
                worst = Some((
                    excess,
                    BarConflict {
                        z_tip,
                        z_at: z,
                        bar_radius: bar,
                        wall_radius: w,
                    },
                ));
            }
        }
    }
    worst.map(|(_, c)| c)
}

/// The first of `sections` (front to back) in which `bar`, finishing the wall with its
/// nose centre a nose radius `nose_radius` inside it, would meet the wall of `inner`,
/// with the conflict. The tip is tried along the section (0.5 mm steps, both ends
/// 1 µm inside) down to `z_floor`; the bar's envelope is
/// `intuicam_tooling::Tool::boring_bar_parts`, so a bar or head that stands out beyond
/// the tip (the head's far corner is `hypot(x, h/2)`, not `x`) is caught where a
/// narrower section or neck cannot take it. A tool without a known body has no
/// envelope and is not rejected here: its limit is the library's minimum bore.
#[must_use]
pub fn bar_section_conflict(
    bar: &Tool,
    nose_radius: f64,
    inner: &[Zr],
    sections: &[BoreSection],
    z_floor: f64,
) -> Option<(BoreSection, BarConflict)> {
    for s in sections {
        let r_tip = s.radius - nose_radius;
        let parts = bar.boring_bar_parts(r_tip);
        if parts.is_empty() {
            continue;
        }
        let z_back = s.z_back.max(z_floor) + 1e-6;
        let z_front = s.z_front - 1e-6;
        if z_back > z_front {
            continue;
        }
        let mut z = z_front;
        loop {
            if let Some(c) = bar_wall_conflict(inner, &parts, r_tip, z) {
                return Some((*s, c));
            }
            if z <= z_back {
                break;
            }
            z = (z - 0.5).max(z_back);
        }
    }
    None
}

/// Deepest tip `z` (≤ 0) a drill of `diameter` and `point_angle_deg` reaches along the
/// axis with its envelope (cylinder of radius `D/2` above `tip + h`, cone below) inside
/// the bore wall `inner` at every `z`; `f64::NEG_INFINITY` when no part of the wall
/// narrows below the drill.
///
/// At depth `z` the cone's radius is `R (z − t)/h` for tip `t`; it stays inside the wall
/// `w(z) < R` when `t ≥ z − h·w(z)/R`. The bound is linear between profile vertices, so
/// its maximum is at a vertex or where the wall crosses `R`.
#[must_use]
pub fn drill_reach_z(inner: &[Zr], diameter: f64, point_angle_deg: f64) -> f64 {
    let big_r = diameter / 2.0;
    let h = drill_point_height(diameter, point_angle_deg);
    let bound = |z: f64, w: f64| z - h * w / big_r;
    let mut deepest = f64::NEG_INFINITY;
    for q in inner.iter().filter(|q| q.z <= 1e-12) {
        let Some(w) = wall_radius_at(inner, q.z) else {
            continue;
        };
        if w < big_r - 1e-12 {
            deepest = deepest.max(bound(q.z, w));
        }
    }
    // where the wall crosses R: the limit of the bound from the narrower side
    for s in inner.windows(2) {
        let (a, b) = (s[0], s[1]);
        if (a.r < big_r) != (b.r < big_r) && (a.z - b.z).abs() > 1e-12 {
            let z = a.z + (b.z - a.z) * (big_r - a.r) / (b.r - a.r);
            if z <= 1e-12 {
                deepest = deepest.max(bound(z, big_r));
            }
        }
    }
    deepest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inner(pts: &[(f64, f64)]) -> Vec<Zr> {
        pts.iter().map(|&(z, r)| Zr::new(z, r)).collect()
    }

    // Reference: closed form h = (D/2)/tan(σ/2) for a cone of half-angle σ/2 = 59°
    // (DIN 1412 / ISO 5419 point angle 118°): Ø12 → 6/tan 59° = 3.6051 mm.
    #[test]
    fn point_height_is_closed_form() {
        let h = drill_point_height(12.0, 118.0);
        assert!((h - 6.0 / 59f64.to_radians().tan()).abs() < 1e-12);
        assert!((h - 3.6051).abs() < 1e-4);
    }

    // Reference: analytic geometry. A Ø18 drill (R = 9) in a bore of r = 11.188 that
    // narrows to r = 8 at z = −19: the cone touches the shoulder corner (−19, 8) when
    // its radius there is 8, i.e. tip at −19 − 8/tan(59°) = −23.807.
    #[test]
    fn drill_stops_at_the_analytic_shoulder_depth() {
        let w = inner(&[
            (0.0, 12.0),
            (-0.81, 11.188),
            (-16.0, 11.188),
            (-16.0, 12.25),
            (-19.0, 12.25),
            (-19.0, 8.0),
            (-30.0, 8.0),
        ]);
        let t = drill_reach_z(&w, 18.0, 118.0);
        let expected = -19.0 - 8.0 / 59f64.to_radians().tan();
        assert!((t - expected).abs() < 1e-9, "{t} vs {expected}");
        assert!((expected + 23.807).abs() < 1e-3);
        // full diameter ends h above the tip: at −18.4, short of the shoulder
        let full = t + drill_point_height(18.0, 118.0);
        assert!(full > -19.0);
        // the matching Ø16 drill goes through the Ø16 passage
        assert_eq!(drill_reach_z(&w, 16.0, 118.0), f64::NEG_INFINITY);
    }

    // Reference: analytic. A Ø12 drill in a Ø12 blind bore ending in a 118° cone reaches
    // the cone's apex: the envelope coincides with the wall (collar shaft drawing).
    #[test]
    fn matching_drill_reaches_the_apex_of_a_drilled_bottom() {
        let h = drill_point_height(12.0, 118.0);
        let w = inner(&[(0.0, 6.0), (-10.0, 6.0), (-10.0 - h, 0.0)]);
        let t = drill_reach_z(&w, 12.0, 118.0);
        assert!((t - (-10.0 - h)).abs() < 1e-9, "{t}");
    }

    // Reference: definition of a cylindrical wall interval (ISO 14649-12 `round_hole`
    // style features are not defined for stepped bores; unverified): equal radius at
    // distinct z.
    #[test]
    fn sections_are_the_cylindrical_walls() {
        let p = TurnProfile {
            outer: vec![],
            inner: inner(&[
                (0.0, 12.0),
                (-0.8, 11.0),
                (-16.0, 11.0),
                (-16.0, 12.25),
                (-19.0, 12.25),
                (-19.0, 8.0),
                (-30.0, 8.0),
            ]),
            length: 30.0,
            max_radius: 18.0,
            through_bore: true,
            warnings: vec![],
        };
        let s = bore_sections(&p);
        assert_eq!(s.len(), 3);
        assert!((s[0].radius - 11.0).abs() < 1e-12 && (s[0].z_back + 16.0).abs() < 1e-12);
        assert!((s[1].radius - 12.25).abs() < 1e-12);
        assert!((s[2].radius - 8.0).abs() < 1e-12 && (s[2].z_front + 19.0).abs() < 1e-12);
    }
}
