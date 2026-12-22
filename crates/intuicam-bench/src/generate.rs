//! Turned parts generated from a seed, each with its ground truth.
//!
//! A part is built the way a drawing of a turned part is: a few cylinders that grow
//! towards the chuck, joined by shoulders, chamfers, tapers or fillets, with grooves cut
//! into the cylinders and an optional bore from the front. Every feature is recorded as
//! it is constructed, in the vocabulary of ISO 14649-12 that the feature recogniser uses,
//! so what the analysis finds can be compared with what was built. The section is a
//! closed (z, r) polygon in setup coordinates (ISO 841: `z` along the spindle, front face
//! at `z = 0`, the part in `z ∈ [-L, 0]`), so Pappus's theorem gives its exact volume.
//!
//! The largest diameter is at the back: shoulders face the tailstock, where a turning
//! tool cutting towards the chuck (κr ≤ 95°, ISO 3002-1) reaches them.

use intuicam_analysis::features::Side;
use intuicam_analysis::FeatureKind;
use intuicam_geom::lathe::{polygon_area, revolved_volume, Zr};
use serde::{Deserialize, Serialize};

use intuicam_tooling::slenderness::MAX_UNSUPPORTED_SLENDERNESS;

use crate::rng::Rng;

/// Half the point angle of a twist drill: 118° (ISO 5419 standard point).
const DRILL_HALF_POINT_DEG: f64 = 59.0;
/// Thinnest wall left between a bore and the outside, groove bottoms included (mm).
const MIN_WALL: f64 = 2.5;
/// Shortest cylinder between two transitions (mm).
const MIN_LAND: f64 = 5.0;
/// Segments a fillet is sampled with.
const FILLET_SEGMENTS: usize = 8;

/// What the generator may build.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneratorOptions {
    /// Smallest and largest outer diameter (mm).
    pub diameter: (f64, f64),
    /// Most cylinders.
    pub max_steps: usize,
    /// Bores from the front (blind with a 118° drill point, or through).
    pub bores: bool,
    /// Grooves in the cylinders.
    pub grooves: bool,
    /// Tapers between cylinders.
    pub tapers: bool,
    /// Fillets in the corners between cylinders and shoulders.
    pub fillets: bool,
    /// Drill diameters a blind hole may have (mm): a blind hole is drilled to size.
    pub drills: Vec<f64>,
    /// ISO 261 coarse metric threads with a DIN 76-1 undercut on an outer cylinder.
    pub threads: bool,
    /// Chance that a part that can carry a thread gets one (most parts stay plain).
    pub thread_probability: f64,
    /// Largest pitch a thread may have (mm): the largest the library's threading tools
    /// cut (3.0 for generic-25mm, 1.5 for the Paulimot sets).
    pub thread_max_pitch: f64,
    /// Chance that a cylinder carries an ISO 286 tolerance class ([`crate::fits`]).
    pub fit_probability: f64,
    /// Deliberately unmakeable parts: when not empty, every part is one of these kinds
    /// (picked by seed), and the workflow is expected to refuse it.
    pub unmakeable: Vec<crate::unmakeable::Unmakeable>,
}

impl Default for GeneratorOptions {
    /// Ø12 to Ø60, up to four cylinders, every kind of feature, blind holes of the
    /// generic library's drills that admit a boring bar or finish the hole.
    fn default() -> Self {
        Self {
            diameter: (12.0, 60.0),
            max_steps: 4,
            bores: true,
            grooves: true,
            tapers: true,
            fillets: true,
            drills: vec![10.0, 14.0, 20.0],
            threads: true,
            thread_probability: 0.12,
            thread_max_pitch: 3.0,
            fit_probability: 0.0,
            unmakeable: Vec::new(),
        }
    }
}

