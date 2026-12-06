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
    /// The chuck as it holds this bar: its body and a jaw gripping the bar's radius,
    /// placed at [`Self::chuck_face`]. Empty when the chuck's shape is unknown.
    #[serde(default)]
    pub chuck: Vec<Vec<Zr>>,
}

/// How far (mm) a profile point may lie from an end face and still count as on it.
const END_FACE_TOL: f64 = 1e-3;

impl Workpiece {
    /// Builds the workpiece from the analysis results.
    #[must_use]
    pub fn new(profile: &TurnProfile, stock: &StockSpec, parting_width: f64) -> Self {
        // where the end faces meet the outer profile: the largest radius among the
        // profile's points on each end face (within END_FACE_TOL of it, so that a face
        // a few µm out of square, as from a mesh, still counts)
        let end_radius = |near: &dyn Fn(f64) -> bool| {
            profile
                .outer
                .iter()
                .filter(|p| near(p.z))
                .map(|p| p.r)
                .fold(0.0, f64::max)
        };
        let back_radius = end_radius(&|z| z <= -profile.length + END_FACE_TOL);
        let back_radius = if back_radius > 0.0 {
            back_radius
        } else {
            profile.max_radius
        };
        let back_bore_radius = if profile.through_bore {
            profile.inner.last().map_or(0.0, |p| p.r)
        } else {
            0.0
        };
        let front_bore_radius = profile.inner.first().map_or(0.0, |p| p.r);
        let front_outer_radius = end_radius(&|z| z >= -END_FACE_TOL);
        Self {
            section: profile.section(),
            length: profile.length,
            stock_radius: stock.radius(),
            stock_front: stock.front_allowance,
            chuck_face: stock.chuck_face_z,
            chuck: Vec::new(),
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
        parts.extend(self.jaws());
        union_all(parts)
    }

    /// Material allowed to remain after turning: everything [`Self::protected`] keeps
    /// plus all of the bar behind the part's back face (cut off with the bar when
    /// parting).
    #[must_use]
    pub fn keep_after_turning(&self) -> MultiPolygon<f64> {
        let mut parts = vec![polygon(&self.section)];
        parts.extend(self.jaws());
        parts.push(rect(
            self.chuck_face - 1.0,
            -self.length,
            0.0,
            self.stock_radius + 1.0,
        ));
        union_all(parts)
    }

    /// Material a boring tool must not touch, *mirrored* (`r → −r`) so that boring is
    /// planned like external turning: the near bore wall lies below the tool, the far
    /// wall (unmirrored) above it. `allowance` grows the part.
    #[must_use]
    pub fn protected_for_boring(&self, allowance: f64) -> MultiPolygon<f64> {
        let near = mirror(&self.protected(allowance));
        let far = self.protected(allowance);
        union_all(near.0.into_iter().chain(far.0).collect())
    }

    /// Material drills must not touch: the part and the jaws (drills may run into the
    /// bar behind the part).
    #[must_use]
    pub fn protected_for_drilling(&self) -> MultiPolygon<f64> {
        union_all([vec![polygon(&self.section)], self.jaws()].concat())
    }

    /// Material the parting tool must not touch: the part and the jaws.
    #[must_use]
    pub fn protected_for_parting(&self) -> MultiPolygon<f64> {
        union_all([vec![polygon(&self.section)], self.jaws()].concat())
    }

    fn remnant(&self) -> geo::Polygon<f64> {
        rect(
            self.chuck_face - 1.0,
            self.remnant_start(),
            0.0,
            self.stock_radius,
        )
    }

    /// Places `chuck`'s body at the jaw face and its jaws on the bar's radius.
    pub fn place_chuck(&mut self, chuck: &intuicam_tooling::machine::Chuck) {
        let (z0, r0) = (self.chuck_face, self.stock_radius);
        let at = |pts: &[Zr], dr: f64| -> Vec<Zr> {
            pts.iter().map(|p| Zr::new(p.z + z0, p.r + dr)).collect()
        };
        self.chuck = [at(&chuck.body, 0.0), at(&chuck.jaw, r0)]
            .into_iter()
            .filter(|p| p.len() >= 3)
            .collect();
    }

    /// The chuck as the simulation checks tools against it: its placed outline, or a
    /// block when its shape is unknown (see [`Self::jaws`]).
    #[must_use]
    pub fn fixture(&self) -> MultiPolygon<f64> {
        crate::config::union_all(self.jaws())
    }

    /// The chuck: its placed outline, or, when its shape is unknown, a block 40 mm
    /// deep reaching 30 mm above the bar.
    fn jaws(&self) -> Vec<geo::Polygon<f64>> {
        if !self.chuck.is_empty() {
            return self.chuck.iter().map(|p| polygon(p)).collect();
        }
        vec![rect(
            self.chuck_face - 40.0,
            self.chuck_face,
            0.0,
            self.stock_radius + 30.0,
        )]
    }
}

/// Mirrors a region about the axis (`r → −r`).
#[must_use]
pub fn mirror(mp: &MultiPolygon<f64>) -> MultiPolygon<f64> {
    use geo::MapCoords;
    mp.map_coords(|c| geo::Coord { x: c.x, y: -c.y })
}

/// Mirrors a toolpath about the axis (`r → −r`).
#[must_use]
pub fn mirror_path(p: &crate::path::Toolpath) -> crate::path::Toolpath {
    let f = |q: Zr| Zr::new(q.z, -q.r);
    crate::path::Toolpath {
        start: f(p.start),
        moves: p
            .moves
            .iter()
            .map(|m| crate::path::Move {
                kind: m.kind,
                to: f(m.to),
            })
            .collect(),
    }
}
