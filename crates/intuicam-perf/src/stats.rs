//! Robust statistics for timing samples (docs/perf/methodology.md, protocol step 7).

/// Summary of one sample of times (seconds).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Summary {
    /// Number of observations.
    pub n: usize,
    /// Median.
    pub median: f64,
    /// Lower end of the distribution-free 95 % confidence interval of the median.
    pub ci_low: f64,
    /// Upper end of that interval.
    pub ci_high: f64,
    /// First quartile.
    pub q1: f64,
    /// Third quartile.
    pub q3: f64,
    /// Smallest observation.
    pub min: f64,
    /// Largest observation.
    pub max: f64,
}

impl Summary {
    /// Summarises `xs` (not empty).
    ///
    /// # Panics
    ///
    /// When `xs` is empty or holds a NaN.
    #[must_use]
    pub fn of(xs: &[f64]) -> Self {
        assert!(!xs.is_empty(), "no observations");
        let mut s = xs.to_vec();
        s.sort_by(|a, b| a.partial_cmp(b).expect("no NaN"));
        let (lo, hi) = median_ci_ranks(s.len(), 0.95);
        Self {
            n: s.len(),
            median: quantile_sorted(&s, 0.5),
            ci_low: s[lo - 1],
            ci_high: s[hi - 1],
            q1: quantile_sorted(&s, 0.25),
            q3: quantile_sorted(&s, 0.75),
            min: s[0],
            max: s[s.len() - 1],
        }
    }

    /// `IQR / median`, the run's noise figure.
    #[must_use]
    pub fn relative_iqr(&self) -> f64 {
        if self.median > 0.0 {
            (self.q3 - self.q1) / self.median
        } else {
            0.0
        }
    }
}

/// Quantile `p` of sorted data, linear between order statistics (Hyndman & Fan 1996,
/// definition 7, the default of R and NumPy).
#[must_use]
pub fn quantile_sorted(s: &[f64], p: f64) -> f64 {
    let h = (s.len() - 1) as f64 * p;
    let i = h.floor() as usize;
    let f = h - i as f64;
    if i + 1 < s.len() {
        s[i] + f * (s[i + 1] - s[i])
    } else {
        s[i]
    }
}

/// `P(B ≤ k)` for `B ~ Binomial(n, 1/2)`.
#[must_use]
pub fn binomial_half_cdf(n: usize, k: usize) -> f64 {
    // ln C(n, i) built up term by term, summed in linear space (n is small)
    let mut ln_c = 0.0f64;
    let ln_half_n = n as f64 * 0.5f64.ln();
    let mut sum = 0.0;
    for i in 0..=k.min(n) {
        if i > 0 {
            ln_c += ((n - i + 1) as f64).ln() - (i as f64).ln();
        }
        sum += (ln_c + ln_half_n).exp();
    }
    sum.min(1.0)
}

/// 1-based ranks `(l, u)` of the order statistics `x(l) ≤ median ≤ x(u)` that cover the
/// median with probability at least `level`, from the binomial distribution of the
/// number of observations below it (Conover, *Practical Nonparametric Statistics*,
/// 3rd ed., 1999, §3.2, confidence interval for a quantile). For samples too small
/// to reach `level` the whole range `(1, n)` is returned.
#[must_use]
pub fn median_ci_ranks(n: usize, level: f64) -> (usize, usize) {
    let alpha = 1.0 - level;
    // largest l with P(B ≤ l - 1) ≤ alpha / 2
    let mut l = 1;
    while l < n / 2 && binomial_half_cdf(n, l) <= alpha / 2.0 {
        l += 1;
    }
    if binomial_half_cdf(n, l - 1) > alpha / 2.0 {
        return (1, n);
    }
    (l, n + 1 - l)
}

/// Median of a slice (sorted inside).
#[must_use]
pub fn median(xs: &[f64]) -> f64 {
    let mut s = xs.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).expect("no NaN"));
    quantile_sorted(&s, 0.5)
}

/// Theil–Sen slope of `y` on `x`: the median of the slopes of all pairs with distinct
/// `x` (Sen 1968, *J. Amer. Statist. Assoc.* 63, 1379–1389).
#[must_use]
pub fn theil_sen(x: &[f64], y: &[f64]) -> f64 {
    let mut slopes = Vec::new();
    for i in 0..x.len() {
        for j in i + 1..x.len() {
            if (x[j] - x[i]).abs() > 1e-12 {
                slopes.push((y[j] - y[i]) / (x[j] - x[i]));
            }
        }
    }
    median(&slopes)
}

/// SplitMix64 (Steele, Lea & Flood 2014), a small fixed-seed generator for the
/// shuffles and bootstrap resamples, so every run is reproducible.
#[derive(Debug, Clone)]
pub struct SplitMix64(pub u64);

