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
    /// `surface_of_revolution` (ISO 10303-42:2022 §4.4.27): `generatrix` swept about the
    /// axis through `origin` along `axis`. Its meridian is the generatrix's `(z, r)`, so the
    /// section is read from the curve itself, whatever the curve's form.
    Revolution {
        /// A point on the axis of revolution.
        origin: [f64; 3],
        /// Unit axis.
        axis: [f64; 3],
        /// The swept curve over the face's span of it, in the same frame.
        generatrix: Generatrix,
    },
}

/// A NURBS curve in homogeneous form (ISO 10303-42 `rational_b_spline_curve`, with a
/// polynomial B-spline as weights 1): degree `knots.len() − points.len() − 1`, evaluated
/// with de Boor's algorithm (Piegl & Tiller, *The NURBS Book*, 2nd ed., §2.2 and §4.2)
/// over `range`. Lines and polylines are degree 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Generatrix {
    /// The full (expanded) knot vector, non-decreasing.
    pub knots: Vec<f64>,
    /// Control points as `[w·x, w·y, w·z, w]`.
    pub points: Vec<[f64; 4]>,
    /// The parameter span the face uses.
    pub range: [f64; 2],
}

/// Largest distance (mm) in the `(z, r)` plane between a surface of revolution's meridian
/// and the chords [`exact_section`] replaces it with: 0.5 µm, the bound the turning profile
/// densifies true arcs to. No standard sets it.
pub const MERIDIAN_CHORD: f64 = 5e-4;

impl Generatrix {
    /// The curve's degree, `None` for an inconsistent knot vector.
    #[must_use]
    pub fn degree(&self) -> Option<usize> {
        let p = self
            .knots
            .len()
            .checked_sub(self.points.len() + 1)
            .filter(|&p| p >= 1)?;
        let sorted = self.knots.windows(2).all(|w| w[0] <= w[1]);
        let weights = self
            .points
            .iter()
            .all(|q| q[3] > 0.0 && q.iter().all(|v| v.is_finite()));
        (sorted && weights && self.points.len() > p).then_some(p)
    }

    /// The point at `t` (clamped to the knot domain).
    #[must_use]
    pub fn point(&self, t: f64) -> Option<[f64; 3]> {
        let p = self.degree()?;
        let n = self.points.len();
        let (lo, hi) = (self.knots[p], self.knots[n]);
        let t = t.clamp(lo, hi);
        // span k with knots[k] <= t < knots[k + 1], the last non-empty one at the end
        let mut k = p;
        while k + 1 < n && self.knots[k + 1] <= t {
            k += 1;
        }
        let mut d: Vec<[f64; 4]> = (0..=p).map(|j| self.points[j + k - p]).collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = j + k - p;
                let den = self.knots[i + p + 1 - r] - self.knots[i];
                let a = if den > 0.0 {
                    (t - self.knots[i]) / den
                } else {
                    0.0
                };
                let prev = d[j - 1];
                d[j] = std::array::from_fn(|c| (1.0 - a) * prev[c] + a * d[j][c]);
            }
        }
        let q = d[p];
        Some([q[0] / q[3], q[1] / q[3], q[2] / q[3]])
    }

    /// Breakpoints of the curve inside `range`: its ends and the distinct knots between.
    fn breaks(&self) -> Vec<f64> {
        let (a, b) = (
            self.range[0].min(self.range[1]),
            self.range[0].max(self.range[1]),
        );
        let mut v = vec![a];
        for &k in &self.knots {
            if k > a && k < b && v.last().is_some_and(|&l| k > l) {
                v.push(k);
            }
        }
        v.push(b);
        if self.range[0] > self.range[1] {
            v.reverse();
        }
        v
    }
}

