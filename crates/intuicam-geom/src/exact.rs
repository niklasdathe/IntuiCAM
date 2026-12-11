//! Exact turning section `(z, r)` of a part, read from the analytic faces of its B-rep.
//!
//! The mesh profile of `intuicam-analysis` is a polyline; a B-rep of a turned part knows its
//! faces exactly: planes square to the spindle, `CYLINDRICAL_SURFACE`, `CONICAL_SURFACE`,
//! `SPHERICAL_SURFACE` and `TOROIDAL_SURFACE` about it (ISO 10303-42:2022 §4.4, entities
//! `plane`, `cylindrical_surface`, `conical_surface`, `spherical_surface`,
//! `toroidal_surface`). Meridian sections of those are straight lines and true circular arcs,
//! which this module returns, each tied to the face it came from.
//!
//! The types here mirror what a B-rep reader provides without depending on one, so the module
//! is host-independent (it builds for `wasm32-unknown-unknown`). Lengths are millimetres.
//!
//! Coordinates: the caller gives the spindle axis as an origin and a unit direction; `z` is
//! the signed distance along it and `r` the distance from it. For setup coordinates per
//! ISO 841 / DIN 66217 (part in `z ∈ [-L, 0]`) put the origin on the finished front face and
//! the direction away from the workpiece.

use crate::lathe::Zr;
use serde::{Deserialize, Serialize};

/// Tolerance (mm for lengths, rad for angles, as a sine) below which a face counts as
/// coaxial / square to the axis.
pub const EXACT_TOL: f64 = 1e-6;

/// The analytic surface of a face, in the frame the axis is given in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ExactSurface {
    /// `plane`: a point and the normal.
    Plane {
        /// A point on the plane.
        origin: [f64; 3],
        /// Unit normal.
        normal: [f64; 3],
    },
    /// `cylindrical_surface`.
    Cylinder {
        /// A point on the cylinder's axis.
        origin: [f64; 3],
        /// Unit axis.
        axis: [f64; 3],
        /// Radius.
        radius: f64,
    },
    /// `conical_surface`: radius `radius_at_origin + t·tan(half_angle)` at `t` along `axis`.
    Cone {
        /// The reference point on the cone's axis.
        origin: [f64; 3],
        /// Unit axis.
        axis: [f64; 3],
        /// Radius at `origin`.
        radius_at_origin: f64,
        /// Semi-angle, radians.
        half_angle_rad: f64,
    },
    /// `spherical_surface`.
    Sphere {
        /// Centre.
        center: [f64; 3],
        /// Radius.
        radius: f64,
    },
    /// `toroidal_surface`.
    Torus {
        /// Centre.
        center: [f64; 3],
        /// Unit axis.
        axis: [f64; 3],
        /// Major radius.
        major_radius: f64,
        /// Minor radius.
        minor_radius: f64,
    },
}

/// A face: its surface, boundary vertices (`vertex_point`s of its loops) and an optional
/// point inside the face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExactFace {
    /// The face's index in its B-rep.
    pub face_index: usize,
    /// Its surface.
    pub surface: ExactSurface,
    /// Positions of the vertices on the face's boundary loops.
    pub vertices: Vec<[f64; 3]>,
    /// A point on the face away from its boundary; tells which side of a torus tube or
    /// sphere the face is. Without it the shorter arc is taken.
    pub interior: Option<[f64; 3]>,
}

/// The part axis: a point on it and the unit direction `z` grows along.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartAxis {
    /// A point on the axis (`z = 0`).
    pub origin: [f64; 3],
    /// Unit direction.
    pub direction: [f64; 3],
}

/// One meridian piece of the section.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SectionShape {
    /// A straight segment.
    Line {
        /// Start.
        a: Zr,
        /// End.
        b: Zr,
    },
    /// A circular arc from `a` to `b` about `centre`.
    Arc {
        /// Start.
        a: Zr,
        /// End.
        b: Zr,
        /// Centre in the `(z, r)` half plane.
        centre: Zr,
        /// Radius.
        radius: f64,
        /// `true` when `a → b` turns counter-clockwise in the `(z, r)` plane.
        ccw: bool,
    },
}

/// A piece of the section and the face it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SectionPiece {
    /// Source face.
    pub face_index: usize,
    /// Its shape.
    pub shape: SectionShape,
}

