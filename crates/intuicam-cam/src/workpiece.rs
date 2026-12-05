//! The workpiece in the lathe half-plane: finished part, bar stock, the bar left in the
//! chuck and the chuck jaws.

use geo::{Buffer, MultiPolygon};
use intuicam_analysis::{StockSpec, TurnProfile};
use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::config::{polygon, rect, union_all};

/// Geometry every operation is planned against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workpiece {
    /// The finished part's section (CCW, `r ≥ 0`, `z ∈ [-length, 0]`).
    pub section: Vec<Zr>,
    /// Part length (mm).
    pub length: f64,
    /// Bar radius (mm).
    pub stock_radius: f64,
    /// z of the bar's front end before facing (mm, ≥ 0).
    pub stock_front: f64,
    /// z of the chuck jaws' face (mm).
    pub chuck_face: f64,
    /// Width reserved behind the part for the parting tool (mm).
    pub parting_width: f64,
    /// Outer radius at the back of the part (mm).
    pub back_radius: f64,
    /// Bore radius at the back for through bores, else 0 (mm).
    pub back_bore_radius: f64,
    /// Bore radius at the front, 0 when there is none (mm).
    pub front_bore_radius: f64,
    /// Outer radius where the front face meets the outer profile (mm).
    pub front_outer_radius: f64,
}

impl Workpiece {
    /// Builds the workpiece from the analysis results.
    #[must_use]
    pub fn new(profile: &TurnProfile, stock: &StockSpec, parting_width: f64) -> Self {
        let back_radius = profile
            .outer_radius_at(-profile.length + 1e-6)
            .unwrap_or(profile.max_radius);
        let back_bore_radius = if profile.through_bore {
            profile.inner.last().map_or(0.0, |p| p.r)
        } else {
            0.0
        };
        let front_bore_radius = profile.inner.first().map_or(0.0, |p| p.r);
        let front_outer_radius = profile
            .outer
            .iter()
            .take_while(|p| p.z.abs() < 1e-6)
            .map(|p| p.r)
            .fold(0.0, f64::max);
        Self {
            section: profile.section(),
            length: profile.length,
            stock_radius: stock.radius(),
            stock_front: stock.front_allowance,
            chuck_face: stock.chuck_face_z,
            parting_width,
            back_radius,
            back_bore_radius,
            front_bore_radius,
            front_outer_radius,
        }
    }

    /// z where the bar left for the chuck begins: behind the parting groove.
    #[must_use]
    pub fn remnant_start(&self) -> f64 {
        -self.length - self.parting_width - 0.5
    }

    /// The finished part.
    #[must_use]
    pub fn part(&self) -> MultiPolygon<f64> {
        MultiPolygon(vec![polygon(&self.section)])
    }

    /// The bar stock before machining.
    #[must_use]
    pub fn stock(&self) -> MultiPolygon<f64> {
        MultiPolygon(vec![rect(
            self.chuck_face,
            self.stock_front,
            0.0,
            self.stock_radius,
        )])
    }

    /// Material turning tools must not touch: the part grown by `allowance`, the web
    /// left for the parting tool, the bar in the chuck and the jaws.
    #[must_use]
    pub fn protected(&self, allowance: f64) -> MultiPolygon<f64> {
        let mut parts = self.part().0;
        if allowance > 0.0 {
            parts = self.part().buffer(allowance).0;
        }
        let rs = self.remnant_start();
        // web under the parting groove, at the part's back radius
        parts.push(rect(
            rs - 1.0,
            -self.length + 1e-9,
            self.back_bore_radius,
            self.back_radius + allowance,
        ));
        parts.push(self.remnant());
        parts.push(self.jaws());
        union_all(parts)
    }

    /// Material allowed to remain after turning: everything [`Self::protected`] keeps
    /// plus all of the bar behind the part's back face (cut off with the bar when
    /// parting).
    #[must_use]
    pub fn keep_after_turning(&self) -> MultiPolygon<f64> {
        union_all(vec![
            polygon(&self.section),
            self.jaws(),
            rect(
                self.chuck_face - 1.0,
                -self.length,
                0.0,
                self.stock_radius + 1.0,
            ),
        ])
    }

    /// Material drills must not touch: the part and the jaws (drills may run into the
    /// bar behind the part).
    #[must_use]
    pub fn protected_for_drilling(&self) -> MultiPolygon<f64> {
        union_all(vec![polygon(&self.section), self.jaws()])
    }

    /// Material the parting tool must not touch: the part and the jaws.
    #[must_use]
    pub fn protected_for_parting(&self) -> MultiPolygon<f64> {
        union_all(vec![polygon(&self.section), self.jaws()])
    }

    fn remnant(&self) -> geo::Polygon<f64> {
        rect(
            self.chuck_face - 1.0,
            self.remnant_start(),
            0.0,
            self.stock_radius,
        )
    }

    fn jaws(&self) -> geo::Polygon<f64> {
        rect(
            self.chuck_face - 40.0,
            self.chuck_face,
            0.0,
            self.stock_radius + 30.0,
        )
    }
}
