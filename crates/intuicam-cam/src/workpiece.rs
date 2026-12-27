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
    /// Extra back-face stock allowance left behind `-length` on Op1 for facing in Op2 (mm).
    #[serde(default)]
    pub back_face_allowance: f64,
    /// Extra length (mm) of bar turned down to the part's back radius behind the parting
    /// groove, so that a left-hand holder trailing towards the chuck clears the bar left
    /// for the chuck when back turning (`crate::back`, #199). 0 when not needed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub back_relief: f64,
    /// Outer radius at the back of the part (mm).
    pub back_radius: f64,
    /// Bore radius at the back for through bores, else 0 (mm).
    pub back_bore_radius: f64,
    /// Bore radius at the front, 0 when there is none (mm).
    pub front_bore_radius: f64,
    /// Outer radius where the front face meets the outer profile (mm).
    pub front_outer_radius: f64,
    /// Axial length of bar stock clamped inside the chuck jaws behind [`Self::chuck_face`] (mm).
    #[serde(default)]
    pub grip_length: f64,
    /// Inner bore radius of hollow tube stock (`0.0` for solid round / hex bar, mm).
    #[serde(default)]
    pub stock_inner_radius: f64,
    /// Carried in-process stock polygons in setup `(z, r)` coordinates for second-setup
    /// operations; when `None`, raw bar stock from `stock_back()..stock_front` is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_stock: Option<Vec<Vec<Zr>>>,
    /// The chuck as it holds this bar: its body and a jaw gripping the bar's radius,
    /// placed at [`Self::chuck_face`]. Empty when the chuck's shape is unknown.
    #[serde(default)]
    pub chuck: Vec<Vec<Zr>>,
    /// Axial distance (mm) tools keep from the jaws' face ([`Chuck::jaw_clearance`] of the
    /// placed chuck).
    ///
    /// [`Chuck::jaw_clearance`]: intuicam_tooling::machine::Chuck::jaw_clearance
    #[serde(default)]
    pub jaw_clearance: f64,
    /// The centre hole in the front face for a tailstock centre; the section has it too.
    /// `None` when the work is held in the chuck only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre_hole: Option<intuicam_tooling::CentreHole>,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if takes &T
