//! Toolpaths in the lathe half-plane.
//!
//! Positions are those of the tool's *reference point*: the nose-radius centre for
//! turning, grooving and parting tools, the tip for drills. The post-processor turns
//! them into programmed points (tool tip or nose centre with radius compensation).

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

/// How the machine moves to the target.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MoveKind {
    /// Positioning at rapid traverse (ISO 6983 G00).
    Rapid,
    /// Linear cutting move at `feed` mm/rev (ISO 6983 G01 with G95).
    Feed {
        /// Feed per revolution (mm).
        feed: f64,
    },
    /// Thread cutting: a linear move synchronised with the spindle, `lead` mm per
    /// revolution (ISO 6983 G33; Fanuc G32).
    Thread {
        /// Lead per revolution (mm).
        lead: f64,
    },
    /// The tool stands still in the cut while the spindle makes `revs` turns, so that a
    /// plunged floor comes out round instead of as a spiral (ISO 6983 G04 dwell).
    Dwell {
        /// Spindle revolutions.
        revs: f64,
    },
}

impl MoveKind {
    /// `true` for moves that cut (feed and thread moves, and dwells).
    #[must_use]
    pub fn cuts(self) -> bool {
        !matches!(self, Self::Rapid)
    }

    /// Advance per spindle revolution of a cutting move (mm).
    #[must_use]
    pub fn per_rev(self) -> Option<f64> {
        match self {
            Self::Rapid | Self::Dwell { .. } => None,
            Self::Feed { feed } => Some(feed),
            Self::Thread { lead } => Some(lead),
        }
    }
}

/// One move to `to`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Move {
    /// Kind of motion.
    pub kind: MoveKind,
    /// Target position of the reference point.
    pub to: Zr,
}

/// How the spindle turns during a toolpath.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Spindle {
    /// Constant surface speed `vc` (m/min) capped at `max_rpm` (ISO 6983 G96 + G50/G92).
    ConstantSurfaceSpeed {
        /// Cutting speed (m/min).
        vc: f64,
        /// Speed cap (rpm).
        max_rpm: f64,
    },
    /// Fixed speed (rpm, G97), e.g. for drilling on the axis.
    Fixed {
        /// Spindle speed (rpm).
        rpm: f64,
    },
}

impl Spindle {
    /// Spindle speed (rpm) with the tool at radius `r` (mm).
    #[must_use]
    pub fn rpm_at(&self, r: f64) -> f64 {
        match *self {
            Self::ConstantSurfaceSpeed { vc, max_rpm } => {
                let d = 2.0 * r.abs();
                if d < 1e-9 {
                    max_rpm
                } else {
                    (1000.0 * vc / (std::f64::consts::PI * d)).min(max_rpm)
                }
            }
            Self::Fixed { rpm } => rpm,
        }
    }
}

/// A continuous sequence of moves of one tool.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Toolpath {
    /// Where the reference point is before the first move.
    pub start: Zr,
    /// The moves.
    pub moves: Vec<Move>,
}

impl Toolpath {
    /// An empty path starting at `start`.
    #[must_use]
    pub fn new(start: Zr) -> Self {
        Self {
            start,
            moves: Vec::new(),
        }
    }

    /// Current end position.
    #[must_use]
    pub fn end(&self) -> Zr {
        self.moves.last().map_or(self.start, |m| m.to)
    }

    /// Appends a rapid move (skipped when it goes nowhere).
    pub fn rapid(&mut self, to: Zr) {
        if self.end().distance(to) > 1e-9 {
            self.moves.push(Move {
                kind: MoveKind::Rapid,
                to,
            });
        }
    }

    /// Appends a feed move (skipped when it goes nowhere).
    pub fn feed(&mut self, to: Zr, feed: f64) {
        if self.end().distance(to) > 1e-9 {
            self.moves.push(Move {
                kind: MoveKind::Feed { feed },
                to,
            });
        }
    }