/// Distance of `p` from the segment `a`–`b`.
fn seg_dist(p: Zr, a: Zr, b: Zr) -> f64 {
    let (dz, dr) = (b.z - a.z, b.r - a.r);
    let l2 = dz * dz + dr * dr;
    let t = if l2 > 0.0 {
        (((p.z - a.z) * dz + (p.r - a.r) * dr) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.z - a.z - t * dz).hypot(p.r - a.r - t * dr)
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
    /// The body (solid) of the file the face belongs to, 0 for the first; faces of
    /// different bodies that coincide are where the bodies touch.
    pub body: usize,
}

/// What a file says of one of its faces besides the surface, and which side of it is free.
/// Every face has one, also those without an [`ExactFace`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FaceLabel {
    /// As in [`ExactFace::face_index`].
    pub face_index: usize,
    /// The name of its `advanced_face` (ISO 10303-42), empty if it has none.
    pub name: String,
    /// Its UUIDs (ISO 10303-242 edition 4, `uuid_attribute`), lower case.
    pub uuids: Vec<String>,
    /// Area of its triangles (mm²).
    pub area: f64,
    /// Their centroid: on a plane a point of the face.
    pub middle: [f64; 3],
    /// A point of the face away from its boundary, and the unit normal there, pointing out of
    /// the material. `None` for a face the mesher left out.
    pub outward: Option<([f64; 3], [f64; 3])>,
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
    /// Where bodies touch: stretches of their faces' sections that lie on each other and
    /// are inside the bodies' union, so no piece.
    pub contacts: Vec<SectionShape>,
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
///   boundary circles, on the side of the face's interior point; a whole torus is its tube's full
///   circle, as its outer and its inner half.
/// - `spherical_surface` centred on the axis: the arc about `(z_c, 0)`; a cap with one
///   boundary circle ends at the pole on the interior point's side.
/// - coaxial `surface_of_revolution`: its generatrix's `(z, r)` as chords within
///   [`MERIDIAN_CHORD`] (one chord per straight run, so a line or polyline is exact); several
///   pieces for one face.
///
/// Anything else lands in [`ExactSection::not_of_revolution`].
#[must_use]
pub fn exact_section(faces: &[ExactFace], axis: PartAxis) -> ExactSection {
    let cx = Ctx { axis };
    let mut out = ExactSection::default();
    for f in faces {
        match pieces(&cx, f) {
            Some(shapes) => out
                .pieces
                .extend(shapes.into_iter().map(|shape| SectionPiece {
                    face_index: f.face_index,
                    shape,
                })),
            None => out.not_of_revolution.push(f.face_index),
        }
    }
    let body = |i: usize| {
        faces
            .iter()
            .find(|f| f.face_index == i)
            .map_or(0, |f| f.body)
    };
    (out.pieces, out.contacts) = coincident(out.pieces, body);
    out
}

/// Pieces that lie on each other: a face split in two halves along its seam gives the same
/// piece twice (kept once), and where bodies touch, the meridian lines of their touching
/// planes or cylinders overlap. On one line (`z = c` or `r = c`) a stretch covered by an
/// even number of bodies is inside the union of the bodies and is dropped; one covered by
/// an odd number is boundary and stays, with the face of the first piece covering it.
/// Returns the pieces and the dropped stretches.
fn coincident(
    pieces: Vec<SectionPiece>,
    body: impl Fn(usize) -> usize,
) -> (Vec<SectionPiece>, Vec<SectionShape>) {
    let same = |a: Zr, b: Zr| (a.z - b.z).abs() < EXACT_TOL && (a.r - b.r).abs() < EXACT_TOL;
    let ends = |s: &SectionShape| match *s {
        SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => (a, b),
    };
    // two halves of a circle have the same ends, but not the same middle
    let middle = |s: &SectionShape| match *s {
        SectionShape::Line { a, b } => a.lerp(b, 0.5),
        SectionShape::Arc {
            a,
            b,
            centre,
            radius,
            ccw,
        } => {
            let ang = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
            let (from, to) = if ccw { (a, b) } else { (b, a) };
            let sweep = (ang(to) - ang(from)).rem_euclid(std::f64::consts::TAU);
            let (sin, cos) = (ang(from) + 0.5 * sweep).sin_cos();
            Zr::new(centre.z + radius * cos, centre.r + radius * sin)
        }
    };
    // 1. a piece repeated in its own body (split faces) is kept once
    let mut kept: Vec<SectionPiece> = Vec::with_capacity(pieces.len());
    for p in pieces {
        let (a, b) = ends(&p.shape);
        let twin = kept.iter().any(|q| {
            let (c, d) = ends(&q.shape);
            body(q.face_index) == body(p.face_index)
                && std::mem::discriminant(&q.shape) == std::mem::discriminant(&p.shape)
                && ((same(a, c) && same(b, d)) || (same(a, d) && same(b, c)))
                && same(middle(&q.shape), middle(&p.shape))
        });
        if !twin {
            kept.push(p);
        }
    }
    // 2. axis-aligned lines of several bodies on one line: the parity of the bodies
    // covering each stretch. A line as (radial?, its constant, lo, hi).
    let line_of = |p: &SectionPiece| -> Option<(bool, f64, f64, f64)> {
        let SectionShape::Line { a, b } = p.shape else {
            return None;
        };
        if (a.z - b.z).abs() < EXACT_TOL && (a.r - b.r).abs() >= EXACT_TOL {
            Some((true, a.z, a.r.min(b.r), a.r.max(b.r)))
        } else if (a.r - b.r).abs() < EXACT_TOL && (a.z - b.z).abs() >= EXACT_TOL {
            Some((false, a.r, a.z.min(b.z), a.z.max(b.z)))
        } else {
            None
        }
    };
    let mut groups: Vec<(bool, f64, Vec<usize>)> = Vec::new();
    for (i, p) in kept.iter().enumerate() {
        if let Some((radial, c, ..)) = line_of(p) {
            match groups
                .iter_mut()
                .find(|g| g.0 == radial && (g.1 - c).abs() < EXACT_TOL)
            {
                Some(g) => g.2.push(i),
                None => groups.push((radial, c, vec![i])),
            }
        }
    }
    let mut drop = vec![false; kept.len()];
    let mut added = Vec::new();
    let mut contacts = Vec::new();
    for (radial, c, idx) in groups {
        let mut bodies: Vec<usize> = idx.iter().map(|&i| body(kept[i].face_index)).collect();
        bodies.sort_unstable();
        bodies.dedup();
        if bodies.len() < 2 {
            continue;
        }
        let span = |i: usize| line_of(&kept[i]).map_or((0.0, 0.0), |l| (l.2, l.3));
        let mut cuts: Vec<f64> = idx.iter().flat_map(|&i| [span(i).0, span(i).1]).collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|x, y| (*x - *y).abs() < EXACT_TOL);
        let mut out: Vec<(f64, f64, usize)> = Vec::new();
        for w in cuts.windows(2) {
            let mid = 0.5 * (w[0] + w[1]);
            let covering: Vec<usize> = idx
                .iter()
                .copied()
                .filter(|&i| span(i).0 < mid && mid < span(i).1)
                .collect();
            let mut covered: Vec<usize> =
                covering.iter().map(|&i| body(kept[i].face_index)).collect();
            covered.sort_unstable();
            covered.dedup();
            let pt = |t: f64| if radial { Zr::new(c, t) } else { Zr::new(t, c) };
            if covered.len() % 2 == 0 {
                if !covered.is_empty() {
                    contacts.push(SectionShape::Line {
                        a: pt(w[0]),
                        b: pt(w[1]),
                    });
                }
                continue;
            }
            let face = kept[covering[0]].face_index;
            match out.last_mut() {
                Some(l) if l.2 == face && (l.1 - w[0]).abs() < EXACT_TOL => l.1 = w[1],
                _ => out.push((w[0], w[1], face)),
            }
        }
        for &i in &idx {
            drop[i] = true;
        }
        let pt = |t: f64| if radial { Zr::new(c, t) } else { Zr::new(t, c) };
        added.extend(out.into_iter().map(|(lo, hi, face_index)| SectionPiece {
            face_index,
            shape: SectionShape::Line {
                a: pt(lo),
                b: pt(hi),
            },
        }));
    }
    let pieces = kept
        .into_iter()
        .zip(drop)
        .filter_map(|(p, d)| (!d).then_some(p))
        .chain(added)
        .collect();
    (pieces, contacts)
}

