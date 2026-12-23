//! Thin walls under the cut and under the jaws: the minimum wall a part can be turned
//! with (issue #209).
//!
//! Two loads damage a thin wall between the outside and a bore:
//!
//! - **the cut**: the tool presses on the finished wall with the cutting force. The wall
//!   is taken as a plate under a concentrated load, simply supported at the distance where
//!   the bending of a cylindrical shell under a local load dies out. Plate: Timoshenko &
//!   Woinowsky-Krieger, *Theory of Plates and Shells*, 2nd ed., §19 (load over a small
//!   circle, Westergaard's equivalent radius), as Roark's *Formulas for Stress and Strain*,
//!   7th ed., Table 11.2 case 16 tabulates it. Shell: the same book, §114, `β⁴ =
//!   3(1 − ν²)/(R²·t²)`.
//! - **the jaws**: a tube held in an `n`-jaw chuck is a ring under `n` equal radial loads,
//!   Roark's *Formulas for Stress and Strain*, 7th ed., Table 9.2 case 5 (thin ring,
//!   `k₂ = 1`). The load is the least clamping force that holds the cut (VDI 3106 torque
//!   balance, as [`crate::workholding`] uses it). A jaw bored to the part's diameter
//!   presses over an arc instead of a line: [`ring_under_jaw_arcs`] superposes the same
//!   ring case over that arc.
//!
//! Each formula is the reference's. Putting the plate on the shell (its radius `π/(2β)`,
//! the load spread over half the cutting edge's engagement, the cutting force `F_c` taken
//! as the load normal to the wall) is IntuiCAM's own modelling, **unverified**: no
//! standard gives a minimum wall for turning (`docs/references.md`).
//!
//! Pure closed-form calculations; no I/O.

use std::f64::consts::PI;

/// Bending moments and hoop force in a thin ring under `n` equal, equally spaced radial
/// loads (Roark 7th ed., Table 9.2 case 5, `k₂ = 1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RingUnderJaws {
    /// Magnitude of the bending moment under a load, `W·R/2 · (1/θ − cot θ)` (N·mm).
    pub moment_at_load: f64,
    /// Magnitude of the bending moment midway between two loads,
    /// `W·R/2 · (1/sin θ − 1/θ)` (N·mm).
    pub moment_between: f64,
    /// Hoop (compressive) force midway between two loads, `W/(2·sin θ)`, the largest in
    /// the ring (N).
    pub hoop_force: f64,
}

/// The thin ring of mean radius `r` (mm) under `n ≥ 2` inward radial loads of `w` (N)
/// each, `θ = π/n` (Roark 7th ed., Table 9.2 case 5: `M = W·R/2·(cos x / sin θ − 1/θ)`,
/// `N = W·cos x/(2·sin θ)`, `x` from midway between loads, `0 ≤ x ≤ θ`).
#[must_use]
pub fn ring_under_jaws(n: u32, w: f64, r: f64) -> RingUnderJaws {
    let theta = PI / f64::from(n.max(2));
    let (s, c) = theta.sin_cos();
    RingUnderJaws {
        moment_at_load: 0.5 * w * r * (1.0 / theta - c / s),
        moment_between: 0.5 * w * r * (1.0 / s - 1.0 / theta),
        hoop_force: 0.5 * w / s,
    }
}

/// The ring of [`ring_under_jaws`] with each load spread evenly over an arc of half angle
/// `alpha` (rad) on either side of the jaw's centre: `w` (N) is the sum of the radial
/// forces of one jaw, the quantity clamping forces are given in.
///
/// Superposition of Roark's Table 9.2 case 5 over the arc (the ring is linear): the mean of
/// `cos x` over the load's positions replaces `cos x`. With `θ = π/n`,
///
/// - under the jaw's centre `M = W·R/2·(1/θ − (sin θ − sin(θ − α))/(α·sin θ))`,
/// - between the jaws `M = W·R/2·(sin α/(α·sin θ) − 1/θ)`, `N = W·sin α/(2·α·sin θ)`.
///
/// `alpha → 0` is the point load; `alpha = θ` (jaws all the way round) is a uniform
/// pressure without bending. `alpha` is held within `0..=θ`.
#[must_use]
pub fn ring_under_jaw_arcs(n: u32, w: f64, r: f64, alpha: f64) -> RingUnderJaws {
    let theta = PI / f64::from(n.max(2));
    let a = alpha.min(theta);
    if a.is_nan() || a < 1e-6 {
        return ring_under_jaws(n, w, r);
    }
    let s = theta.sin();
    let between = a.sin() / (a * s);
    let under = (s - (theta - a).sin()) / (a * s);
    RingUnderJaws {
        moment_at_load: 0.5 * w * r * (1.0 / theta - under).abs(),
        moment_between: 0.5 * w * r * (between - 1.0 / theta).abs(),
        hoop_force: 0.5 * w * between,
    }
}

