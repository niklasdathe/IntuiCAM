//! A neutral, kernel-independent description of boundary-representation models.
//!
//! Importers (STEP, and later IGES or native formats) produce a [`BrepModel`]; a
//! geometry kernel adapter consumes it. Neither side depends on the other, so a new
//! file format or a different kernel only has to speak this vocabulary.

use crate::{Aabb, Frame};
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// An unbounded or parametric surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SurfaceDef {
    /// Plane through `frame.origin` with normal `frame.z`.
    Plane {
        /// Placement.
        frame: Frame,
    },
    /// Circular cylinder about `frame.z`.
    Cylinder {
        /// Placement (axis = `z`).
        frame: Frame,
        /// Radius.
        radius: f64,
    },
    /// Circular cone about `frame.z`; `radius` at the placement origin, opening with
    /// `semi_angle` (radians) towards `+z`.
    Cone {
        /// Placement (axis = `z`).
        frame: Frame,
        /// Radius at the origin.
        radius: f64,
        /// Half opening angle in radians.
        semi_angle: f64,
    },
    /// Sphere centred at `frame.origin`.
    Sphere {
        /// Placement.
        frame: Frame,
        /// Radius.
        radius: f64,
    },
    /// Torus about `frame.z`.
    Torus {
        /// Placement (axis = `z`).
        frame: Frame,
        /// Distance from the axis to the tube centre.
        major_radius: f64,
        /// Tube radius.
        minor_radius: f64,
    },
    /// Non-uniform rational B-spline surface.
    BSpline(BSplineSurfaceDef),
}

impl SurfaceDef {
    /// The rotation axis of a surface of revolution (cylinder, cone, sphere, torus).
    #[must_use]
    pub fn revolution_axis(&self) -> Option<(DVec3, DVec3)> {
        match self {
            Self::Cylinder { frame, .. } | Self::Cone { frame, .. } | Self::Torus { frame, .. } => {
                Some((frame.origin, frame.z))
            }
            _ => None,
        }
    }

    /// Short human-readable kind name.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Plane { .. } => "plane",
            Self::Cylinder { .. } => "cylinder",
            Self::Cone { .. } => "cone",
            Self::Sphere { .. } => "sphere",
            Self::Torus { .. } => "torus",
            Self::BSpline(_) => "b-spline surface",
        }
    }
}

/// A B-spline surface with explicit (expanded) knot vectors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BSplineSurfaceDef {
    /// Degree in u.
    pub u_degree: usize,
    /// Degree in v.
    pub v_degree: usize,
    /// Control points, `points[i][j]` with `i` along u and `j` along v.
    pub points: Vec<Vec<DVec3>>,
    /// Weights, same shape as `points`; `None` for a polynomial surface.
    pub weights: Option<Vec<Vec<f64>>>,
    /// Expanded u knot vector (`points.len() + u_degree + 1` entries).
    pub u_knots: Vec<f64>,
    /// Expanded v knot vector.
    pub v_knots: Vec<f64>,
}

/// A 3D curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CurveDef {
    /// Infinite line through `origin` along unit `direction`.
    Line {
        /// A point on the line.
        origin: DVec3,
        /// Unit direction.
        direction: DVec3,
    },
    /// Circle in the frame's XY plane about its origin.
    Circle {
        /// Placement.
        frame: Frame,
        /// Radius.
        radius: f64,
    },
    /// Ellipse in the frame's XY plane; `semi_axis_1` along `x`.
    Ellipse {
        /// Placement.
        frame: Frame,
        /// Semi axis along `frame.x`.
        semi_axis_1: f64,
        /// Semi axis along `frame.y`.
        semi_axis_2: f64,
    },
    /// Non-uniform rational B-spline curve.
    BSpline(BSplineCurveDef),
}

/// A B-spline curve with an expanded knot vector.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BSplineCurveDef {
    /// Degree.
    pub degree: usize,
    /// Control points.
    pub points: Vec<DVec3>,
    /// Weights; `None` for a polynomial curve.
    pub weights: Option<Vec<f64>>,
    /// Expanded knot vector (`points.len() + degree + 1` entries).
    pub knots: Vec<f64>,
}

