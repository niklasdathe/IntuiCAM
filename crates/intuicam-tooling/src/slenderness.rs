//! Slender work: how far a bar may stand out of the chuck, and how far it bends away
//! from the tool under the cutting force.
//!
//! Two checks, both used by the planner's slenderness guard:
//!
//! 1. **Unsupported length.** Work that stands out of the chuck more than
//!    [`MAX_UNSUPPORTED_SLENDERNESS`] times its diameter needs a tailstock centre or a
//!    steady rest: US Army TC 9-524, *Fundamentals of Machine Tools* (1996), chapter 7
//!    "Lathes", page 7-30, "Turning work in chucks". A shop rule from a trusted training
//!    manual, not a standard.
//! 2. **Deflection.** The bar is an Euler–Bernoulli beam clamped at the chuck face,
//!    loaded by the cutting force at the tool. A stepped shaft (outer and bore radius
//!    changing along z) is integrated with the unit-load (Mohr) method,
//!    `δ = ∫ M(x)·m(x) / (E·I(x)) dx`, `I = π·(D⁴ − d⁴)/64`; for a uniform shaft this is
//!    the closed form `F·L³/(3·E·I)` (chuck only) or, with a tailstock centre at the
//!    free end (propped cantilever), `F·a³·b²·(3L + b)/(12·E·I·L³)` under the load
//!    (Roark's *Formulas for Stress and Strain*, 7th ed., Table 8.1 case 1c). The
//!    deflection widens the finished diameter by `2·δ`.
//!
//! The beam starts at the jaw face: the jaws are taken as rigid (a stiffer model than
//! the real chuck, so a part this check passes can still bend more).

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::material::{IsoGroup, Material};

/// Length out of the chuck over diameter beyond which the work needs a tailstock centre
/// or a steady rest: "If the work extends more than three times the diameter of the
/// workpiece from the chuck or collet", US Army TC 9-524 (1996), page 7-30.
pub const MAX_UNSUPPORTED_SLENDERNESS: f64 = 3.0;

/// Young's modulus `E` (N/mm²) of a material, with where the value comes from.
///
/// - steels (ISO 513 P, H): 210 000, EN 1993-1-1:2005 §3.2.6(1);
/// - austenitic stainless steel (M): 200 000, EN 1993-1-4:2006 §2.1.3;
/// - aluminium alloys: 70 000, EN 1999-1-1:2007 §3.2.5(1);
///
/// the three as widely quoted from those clauses, **unverified** against the texts.
/// Grey cast iron EN-GJL-250 (103 000, the low end of EN 1561's informative range),
/// brass CuZn39Pb3 (96 000) and POM-C (2 800) are typical data-sheet values, **unverified**.
/// Ti6Al4V: 105 000, Böge, Handbuch Maschinenbau (24th ed., 2021), p. 460. Unknown materials of group N take aluminium's, of S
/// titanium's.
#[must_use]
pub fn youngs_modulus(material: &Material) -> (f64, &'static str) {
    match material.id.as_str() {
        "en-gjl-250" => (103_000.0, "EN 1561 informative range (unverified)"),
        "cuzn39pb3" => (96_000.0, "typical value for CuZn39Pb3 (unverified)"),
        "pom" => (2_800.0, "typical value for POM-C (unverified)"),
        "ti6al4v" => (105_000.0, "Böge, Handbuch Maschinenbau, 24th ed., p. 460"),
        _ => match material.group {
            IsoGroup::P | IsoGroup::H => (210_000.0, "EN 1993-1-1 §3.2.6"),
            IsoGroup::M => (200_000.0, "EN 1993-1-4 §2.1.3"),
            IsoGroup::K => (103_000.0, "EN 1561 informative range (unverified)"),
            IsoGroup::N => (70_000.0, "EN 1999-1-1 §3.2.5"),
            IsoGroup::S => (105_000.0, "Böge, Handbuch Maschinenbau, 24th ed., p. 460"),
        },
    }
}

/// Second moment of area (mm⁴) of a round tube of outer diameter `d_out` and bore
/// `d_in` (0 for a solid bar): `π·(D⁴ − d⁴)/64`.
#[must_use]
pub fn second_moment(d_out: f64, d_in: f64) -> f64 {
    PI * (d_out.max(0.0).powi(4) - d_in.clamp(0.0, d_out.max(0.0)).powi(4)) / 64.0
}