/// Half the angle (rad) a jaw `width` wide (mm) covers on a cylinder of radius `r_grip`
/// (mm) it is bored to: `sin α = width/(2·r_grip)`, and no more than its `1/n` share of
/// the circle.
#[must_use]
pub fn jaw_half_angle(n: u32, width: f64, r_grip: f64) -> f64 {
    let share = PI / f64::from(n.max(2));
    (0.5 * width.max(0.0) / r_grip.max(1e-9))
        .min(1.0)
        .asin()
        .min(share)
}

/// [`tube_clamping_stress`] for jaws that press over an arc of half angle `alpha` (rad),
/// from [`ring_under_jaw_arcs`].
#[must_use]
pub fn tube_clamping_stress_arcs(n: u32, f_total: f64, r: f64, t: f64, b: f64, alpha: f64) -> f64 {
    let n = n.max(2);
    let ring = ring_under_jaw_arcs(n, f_total / f64::from(n), r, alpha);
    let m = ring.moment_at_load.max(ring.moment_between);
    6.0 * m / (b * t * t) + ring.hoop_force / (b * t)
}

/// Largest fibre stress (N/mm²) in a tube wall of mean radius `r`, thickness `t` and
/// axial grip length `b` (mm) held by `n` jaws with the total radial force `f_total` (N):
/// the bending stress `6·M/(b·t²)` under a jaw plus the hoop stress `N/(b·t)` (Roark
/// Table 9.2 case 5; straight-beam stress, valid for `t ≪ r`).
#[must_use]
pub fn tube_clamping_stress(n: u32, f_total: f64, r: f64, t: f64, b: f64) -> f64 {
    let n = n.max(2);
    let ring = ring_under_jaws(n, f_total / f64::from(n), r);
    let m = ring.moment_at_load.max(ring.moment_between);
    6.0 * m / (b * t * t) + ring.hoop_force / (b * t)
}

/// The shell parameter `β` (1/mm) of a cylinder of mean radius `r` and wall `t` (mm):
/// `β⁴ = 3(1 − ν²)/(r²·t²)` (Timoshenko & Woinowsky-Krieger, 2nd ed., §114). A local
/// load bends the wall as `e^(−βx)·cos βx`: the bending first vanishes at `π/(2β)`.
#[must_use]
pub fn shell_beta(r: f64, t: f64, nu: f64) -> f64 {
    (3.0 * (1.0 - nu * nu) / (r * r * t * t)).powf(0.25)
}

/// Westergaard's equivalent radius `b'` (mm) of a load spread over a circle of radius `c`
/// on a plate of thickness `t`: `√(1.6·c² + t²) − 0.675·t` for `c < 1.724·t`, else `c`
/// (Timoshenko & Woinowsky-Krieger, 2nd ed., §19; Roark 7th ed., §11.2 `r'₀`).
#[must_use]
pub fn westergaard_radius(c: f64, t: f64) -> f64 {
    if c < 1.724 * t {
        (1.6 * c * c + t * t).sqrt() - 0.675 * t
    } else {
        c
    }
}

/// Largest bending stress (N/mm²) in a simply supported circular plate of radius `a` and
/// thickness `t` (mm) under the load `w` (N) spread over a central circle of radius `c`:
/// `σ = 3W/(2π·t²) · ((1 + ν)·ln(a/b') + 1)` with Westergaard's `b'` (Roark 7th ed.,
/// Table 11.2 case 16; Timoshenko & Woinowsky-Krieger §19).
#[must_use]
pub fn plate_point_load_stress(w: f64, t: f64, a: f64, c: f64, nu: f64) -> f64 {
    let b = westergaard_radius(c.max(0.0), t);
    3.0 * w / (2.0 * PI * t * t) * ((1.0 + nu) * (a / b).max(1.0).ln() + 1.0)
}

/// Bending stress (N/mm²) in a turned wall of mean radius `r` and thickness `t` (mm)
/// under the cutting force `w` (N) of a cut `ap` deep (mm): the plate of
/// [`plate_point_load_stress`] with radius `π/(2β)` ([`shell_beta`]) and the load spread
/// over a circle of radius `ap/2` (half the cutting edge's engagement at `κr ≈ 90°`).
/// Modelling **unverified** (see the module documentation).
#[must_use]
pub fn wall_stress_under_cut(w: f64, r: f64, t: f64, ap: f64, nu: f64) -> f64 {
    let a = PI / (2.0 * shell_beta(r, t, nu));
    plate_point_load_stress(w, t, a, 0.5 * ap, nu)
}