/// The exact section.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExactSection {
    /// Pieces, in face order.
    pub pieces: Vec<SectionPiece>,
    /// Faces that are not a surface of revolution about the axis (or whose section cannot be
    /// read from their vertices), by face index.
    pub not_of_revolution: Vec<usize>,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

struct Ctx {
    axis: PartAxis,
}

impl Ctx {
    fn zr(&self, p: [f64; 3]) -> Zr {
        let d = sub(p, self.axis.origin);
        let z = dot(d, self.axis.direction);
        let rad = sub(
            d,
            [
                self.axis.direction[0] * z,
                self.axis.direction[1] * z,
                self.axis.direction[2] * z,
            ],
        );
        Zr::new(z, norm(rad))
    }
    /// Parallel to the part axis.
    fn parallel(&self, v: [f64; 3]) -> bool {
        let n = norm(v);
        n > 0.0 && norm(cross(v, self.axis.direction)) / n < EXACT_TOL
    }
    fn on_axis(&self, p: [f64; 3]) -> bool {
        self.zr(p).r < EXACT_TOL
    }
    fn points(&self, f: &ExactFace) -> Vec<Zr> {
        let mut out: Vec<Zr> = Vec::new();
        for &v in &f.vertices {
            let q = self.zr(v);
            if !out
                .iter()
                .any(|p| (p.z - q.z).abs() < EXACT_TOL && (p.r - q.r).abs() < EXACT_TOL)
            {
                out.push(q);
            }
        }
        out
    }
}

fn z_extremes(pts: &[Zr]) -> Option<(Zr, Zr)> {
    let lo = pts.iter().copied().min_by(|a, b| a.z.total_cmp(&b.z))?;
    let hi = pts.iter().copied().max_by(|a, b| a.z.total_cmp(&b.z))?;
    Some((lo, hi))
}

/// Arc about `c` of radius `rad` between `a` and `b` passing through the direction of
/// `through` (the shorter arc when `None`).
fn arc(a: Zr, b: Zr, c: Zr, rad: f64, through: Option<Zr>) -> SectionShape {
    let ang = |p: Zr| (p.r - c.r).atan2(p.z - c.z);
    let tau = std::f64::consts::TAU;
    let ccw_sweep = (ang(b) - ang(a)).rem_euclid(tau);
    let ccw = match through {
        Some(m) => (ang(m) - ang(a)).rem_euclid(tau) <= ccw_sweep,
        None => ccw_sweep <= std::f64::consts::PI,
    };
    SectionShape::Arc {
        a,
        b,
        centre: c,
        radius: rad,
        ccw,
    }
}

/// The exact meridian section of `faces` about `axis`.
///
/// - `plane` square to the axis: a radial line at its `z` from the least to the greatest
///   radius of its vertices (one vertex circle: a disc, from the axis).
/// - coaxial `cylindrical_surface`: the line `r = R` over the `z` range of its vertices.
/// - coaxial `conical_surface`: the line between its end circles (vertices must lie on the
///   cone).
/// - coaxial `toroidal_surface`: the arc of the minor circle about `(z_c, R)` between its two
///   boundary circles, on the side of the face's interior point.
/// - `spherical_surface` centred on the axis: the arc about `(z_c, 0)`; a cap with one
///   boundary circle ends at the pole on the interior point's side.
///
/// Anything else lands in [`ExactSection::not_of_revolution`].
#[must_use]
pub fn exact_section(faces: &[ExactFace], axis: PartAxis) -> ExactSection {
    let cx = Ctx { axis };
    let mut out = ExactSection::default();
    for f in faces {
        match piece(&cx, f) {
            Some(shape) => out.pieces.push(SectionPiece {
                face_index: f.face_index,
                shape,
            }),
            None => out.not_of_revolution.push(f.face_index),
        }
    }
    out
}