impl BSplineCurveDef {
    /// Evaluates the curve at `t` (de Boor; rational when weighted).
    #[must_use]
    pub fn point(&self, t: f64) -> DVec3 {
        let p = self.degree;
        let n = self.points.len();
        if n == 0 {
            return DVec3::ZERO;
        }
        let k = &self.knots;
        let t = t.clamp(k[p], k[n]);
        let mut span = p;
        while span + 1 < n && t >= k[span + 1] {
            span += 1;
        }
        let w = |i: usize| self.weights.as_ref().map_or(1.0, |w| w[i]);
        let mut d: Vec<(DVec3, f64)> =
            (0..=p).map(|j| (self.points[span - p + j] * w(span - p + j), w(span - p + j))).collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span - p + j;
                let denom = k[i + p + 1 - r] - k[i];
                let a = if denom.abs() < 1e-300 { 0.0 } else { (t - k[i]) / denom };
                d[j] = (d[j - 1].0 * (1.0 - a) + d[j].0 * a, d[j - 1].1 * (1.0 - a) + d[j].1 * a);
            }
        }
        let (pw, ww) = d[p];
        if ww.abs() < 1e-300 {
            pw
        } else {
            pw / ww
        }
    }

    /// Parameter range `[knots[degree], knots[n]]`.
    #[must_use]
    pub fn domain(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.points.len()])
    }
}

impl CurveDef {
    /// Point at `t`, using the STEP parameterisations (lines: length, conics: radians).
    #[must_use]
    pub fn point(&self, t: f64) -> DVec3 {
        match self {
            Self::Line { origin, direction } => *origin + *direction * t,
            Self::Circle { frame, radius } => {
                frame.origin + (frame.x * t.cos() + frame.y * t.sin()) * *radius
            }
            Self::Ellipse { frame, semi_axis_1, semi_axis_2 } => {
                frame.origin + frame.x * (semi_axis_1 * t.cos()) + frame.y * (semi_axis_2 * t.sin())
            }
            Self::BSpline(b) => b.point(t),
        }
    }

    /// Parameter of the point of the curve closest to `p` (exact for lines and
    /// conics, sampled and refined for B-splines).
    #[must_use]
    pub fn parameter_of(&self, p: DVec3) -> f64 {
        match self {
            Self::Line { origin, direction } => (p - *origin).dot(*direction),
            Self::Circle { frame, .. } => {
                let l = frame.to_local(p);
                l.y.atan2(l.x)
            }
            Self::Ellipse { frame, semi_axis_1, semi_axis_2 } => {
                let l = frame.to_local(p);
                (l.y / semi_axis_2).atan2(l.x / semi_axis_1)
            }
            Self::BSpline(b) => {
                let (t0, t1) = b.domain();
                let n = 64 * b.points.len().max(2);
                let mut best = (f64::INFINITY, t0);
                #[allow(clippy::cast_precision_loss)]
                for i in 0..=n {
                    let t = t0 + (t1 - t0) * i as f64 / n as f64;
                    let d = b.point(t).distance_squared(p);
                    if d < best.0 {
                        best = (d, t);
                    }
                }
                // golden-section refinement around the best sample
                #[allow(clippy::cast_precision_loss)]
                let h = (t1 - t0) / n as f64;
                let (mut a, mut c) = ((best.1 - h).max(t0), (best.1 + h).min(t1));
                for _ in 0..60 {
                    let m1 = a + (c - a) * 0.381_966;
                    let m2 = a + (c - a) * 0.618_034;
                    if b.point(m1).distance_squared(p) < b.point(m2).distance_squared(p) {
                        c = m2;
                    } else {
                        a = m1;
                    }
                }
                0.5 * (a + c)
            }
        }
    }

    /// `true` for periodic curves (full circles and ellipses).
    #[must_use]
    pub fn is_periodic(&self) -> bool {
        matches!(self, Self::Circle { .. } | Self::Ellipse { .. })
    }
}

/// A bounded edge: a curve between two vertices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeDef {
    /// Start vertex.
    pub start: DVec3,
    /// End vertex.
    pub end: DVec3,
    /// Underlying curve.
    pub curve: CurveDef,
    /// `true` when the curve direction runs from `start` to `end`.
    pub same_sense: bool,
}