fn pieces(cx: &Ctx, f: &ExactFace) -> Option<Vec<SectionShape>> {
    if let ExactSurface::Revolution {
        origin,
        axis,
        generatrix,
    } = &f.surface
    {
        if !cx.parallel(*axis) || !cx.on_axis(*origin) {
            return None;
        }
        let m = meridian(cx, generatrix)?;
        // the face's vertices must lie on the meridian read
        if cx.points(f).iter().any(|p| {
            m.windows(2)
                .map(|w| seg_dist(*p, w[0], w[1]))
                .fold(f64::INFINITY, f64::min)
                > MERIDIAN_CHORD
        }) {
            return None;
        }
        return Some(
            m.windows(2)
                .map(|w| SectionShape::Line { a: w[0], b: w[1] })
                .collect(),
        );
    }
    if let ExactSurface::Torus {
        center,
        axis,
        major_radius,
        minor_radius,
    } = f.surface
    {
        // bounded by its seams alone, the face has one vertex: a whole torus, whose section
        // is the full circle of its tube (#529). It is given as its outer and its inner half.
        if let [p] = cx.points(f).as_slice() {
            let c = Zr::new(cx.zr(center).z, major_radius);
            let on_tube = ((p.z - c.z).hypot(p.r - c.r) - minor_radius).abs() <= EXACT_TOL;
            if !cx.parallel(axis) || !cx.on_axis(center) || !on_tube {
                return None;
            }
            let half = |side: f64| {
                let end = |z: f64| Zr::new(c.z + z * minor_radius, c.r);
                let through = Zr::new(c.z, c.r + side * minor_radius);
                arc(end(1.0), end(-1.0), c, minor_radius, Some(through))
            };
            return Some(vec![half(1.0), half(-1.0)]);
        }
    }
    piece(cx, f).map(|s| vec![s])
}

