//! Parts that cannot be made on the machine: the workflow must refuse them with a
//! message, and release no program.
//!
//! Each kind breaks one limit a lathe or a shop rule sets; the limit is named with its
//! source in the kind's doc comment. Where the workflow has no guard for a limit today,
//! the corpus lists the case as a known failure (`tests/reference/bench/corpus.json`)
//! until the guard exists; the generator does not know what the workflow guards.

use intuicam_analysis::features::Side;
use intuicam_analysis::FeatureKind;
use intuicam_geom::lathe::{polygon_area, revolved_volume, Zr};
use serde::{Deserialize, Serialize};

use crate::generate::{Builder, GeneratedPart, GeneratorOptions};
use crate::rng::Rng;

/// Why a part cannot be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unmakeable {
    /// Larger than the chuck grips or the lathe turns: Ø above the generic machine's
    /// 200 mm chuck (`Chuck::max_grip_diameter`) or 300 mm swing
    /// (`max_turning_diameter`), the limits of the machine profile, not a standard.
    Oversize,
    /// Longer than the machine's `max_turning_length` (500 mm for the generic lathe).
    Overlong,
    /// A groove narrower than every grooving and parting blade of the library (the
    /// narrowest is 3 mm wide): no tool can cut it.
    NarrowGroove,
    /// A wall of 0.15 or 0.2 mm between a through bore and the outside: even the lightest
    /// finishing cut bends it past the strength of the bench's C45. The wall guard
    /// (`intuicam_tooling::wall`, plate-on-shell model, **unverified**, no standard gives a
    /// minimum wall) asks about 0.86 mm for the default finishing cut on Ø24 to Ø50, and about
    /// 0.3 mm for the lightest (#590).
    ThinWall,
    /// Length over diameter above 10: bends away from the tool more than the tolerance
    /// (the planner's slenderness guard, issue #210: Euler–Bernoulli deflection under the
    /// finishing force, beyond the 3:1 of US Army TC 9-524 page 7-30).
    Slender,
}

impl Unmakeable {
    /// Every kind.
    pub const ALL: [Unmakeable; 5] = [
        Self::Oversize,
        Self::Overlong,
        Self::NarrowGroove,
        Self::ThinWall,
        Self::Slender,
    ];

    /// The kebab-case name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Oversize => "oversize",
            Self::Overlong => "overlong",
            Self::NarrowGroove => "narrow-groove",
            Self::ThinWall => "thin-wall",
            Self::Slender => "slender",
        }
    }
}

fn snap(x: f64, step: f64) -> f64 {
    (x / step).round() * step
}

/// The unmakeable part of `seed`: the kind is picked by the seed from
/// `opts.unmakeable`.
///
/// # Panics
///
/// When `opts.unmakeable` is empty.
#[must_use]
pub fn generate(seed: u64, opts: &GeneratorOptions) -> GeneratedPart {
    let mut rng = Rng::new(seed ^ 0x0A11_C0DE);
    let kind = opts.unmakeable[(seed % opts.unmakeable.len() as u64) as usize];
    // (radius, length, groove (z from front, width, depth), bore radius)
    let (r, length, groove, rb) = match kind {
        Unmakeable::Oversize => {
            let d = snap(rng.range(210.0, 380.0), 1.0);
            (d / 2.0, snap(rng.range(0.4, 1.0) * d, 1.0), None, 0.0)
        }
        Unmakeable::Overlong => {
            let d = snap(rng.range(40.0, 80.0), 1.0);
            (d / 2.0, snap(rng.range(520.0, 700.0), 1.0), None, 0.0)
        }
        Unmakeable::NarrowGroove => {
            let d = snap(rng.range(24.0, 50.0), 1.0);
            let w = snap(rng.range(0.8, 2.0), 0.1);
            let depth = snap(rng.range(1.0, 2.0), 0.1);
            let length = snap(rng.range(40.0, 80.0), 1.0);
            let z = snap(rng.range(10.0, length - 10.0), 1.0);
            (d / 2.0, length, Some((z, w, depth)), 0.0)
        }
        Unmakeable::ThinWall => {
            let d = snap(rng.range(24.0, 50.0), 1.0);
            let wall = snap(rng.range(0.15, 0.2), 0.05);
            (
                d / 2.0,
                snap(rng.range(30.0, 70.0), 1.0),
                None,
                d / 2.0 - wall,
            )
        }
        Unmakeable::Slender => {
            let d = snap(rng.range(15.0, 30.0), 1.0);
            (d / 2.0, snap(rng.range(11.0, 16.0) * d, 1.0), None, 0.0)
        }
    };
    let mut o = Builder::new(Side::Outer, Zr::new(0.0, rb));
    o.to(FeatureKind::FrontFace, 0.0, r);
    if let Some((z, w, depth)) = groove {
        o.to(FeatureKind::Diameter, -z, r);
        o.add(
            FeatureKind::Groove,
            &[
                Zr::new(-z, r - depth),
                Zr::new(-z - w, r - depth),
                Zr::new(-z - w, r),
            ],
            depth,
        );
    }
    o.to(FeatureKind::Diameter, -length, r);
    o.to(FeatureKind::BackFace, -length, rb);
    let mut b = Builder::new(Side::Inner, Zr::new(0.0, rb));
    let inner = if rb > 0.0 {
        b.to(FeatureKind::Diameter, -length, rb);
        b.points.clone()
    } else {
        Vec::new()
    };
    let mut section = o.points.clone();
    section.extend(inner.iter().rev().copied());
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
        through_bore: rb > 0.0,
        length,
        max_diameter: 2.0 * r,
        section,
        volume,
        features,
        thread: None,
        unmakeable: Some(kind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: construction. Every kind breaks the limit its doc comment names, by the
    // machine profile of the generic lathe (chuck Ø200, swing Ø300, length 500 mm).
    #[test]
    fn each_kind_breaks_its_limit() {
        for kind in Unmakeable::ALL {
            let opts = GeneratorOptions {
                unmakeable: vec![kind],
                ..GeneratorOptions::default()
            };
            for seed in 0..100 {
                let p = generate(seed, &opts);
                assert_eq!(p.unmakeable, Some(kind));
                assert!(p.volume > 0.0);
                match kind {
                    Unmakeable::Oversize => assert!(p.max_diameter > 200.0),
                    Unmakeable::Overlong => assert!(p.length > 500.0),
                    Unmakeable::NarrowGroove => {
                        let g = p
                            .features
                            .iter()
                            .find(|f| f.kind == FeatureKind::Groove)
                            .unwrap();
                        assert!(g.z_front - g.z_back < 3.0);
                    }
                    Unmakeable::ThinWall => {
                        assert!(p.max_diameter / 2.0 - p.inner[0].r < 0.25);
                    }
                    Unmakeable::Slender => assert!(p.length / p.max_diameter > 10.0),
                }
            }
        }
    }
}