/// How the free end of the work is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Support {
    /// Held in the chuck only: a cantilever.
    ChuckOnly,
    /// A tailstock centre at the free end: a propped cantilever (fixed at the chuck,
    /// pinned at the centre).
    Tailstock,
}

/// A shaft clamped at `x = 0` (the jaw face), sampled along its length.
#[derive(Debug, Clone, PartialEq)]
pub struct Beam {
    /// Length from the jaw face to the free end (mm).
    pub length: f64,
    /// Flexural rigidity `E·I` (N·mm²) at the midpoints of equal slices of the length.
    pub rigidity: Vec<f64>,
}

impl Beam {
    /// Samples a shaft of `length` mm whose outer and bore diameters at distance `x` from
    /// the jaw face are `diameters(x) = (D, d)`, in `slices` equal slices, with Young's
    /// modulus `e` (N/mm²).
    #[must_use]
    pub fn sample(
        length: f64,
        e: f64,
        slices: usize,
        diameters: impl Fn(f64) -> (f64, f64),
    ) -> Self {
        let n = slices.max(1);
        let length = length.max(0.0);
        let h = length / n as f64;
        let rigidity = (0..n)
            .map(|i| {
                let (d_out, d_in) = diameters((i as f64 + 0.5) * h);
                (e * second_moment(d_out, d_in)).max(1e-9)
            })
            .collect();
        Self { length, rigidity }
    }

    /// A uniform shaft.
    #[must_use]
    pub fn uniform(length: f64, ei: f64, slices: usize) -> Self {
        Self {
            length: length.max(0.0),
            rigidity: vec![ei.max(1e-9); slices.max(1)],
        }
    }

    /// `∫₀^upto (p − x)(q − x) / EI(x) dx`, exact for EI constant over each slice.
    fn integral(&self, upto: f64, p: f64, q: f64) -> f64 {
        let n = self.rigidity.len();
        let h = self.length / n as f64;
        let mut sum = 0.0;
        for (i, ei) in self.rigidity.iter().enumerate() {
            let x0 = i as f64 * h;
            if x0 >= upto {
                break;
            }
            let x1 = (x0 + h).min(upto);
            // EI is constant over the slice: integrate the polynomial exactly
            let prim = |x: f64| p * q * x - 0.5 * (p + q) * x * x + x * x * x / 3.0;
            sum += (prim(x1) - prim(x0)) / ei;
        }
        sum
    }

    /// `∫₀^upto (p − x) / EI(x) dx`, exact for EI constant over each slice.
    fn integral_linear(&self, upto: f64, p: f64) -> f64 {
        let h = self.length / self.rigidity.len() as f64;
        let mut sum = 0.0;
        for (i, ei) in self.rigidity.iter().enumerate() {
            let x0 = i as f64 * h;
            if x0 >= upto {
                break;
            }
            let x1 = (x0 + h).min(upto);
            sum += (x1 - x0) * (p - 0.5 * (x0 + x1)) / ei;
        }
        sum
    }

    /// Deflection (mm) under a force `f` (N) at distance `a` from the jaw face, at the
    /// point of the load.
    #[must_use]
    pub fn deflection_at(&self, f: f64, a: f64, support: Support) -> f64 {
        let a = a.clamp(0.0, self.length);
        // cantilever: δ(a) = ∫₀ᵃ F (a − x)² / EI dx
        let free = f * self.integral(a, a, a);
        match support {
            Support::ChuckOnly => free,
            Support::Tailstock => {
                let l = self.length;
                // the prop's reaction R cancels the free end's deflection:
                // R ∫₀ᴸ (L − x)² / EI = F ∫₀ᵃ (a − x)(L − x) / EI
                let stiff = self.integral(l, l, l);
                if stiff <= 0.0 {
                    return 0.0;
                }
                let r = f * self.integral(a, a, l) / stiff;
                (free - r * self.integral(a, a, l)).max(0.0)
            }
        }
    }