impl SplitMix64 {
    /// Next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// An index below `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    /// Fisher–Yates shuffle.
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// Scaling exponent `b` of `t ≈ a·nᵇ` with its bootstrap 95 % interval.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Exponent {
    /// Theil–Sen slope of `ln t` on `ln n` through the case medians.
    pub b: f64,
    /// 2.5 % percentile of the bootstrap slopes.
    pub low: f64,
    /// 97.5 % percentile of the bootstrap slopes.
    pub high: f64,
}

/// The scaling exponent of the times `samples[i]` (all runs of case `i`) against the
/// sizes `sizes[i]`: Theil–Sen on the medians, interval from `resamples` bootstrap
/// draws that resample each case's runs with replacement (Efron & Tibshirani, *An
/// Introduction to the Bootstrap*, 1993, percentile interval).
#[must_use]
pub fn scaling_exponent(
    sizes: &[f64],
    samples: &[Vec<f64>],
    resamples: usize,
    seed: u64,
) -> Exponent {
    let lx: Vec<f64> = sizes.iter().map(|n| n.ln()).collect();
    let ly: Vec<f64> = samples.iter().map(|s| median(s).ln()).collect();
    let b = theil_sen(&lx, &ly);
    let mut rng = SplitMix64(seed);
    let mut boot = Vec::with_capacity(resamples);
    for _ in 0..resamples {
        let ly: Vec<f64> = samples
            .iter()
            .map(|s| {
                let r: Vec<f64> = (0..s.len()).map(|_| s[rng.below(s.len())]).collect();
                median(&r).ln()
            })
            .collect();
        boot.push(theil_sen(&lx, &ly));
    }
    boot.sort_by(|a, c| a.partial_cmp(c).expect("no NaN"));
    Exponent {
        b,
        low: quantile_sorted(&boot, 0.025),
        high: quantile_sorted(&boot, 0.975),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: Conover (1999), Table A3 / §3.2 example: for n = 30 the 95 % interval
    // of the median is x(10)..x(21) (P(B ≤ 9) = 0.0214 for B ~ Bin(30, 1/2)).
    #[test]
    fn median_interval_ranks_for_thirty() {
        assert_eq!(median_ci_ranks(30, 0.95), (10, 21));
        assert!((binomial_half_cdf(30, 9) - 0.021_387).abs() < 1e-5);
    }

    // Reference: the exact binomial; for n = 10, P(B ≤ 1) = 11/1024 = 0.0107 ≤ 0.025
    // and P(B ≤ 2) = 56/1024 = 0.0547: the interval is x(2)..x(9), level 0.9785.
    #[test]
    fn median_interval_ranks_for_ten() {
        assert_eq!(median_ci_ranks(10, 0.95), (2, 9));
        assert!((binomial_half_cdf(10, 1) - 11.0 / 1024.0).abs() < 1e-12);
        // five observations cannot give 95 %: (1/2)^5·2 = 0.0625
        assert_eq!(median_ci_ranks(5, 0.95), (1, 5));
    }

    // Reference: Hyndman & Fan (1996) definition 7 = NumPy's default:
    // numpy.percentile([1, 2, 3, 4], [25, 50, 75]) = [1.75, 2.5, 3.25].
    #[test]
    fn quantiles_match_numpy() {
        let s = [1.0, 2.0, 3.0, 4.0];
        assert!((quantile_sorted(&s, 0.25) - 1.75).abs() < 1e-12);
        assert!((quantile_sorted(&s, 0.5) - 2.5).abs() < 1e-12);
        assert!((quantile_sorted(&s, 0.75) - 3.25).abs() < 1e-12);
    }

    // Reference: closed form. Exact power laws t = 3·n² give slope 2, and one wild
    // point does not move the Theil–Sen slope (breakdown point 29 %).
    #[test]
    fn theil_sen_recovers_a_power_law() {
        let n = [10.0, 100.0, 1000.0, 10_000.0, 100_000.0];
        let x: Vec<f64> = n.iter().map(|v: &f64| v.ln()).collect();
        let mut y: Vec<f64> = n.iter().map(|v| (3.0 * v * v).ln()).collect();
        assert!((theil_sen(&x, &y) - 2.0).abs() < 1e-12);
        y[2] += 5.0;
        assert!((theil_sen(&x, &y) - 2.0).abs() < 1e-12);
        let samples: Vec<Vec<f64>> = n.iter().map(|v| vec![v * 1e-6; 5]).collect();
        let e = scaling_exponent(&n, &samples, 100, 1);
        assert!((e.b - 1.0).abs() < 1e-9 && (e.low - 1.0).abs() < 1e-9);
    }

    // Reference: Steele, Lea & Flood (2014) reference implementation, seed 0:
    // first output 0xE220A8397B1DCDAF.
    #[test]
    fn splitmix_reference_output() {
        assert_eq!(SplitMix64(0).next_u64(), 0xE220_A839_7B1D_CDAF);
    }
}