/// The meridian of `g` about the part axis as a polyline within [`MERIDIAN_CHORD`]: each knot
/// span is halved until the curve at its quarter points lies that close to the chord.
fn meridian(cx: &Ctx, g: &Generatrix) -> Option<Vec<Zr>> {
    g.degree()?;
    let at = |t: f64| g.point(t).map(|p| cx.zr(p));
    let mut out = vec![at(*g.breaks().first()?)?];
    fn split(
        at: &dyn Fn(f64) -> Option<Zr>,
        t0: f64,
        t1: f64,
        a: Zr,
        b: Zr,
        depth: u32,
        out: &mut Vec<Zr>,
    ) -> Option<()> {
        let tm = 0.5 * (t0 + t1);
        let m = at(tm)?;
        let flat = [0.25, 0.75]
            .iter()
            .map(|f| at(t0 + f * (t1 - t0)))
            .chain([Some(m)])
            .try_fold(0.0f64, |w, q| q.map(|q| w.max(seg_dist(q, a, b))))?
            <= MERIDIAN_CHORD;
        if (flat && depth >= 1) || depth >= 24 {
            out.push(b);
            return Some(());
        }
        split(at, t0, tm, a, m, depth + 1, out)?;
        split(at, tm, t1, m, b, depth + 1, out)
    }
    for w in g.breaks().windows(2) {
        let a = *out.last()?;
        let b = at(w[1])?;
        split(&at, w[0], w[1], a, b, 0, &mut out)?;
    }
    out.dedup_by(|p, q| (p.z - q.z).abs() < EXACT_TOL && (p.r - q.r).abs() < EXACT_TOL);
    // collinear runs (a straight generatrix) become one chord
    let mut lean: Vec<Zr> = Vec::with_capacity(out.len());
    for p in out {
        if lean.len() >= 2 {
            let (a, b) = (lean[lean.len() - 2], lean[lean.len() - 1]);
            let (u, v) = ((b.z - a.z, b.r - a.r), (p.z - b.z, p.r - b.r));
            let cross = u.0 * v.1 - u.1 * v.0;
            let len = u.0.hypot(u.1) * v.0.hypot(v.1);
            if len > 0.0 && cross.abs() <= 1e-12 * len && u.0 * v.0 + u.1 * v.1 > 0.0 {
                *lean.last_mut()? = p;
                continue;
            }
        }
        lean.push(p);
    }
    (lean.len() >= 2).then_some(lean)
}

