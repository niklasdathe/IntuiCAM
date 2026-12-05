//! Single-point threading: the passes of a multi-pass threading cycle.
//!
//! The cycle is LinuxCNC's `G76` (LinuxCNC G-code reference, "G76 Threading Cycle"),
//! reproduced move for move so that a program can carry either the cycle or its passes:
//!
//! - pass `n` cuts `J·n^(1/R)` deep (radially, from the crest) while that is less than the
//!   full depth `K`, then one pass at `K`, then `H` spring passes at `K`. `R = 1` cuts at
//!   constant depth, `R = 2` at constant chip area (Sandvik Coromant's "decreasing infeed",
//!   `Δap ∝ √n`);
//! - with a compound angle `Q` (modified flank infeed) a pass at depth `d` starts `d·tan Q`
//!   further along the thread and ends `(K − d)·tan Q` short of its end, so every pass
//!   ends on a line parallel to the flank through the end of the full-depth pass;
//! - between passes the tool waits on a line `K − d` outside the drive line.
//!
//! `tests/threading.rs` compares the passes with LinuxCNC's own expansion of `G76`.

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::path::Toolpath;

/// A threading cycle, in radial terms (mm) in the lathe half-plane.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThreadCycle {
    /// Lead per spindle revolution (mm): the pitch of a single-start thread.
    pub pitch: f64,
    /// Where each pass starts (the run-in end, in front of the thread).
    pub z_start: f64,
    /// Where the full-depth pass ends.
    pub z_end: f64,
    /// Radius of the drive line the tool starts and ends on (outside the crest: above it
    /// for external threads, below it for internal ones).
    pub drive_r: f64,
    /// Radius where cutting starts: the turned major radius outside, the bore inside.
    pub crest_r: f64,
    /// Full thread depth `K`, radial (mm).
    pub depth: f64,
    /// Depth of the first pass `J`, radial (mm).
    pub first_depth: f64,
    /// Depth degression `R` (1: constant depth; 2: constant area).
    pub degression: f64,
    /// Compound (infeed) angle `Q` (degrees, 0 for radial infeed).
    pub compound_deg: f64,
    /// Passes repeated at full depth.
    pub spring_passes: u32,
}

impl ThreadCycle {
    /// `+1` for an internal thread (cuts away from the axis), `−1` for an external one.
    #[must_use]
    pub fn side(&self) -> f64 {
        if self.crest_r > self.drive_r {
            1.0
        } else {
            -1.0
        }
    }

    /// The radial depth of every pass, spring passes included.
    #[must_use]
    pub fn depths(&self) -> Vec<f64> {
        let mut out = Vec::new();
        if self.first_depth > 0.0 && self.degression > 0.0 {
            for n in 1u32.. {
                let d = self.first_depth * f64::from(n).powf(1.0 / self.degression);
                if d >= self.depth || n > 10_000 {
                    break;
                }
                out.push(d);
            }
        }
        out.extend(std::iter::repeat_n(
            self.depth,
            1 + self.spring_passes as usize,
        ));
        out
    }

    /// The cycle's moves from the drive line at the start, back to the drive line at the
    /// end: rapid out and along, rapid in, cut (synchronised feed), rapid out, per pass.
    #[must_use]
    pub fn path(&self) -> Toolpath {
        let s = self.side();
        let t = (self.z_end - self.z_start).signum();
        let tan_q = self.compound_deg.to_radians().tan();
        let mut p = Toolpath::new(Zr::new(self.z_start, self.drive_r));
        for d in self.depths() {
            let away = self.drive_r - s * (self.depth - d);
            let r = self.crest_r + s * d;
            let zs = self.z_start + t * d * tan_q;
            let ze = self.z_end - t * (self.depth - d) * tan_q;
            p.rapid(Zr::new(zs, away));
            p.rapid(Zr::new(zs, r));
            p.thread(Zr::new(ze, r), self.pitch);
            p.rapid(Zr::new(ze, away));
        }
        p
    }

    /// The radius of the thread's root.
    #[must_use]
    pub fn root_r(&self) -> f64 {
        self.crest_r + self.side() * self.depth
    }

    /// The `G76` words that make this cycle, in diameter mode (`G7`):
    /// `P Z I J K R Q H`, with `I`, `J`, `K` on the diameter.
    #[must_use]
    pub fn g76_words(&self) -> [(char, f64); 8] {
        [
            ('P', self.pitch),
            ('Z', self.z_end),
            ('I', 2.0 * (self.crest_r - self.drive_r)),
            ('J', 2.0 * self.first_depth),
            ('K', 2.0 * self.depth),
            ('R', self.degression),
            ('Q', self.compound_deg),
            ('H', f64::from(self.spring_passes)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: LinuxCNC G-code reference, G76: pass depth J·n^(1/R) while below K,
    // then K, then H spring passes. J 0.2, K 0.767, R 2: n = 1..14 (0.2·√14 = 0.748),
    // then K, then one spring pass: 16 passes.
    #[test]
    fn depths_follow_the_degression_law() {
        let c = ThreadCycle {
            pitch: 2.5,
            z_start: 5.0,
            z_end: -30.0,
            drive_r: 11.0,
            crest_r: 10.5,
            depth: 0.767,
            first_depth: 0.2,
            degression: 2.0,
            compound_deg: 0.0,
            spring_passes: 1,
        };
        let d = c.depths();
        assert_eq!(d.len(), 16);
        assert!((d[3] - 0.4).abs() < 1e-12);
        assert!((d[13] - 0.2 * 14f64.sqrt()).abs() < 1e-12);
        assert_eq!(&d[14..], &[0.767, 0.767]);
        assert!((c.root_r() - 9.733).abs() < 1e-12);
        // constant depth: R 1
        let c1 = ThreadCycle {
            degression: 1.0,
            first_depth: 0.15,
            depth: 0.9201,
            spring_passes: 0,
            ..c
        };
        assert_eq!(c1.depths().len(), 7);
    }
}