    /// Deflection (mm) at distance `a` from the jaw face under a bending moment `m` (N·mm)
    /// acting there: what a force along the axis does that acts beside it. Positive in the
    /// direction the moment turns the free end.
    #[must_use]
    pub fn deflection_by_moment(&self, m: f64, a: f64, support: Support) -> f64 {
        let a = a.clamp(0.0, self.length);
        // cantilever: δ(a) = ∫₀ᵃ M (a − x) / EI dx
        let free = m * self.integral_linear(a, a);
        match support {
            Support::ChuckOnly => free,
            Support::Tailstock => {
                let l = self.length;
                // as for a force: R ∫₀ᴸ (L − x)² / EI = M ∫₀ᵃ (L − x) / EI
                let stiff = self.integral(l, l, l);
                if stiff <= 0.0 {
                    return 0.0;
                }
                let r = m * self.integral_linear(a, l) / stiff;
                free - r * self.integral(a, a, l)
            }
        }
    }

    /// The largest deflection (mm) under a force `f` (N) moving along the whole length,
    /// with where (mm from the jaw face) it occurs.
    #[must_use]
    pub fn max_deflection(&self, f: f64, support: Support) -> (f64, f64) {
        match support {
            // a cantilever bends most with the load at its tip
            Support::ChuckOnly => (self.deflection_at(f, self.length, support), self.length),
            Support::Tailstock => {
                let steps = 200;
                (0..=steps)
                    .map(|i| {
                        let a = self.length * i as f64 / steps as f64;
                        (self.deflection_at(f, a, support), a)
                    })
                    .fold((0.0, 0.0), |best, d| if d.0 > best.0 { d } else { best })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::builtin_material;

    // Reference: closed form, second moment of a circle πD⁴/64 and of a tube
    // π(D⁴ − d⁴)/64 (any strength-of-materials text; Roark 7th ed. Table A.1 case 15–16).
    #[test]
    fn second_moment_of_round_sections() {
        assert!((second_moment(20.0, 0.0) - PI * 160_000.0 / 64.0).abs() < 1e-9);
        assert!((second_moment(20.0, 10.0) - PI * 150_000.0 / 64.0).abs() < 1e-9);
        assert_eq!(second_moment(20.0, 30.0), 0.0);
    }

    // Reference: cantilever with an end load, δ = F·L³/(3·E·I) (Roark 7th ed. Table 8.1
    // case 1a). Ø20 C45 bar, 200 mm out, 100 N: I = 7853.98 mm⁴, E = 210 000 N/mm²,
    // δ = 100·8e6/(3·210000·7853.98) = 0.161 69 mm.
    #[test]
    fn uniform_cantilever_matches_closed_form() {
        let c45 = builtin_material("c45").unwrap();
        let (e, _) = youngs_modulus(&c45);
        assert_eq!(e, 210_000.0);
        let beam = Beam::sample(200.0, e, 400, |_| (20.0, 0.0));
        let (d, at) = beam.max_deflection(100.0, Support::ChuckOnly);
        let i = PI * 20.0_f64.powi(4) / 64.0;
        let exact = 100.0 * 200.0_f64.powi(3) / (3.0 * e * i);
        assert!((exact - 0.161_69).abs() < 1e-5);
        assert!((d - exact).abs() < 1e-6 * exact, "{d} vs {exact}");
        assert_eq!(at, 200.0);
        // under a load half way out: F·a³/(3EI)
        let half = beam.deflection_at(100.0, 100.0, Support::ChuckOnly);
        assert!((half - exact / 8.0).abs() < 1e-6 * exact);
    }

    // Reference: propped cantilever (fixed at the chuck, pinned at the centre), load P
    // at a from the fixed end, b = L − a: deflection under the load
    // P·a³·b²·(3L + b)/(12·E·I·L³) (Roark 7th ed. Table 8.1 case 1c, from its reactions);
    // its largest value over a is 0.0098·P·L³/(E·I) at a = (2 − √2)·L = 0.5858·L (the
    // load 0.414·L from the centre), as tabulated for the propped cantilever.
    #[test]
    fn uniform_propped_cantilever_matches_closed_form() {
        let (l, ei, p) = (300.0, 210_000.0 * second_moment(25.0, 0.0), 150.0);
        let beam = Beam::uniform(l, ei, 2000);
        for a in [60.0, 150.0, 240.0] {
            let b = l - a;
            let exact = p * a.powi(3) * b * b * (3.0 * l + b) / (12.0 * ei * l.powi(3));
            let got = beam.deflection_at(p, a, Support::Tailstock);
            assert!(
                (got - exact).abs() < 1e-5 * exact,
                "a {a}: {got} vs {exact}"
            );
        }
        let (dmax, at) = beam.max_deflection(p, Support::Tailstock);
        let k = dmax * ei / (p * l.powi(3));
        assert!((k - 0.009_812).abs() < 2e-6, "{k}");
        assert!((at / l - (2.0 - 2.0_f64.sqrt())).abs() < 0.01, "{at}");
    }

    // Reference: cantilever with a moment M at a, deflection there M·a²/(2·E·I) (Roark 7th
    // ed. Table 8.1 case 3a). Propped at the free end, statics and superposition give the
    // prop's reaction 3·M·a·(2L − a)/(2·L³) and the deflection
    // M·a²/(2EI) − R·a²·(3L − a)/(6EI), which is zero at the prop (a = L).
    #[test]
    fn moment_on_a_uniform_shaft_matches_closed_form() {
        let (l, ei, m) = (300.0, 210_000.0 * second_moment(25.0, 0.0), 20_000.0);
        let beam = Beam::uniform(l, ei, 2000);
        for a in [60.0, 150.0, 300.0] {
            let free = m * a * a / (2.0 * ei);
            let got = beam.deflection_by_moment(m, a, Support::ChuckOnly);
            assert!((got - free).abs() < 1e-9 * free, "a {a}: {got} vs {free}");
            let r = 3.0 * m * a * (2.0 * l - a) / (2.0 * l.powi(3));
            let held = free - r * a * a * (3.0 * l - a) / (6.0 * ei);
            let got = beam.deflection_by_moment(m, a, Support::Tailstock);
            assert!((got - held).abs() < 1e-6 * free, "a {a}: {got} vs {held}");
        }
    }

    // Reference: unit-load method on a two-step cantilever, closed form: Ø20 over the
    // first 100 mm, Ø10 over the last 100 mm, end load F:
    // δ = F/E·[∫₀¹⁰⁰ (200 − x)²/I₁ dx + ∫₁₀₀²⁰⁰ (200 − x)²/I₂ dx]
    //   = F/E·[(200³ − 100³)/(3·I₁) + 100³/(3·I₂)].
    #[test]
    fn stepped_cantilever_by_unit_load() {
        let e = 210_000.0;
        let beam = Beam::sample(200.0, e, 400, |x| {
            if x < 100.0 {
                (20.0, 0.0)
            } else {
                (10.0, 0.0)
            }
        });
        let (i1, i2) = (second_moment(20.0, 0.0), second_moment(10.0, 0.0));
        let exact = 50.0 / e * ((8e6 - 1e6) / (3.0 * i1) + 1e6 / (3.0 * i2));
        let (d, _) = beam.max_deflection(50.0, Support::ChuckOnly);
        assert!((d - exact).abs() < 1e-6 * exact, "{d} vs {exact}");
        // the thin end makes it bend more than a Ø20 shaft and less than a Ø10 one
        assert!(d > 50.0 * 8e6 / (3.0 * e * i1) && d < 50.0 * 8e6 / (3.0 * e * i2));
    }

    // Reference: EN 1993-1-1 §3.2.6 (steel), EN 1993-1-4 §2.1.3 (austenitic stainless),
    // EN 1999-1-1 §3.2.5 (aluminium), as quoted, unverified against the texts; Böge, Handbuch
    // Maschinenbau (24th ed., 2021), p. 460 (Ti6Al4V).
    #[test]
    fn moduli_by_material() {
        let e = |id: &str| youngs_modulus(&builtin_material(id).unwrap()).0;
        assert_eq!(e("s235"), 210_000.0);
        assert_eq!(e("42crmo4"), 210_000.0);
        assert_eq!(e("x5crni18-10"), 200_000.0);
        assert_eq!(e("en-aw-6082"), 70_000.0);
        assert_eq!(e("ti6al4v"), 105_000.0);
        assert!(e("pom") < 10_000.0);
    }
}