/// A feature as it was constructed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrueFeature {
    /// What it is.
    pub kind: FeatureKind,
    /// Outer or inner surface.
    pub side: Side,
    /// Front end (largest z).
    pub z_front: f64,
    /// Back end (smallest z).
    pub z_back: f64,
    /// Smaller diameter at its ends (mm).
    pub d_min: f64,
    /// Larger diameter at its ends (mm).
    pub d_max: f64,
    /// Groove depth or fillet radius (mm), 0 otherwise.
    pub size: f64,
}

/// A generated part with its ground truth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeneratedPart {
    /// The seed it was made from.
    pub seed: u64,
    /// Outer profile from the front face to the back face, as in
    /// [`intuicam_analysis::TurnProfile::outer`].
    pub outer: Vec<Zr>,
    /// Bore from the front, empty when there is none.
    pub inner: Vec<Zr>,
    /// `true` when the bore runs through.
    pub through_bore: bool,
    /// Length (mm).
    pub length: f64,
    /// Largest diameter (mm).
    pub max_diameter: f64,
    /// The closed section, counter-clockwise.
    pub section: Vec<Zr>,
    /// Volume by Pappus's theorem (mm³).
    pub volume: f64,
    /// Every feature, outer first, each front to back.
    pub features: Vec<TrueFeature>,
    /// The thread on an outer cylinder, with its undercut among the features.
    #[serde(default)]
    pub thread: Option<crate::threads::TrueThread>,
    /// Set for a part that cannot be made: why, and the workflow must refuse it.
    #[serde(default)]
    pub unmakeable: Option<crate::unmakeable::Unmakeable>,
}

impl GeneratedPart {
    /// The part turned end for end, when it can be (no blind hole): what was the back
    /// face is the front face.
    #[must_use]
    pub fn reversed(&self) -> Option<Self> {
        if !self.inner.is_empty() && !self.through_bore {
            return None;
        }
        let l = self.length;
        let flip =
            |p: &[Zr]| -> Vec<Zr> { p.iter().rev().map(|q| Zr::new(-l - q.z, q.r)).collect() };
        let mut features = Vec::new();
        for side in [Side::Outer, Side::Inner] {
            features.extend(
                self.features
                    .iter()
                    .rev()
                    .filter(|f| f.side == side)
                    .map(|f| TrueFeature {
                        kind: match f.kind {
                            FeatureKind::FrontFace => FeatureKind::BackFace,
                            FeatureKind::BackFace => FeatureKind::FrontFace,
                            k => k,
                        },
                        z_front: -l - f.z_back,
                        z_back: -l - f.z_front,
                        ..f.clone()
                    }),
            );
        }
        let mut section: Vec<Zr> = self
            .section
            .iter()
            .map(|q| Zr::new(-l - q.z, q.r))
            .collect();
        section.reverse();
        Some(Self {
            outer: flip(&self.outer),
            inner: flip(&self.inner),
            section,
            features,
            // the thread no longer runs into its undercut when the part is turned round
            thread: None,
            ..self.clone()
        })
    }
}

/// Rounds to a multiple of `step`, as dimensions on a drawing are.
fn snap(x: f64, step: f64) -> f64 {
    (x / step).round() * step
}

/// How two cylinders are joined.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Transition {
    Shoulder,
    /// A shoulder whose outer edge is broken by a 45° chamfer of this leg.
    ChamferedShoulder(f64),
    /// A cone of this axial length.
    Taper(f64),
    /// A shoulder with a fillet of this radius in its inner corner.
    Fillet(f64),
}

pub(crate) struct Builder {
    pub(crate) side: Side,
    pub(crate) points: Vec<Zr>,
    pub(crate) features: Vec<TrueFeature>,
}

impl Builder {
    pub(crate) fn new(side: Side, start: Zr) -> Self {
        Self {
            side,
            points: vec![start],
            features: Vec::new(),
        }
    }

    pub(crate) fn last(&self) -> Zr {
        self.points[self.points.len() - 1]
    }

