//! Turning-feature recognition.
//!
//! Splits the outer and inner profiles into the features a machinist would name, using
//! the vocabulary of ISO 14649-12 (turning features for STEP-NC): outer diameters,
//! revolved flats (faces and shoulders), tapers, revolved rounds, grooves and holes.
//! Features drive the operation timeline and its explanations.

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::profile::TurnProfile;

/// Below this a length or radius difference counts as zero (mm).
const TOL: f64 = 1e-3;
/// Longest conical segment still called a chamfer (mm).
const MAX_CHAMFER: f64 = 3.0;
/// Widest recess still called a groove (mm).
const MAX_GROOVE_WIDTH: f64 = 12.0;
/// Shallowest recess still called a groove (mm). The shallowest circlip grooves are 0.2 mm
/// deep (DIN 471 and DIN 472 up to 10 mm, from makers' tables), and breaking their edges
/// ([`crate::edges::finish_edges`]) may take half of that wall.
const MIN_GROOVE_DEPTH: f64 = 0.09;
/// Largest direction change between segments of a sampled arc (degrees).
const MAX_ARC_TURN_DEG: f64 = 25.0;
/// Longest segment of a sampled arc (mm).
const MAX_ARC_SEGMENT: f64 = 2.0;
/// Most the chords of one sampled arc may differ in length (ratio).
const ARC_CHORD_RATIO: f64 = 1.5;

/// Which surface of the part a feature lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    /// Outside (turned from the outer diameter).
    Outer,
    /// Inside (bored from the front).
    Inner,
}

/// Kind of a turning feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FeatureKind {
    /// The front face (`z = 0`).
    FrontFace,
    /// The back face, made by parting off.
    BackFace,
    /// A cylinder.
    Diameter,
    /// A face perpendicular to the axis between two diameters.
    Shoulder,
    /// A cone longer than a chamfer.
    Taper,
    /// A short cone breaking an edge.
    Chamfer,
    /// A circular arc (fillet or radius).
    Round,
    /// A narrow recess between two walls.
    Groove,
    /// The bottom of a blind hole (drill point or flat).
    HoleBottom,
    /// A freeform meridian: one face that is a surface of revolution of a spline curve,
    /// turned as a contour (ISO 14649-12 `general_revolution`).
    Contour,
}

impl FeatureKind {
    /// The closest ISO 14649-12 entity name.
    #[must_use]
    pub fn iso_14649_name(self) -> &'static str {
        match self {
            Self::FrontFace | Self::BackFace | Self::Shoulder => "revolved_flat",
            Self::Diameter => "outer_diameter",
            Self::Taper | Self::Chamfer => "general_revolution",
            Self::Round => "revolved_round",
            Self::Groove => "groove",
            Self::HoleBottom | Self::Contour => "general_revolution",
        }
    }
}

/// A recognised feature of the part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    /// What it is.
    pub kind: FeatureKind,
    /// Outer or inner surface.
    pub side: Side,
    /// Front end (largest z).
    pub z_front: f64,
    /// Back end (smallest z).
    pub z_back: f64,
    /// Diameter at the front end.
    pub d_front: f64,
    /// Diameter at the back end.
    pub d_back: f64,
    /// Depth for grooves (radial, mm); arc radius for rounds; 0 otherwise.
    pub depth: f64,
    /// The profile points of the feature, front to back.
    pub profile: Vec<Zr>,
}

impl Feature {
    /// Axial length (mm).
    #[must_use]
    pub fn length(&self) -> f64 {
        self.z_front - self.z_back
    }