fn piece(cx: &Ctx, f: &ExactFace) -> Option<SectionShape> {
    let pts = cx.points(f);
    if pts.is_empty() {
        return None;
    }
    match f.surface {
        ExactSurface::Revolution { .. } => None,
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

/// A toleranced size in a STEP file's semantic PMI (ISO 10303-242): one with an ISO 286
/// class, such as `Ø20 h6`, or with explicit limit deviations only, such as `Ø20 ±0.02`
/// or `Ø34.8–35.2`. Lives here so projects can store it without depending on the STEP
/// reader.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToleranceCallout {
    /// The size's name in the file (`diameter`, `radius`, ...).
    pub size: String,
    /// Nominal size (mm).
    pub nominal: f64,
    /// Fundamental deviation letter, upper case for holes, lower case for shafts
    /// (`H`, `h`, `js`); empty for a size with explicit limits only.
    pub letter: String,
    /// Standard tolerance grade (IT number); 0 for a size with explicit limits only.
    pub grade: u8,
    /// Lower and upper limit deviations (mm) the file gives (`tolerance_value`, or a
    /// limit dimension's limits less its nominal value), if any.
    pub limits: Option<(f64, f64)>,
    /// STEP entity ids of the `ADVANCED_FACE`s the size is attached to (semantic PMI
    /// linkage, CAx-IF Recommended Practices for Representation and Presentation of PMI
    /// (AP242)); empty when the file does not say.
    pub faces: Vec<u64>,
    /// `face_index` ([`ExactFace`]) of those of `faces` found in the body's B-rep, set
    /// by the STEP reader (numbered across the file's bodies); empty when not resolved.
    pub face_indices: Vec<usize>,
}

impl ToleranceCallout {
    /// Whether the size carries an ISO 286 class (else only explicit limits).
    #[must_use]
    pub fn has_class(&self) -> bool {
        !self.letter.is_empty() && self.grade > 0
    }
}

/// A geometrical characteristic (ISO 1101:2017 Table 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)] // named as in the standard
pub enum GeometricCharacteristic {
    Straightness,
    Flatness,
    Roundness,
    Cylindricity,
    LineProfile,
    SurfaceProfile,
    Parallelism,
    Perpendicularity,
    Angularity,
    Position,
    Concentricity,
    Coaxiality,
    Symmetry,
    CircularRunout,
    TotalRunout,
}

impl GeometricCharacteristic {
    /// Its name.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Straightness => "straightness",
            Self::Flatness => "flatness",
            Self::Roundness => "roundness",
            Self::Cylindricity => "cylindricity",
            Self::LineProfile => "line profile",
            Self::SurfaceProfile => "surface profile",
            Self::Parallelism => "parallelism",
            Self::Perpendicularity => "perpendicularity",
            Self::Angularity => "angularity",
            Self::Position => "position",
            Self::Concentricity => "concentricity",
            Self::Coaxiality => "coaxiality",
            Self::Symmetry => "symmetry",
            Self::CircularRunout => "circular run-out",
            Self::TotalRunout => "total run-out",
        }
    }
}

/// A geometrical tolerance from a model's PMI, such as `run-out 0.02 A` on a cylinder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometricTolerance {
    /// What it limits.
    pub characteristic: GeometricCharacteristic,
    /// Width or diameter of the tolerance zone (mm).
    pub value: f64,
    /// Whether the file gives [`Self::value`] in metres although the shape is in a smaller
    /// unit. No drawing tolerances a millimetre part in metres; Open CASCADE writes the
    /// millimetre number with that unit, so the value is likely 1000 times too large.
    pub unit_doubtful: bool,
    /// Whether the zone is a cylinder or circle (`Ø` before the value).
    pub diametral: bool,
    /// The compartments of its datum system, primary first; a common datum is `A-B`.
    pub datums: Vec<String>,
    /// Modifiers on the tolerance itself, as the file names them
    /// (`MAXIMUM_MATERIAL_REQUIREMENT`).
    pub modifiers: Vec<String>,
    /// The datums that have modifiers of their own.
    pub datum_modifiers: Vec<DatumModifiers>,
    /// STEP ids of the `ADVANCED_FACE`s it applies to.
    pub faces: Vec<u64>,
    /// `face_index` of those found in the model, as in [`ToleranceCallout`].
    pub face_indices: Vec<usize>,
}