fn is_zero(v: &f64) -> bool {
    *v == 0.0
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
            jaw_clearance: 0.0,
            parting_width,
            back_face_allowance: 0.0,
            back_relief: 0.0,
            back_radius,
            back_bore_radius,
            front_bore_radius,
            front_outer_radius,
            grip_length: stock.grip_length(),
            stock_inner_radius: stock.inner_radius(),
            initial_stock: None,
            centre_hole: None,
        }
    }

    /// Axial `z` coordinate where the parting blade's leading wall sits (mm).
    #[must_use]
    pub fn parting_cut_z(&self) -> f64 {
        -self.length - self.back_face_allowance.max(0.0)
    }

    /// Axial `z` coordinate where the clamped material ends inside the chuck jaws (mm).
    #[must_use]
    pub fn stock_back(&self) -> f64 {
        self.chuck_face - self.grip_length.max(0.0)
    }

    /// Length of the bar (mm), clamped end included.
    #[must_use]
    pub fn bar_length(&self) -> f64 {
        self.stock_front - self.stock_back()
    }

    /// Portion of the raw stock clamped behind the chuck jaw face (`z ∈ [stock_back, chuck_face]`).
    #[must_use]
    pub fn clamped_region(&self) -> MultiPolygon<f64> {
        if self.grip_length <= 1e-6 || self.stock_radius <= self.stock_inner_radius + 1e-6 {
            return MultiPolygon(Vec::new());
        }
        MultiPolygon(vec![rect(
            self.stock_back(),
            self.chuck_face,
            self.stock_inner_radius,
            self.stock_radius,
        )])
    }

    /// Builds a 3D solid mesh of the raw (or carried Op2) stock in chuck-face coordinates
    /// (`z = 0` at [`Self::chuck_face`]), including the material clamped inside the jaws.
    #[must_use]
    pub fn stock_mesh_3d(
        &self,
        form: intuicam_tooling::workholding::StockForm,
        segments: usize,
    ) -> intuicam_geom::TriMesh {
        if let Some(polys) = &self.initial_stock {
            let mut out = intuicam_geom::TriMesh::new();
            let segs = segments.max(18);
            for poly in polys {
                if poly.len() < 3 {
                    continue;
                }
                let shifted: Vec<Zr> = poly
                    .iter()
                    .map(|p| Zr::new(p.z - self.chuck_face, p.r.max(0.0)))
                    .collect();
                let mut m =
                    intuicam_geom::mesh::revolve(&shifted, segs, &intuicam_geom::Frame::WORLD)
                        .welded(1e-9);
                if m.volume() < 0.0 {
                    m.flip();
                }
                out.append(&m);
            }
            return out;
        }
        intuicam_tooling::workpiece_stock_mesh(
            form,
            self.stock_radius,
            -self.grip_length.max(0.0),
            self.stock_front - self.chuck_face,
            segments,
        )
    }

    /// z where the bar left for the chuck begins: behind the parting groove and any
    /// [`Self::back_relief`]. In a second setup (carried stock, no parting) the part
    /// itself is held from there back, so turning stops at the jaws' face and their
    /// clearance (#303).
    #[must_use]
    pub fn remnant_start(&self) -> f64 {
        let behind_parting =
            self.parting_cut_z() - self.parting_width - 0.5 - self.back_relief.max(0.0);
        if self.initial_stock.is_some() && self.grip_length > 1e-6 {
            behind_parting.max(self.chuck_face + self.jaw_clearance.max(0.0))
        } else {
            behind_parting
        }
    }

    /// The finished part.
    #[must_use]
    pub fn part(&self) -> MultiPolygon<f64> {
        MultiPolygon(vec![polygon(&self.section)])
    }

    /// The bar stock before machining, including both the portion clamped in the chuck
    /// (`[stock_back, chuck_face]`) and any carried in-process stock for multi-setup Op2.
    #[must_use]
    pub fn stock(&self) -> MultiPolygon<f64> {
        if let Some(polys) = &self.initial_stock {
            return union_all(
                polys
                    .iter()
                    .filter(|p| p.len() >= 3)
                    .map(|p| polygon(p))
                    .collect(),
            );
        }
        MultiPolygon(vec![rect(
            self.stock_back(),
            self.stock_front,
            self.stock_inner_radius,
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
        if self.initial_stock.is_none() {
            let rs = self.remnant_start();
            // web under the parting groove (and any Op2 back-face allowance), at the part's back radius
            parts.push(rect(
                rs - 1.0,
                self.parting_cut_z() + 1e-9,
                self.back_bore_radius,
                self.back_radius + allowance,
            ));
            parts.push(self.remnant());
        }
        parts.extend(self.jaws());
        union_all(parts)
    }

    /// Material allowed to remain after turning: everything [`Self::protected`] keeps
    /// plus all of the bar behind the part's back face (cut off with the bar when
    /// parting) when turning from bar stock.
    #[must_use]
    pub fn keep_after_turning(&self) -> MultiPolygon<f64> {
        let mut parts = vec![polygon(&self.section)];
        parts.extend(self.jaws());
        if self.initial_stock.is_none() {
            parts.push(rect(
                self.stock_back() - 1.0,
                -self.length,
                self.stock_inner_radius,
                self.stock_radius + 1.0,
            ));
        }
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
            self.stock_back() - 1.0,
            self.remnant_start(),
            self.stock_inner_radius,
            self.stock_radius,
        )
    }

    /// Places `chuck`'s body at the jaw face and its jaws on the bar's radius.
    pub fn place_chuck(&mut self, chuck: &intuicam_tooling::machine::Chuck) {
        self.place_chuck_at(chuck, self.stock_radius);
    }

    /// Places `chuck`'s body at [`Self::chuck_face`] and its jaws at an explicit gripping
    /// radius `grip_radius`. The body is placed solid: in setup 1 the bar fills its
    /// through bore.
    pub fn place_chuck_at(&mut self, chuck: &intuicam_tooling::machine::Chuck, grip_radius: f64) {
        self.place_chuck_body(chuck, grip_radius, vec![chuck.body.clone()]);
    }

    /// As [`Self::place_chuck_at`], with the body's through bore
    /// ([`intuicam_tooling::machine::Chuck::bore_radius`]) left open: for second setups
    /// gripping an Op1-turned step, where the end of the part behind the grip passes into
    /// the bore (issue #315).
    pub fn place_chuck_with_open_bore(
        &mut self,
        chuck: &intuicam_tooling::machine::Chuck,
        grip_radius: f64,
    ) {
        self.place_chuck_body(chuck, grip_radius, chuck.body_with_bore());
    }

    fn place_chuck_body(
        &mut self,
        chuck: &intuicam_tooling::machine::Chuck,
        grip_radius: f64,
        body: Vec<Vec<Zr>>,
    ) {
        let (z0, r0) = (self.chuck_face, grip_radius);
        self.jaw_clearance = chuck.jaw_clearance;
        let at = |pts: &[Zr], dr: f64| -> Vec<Zr> {
            pts.iter().map(|p| Zr::new(p.z + z0, p.r + dr)).collect()
        };
        self.chuck = body
            .iter()
            .map(|b| at(b, 0.0))
            .chain(std::iter::once(at(&chuck.jaw, r0)))
            .filter(|p| p.len() >= 3)
            .collect();
    }

    /// The chuck as the simulation checks tools against it: its placed outline, or a
    /// block when its shape is unknown (see [`Self::jaws`]).
    #[must_use]
    pub fn fixture(&self) -> MultiPolygon<f64> {
        crate::config::union_all(self.jaws())
    }

    /// The chuck: its placed outline, or, when its shape is unknown, an upper jaw block
    /// holding the bar from `chuck_face - jaw_len` to `chuck_face` plus the solid chuck
    /// body behind the clamped bar end.
    fn jaws(&self) -> Vec<geo::Polygon<f64>> {
        if !self.chuck.is_empty() {
            return self.chuck.iter().map(|p| polygon(p)).collect();
        }
        let jaw_len = self.grip_length.clamp(24.0, 40.0);
        let body_front = self.stock_back().min(self.chuck_face - jaw_len);
        vec![
            rect(
                self.chuck_face - jaw_len,
                self.chuck_face,
                self.stock_radius,
                self.stock_radius + 30.0,
            ),
            rect(body_front - 25.0, body_front, 0.0, self.stock_radius + 30.0),
        ]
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