    /// A short human-readable description, e.g. `Ø20.000 diameter, 21.0 long`.
    #[must_use]
    pub fn describe(&self) -> String {
        let side = match self.side {
            Side::Outer => "",
            Side::Inner => "bore ",
        };
        match self.kind {
            FeatureKind::FrontFace => "front face".into(),
            FeatureKind::BackFace => "back face (part-off)".into(),
            FeatureKind::Diameter => {
                format!("{side}Ø{:.3}, {:.1} long", self.d_front, self.length())
            }
            FeatureKind::Shoulder => format!(
                "{side}shoulder Ø{:.3} → Ø{:.3}",
                self.d_front.min(self.d_back),
                self.d_front.max(self.d_back)
            ),
            FeatureKind::Taper => format!(
                "{side}taper Ø{:.3} → Ø{:.3}, {:.1} long",
                self.d_front,
                self.d_back,
                self.length()
            ),
            FeatureKind::Chamfer => {
                let leg_r = (self.d_front - self.d_back).abs() / 2.0;
                format!("{side}chamfer {:.2} × {:.2}", self.length(), leg_r)
            }
            FeatureKind::Round => format!("{side}radius R{:.2}", self.depth),
            FeatureKind::Groove => format!(
                "{side}groove {:.2} wide, {:.2} deep, Ø{:.3} bottom",
                self.length(),
                self.depth,
                self.d_back.min(self.d_front) - 2.0 * self.depth
            ),
            FeatureKind::HoleBottom => format!("hole bottom at z = {:.2}", self.z_back),
            FeatureKind::Contour => format!(
                "{side}contour Ø{:.3} → Ø{:.3}, {:.1} long",
                self.d_front,
                self.d_back,
                self.length()
            ),
        }
    }
}

/// Joins the features read off the chords of one freeform face into one
/// [`FeatureKind::Contour`]: `faces` holds, per such face, the `(z, r)` segments of its
/// meridian in the profile's frame. A chamfer, taper or round all of whose points lie on one
/// face's meridian (within 1 nm) belongs to it, and so does a diameter or shoulder between
/// two such features of the same face (a chord that happens to be square, at the curve's
/// crest); a straight run of the meridian between other features stays what it is.
/// Consecutive features of the same face and side become one feature.
#[must_use]
pub fn join_contours(feats: Vec<Feature>, faces: &[Vec<(Zr, Zr)>]) -> Vec<Feature> {
    const ON: f64 = 1e-6;
    let curved = |k: FeatureKind| {
        matches!(
            k,
            FeatureKind::Chamfer | FeatureKind::Taper | FeatureKind::Round
        )
    };
    let face_of = |f: &Feature| -> Option<usize> {
        if !curved(f.kind) && !matches!(f.kind, FeatureKind::Diameter | FeatureKind::Shoulder) {
            return None;
        }
        faces.iter().position(|segs| {
            f.profile.iter().all(|&p| {
                segs.iter()
                    .any(|&(a, b)| intuicam_geom::lathe::point_segment_distance(p, a, b) <= ON)
            })
        })
    };
    let on: Vec<Option<usize>> = feats.iter().map(face_of).collect();
    let curved_on = |k: usize, i: usize| on[k] == Some(i) && curved(feats[k].kind);
    let member: Vec<Option<usize>> = (0..feats.len())
        .map(|k| {
            let i = on[k]?;
            if curved(feats[k].kind) {
                return Some(i);
            }
            let side = feats[k].side;
            let before = (0..k)
                .rev()
                .take_while(|&j| on[j] == Some(i) && feats[j].side == side)
                .any(|j| curved_on(j, i));
            let after = (k + 1..feats.len())
                .take_while(|&j| on[j] == Some(i) && feats[j].side == side)
                .any(|j| curved_on(j, i));
            (before && after).then_some(i)
        })
        .collect();
    let mut out: Vec<Feature> = Vec::with_capacity(feats.len());
    let mut last: Option<(usize, Side)> = None;
    for (f, m) in feats.into_iter().zip(member) {
        match (m, last) {
            (Some(i), Some((j, side))) if i == j && side == f.side => {
                let prev = out.last_mut().expect("a contour was started");
                let mut pts = prev.profile.clone();
                let skip = usize::from(pts.last().is_some_and(|q| q.distance(f.profile[0]) <= ON));
                pts.extend_from_slice(&f.profile[skip..]);
                *prev = feature(FeatureKind::Contour, f.side, &pts, 0.0);
            }
            (Some(i), _) => {
                out.push(feature(FeatureKind::Contour, f.side, &f.profile, 0.0));
                last = Some((i, f.side));
            }
            (None, _) => {
                out.push(f);
                last = None;
            }
        }
    }
    out
}