    /// Adds points and records them as one feature.
    pub(crate) fn add(&mut self, kind: FeatureKind, pts: &[Zr], size: f64) {
        let a = self.last();
        let b = pts[pts.len() - 1];
        self.points.extend_from_slice(pts);
        self.features.push(TrueFeature {
            kind,
            side: self.side,
            z_front: a.z.max(b.z),
            z_back: a.z.min(b.z),
            d_min: 2.0 * a.r.min(b.r),
            d_max: 2.0 * a.r.max(b.r),
            size,
        });
    }

    pub(crate) fn to(&mut self, kind: FeatureKind, z: f64, r: f64) {
        self.add(kind, &[Zr::new(z, r)], 0.0);
    }
}

/// Longest front chamfer the generator draws (mm): it adds to the pin's length.
const MAX_FRONT_CHAMFER: f64 = 1.5;

/// Keeps a thread pin short enough to be cut without a tailstock (issue #326).
///
/// The thread sits on a thin cylinder near the front, and everything in front of its
/// undercut is thinner still. That pin is cut standing out of the shoulder behind it, so
/// it is held to the shop rule the planner's slenderness guard uses for the whole work:
/// no more than [`MAX_UNSUPPORTED_SLENDERNESS`] times its diameter, here the thread's
/// nominal diameter, from where it is held (US Army TC 9-524, *Fundamentals of Machine
/// Tools* (1996), ch. 7, p. 7-30, "Turning work in chucks"). Applying the rule to the
/// pin rather than to the bar out of the chuck is this generator's own reading: the
/// manual speaks of the work in the chuck. Where the thread cylinder and the
/// cylinders in front of it cannot be that short ([`MIN_LAND`], the thread's own
/// [`crate::threads::Chosen::min_land`]), they keep those minima.
///
/// Only the cylinders in front of the thread and the thread's own are shortened, those
/// in front first, so parts without a thread are not changed.
fn cap_thread_pin(lands: &mut [f64], transitions: &[Transition], c: &crate::threads::Chosen) {
    let i = c.index;
    // what lengthens the pin besides the cylinders: tapers and fillets in front of the
    // thread (the two shoulders at its ends are plain), and the front chamfer
    let extra: f64 = transitions[..i]
        .iter()
        .map(|t| match t {
            Transition::Taper(l) => *l,
            Transition::Fillet(rho) => *rho,
            _ => 0.0,
        })
        .sum::<f64>()
        + MAX_FRONT_CHAMFER;
    let thread_min = snap(c.min_land(), 0.5).max(MIN_LAND);
    let budget = MAX_UNSUPPORTED_SLENDERNESS * c.diameter - extra;
    let pin: f64 = lands[..=i].iter().sum();
    if pin <= budget {
        return;
    }
    // the cylinders in front, down to MIN_LAND, then the thread's
    let front: f64 = lands[..i].iter().sum();
    let front_room = front - MIN_LAND * i as f64;
    let mut excess = pin - budget;
    if front_room > 1e-9 {
        let cut = excess.min(front_room);
        for l in &mut lands[..i] {
            let share = (*l - MIN_LAND) / front_room;
            *l = (snap(*l - cut * share, 0.5)).max(MIN_LAND);
        }
        excess = lands[..=i].iter().sum::<f64>() - budget;
    }
    if excess > 1e-9 {
        lands[i] = (snap(lands[i] - excess, 0.5)).max(thread_min);
    }
    // snapping can leave half a millimetre over: take it from the longest one that has
    // room
    while lands[..=i].iter().sum::<f64>() > budget + 1e-9 {
        let k = (0..=i)
            .filter(|&k| lands[k] - 0.5 >= if k == i { thread_min } else { MIN_LAND } - 1e-9)
            .max_by(|&a, &b| lands[a].total_cmp(&lands[b]));
        match k {
            Some(k) => lands[k] -= 0.5,
            None => break,
        }
    }
}