/// The thinnest wall (mm) of outer radius `r_outer` that stays below `strength` (N/mm²)
/// under the cut of [`wall_stress_under_cut`], to 1 µm; `r_outer` when even a solid wall
/// does not.
#[must_use]
pub fn min_wall_under_cut(w: f64, r_outer: f64, ap: f64, nu: f64, strength: f64) -> f64 {
    let stress = |t: f64| wall_stress_under_cut(w, r_outer - 0.5 * t, t, ap, nu);
    let (mut lo, mut hi) = (1e-4_f64, r_outer);
    if stress(hi) > strength {
        return r_outer;
    }
    while hi - lo > 1e-3 {
        let mid = 0.5 * (lo + hi);
        if stress(mid) > strength {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * b.abs().max(1.0)
    }

    // Reference: Roark 7th ed., Table 9.2 case 1 (ring under two opposed loads): the
    // moment under a load is W·R/π = 0.3183·W·R and at 90° from it 0.1817·W·R; case 5
    // with n = 2 must give the same. Hoop force there W/2 (each half carries half).
    #[test]
    fn two_jaws_are_the_diametral_ring() {
        let r = ring_under_jaws(2, 1000.0, 20.0);
        assert!(close(r.moment_at_load, 1000.0 * 20.0 / PI, 1e-12));
        #[allow(clippy::approx_constant)] // Roark tabulates the coefficient as 0.3183
        let roark = 0.3183;
        assert!(close(r.moment_at_load, roark * 1000.0 * 20.0, 1e-4));
        assert!(close(r.moment_between, 0.1817 * 1000.0 * 20.0, 1e-3));
        assert!(close(r.hoop_force, 500.0, 1e-12));
    }

    // Reference: Roark 7th ed., Table 9.2 case 5, M = W·R/2·(cos x/sin θ − 1/θ) at x = θ
    // (under a load) and x = 0 (between loads), three jaws θ = 60°; and the closed-form
    // limit: with many loads the ring carries a uniform pressure as hoop force alone
    // (M → 0, N·sin θ → W/2, Roark Table 9.2 case 5 for n → ∞, i.e. a pressure p = W/(R·2θ),
    // N = p·R).
    #[test]
    fn three_jaws_and_the_uniform_limit() {
        let (w, rad) = (1000.0, 20.0);
        let r = ring_under_jaws(3, w, rad);
        let th = PI / 3.0;
        assert!(close(
            r.moment_at_load,
            -(w * rad / 2.0) * (th.cos() / th.sin() - 1.0 / th),
            1e-12
        ));
        assert!(close(
            r.moment_between,
            (w * rad / 2.0) * (1.0 / th.sin() - 1.0 / th),
            1e-12
        ));
        assert!(r.moment_at_load > r.moment_between);
        let many = ring_under_jaws(720, w, rad);
        assert!(many.moment_at_load / (w * rad) < 1e-3);
        let p = w / (rad * 2.0 * PI / 720.0);
        assert!(close(many.hoop_force, p * rad, 1e-4));
    }

    // Reference: Roark 7th ed., Table 9.2 case 5: numerical superposition of its point-load
    // moment M(x) = W·R/2·(cos x/sin θ − 1/θ) over the arc, and its two limits, the point
    // load (α → 0) and the uniform pressure p = W/(R·2θ) (α = θ: M = 0, N = p·R).
    #[test]
    fn spread_jaws_superpose_the_point_load() {
        let (w, rad) = (1000.0, 20.0);
        for n in [2_u32, 3, 6] {
            let th = PI / f64::from(n);
            for share in [0.1, 0.5, 0.9] {
                let alpha = share * th;
                let m = |x: f64| 0.5 * w * rad * (x.cos() / th.sin() - 1.0 / th);
                let steps = 2000_u32;
                let mean = |x_of: &dyn Fn(f64) -> f64| {
                    (0..steps)
                        .map(|i| {
                            let s = alpha * ((f64::from(i) + 0.5) / f64::from(steps) * 2.0 - 1.0);
                            m(x_of(s))
                        })
                        .sum::<f64>()
                        / f64::from(steps)
                };
                let ring = ring_under_jaw_arcs(n, w, rad, alpha);
                assert!(close(
                    ring.moment_at_load,
                    mean(&|s| th - s.abs()).abs(),
                    1e-5
                ));
                assert!(close(ring.moment_between, mean(&|s| s).abs(), 1e-5));
            }
            let point = ring_under_jaws(n, w, rad);
            let narrow = ring_under_jaw_arcs(n, w, rad, 1e-5);
            assert!(close(narrow.moment_at_load, point.moment_at_load, 1e-4));
            assert!(close(narrow.hoop_force, point.hoop_force, 1e-4));
            let full = ring_under_jaw_arcs(n, w, rad, th);
            assert!(full.moment_at_load < 1e-6 && full.moment_between < 1e-6);
            assert!(close(full.hoop_force, w / (2.0 * th), 1e-12));
        }
    }

    // Reference: closed form, a chord of width b on a circle of radius R spans
    // 2·asin(b/2R): 30° either side for b = R; three jaws cover at most 60° either side.
    #[test]
    fn a_jaw_covers_its_chord() {
        assert!(close(jaw_half_angle(3, 16.0, 16.0), PI / 6.0, 1e-12));
        assert!(close(jaw_half_angle(3, 16.0, 5.0), PI / 3.0, 1e-12));
    }

    // Reference: Roark 7th ed., Table 9.2 case 5 and the straight-beam stresses
    // σ = 6·M/(b·t²) + N/(b·t): three jaws of 1000 N each on a ring of R 20, t 1, b 10.
    #[test]
    fn tube_stress_is_the_ring_moment_and_hoop_force() {
        let ring = ring_under_jaws(3, 1000.0, 20.0);
        let s = tube_clamping_stress(3, 3000.0, 20.0, 1.0, 10.0);
        assert!(close(
            s,
            6.0 * ring.moment_at_load / 10.0 + ring.hoop_force / 10.0,
            1e-12
        ));
    }

    // Reference: Timoshenko & Woinowsky-Krieger §114: for ν = 0.3, β = 1.285/√(R·t).
    #[test]
    fn shell_parameter_for_steel() {
        let b = shell_beta(20.0, 1.0, 0.3);
        assert!(close(b * (20.0_f64).sqrt(), 1.285, 1e-3));
    }

    // Reference: Westergaard's radius (Timoshenko & Woinowsky-Krieger §19) meets the
    // true radius where its range ends, c = 1.724·t (closed form: √(1.6·1.724² + 1) −
    // 0.675 = 1.724), and tends to 0.325·t for a point load.
    #[test]
    fn westergaard_radius_is_continuous() {
        let t = 0.8;
        let c = 1.724 * t;
        assert!(close(westergaard_radius(c - 1e-9, t), c, 1e-3));
        assert!(close(westergaard_radius(0.0, t), 0.325 * t, 1e-9));
    }

    // Reference: the exact thin-plate solution for a simply supported circular plate
    // under a load over a central circle of radius c (Timoshenko & Woinowsky-Krieger §19):
    // M_max = P/(4π)·((1 + ν)·ln(a/c) + 1 − (1 − ν)·c²/(4a²)), σ = 6·M/t². Where
    // Westergaard's correction does not apply (c ≥ 1.724·t) the formula used differs from
    // it only by the c²/a² term.
    #[test]
    fn plate_stress_matches_the_thin_plate_solution() {
        let (p, t, a, c, nu): (f64, f64, f64, f64, f64) = (100.0, 1.0, 50.0, 2.0, 0.3);
        let exact = 6.0 / (t * t) * p / (4.0 * PI)
            * ((1.0 + nu) * (a / c).ln() + 1.0 - (1.0 - nu) * c * c / (4.0 * a * a));
        let ours = plate_point_load_stress(p, t, a, c, nu);
        let term = 6.0 / (t * t) * p / (4.0 * PI) * (1.0 - nu) * c * c / (4.0 * a * a);
        assert!(close(ours - exact, term, 1e-9));
    }

    // No outside reference for the wall model as a whole (module documentation): a
    // regression on the issue's case. Ø40, C45 (340 N/mm²), a finishing cut of
    // F_c ≈ 107 N at ap 0.4 (Kienzle, kc1.1 1500, mc 0.25, f 0.1): the 0.3 mm wall of
    // #209 fails many times over, a 2 mm wall holds, and the minimum lies between.
    #[test]
    fn the_issue_wall_fails_and_a_two_mm_wall_holds() {
        let w = 1500.0 * 0.1_f64.powf(-0.25) * 0.4 * 0.1;
        assert!(wall_stress_under_cut(w, 19.85, 0.3, 0.4, 0.3) > 3.0 * 340.0);
        assert!(wall_stress_under_cut(w, 19.0, 2.0, 0.4, 0.3) < 340.0);
        let t = min_wall_under_cut(w, 20.0, 0.4, 0.3, 340.0);
        assert!(t > 0.3 && t < 2.0, "{t}");
        assert!(wall_stress_under_cut(w, 20.0 - t / 2.0, t, 0.4, 0.3) <= 340.0);
    }
}