/// Recognises the features of both profiles, outer first, each front to back.
#[must_use]
pub fn recognize_features(profile: &TurnProfile) -> Vec<Feature> {
    let mut out = classify(&profile.outer, Side::Outer, profile.length);
    if profile.inner.len() >= 2 {
        out.extend(classify(&profile.inner, Side::Inner, profile.length));
    }
    out
}

/// The features of the blind bore that opens at the back ([`TurnProfile::back_inner`]),
/// front to back, in the profile's own frame. They are apart from [`recognize_features`],
/// which lists what this setup can machine: a second setup makes these.
#[must_use]
pub fn back_bore_features(profile: &TurnProfile) -> Vec<Feature> {
    if profile.back_inner.len() < 2 {
        return Vec::new();
    }
    // recognised as the front bore it is once the part is turned end for end
    let l = profile.length;
    let mut out: Vec<Feature> = classify(
        &crate::setup::reversed_profile(&profile.back_inner, l),
        Side::Inner,
        l,
    )
    .into_iter()
    .map(|f| Feature {
        z_front: -l - f.z_back,
        z_back: -l - f.z_front,
        d_front: f.d_back,
        d_back: f.d_front,
        profile: crate::setup::reversed_profile(&f.profile, l),
        ..f
    })
    .collect();
    out.reverse();
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seg {
    Radial,
    Axial,
    Cone,
}

fn seg_kind(a: Zr, b: Zr) -> Seg {
    let (dz, dr) = ((b.z - a.z).abs(), (b.r - a.r).abs());
    if dz <= TOL {
        Seg::Radial
    } else if dr <= TOL {
        Seg::Axial
    } else {
        Seg::Cone
    }
}

fn feature(kind: FeatureKind, side: Side, pts: &[Zr], depth: f64) -> Feature {
    let a = pts[0];
    let b = pts[pts.len() - 1];
    Feature {
        kind,
        side,
        z_front: a.z.max(b.z),
        z_back: a.z.min(b.z),
        d_front: if a.z >= b.z {
            a.diameter()
        } else {
            b.diameter()
        },
        d_back: if a.z >= b.z {
            b.diameter()
        } else {
            a.diameter()
        },
        depth,
        profile: pts.to_vec(),
    }
}

fn turn_deg(a: Zr, b: Zr, c: Zr) -> f64 {
    let u = (b - a).normalized();
    let v = (c - b).normalized();
    u.cross(v).atan2(u.dot(v)).to_degrees()
}

/// Radius of the circle through three points (∞ when collinear).
fn circumradius(a: Zr, b: Zr, c: Zr) -> f64 {
    let area2 = (b - a).cross(c - a).abs();
    if area2 < 1e-12 {
        return f64::INFINITY;
    }
    a.distance(b) * b.distance(c) * c.distance(a) / (2.0 * area2)
}

fn classify(poly: &[Zr], side: Side, length: f64) -> Vec<Feature> {
    classify_with(poly, side, length, true)
}

/// The features of an outline with every groove as its walls and floor.
pub(crate) fn segments(poly: &[Zr], side: Side, length: f64) -> Vec<Feature> {
    classify_with(poly, side, length, false)
}

fn classify_with(poly: &[Zr], side: Side, length: f64, grooves: bool) -> Vec<Feature> {
    let mut feats = Vec::new();
    let n = poly.len();
    if n < 2 {
        return feats;
    }
    let mut i = 0;
    while i + 1 < n {
        let (a, b) = (poly[i], poly[i + 1]);
        // Groove: an inward radial wall, a bottom, an outward radial wall.
        if let Some((j, depth)) = groove_at(poly, i, side).filter(|_| grooves) {
            feats.push(feature(FeatureKind::Groove, side, &poly[i..=j], depth));
            i = j;
            continue;
        }
        // Round: a run of short segments turning the same way by small steps.
        if let Some((j, radius)) = arc_at(poly, i) {
            feats.push(feature(FeatureKind::Round, side, &poly[i..=j], radius));
            i = j;
            continue;
        }
        let kind = match seg_kind(a, b) {
            Seg::Radial if side == Side::Outer && a.z.abs() <= TOL => FeatureKind::FrontFace,
            Seg::Radial if side == Side::Outer && (a.z + length).abs() <= TOL => {
                FeatureKind::BackFace
            }
            Seg::Radial if side == Side::Inner && b.r <= TOL => FeatureKind::HoleBottom,
            Seg::Radial => FeatureKind::Shoulder,
            Seg::Axial => FeatureKind::Diameter,
            Seg::Cone if side == Side::Inner && b.r <= TOL => FeatureKind::HoleBottom,
            Seg::Cone if a.distance(b) <= MAX_CHAMFER * std::f64::consts::SQRT_2 => {
                FeatureKind::Chamfer
            }
            Seg::Cone => FeatureKind::Taper,
        };
        // the outer profile starts/ends on the axis: skip zero-radius degenerate pieces
        if a.distance(b) > TOL {
            feats.push(feature(kind, side, &[a, b], 0.0));
        }
        i += 1;
    }
    feats
}

/// Groove starting with the segment `i`: returns the index of its last point and depth.
fn groove_at(poly: &[Zr], i: usize, side: Side) -> Option<(usize, f64)> {
    let into = |a: Zr, b: Zr| match side {
        Side::Outer => b.r < a.r - TOL,
        Side::Inner => b.r > a.r + TOL,
    };
    let (a, b) = (poly[i], poly[i + 1]);
    if seg_kind(a, b) != Seg::Radial || !into(a, b) {
        return None;
    }
    // walk along the bottom until a wall leads back out
    let mut j = i + 1;
    while j + 1 < poly.len() {
        let (p, q) = (poly[j], poly[j + 1]);
        if (a.z - q.z).abs() > MAX_GROOVE_WIDTH {
            return None;
        }
        if seg_kind(p, q) == Seg::Radial {
            if into(q, p) {
                let rim = match side {
                    Side::Outer => a.r.min(q.r),
                    Side::Inner => a.r.max(q.r),
                };
                let bottom = poly[i + 1..=j].iter().map(|p| p.r);
                let depth = match side {
                    Side::Outer => rim - bottom.fold(f64::INFINITY, f64::min),
                    Side::Inner => bottom.fold(0.0, f64::max) - rim,
                };
                // a real groove has walls on both sides, not a mere step down
                let width = (a.z - q.z).abs();
                if depth >= MIN_GROOVE_DEPTH && width > TOL {
                    return Some((j + 1, depth));
                }
                return None;
            }
            return None;
        }
        j += 1;
    }
    None
}

/// Arc of at least three short segments starting at segment `i`: chords of about the
/// same length turning the same way by about the same angle, as a sampled circle has.
/// A straight line tangent to the arc turns by only half a chord's angle and is
/// usually of another length, so it is not taken in.
fn arc_at(poly: &[Zr], i: usize) -> Option<(usize, f64)> {
    if i + 3 >= poly.len() {
        return None;
    }
    let chord = poly[i].distance(poly[i + 1]);
    if chord > MAX_ARC_SEGMENT {
        return None;
    }
    let first = turn_deg(poly[i], poly[i + 1], poly[i + 2]);
    if first.abs() < 1.0 || first.abs() > MAX_ARC_TURN_DEG {
        return None;
    }
    let similar = |k: usize| {
        let l = poly[k].distance(poly[k + 1]);
        l <= MAX_ARC_SEGMENT && l <= ARC_CHORD_RATIO * chord && l * ARC_CHORD_RATIO >= chord
    };
    // j: the next segment to take in, from point j to j + 1
    let mut j = i + 1;
    while j + 1 < poly.len() && similar(j) {
        let t = turn_deg(poly[j - 1], poly[j], poly[j + 1]);
        if t.signum() != first.signum() || (t - first).abs() > 0.25 * first.abs() + 1.0 {
            break;
        }
        j += 1;
    }
    if j - i < 3 {
        return None;
    }
    let r = circumradius(poly[i], poly[(i + j) / 2], poly[j]);
    r.is_finite().then_some((j, r))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::TurnProfile;

    fn p(z: f64, r: f64) -> Zr {
        Zr::new(z, r)
    }

    // Reference: the profiles below are construction drawings; the expected features
    // are their construction parameters (ground truth by construction).
    #[test]
    fn shaft_with_groove_chamfer_and_blind_bore() {
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: vec![
                p(0.0, 4.0),
                p(0.0, 9.0),
                p(-1.0, 10.0),
                p(-21.0, 10.0),
                p(-21.0, 8.5),
                p(-24.0, 8.5),
                p(-24.0, 10.0),
                p(-30.0, 10.0),
                p(-30.0, 15.0),
                p(-60.0, 15.0),
                p(-60.0, 0.0),
            ],
            inner: vec![p(0.0, 4.0), p(-10.0, 4.0), p(-12.0, 0.0)],
            length: 60.0,
            max_radius: 15.0,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: vec![],
        };
        let f = recognize_features(&prof);
        let kinds: Vec<_> = f.iter().map(|x| (x.side, x.kind)).collect();
        use FeatureKind::*;
        use Side::*;
        assert_eq!(
            kinds,
            vec![
                (Outer, FrontFace),
                (Outer, Chamfer),
                (Outer, Diameter),
                (Outer, Groove),
                (Outer, Diameter),
                (Outer, Shoulder),
                (Outer, Diameter),
                (Outer, BackFace),
                (Inner, Diameter),
                (Inner, HoleBottom),
            ]
        );
        let groove = &f[3];
        assert!((groove.length() - 3.0).abs() < 1e-9);
        assert!((groove.depth - 1.5).abs() < 1e-9);
        assert!((f[2].d_front - 20.0).abs() < 1e-9);
        assert!((f[6].d_front - 30.0).abs() < 1e-9);
        assert!((f[8].d_front - 8.0).abs() < 1e-9 && (f[8].length() - 10.0).abs() < 1e-9);
    }

    // Reference: a quarter circle of radius 3 sampled at 10° steps; the fitted radius
    // must equal the construction radius.
    #[test]
    fn sampled_fillet_is_a_round() {
        let mut outer = vec![p(0.0, 0.0), p(0.0, 7.0)];
        for k in 0..=9 {
            let a = f64::from(k) * 10f64.to_radians();
            // centre (-3, 7): arc from (0,7)... going to (-3,10)
            outer.push(p(-3.0 + 3.0 * a.cos(), 7.0 + 3.0 * a.sin()));
        }
        outer.dedup_by(|a, b| a.distance(*b) < 1e-9);
        outer.push(p(-40.0, 10.0));
        outer.push(p(-40.0, 0.0));
        let prof = TurnProfile {
            outer,
            length: 40.0,
            max_radius: 10.0,
            ..Default::default()
        };
        let f = recognize_features(&prof);
        let round = f
            .iter()
            .find(|x| x.kind == FeatureKind::Round)
            .expect("a round");
        assert!((round.depth - 3.0).abs() < 1e-6, "radius {}", round.depth);
    }
}