/// The part made from `seed`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn generate(seed: u64, opts: &GeneratorOptions) -> GeneratedPart {
    if !opts.unmakeable.is_empty() {
        return crate::unmakeable::generate(seed, opts);
    }
    let mut rng = Rng::new(seed);
    let big_r = snap(rng.range(opts.diameter.0, opts.diameter.1), 0.5) / 2.0;

    // the bore
    let half_point = DRILL_HALF_POINT_DEG.to_radians();
    let bore = if opts.bores && rng.chance(0.4) {
        let through = rng.chance(0.4);
        let room = big_r - MIN_WALL - 1.0;
        if through {
            let rb = snap(rng.range(5.0, (0.55 * big_r).max(5.0)), 0.5);
            (rb <= room).then_some((rb, true))
        } else {
            let fitting: Vec<f64> = opts
                .drills
                .iter()
                .map(|d| d / 2.0)
                .filter(|r| *r <= room.min(0.55 * big_r))
                .collect();
            (!fitting.is_empty()).then(|| (rng.pick(&fitting), false))
        }
    } else {
        None
    };
    let rb = bore.map_or(0.0, |b| b.0);
    let r_floor = (rb + MIN_WALL).max(3.0);

    // the cylinders, smallest at the front
    let steps = 1 + (rng.next_u64() % opts.max_steps.max(1) as u64) as usize;
    let mut radii = vec![big_r];
    for _ in 1..steps {
        let next = snap(radii[radii.len() - 1] - rng.range(1.0, 6.0), 0.25);
        if next < r_floor + 1.0 {
            break;
        }
        radii.push(next);
    }
    radii.reverse();
    let n = radii.len();

    // transitions between cylinder i and i + 1
    let mut transitions: Vec<Transition> = (0..n - 1)
        .map(|i| {
            let dr = radii[i + 1] - radii[i];
            let mut choices = vec![Transition::Shoulder];
            if dr >= 1.0 {
                let c = snap(rng.range(0.3, (dr - 0.5).min(2.0)), 0.1);
                choices.push(Transition::ChamferedShoulder(c));
            }
            if opts.tapers {
                choices.push(Transition::Taper(snap(rng.range(5.0, 20.0), 0.5)));
            }
            if opts.fillets && dr >= 1.5 {
                let rho = snap(rng.range(1.0, (dr - 0.5).min(3.0)), 0.1);
                choices.push(Transition::Fillet(rho));
            }
            rng.pick(&choices)
        })
        .collect();

    // the lengths of the cylinders
    let target = snap(rng.range(0.8, 3.0) * 2.0 * big_r, 0.5).clamp(15.0, 150.0);
    let weights: Vec<f64> = (0..n).map(|_| rng.range(0.5, 1.5)).collect();
    let total_w: f64 = weights.iter().sum();
    let mut lands: Vec<f64> = weights
        .iter()
        .map(|w| snap((target * w / total_w).max(MIN_LAND), 0.5))
        .collect();

    // a thread on one of the cylinders: drawn from its own stream so that the parts
    // without one stay what they were
    let thread = if opts.threads {
        crate::threads::choose(
            seed,
            opts.thread_probability,
            opts.thread_max_pitch,
            &radii,
            r_floor,
        )
    } else {
        None
    };
    if let Some(c) = &thread {
        radii[c.index] = c.diameter / 2.0;
        // the thread's flanks and the tool's run-in need plain shoulders at both ends
        transitions[c.index] = Transition::Shoulder;
        if c.index > 0 {
            transitions[c.index - 1] = Transition::Shoulder;
        }
        lands[c.index] = lands[c.index].max(snap(c.min_land(), 0.5));
        cap_thread_pin(&mut lands, &transitions, c);
    }
    let mut true_thread = None;

    // the front chamfer
    let r0 = radii[0];
    let c0 = (rng.chance(0.6) && r0 - rb >= MIN_WALL + 1.5).then(|| snap(rng.range(0.5, 1.5), 0.1));

    // outer profile, front to back
    let mut o = Builder::new(Side::Outer, Zr::new(0.0, rb));
    match c0 {
        Some(c) => {
            o.to(FeatureKind::FrontFace, 0.0, r0 - c);
            o.to(FeatureKind::Chamfer, -c, r0);
        }
        None => o.to(FeatureKind::FrontFace, 0.0, r0),
    }
    for i in 0..n {
        let r = radii[i];
        let z_start = o.last().z;
        let fillet = match transitions.get(i) {
            Some(Transition::Fillet(rho)) => *rho,
            _ => 0.0,
        };
        let land = lands[i] + fillet;
        let z_end = z_start - land;
        // a groove when the cylinder is long enough and deep enough
        let groove_bottom_min = r_floor.max(0.6 * r);
        let usable = land - fillet;
        let threaded = thread.as_ref().filter(|c| c.index == i);
        if opts.grooves
            && threaded.is_none()
            && usable >= 12.0
            && r - groove_bottom_min >= 0.5
            && rng.chance(0.5)
        {
            let w = snap(rng.range(3.0, 6.0_f64.min(usable - 6.0)), 0.1);
            let depth = snap(rng.range(0.5, (r - groove_bottom_min).min(2.0)), 0.1);
            let a = snap(rng.range(3.0, usable - w - 3.0), 0.5);
            let zg = z_start - a;
            o.to(FeatureKind::Diameter, zg, r);
            o.add(
                FeatureKind::Groove,
                &[
                    Zr::new(zg, r - depth),
                    Zr::new(zg - w, r - depth),
                    Zr::new(zg - w, r),
                ],
                depth,
            );
        }
        if i + 1 == n {
            o.to(FeatureKind::Diameter, z_end, r);
            break;
        }
        let r_next = radii[i + 1];
        if let Some(c) = threaded {
            // the cylinder runs to the thread undercut, which opens into the shoulder
            let (w, depth) = (c.undercut_width, c.undercut_depth());
            let front = if i == 0 { 0.0 } else { z_start };
            o.to(FeatureKind::Diameter, z_end + w, r);
            // the feature recogniser takes the undercut together with the shoulder it
            // opens into as one groove (an outward wall that runs up to the next
            // cylinder), from the cylinder's diameter at the front to the next one at
            // the back
            o.add(
                FeatureKind::Groove,
                &[
                    Zr::new(z_end + w, r - depth),
                    Zr::new(z_end, r - depth),
                    Zr::new(z_end, r_next),
                ],
                depth,
            );
            true_thread = Some(crate::threads::TrueThread {
                diameter: c.diameter,
                pitch: c.pitch,
                z_front: front,
                z_rim: z_end + w,
                z_undercut_end: z_end,
                undercut_diameter: 2.0 * (r - depth),
                length: c.length,
            });
            continue;
        }
        match transitions[i] {
            Transition::Shoulder => {
                o.to(FeatureKind::Diameter, z_end, r);
                o.to(FeatureKind::Shoulder, z_end, r_next);
            }
            Transition::ChamferedShoulder(c) => {
                o.to(FeatureKind::Diameter, z_end, r);
                o.to(FeatureKind::Shoulder, z_end, r_next - c);
                o.to(FeatureKind::Chamfer, z_end - c, r_next);
            }
            Transition::Taper(t) => {
                o.to(FeatureKind::Diameter, z_end, r);
                o.to(FeatureKind::Taper, z_end - t, r_next);
            }
            Transition::Fillet(rho) => {
                // centre (z_end + ρ, r + ρ); from (z_end + ρ, r) to (z_end, r + ρ)
                o.to(FeatureKind::Diameter, z_end + rho, r);
                // θ from -90° to -180° about the centre: φ = θ + 90° runs 0 → 90°
                let arc: Vec<Zr> = (1..=FILLET_SEGMENTS)
                    .map(|k| {
                        #[allow(clippy::cast_precision_loss)]
                        let phi = std::f64::consts::FRAC_PI_2 * k as f64 / FILLET_SEGMENTS as f64;
                        Zr::new(z_end + rho - rho * phi.sin(), r + rho - rho * phi.cos())
                    })
                    .collect();
                o.add(FeatureKind::Round, &arc, rho);
                o.to(FeatureKind::Shoulder, z_end, r_next);
            }
        }
    }
    let length = -o.last().z;
    let (through, depth_limit) = match bore {
        Some((_, true)) => (true, 0.0),
        Some((r, false)) => (false, (5.0 * 2.0 * r).min(0.7 * length)),
        None => (false, 0.0),
    };
    o.to(
        FeatureKind::BackFace,
        -length,
        if through { rb } else { 0.0 },
    );

    // the bore, front to back
    let mut b = Builder::new(Side::Inner, Zr::new(0.0, rb));
    if let Some((r, through)) = bore {
        if through {
            b.to(FeatureKind::Diameter, -length, r);
        } else {
            let h = snap(rng.range(0.5, 1.0) * depth_limit, 0.5)
                .max(2.0 * r)
                .min(snap(0.7 * length, 0.5));
            let cone = r / half_point.tan();
            b.to(FeatureKind::Diameter, -h, r);
            b.to(FeatureKind::HoleBottom, -h - cone, 0.0);
        }
    }
    let inner = if bore.is_some() { b.points } else { Vec::new() };

    // the section: outer front→back, then back along the axis and up the bore
    let mut section = o.points.clone();
    if bore.is_some() {
        section.extend(inner.iter().rev().copied());
    }
    section.dedup_by(|a, b| a.distance(*b) < 1e-9);
    if section.len() > 1 && section[0].distance(section[section.len() - 1]) < 1e-9 {
        section.pop();
    }
    if polygon_area(&section) < 0.0 {
        section.reverse();
    }
    let volume = revolved_volume(&section);
    let mut features = o.features;
    features.extend(b.features);
    GeneratedPart {
        seed,
        outer: o.points,
        inner,
        through_bore: through,
        length,
        max_diameter: 2.0 * big_r,
        section,
        volume,
        features,
        thread: true_thread,
        unmakeable: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: Pappus's second theorem against the closed form of a cylinder,
    // V = π r² L, for a part with one cylinder and no features.
    #[test]
    fn a_plain_cylinder_has_the_closed_form_volume() {
        let opts = GeneratorOptions {
            max_steps: 1,
            bores: false,
            grooves: false,
            ..GeneratorOptions::default()
        };
        for seed in 0..200 {
            let p = generate(seed, &opts);
            if p.features.iter().any(|f| f.kind == FeatureKind::Chamfer) {
                continue;
            }
            let r = p.max_diameter / 2.0;
            let v = std::f64::consts::PI * r * r * p.length;
            assert!((p.volume - v).abs() <= 1e-9 * v, "seed {seed}");
        }
    }

    // Reference: the construction itself (ISO 841 setup coordinates): the section is
    // closed, counter-clockwise, in z ∈ [-L, 0], r ≥ 0; features follow each other
    // without gaps, and walls are at least MIN_WALL thick.
    #[test]
    fn sections_are_well_formed() {
        let opts = GeneratorOptions::default();
        for seed in 0..2000 {
            let p = generate(seed, &opts);
            assert!(polygon_area(&p.section) > 0.0, "seed {seed}");
            assert!(p.section.iter().all(|q| q.r >= 0.0 && q.z <= 1e-12));
            assert!(p.section.iter().any(|q| (q.z + p.length).abs() < 1e-9));
            for side in [Side::Outer, Side::Inner] {
                let f: Vec<_> = p.features.iter().filter(|f| f.side == side).collect();
                assert!(f.iter().all(|f| f.z_front >= f.z_back));
                for w in f.windows(2) {
                    assert!(
                        (w[0].z_back - w[1].z_front).abs() < 1e-9
                            || w[0].z_back >= w[1].z_front - 1e-9
                    );
                }
            }
            if let Some(rb) = p.inner.first().map(|q| q.r) {
                let thinnest = p
                    .outer
                    .iter()
                    .filter(|q| q.r > rb + 1e-9)
                    .map(|q| q.r)
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    thinnest - rb >= MIN_WALL - 1e-9,
                    "seed {seed}: wall {}",
                    thinnest - rb
                );
            }
        }
    }

    // Reference: mirroring is an involution, and Pappus's volume does not change.
    #[test]
    fn reversing_twice_is_the_identity() {
        let o = GeneratorOptions::default();
        for seed in 0..300 {
            let p = generate(seed, &o);
            if let Some(r) = p.reversed() {
                assert!((r.volume - revolved_volume(&r.section)).abs() < 1e-6 * r.volume);
                assert!(polygon_area(&r.section) > 0.0);
                let back = r.reversed().unwrap();
                assert_eq!(back.features.len(), p.features.len());
                for (a, b) in back.section.iter().zip(&p.section) {
                    assert!(a.distance(*b) < 1e-9);
                }
            }
        }
    }

    // Reference: US Army TC 9-524, Fundamentals of Machine Tools (1996), ch. 7, p. 7-30:
    // work standing out more than three times its diameter needs a tailstock centre or
    // a steady rest. A thread pin is held to it from the shoulder behind its undercut,
    // with the thread's nominal diameter (issue #326: seeds 80 and 98 of paulimot-100
    // stood 81 and 53 mm out in front of an M8 undercut).
    #[test]
    fn thread_pins_stay_within_three_diameters() {
        let paulimot = GeneratorOptions {
            thread_max_pitch: 1.5,
            thread_probability: 1.0,
            ..GeneratorOptions::default()
        };
        let generic = GeneratorOptions {
            thread_probability: 1.0,
            ..GeneratorOptions::default()
        };
        let mut threaded = 0;
        for o in [&paulimot, &generic] {
            for seed in 0..1000 {
                let p = generate(seed, o);
                let Some(t) = &p.thread else { continue };
                threaded += 1;
                let pin = -t.z_undercut_end;
                assert!(
                    pin <= 3.0 * t.diameter + 1e-9,
                    "seed {seed}: {pin} mm in front of the M{} undercut",
                    t.diameter
                );
            }
        }
        assert!(threaded > 500, "{threaded} threaded parts");
        for seed in [80, 98] {
            let o = GeneratorOptions {
                thread_max_pitch: 1.5,
                ..GeneratorOptions::default()
            };
            let t = generate(seed, &o)
                .thread
                .expect("issue #326 seeds carry an M8");
            assert!(-t.z_undercut_end <= 24.0 + 1e-9);
        }
    }

    // Reference: none (regression): the thread-pin cap of issue #326 only shortens
    // threaded parts, so a part without a thread is the same part as with threads off.
    #[test]
    fn parts_without_a_thread_are_unchanged_by_the_cap() {
        let o = GeneratorOptions {
            thread_max_pitch: 1.5,
            ..GeneratorOptions::default()
        };
        let without = GeneratorOptions {
            threads: false,
            ..o.clone()
        };
        for seed in 0..200 {
            let p = generate(seed, &o);
            if p.thread.is_none() {
                assert_eq!(p, generate(seed, &without), "seed {seed}");
            }
        }
    }

    // Reference: the same seed must give the same part (the generator is the
    // deterministic SplitMix64 sequence).
    #[test]
    fn seeds_are_reproducible() {
        let o = GeneratorOptions::default();
        assert_eq!(generate(42, &o), generate(42, &o));
        assert_ne!(generate(42, &o), generate(43, &o));
    }
}