fn piece(cx: &Ctx, f: &ExactFace) -> Option<SectionShape> {
    let pts = cx.points(f);
    if pts.is_empty() {
        return None;
    }
    match f.surface {
        ExactSurface::Plane { origin, normal } => {
            if !cx.parallel(normal) {
                return None;
            }
            let z = cx.zr(origin).z;
            // the plane's own z must agree with its vertices
            if pts.iter().any(|p| (p.z - z).abs() > EXACT_TOL) {
                return None;
            }
            let lo = pts.iter().map(|p| p.r).fold(f64::INFINITY, f64::min);
            let hi = pts.iter().map(|p| p.r).fold(f64::NEG_INFINITY, f64::max);
            let lo = if hi - lo < EXACT_TOL { 0.0 } else { lo };
            Some(SectionShape::Line {
                a: Zr::new(z, lo),
                b: Zr::new(z, hi),
            })
        }
        ExactSurface::Cylinder {
            origin,
            axis,
            radius,
        } => {
            if !cx.parallel(axis) || !cx.on_axis(origin) {
                return None;
            }
            if pts.iter().any(|p| (p.r - radius).abs() > EXACT_TOL) {
                return None;
            }
            let (lo, hi) = z_extremes(&pts)?;
            Some(SectionShape::Line {
                a: Zr::new(lo.z, radius),
                b: Zr::new(hi.z, radius),
            })
        }
        ExactSurface::Cone {
            origin,
            axis,
            radius_at_origin,
            half_angle_rad,
        } => {
            if !cx.parallel(axis) || !cx.on_axis(origin) {
                return None;
            }
            let sign = dot(axis, cx.axis.direction).signum();
            let z0 = cx.zr(origin).z;
            let slope = sign * half_angle_rad.tan();
            if pts
                .iter()
                .any(|p| (p.r - (radius_at_origin + (p.z - z0) * slope)).abs() > EXACT_TOL)
            {
                return None;
            }
            let (lo, hi) = z_extremes(&pts)?;
            if hi.z - lo.z < EXACT_TOL {
                return None;
            }
            Some(SectionShape::Line { a: lo, b: hi })
        }
        ExactSurface::Sphere { center, radius } => {
            if !cx.on_axis(center) {
                return None;
            }
            let c = Zr::new(cx.zr(center).z, 0.0);
            if pts
                .iter()
                .any(|p| ((p.z - c.z).hypot(p.r) - radius).abs() > EXACT_TOL)
            {
                return None;
            }
            let mid = f.interior.map(|p| cx.zr(p));
            let (a, b) = match pts.as_slice() {
                [p] => {
                    // a cap with one boundary circle: the pole on the interior point's side
                    let s = mid.map_or(1.0, |m| if m.z >= c.z { 1.0 } else { -1.0 });
                    (*p, Zr::new(c.z + s * radius, 0.0))
                }
                [p, q] => (*p, *q),
                _ => return None,
            };
            Some(arc(a, b, c, radius, mid))
        }
        ExactSurface::Torus {
            center,
            axis,
            major_radius,
            minor_radius,
        } => {
            if !cx.parallel(axis) || !cx.on_axis(center) {
                return None;
            }
            let c = Zr::new(cx.zr(center).z, major_radius);
            if pts
                .iter()
                .any(|p| ((p.z - c.z).hypot(p.r - c.r) - minor_radius).abs() > EXACT_TOL)
            {
                return None;
            }
            let [a, b] = pts.as_slice() else {
                return None;
            };
            Some(arc(*a, *b, c, minor_radius, f.interior.map(|p| cx.zr(p))))
        }
    }
}

/// A size with an ISO 286 class in a STEP file's semantic PMI (ISO 10303-242), such as
/// `Ø20 h6`. Lives here so projects can store it without depending on the STEP reader.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToleranceCallout {
    /// The size's name in the file (`diameter`, `radius`, ...).
    pub size: String,
    /// Nominal size (mm).
    pub nominal: f64,
    /// Fundamental deviation letter, upper case for holes, lower case for shafts
    /// (`H`, `h`, `js`).
    pub letter: String,
    /// Standard tolerance grade (IT number).
    pub grade: u8,
    /// Lower and upper limit deviations (mm) the file also gives, if any.
    pub limits: Option<(f64, f64)>,
    /// STEP entity ids of the `ADVANCED_FACE`s the size is attached to (semantic PMI
    /// linkage, CAx-IF Recommended Practices for Representation and Presentation of PMI
    /// (AP242)); empty when the file does not say.
    #[serde(default)]
    pub faces: Vec<u64>,
    /// `face_index` ([`ExactFace`]) of those of `faces` found in the body's B-rep, set
    /// by the STEP reader for a file with one body; empty when not resolved.
    #[serde(default)]
    pub face_indices: Vec<usize>,
}