/// Modifiers in one compartment of a datum system.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DatumModifiers {
    /// The datum they follow: a whole compartment (`A`, `A-B`) or one letter of a common
    /// datum.
    pub datum: String,
    /// As in [`GeometricTolerance::modifiers`].
    pub modifiers: Vec<String>,
}

impl GeometricTolerance {
    /// The modifiers of the tolerance and those of all its datums.
    pub fn all_modifiers(&self) -> impl Iterator<Item = &String> {
        let datums = self.datum_modifiers.iter().flat_map(|d| &d.modifiers);
        self.modifiers.iter().chain(datums)
    }
}

/// A datum feature of a model's PMI (ISO 5459).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatumFeature {
    /// Its letter.
    pub letter: String,
    /// STEP ids of its `ADVANCED_FACE`s.
    pub faces: Vec<u64>,
    /// `face_index` of those found in the model.
    pub face_indices: Vec<usize>,
}

/// The geometrical tolerances of a part and the datums they refer to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GeometricSpecification {
    /// The tolerances, in file order.
    pub tolerances: Vec<GeometricTolerance>,
    /// The datum features.
    pub datums: Vec<DatumFeature>,
}

impl GeometricSpecification {
    /// Whether it says nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tolerances.is_empty() && self.datums.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: PartAxis = PartAxis {
        origin: [0.0; 3],
        direction: [0.0, 0.0, 1.0],
    };

    // Reference: Bernstein form of a cubic Bézier (Piegl & Tiller, The NURBS Book, 2nd ed.,
    // eq. 1.8): C(½) = (P0 + 3P1 + 3P2 + P3)/8, and C(0), C(1) the end points.
    #[test]
    fn cubic_bezier_midpoint_is_the_bernstein_sum() {
        let p = [
            [0.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [3.0, 2.0, 1.0],
            [4.0, 0.0, 2.0],
        ];
        let g = Generatrix {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: p.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect(),
            range: [0.0, 1.0],
        };
        let mid = g.point(0.5).unwrap();
        for k in 0..3 {
            let want = (p[0][k] + 3.0 * p[1][k] + 3.0 * p[2][k] + p[3][k]) / 8.0;
            assert!((mid[k] - want).abs() < 1e-15);
        }
        assert_eq!(g.point(0.0).unwrap(), p[0]);
        assert_eq!(g.point(1.0).unwrap(), p[3]);
    }

    // Reference: the rational quadratic quarter circle (The NURBS Book §7.5, Ex7.1): control
    // points (1,0), (1,1), (0,1) with weights 1, √2/2, 1 lie on the unit circle for every t.
    // Revolved about z in the xz plane it is a sphere's meridian: every chord end at r² + z² = 1
    // and the sagitta of each chord within MERIDIAN_CHORD.
    #[test]
    fn rational_quarter_circle_stays_on_the_circle() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let g = Generatrix {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[1.0, 0.0, 0.0, 1.0], [w, 0.0, w, w], [0.0, 0.0, 1.0, 1.0]],
            range: [0.0, 1.0],
        };
        for i in 0..=50 {
            let p = g.point(f64::from(i) / 50.0).unwrap();
            assert!((p[0].hypot(p[2]) - 1.0).abs() < 1e-15, "{p:?}");
        }
        let face = ExactFace {
            face_index: 3,
            surface: ExactSurface::Revolution {
                origin: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                generatrix: g,
            },
            vertices: vec![[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            interior: None,
            body: 0,
        };
        let sec = exact_section(&[face], Z);
        assert!(sec.not_of_revolution.is_empty());
        assert!(sec.pieces.len() > 4);
        for p in &sec.pieces {
            assert_eq!(p.face_index, 3);
            let SectionShape::Line { a, b } = p.shape else {
                panic!("chords only")
            };
            for q in [a, b] {
                assert!((q.z.hypot(q.r) - 1.0).abs() < 1e-12);
            }
            let c = a.distance(b);
            assert!(1.0 - (1.0 - c * c / 4.0).sqrt() <= MERIDIAN_CHORD);
        }
    }

    // Reference: geometry: a surface of revolution about an axis parallel to the part's but
    // 1 mm off it is not of revolution about the part, and a face whose vertex is off its
    // generatrix is refused rather than trimmed silently. No outside reference beyond that.
    #[test]
    fn off_axis_or_mismatched_revolutions_are_reported() {
        let line = |o: [f64; 3]| ExactSurface::Revolution {
            origin: o,
            axis: [0.0, 0.0, 1.0],
            generatrix: Generatrix {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![[5.0, 0.0, 0.0, 1.0], [5.0, 0.0, -10.0, 1.0]],
                range: [0.0, 1.0],
            },
        };
        let face = |s, v: Vec<[f64; 3]>| ExactFace {
            face_index: 0,
            surface: s,
            vertices: v,
            interior: None,
            body: 0,
        };
        let ok = exact_section(
            &[face(
                line([0.0; 3]),
                vec![[5.0, 0.0, 0.0], [5.0, 0.0, -10.0]],
            )],
            Z,
        );
        assert_eq!(ok.pieces.len(), 1, "a straight generatrix is one chord");
        let off = exact_section(&[face(line([1.0, 0.0, 0.0]), vec![])], Z);
        assert_eq!(off.not_of_revolution, vec![0]);
        let bad = exact_section(&[face(line([0.0; 3]), vec![[6.0, 0.0, -5.0]])], Z);
        assert_eq!(bad.not_of_revolution, vec![0]);
    }

    // Reference: geometry of solids touching at a plane square to the axis (no outside
    // reference beyond that): bodies 0 and 1 each have an end face at z = -30, body 0's a
    // disc to r = 10, body 1's to r = 15. Inside the union stays r ∈ [0, 10] (both bodies:
    // a contact); r ∈ [10, 15] is body 1's shoulder. A face of body 1 split in two along its
    // seam gives its piece twice, kept once.
    #[test]
    fn touching_bodies_leave_only_the_outside() {
        let disc = |i: usize, body: usize, r: f64| ExactFace {
            face_index: i,
            surface: ExactSurface::Plane {
                origin: [0.0, 0.0, -30.0],
                normal: [0.0, 0.0, 1.0],
            },
            vertices: vec![[r, 0.0, -30.0]],
            interior: None,
            body,
        };
        let cyl = |i: usize| ExactFace {
            face_index: i,
            surface: ExactSurface::Cylinder {
                origin: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                radius: 15.0,
            },
            vertices: vec![[15.0, 0.0, -30.0], [15.0, 0.0, -60.0]],
            interior: None,
            body: 1,
        };
        let sec = exact_section(&[disc(0, 0, 10.0), disc(1, 1, 15.0), cyl(2), cyl(3)], Z);
        let lines: Vec<(usize, Zr, Zr)> = sec
            .pieces
            .iter()
            .map(|p| match p.shape {
                SectionShape::Line { a, b } => (p.face_index, a, b),
                SectionShape::Arc { .. } => panic!("lines only"),
            })
            .collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines
            .iter()
            .any(|&(f, a, b)| f == 1 && a == Zr::new(-30.0, 10.0) && b == Zr::new(-30.0, 15.0)));
        assert!(lines.iter().any(|&(f, ..)| f == 2));
        assert_eq!(
            sec.contacts,
            vec![SectionShape::Line {
                a: Zr::new(-30.0, 0.0),
                b: Zr::new(-30.0, 10.0)
            }]
        );
    }
}
