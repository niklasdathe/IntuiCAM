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
