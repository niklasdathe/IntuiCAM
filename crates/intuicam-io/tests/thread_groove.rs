//! A thread groove cut into a rod as one B-rep boolean: the removed volume against the
//! helical Pappus closed form (issue #220, threads plan P0).
//!
//! Reference: Pappus's centroid theorem carried along a helix. A section of area element
//! `dA` at radius `r` swept a whole turn sweeps `2π·r·dA`, and the groove takes `L/P` turns
//! over a rod of length `L`, so the material removed is `(L/P)·2π·∫ r dA` over the part of
//! the groove section inside the rod. The section is the ISO 68-1 basic profile (60° flanks,
//! flat root `P/4` at `d/2 − 5H/8`, `H = √3/2·P`).
//!
//! `screw_sweep`'s `origin` is only a point on the axis: the sweep starts where the profile
//! lies. #220 placed the groove at `z ≈ 0` with the origin two pitches lower, so the tool
//! began at the end face and missed the half turn that enters below it (3.25 mm³ short at
//! every length). Here the profile sits at the sweep's start, two pitches below the rod.

use solidcore_ops::{
    boolean::boolean,
    make_cylinder,
    sweep::{screw_sweep, Curve},
    BooleanOp,
};
use std::f64::consts::PI;

const D: f64 = 20.0;
const P: f64 = 1.5;

/// The groove section's radial bounds and its half width at the root.
fn section() -> (f64, f64, f64) {
    let h = 3f64.sqrt() / 2.0 * P;
    (D / 2.0 - 5.0 * h / 8.0, D / 2.0 + P / 20.0, P / 8.0)
}

/// `(L/P)·2π·∫ r w(r) dr` from the root to the rod's radius, `w(r) = P/4 + 2(r − root)·tan 30°`.
fn closed_form(l: f64) -> f64 {
    let (root, _, _) = section();
    let t = 30f64.to_radians().tan();
    let f = |r: f64| (P / 4.0 - 2.0 * root * t) * r * r / 2.0 + 2.0 * t * r.powi(3) / 3.0;
    l / P * 2.0 * PI * (f(D / 2.0) - f(root))
}

fn removed(l: f64) -> f64 {
    let (root, out, half) = section();
    let flank = (out - root) * 30f64.to_radians().tan();
    let z0 = -2.0 * P; // the sweep's start, and the profile's place
    let c = [
        [0.0, root, z0 - half],
        [0.0, out, z0 - half - flank],
        [0.0, out, z0 + half + flank],
        [0.0, root, z0 + half],
    ];
    let groove: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: c[i],
            end: c[(i + 1) % 4],
        })
        .collect();
    let turns = (l + 4.0 * P) / P; // past both end faces by more than the groove's width
    let tool = screw_sweep(
        &groove,
        [0.0, 0.0, z0],
        [0.0, 0.0, 1.0],
        P,
        turns,
        None,
        P / 1e4,
    )
    .expect("screw sweep");
    let rod = make_cylinder([0.0; 3], D / 2.0, l).expect("rod");
    let cut = boolean(rod, tool, BooleanOp::Subtract)
        .expect("boolean")
        .expect("a solid");
    PI * (D / 2.0).powi(2) * l - cut.volume(1e-9).expect("volume")
}

#[test]
fn closed_form_matches_issue_220() {
    // Reference: #220 quotes 83.237 mm³ for L = 3, from the same integral.
    assert!((closed_form(3.0) - 83.237).abs() < 1e-3);
}

#[test]
fn groove_removes_the_helical_pappus_volume() {
    // a whole number of pitches and one that is not
    for l in [3.0, 4.0] {
        let (got, want) = (removed(l), closed_form(l));
        assert!(
            ((got - want) / want).abs() < 1e-5,
            "L = {l}: removed {got:.6} mm³, closed form {want:.6} mm³"
        );
    }
}