impl EdgeDef {
    /// Curve parameters `(t_start, t_end)` of the edge's vertices, following the
    /// curve's direction (`t_end > t_start` for periodic curves after unwrapping).
    #[must_use]
    pub fn parameter_range(&self) -> (f64, f64) {
        let (a, b) = if self.same_sense { (self.start, self.end) } else { (self.end, self.start) };
        let t0 = self.curve.parameter_of(a);
        let mut t1 = self.curve.parameter_of(b);
        if self.curve.is_periodic() {
            while t1 <= t0 + 1e-9 {
                t1 += std::f64::consts::TAU;
            }
        }
        (t0, t1)
    }

    /// Samples the edge from `start` to `end` with at most `max_angle` radians of
    /// turning per step on conics and `segments_bspline` steps on B-splines.
    #[must_use]
    pub fn sample(&self, max_angle: f64, segments_bspline: usize) -> Vec<DVec3> {
        let (t0, t1) = self.parameter_range();
        let n = match &self.curve {
            CurveDef::Line { .. } => 1,
            CurveDef::Circle { .. } | CurveDef::Ellipse { .. } => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let n = ((t1 - t0).abs() / max_angle.max(1e-3)).ceil() as usize;
                n.max(2)
            }
            CurveDef::BSpline(_) => segments_bspline.max(2),
        };
        #[allow(clippy::cast_precision_loss)]
        let mut pts: Vec<DVec3> =
            (0..=n).map(|i| self.curve.point(t0 + (t1 - t0) * i as f64 / n as f64)).collect();
        if !self.same_sense {
            pts.reverse();
        }
        // pin exact vertex positions
        if let Some(f) = pts.first_mut() {
            *f = self.start;
        }
        if let Some(l) = pts.last_mut() {
            *l = self.end;
        }
        pts
    }
}

/// An edge as used by a face loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrientedEdgeDef {
    /// Index into [`ShellDef::edges`].
    pub edge: usize,
    /// `true` when the loop traverses the edge from its `start` to its `end`.
    pub forward: bool,
}

/// A closed boundary loop of a face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoopDef {
    /// The edges in loop order.
    pub edges: Vec<OrientedEdgeDef>,
    /// `true` for the outer boundary.
    pub outer: bool,
}

/// A trimmed surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceDef {
    /// Underlying surface.
    pub surface: SurfaceDef,
    /// `true` when the face normal agrees with the surface normal.
    pub same_sense: bool,
    /// Boundary loops (the outer one first when known).
    pub loops: Vec<LoopDef>,
}

/// A connected set of faces sharing edges.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShellDef {
    /// Faces.
    pub faces: Vec<FaceDef>,
    /// Edges referenced by the faces' loops.
    pub edges: Vec<EdgeDef>,
    /// `true` when the shell is known to enclose a volume.
    pub closed: bool,
}

/// One body of a model, already placed in model coordinates (millimetres).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BodyDef {
    /// Display name (product or representation name).
    pub name: String,
    /// The body's shells (an outer shell, then voids).
    pub shells: Vec<ShellDef>,
}

impl BodyDef {
    /// Bounding box of all edge vertices.
    #[must_use]
    pub fn vertex_bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for s in &self.shells {
            for e in &s.edges {
                b.extend(e.start);
                b.extend(e.end);
            }
        }
        b
    }

    /// Number of faces.
    #[must_use]
    pub fn face_count(&self) -> usize {
        self.shells.iter().map(|s| s.faces.len()).sum()
    }
}

/// A complete imported model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrepModel {
    /// Bodies in model coordinates.
    pub bodies: Vec<BodyDef>,
    /// Non-fatal problems met while reading.
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bspline_line() {
        let c = BSplineCurveDef {
            degree: 1,
            points: vec![DVec3::ZERO, DVec3::new(2.0, 0.0, 0.0)],
            weights: None,
            knots: vec![0.0, 0.0, 1.0, 1.0],
        };
        assert!((c.point(0.5) - DVec3::new(1.0, 0.0, 0.0)).length() < 1e-12);
    }

    #[test]
    fn circle_edge_range_wraps() {
        let e = EdgeDef {
            start: DVec3::new(0.0, 1.0, 0.0),
            end: DVec3::new(1.0, 0.0, 0.0),
            curve: CurveDef::Circle { frame: Frame::WORLD, radius: 1.0 },
            same_sense: true,
        };
        let (t0, t1) = e.parameter_range();
        assert!((t1 - t0 - 1.5 * std::f64::consts::PI).abs() < 1e-9);
    }
}