    /// Appends a thread-cutting move (skipped when it goes nowhere).
    pub fn thread(&mut self, to: Zr, lead: f64) {
        if self.end().distance(to) > 1e-9 {
            self.moves.push(Move {
                kind: MoveKind::Thread { lead },
                to,
            });
        }
    }

    /// Appends a dwell of `revs` spindle revolutions where the tool stands.
    pub fn dwell(&mut self, revs: f64) {
        self.moves.push(Move {
            kind: MoveKind::Dwell { revs },
            to: self.end(),
        });
    }

    /// Appends all moves of `other`, joining with a rapid to its start.
    pub fn append(&mut self, other: &Toolpath) {
        self.rapid(other.start);
        self.moves.extend_from_slice(&other.moves);
    }

    /// The path with `z` and `r` swapped in every position (see
    /// [`crate::config::ConfigSpace::transposed`]).
    #[must_use]
    pub fn transposed(&self) -> Self {
        let t = |p: Zr| Zr::new(p.r, p.z);
        Self {
            start: t(self.start),
            moves: self
                .moves
                .iter()
                .map(|m| Move {
                    kind: m.kind,
                    to: t(m.to),
                })
                .collect(),
        }
    }

    /// Iterates over the moves as `(from, move)`.
    pub fn segments(&self) -> impl Iterator<Item = (Zr, &Move)> + '_ {
        let mut prev = self.start;
        self.moves.iter().map(move |m| {
            let from = prev;
            prev = m.to;
            (from, m)
        })
    }

    /// Total length of cutting (feed and thread) moves (mm).
    #[must_use]
    pub fn cutting_length(&self) -> f64 {
        self.segments()
            .filter(|(_, m)| m.kind.cuts())
            .map(|(a, m)| a.distance(m.to))
            .sum()
    }

    /// Total length of rapid moves (mm).
    #[must_use]
    pub fn rapid_length(&self) -> f64 {
        self.segments()
            .filter(|(_, m)| matches!(m.kind, MoveKind::Rapid))
            .map(|(a, m)| a.distance(m.to))
            .sum()
    }

    /// Machining time (s): feed and thread moves at `feed · rpm(r)` (G95 with the spindle
    /// law), integrated along each move, rapids at `rapid_rate` mm/min.
    #[must_use]
    pub fn time_s(&self, spindle: &Spindle, rapid_rate: f64) -> f64 {
        let mut t = 0.0;
        for (a, m) in self.segments() {
            let len = a.distance(m.to);
            match m.kind {
                MoveKind::Dwell { revs } => t += revs * 60.0 / spindle.rpm_at(a.r).max(1e-9),
                MoveKind::Rapid => t += len / rapid_rate.max(1.0) * 60.0,
                MoveKind::Feed { feed } | MoveKind::Thread { lead: feed } => {
                    // Simpson's rule on 1/v(s), exact enough for G96 over one move.
                    let v = |s: f64| feed * spindle.rpm_at(a.r + (m.to.r - a.r) * s).max(1e-9);
                    let inv = (1.0 / v(0.0) + 4.0 / v(0.5) + 1.0 / v(1.0)) / 6.0;
                    t += len * inv * 60.0;
                }
            }
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: n = 1000·vc/(π·D) and t = L/(f·n) (Sandvik turning formulas):
    // 100 mm at f = 0.2 on Ø50 with vc = 200 → n = 1273.24 rpm, t = 23.56 s.
    #[test]
    fn machining_time_formula() {
        let mut p = Toolpath::new(Zr::new(0.0, 25.0));
        p.feed(Zr::new(-100.0, 25.0), 0.2);
        let s = Spindle::ConstantSurfaceSpeed {
            vc: 200.0,
            max_rpm: 4000.0,
        };
        let n = 1000.0 * 200.0 / (std::f64::consts::PI * 50.0);
        let expected = 100.0 / (0.2 * n) * 60.0;
        assert!((p.time_s(&s, 10_000.0) - expected).abs() < 1e-9);
        assert!((p.cutting_length() - 100.0).abs() < 1e-12);
    }
}
