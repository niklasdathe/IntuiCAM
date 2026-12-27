//! STEP (ISO 10303-21 exchange structure, ISO 10303-42 geometry and topology) through
//! the solidcore kernel: `solidcore-step` reads the solids into B-rep records, the
//! kernel makes the pcurves a file leaves out, and `solidcore-tess` meshes each record.

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3, SurfaceMesh};
use serde::{Deserialize, Serialize};
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::pcurve::{exact_pcurves, pcurves_within, EdgeUse, TrimFace, Trims};
use solidcore_ops::probe::SurfaceEvaluator;
pub use solidcore_record::brep::Brep;
use solidcore_record::brep::{Curve2, Frame, Loop, Surface};
use solidcore_step::p21;
use solidcore_step::topology::read_solids_with;
use solidcore_tess::MeshTolerance;

use crate::ImportError;
use intuicam_tooling::StatedMaterial;

/// How finely bodies are meshed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StepOptions {
    /// Largest distance (mm) of a facet from the surface it stands for.
    pub chord: f64,
}

impl Default for StepOptions {
    /// 2 µm: below the 1 µm resolution of a CNC axis on the diameter (an inscribed
    /// facet on a Ø20 cylinder then lies at most 0.002 mm under it).
    fn default() -> Self {
        Self { chord: 0.002 }
    }
}

/// Analytic B-rep face descriptor extracted directly from STEP geometry before tessellation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnalyticFace {
    /// Planar face (`PLANE`).
    Plane {
        face_index: usize,
        origin: [f64; 3],
        normal: [f64; 3],
        /// Positions of the `VERTEX_POINT`s on the face's boundary loops (world frame).
        #[serde(default)]
        vertices: Vec<[f64; 3]>,
    },
    /// Cylindrical face (`CYLINDRICAL_SURFACE`).
    Cylinder {
        face_index: usize,
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
        axial_range: [f64; 2],
        /// Positions of the `VERTEX_POINT`s on the face's boundary loops (world frame).
        #[serde(default)]
        vertices: Vec<[f64; 3]>,
    },
    /// Conical face (`CONICAL_SURFACE`).
    Cone {
        face_index: usize,
        origin: [f64; 3],
        axis: [f64; 3],
        radius_at_origin: f64,
        half_angle_rad: f64,
        axial_range: [f64; 2],
        /// Positions of the `VERTEX_POINT`s on the face's boundary loops (world frame).
        #[serde(default)]
        vertices: Vec<[f64; 3]>,
    },
    /// Spherical face (`SPHERICAL_SURFACE` / ball patch).
    Sphere {
        face_index: usize,
        center: [f64; 3],
        radius: f64,
        /// Positions of the `VERTEX_POINT`s on the face's boundary loops (world frame).
        #[serde(default)]
        vertices: Vec<[f64; 3]>,
        /// A point inside the face's boundary, on the face or a mesh chord off it (world frame).
        #[serde(default)]
        interior: Option<[f64; 3]>,
    },
    /// Toroidal face (`TOROIDAL_SURFACE`).
    Torus {
        face_index: usize,
        center: [f64; 3],
        axis: [f64; 3],
        major_radius: f64,
        minor_radius: f64,
        /// Positions of the `VERTEX_POINT`s on the face's boundary loops (world frame).
        #[serde(default)]
        vertices: Vec<[f64; 3]>,
        /// A point inside the face's boundary, on the face or a mesh chord off it (world frame).
        #[serde(default)]
        interior: Option<[f64; 3]>,
    },
    /// Surface of revolution (`SURFACE_OF_REVOLUTION`) whose swept curve is a line,
    /// polyline or (rational) B-spline, kept as that curve (world frame).
    Revolution {
        face_index: usize,
        /// A point on the axis of revolution.
        origin: [f64; 3],
        /// Unit axis.
        axis: [f64; 3],
        /// The swept curve over the span the face uses.
        generatrix: intuicam_geom::exact::Generatrix,
        /// Positions of the `VERTEX_POINT`s on the face's boundary loops (world frame).
        #[serde(default)]
        vertices: Vec<[f64; 3]>,
    },
    /// Non-analytic / freeform surface (`B_SPLINE_SURFACE`, blend, sweep, a revolution of
    /// another curve).
    Freeform {
        face_index: usize,
        surface_kind: String,
    },
}

/// One body read from a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// The body's or its product's name.
    pub name: String,
    /// The STEP entity id of the solid item it was read from (`MANIFOLD_SOLID_BREP`, ...);
    /// the bodies placed from one item share it. 0 for a body not read from STEP.
    #[serde(default)]
    pub item: u64,
    /// Triangle mesh in the file's world frame, in millimetres: the placements of the
    /// product structure (ISO 10303-44 assembly occurrences, ISO 10303-43 mapped items)
    /// are applied, and a body used `n` times is `n` bodies.
    pub mesh: TriMesh,
    /// Exact analytic faces from the STEP B-rep before tessellation.
    #[serde(default)]
    pub analytic_faces: Vec<AnalyticFace>,
    /// `false` for a sheet (open shells only).
    pub solid: bool,
    /// Faces the mesher left out, with why.
    pub left_out_faces: Vec<String>,
    /// What the reader repaired or noted.
    pub notes: Vec<String>,
}

/// The bodies of a file and the solids that could not be read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepModel {
    /// Bodies read and meshed.
    pub bodies: Vec<Body>,
    /// Solid items that could not be read or meshed, with why.
    pub failures: Vec<String>,
    /// ISO 286 classes on the file's sizes ([`crate::pmi`]).
    pub callouts: Vec<crate::pmi::ToleranceCallout>,
    /// The geometrical tolerances and datums of its semantic PMI.
    pub gdt: crate::pmi::GeometricSpecification,
    /// The materials the file states for its parts, each once.
    pub materials: Vec<StatedMaterial>,
}

/// The kernel's own pcurves for edge uses the file gives none of (SMLib's trims, through
/// `solidcore-ops`); where the kernel has no exact one (a NURBS edge on a spline face) a
/// fitted one ([`fit_pcurve`]).
pub struct KernelTrims;

impl Trims for KernelTrims {
    fn trims(&self, face: &TrimFace<'_>) -> Result<Vec<Vec<Curve2>>, String> {
        let mut loops = Vec::with_capacity(face.loops.len());
        for l in &face.loops {
            let mut uses = Vec::with_capacity(l.len());
            for u in l {
                let e = face
                    .edges
                    .get(u.edge as usize)
                    .ok_or_else(|| format!("edge {} out of range", u.edge))?;
                uses.push(EdgeUse {
                    edge: u.edge,
                    curve: e.nurbs.unwrap_or(e.curve),
                    interval: e.interval,
                    forward: u.forward,
                    tolerance: e.tolerance,
                    given: u.pcurve.as_ref(),
                });
            }
            loops.push(uses);
        }
        let surface = face.nurbs.unwrap_or(face.surface);
        let whole = match pcurves_within(surface, &loops, face.tolerance, Some(face.domain)) {
            Ok(p) => return Ok(p),
            Err(e) => e.to_string(),
        };
        // the kernel's own trims, as SolidCraft imports; a fitted polyline costs far more, as
        // the reader proves its distance from the edge span by span
        if let Ok(p) = solidcore_ops::pcurve::KernelTrims.trims(face) {
            if on_their_edges(&p, &loops) {
                return Ok(p);
            }
        }
        // the exact ones where there are, fitted ones for the rest
        let exact = exact_pcurves(surface, &loops, face.tolerance, Some(face.domain))
            .map_err(|e| format!("{whole}; exact pcurves: {e}"))?;
        let eval = SurfaceEvaluator::new(surface)
            .ok_or_else(|| format!("{whole}; surface not evaluable"))?;
        let mut out = Vec::with_capacity(loops.len());
        for (l, ex) in loops.iter().zip(exact) {
            let mut pcs = Vec::with_capacity(l.len());
            for (u, pc) in l.iter().zip(ex) {
                match pc {
                    Some(pc) => pcs.push(pc),
                    None => {
                        let tol = face.tolerance.max(u.tolerance);
                        pcs.push(
                            fit_pcurve(&eval, u.curve, u.interval, tol, face.domain)
                                .map_err(|e| format!("{whole}; fit of edge {}: {e}", u.edge))?,
                        );
                    }
                }
            }
            out.push(pcs);
        }
        Ok(out)
    }
}

/// Whether every pcurve has the parameter interval of its edge, within the 1e-9 the reader
/// allows. The kernel's own trims can end a little off it (2.4e-6 in NIST's FTC 7), and
/// the reader then refuses the face.
fn on_their_edges(pcurves: &[Vec<Curve2>], loops: &[Vec<EdgeUse<'_>>]) -> bool {
    pcurves.len() == loops.len()
        && pcurves.iter().zip(loops).all(|(made, uses)| {
            made.len() == uses.len()
                && made.iter().zip(uses).all(|(c, u)| {
                    let [t0, t1] = u.interval;
                    let slack = 1e-9 * t0.abs().max(t1.abs()).max(1.0);
                    c.interval()
                        .is_some_and(|[a, b]| (a - t0).abs() <= slack && (b - t1).abs() <= slack)
                })
        })
}

/// A pcurve of `curve` on `interval` (in the curve's own parameter and direction) on the
/// surface `eval`: the piecewise-linear (u, v) curve through the projections of points of
/// the edge. A span is halved, on its own, until its midpoint, lifted onto the surface, lies
/// within `tolerance` of the projection of the edge's point there, so that the lifted
/// curve follows the edge's projection at every sample and span midpoint with the edge's
/// own parameter (ISO 10303-42 `pcurve`; Open CASCADE's "same parameter"). The edge's gap
/// to the face, its tolerance there, is held to [`MAX_EDGE_GAP`].
///
/// On a closed (periodic) surface the projections are unwrapped across the seam by the
/// surface's period (its knot range, confirmed by lifting both parameters to the same
/// point), and the curve starts on the turn of the face's `domain`.
///
/// # Errors
///
/// A point that does not project within [`MAX_EDGE_GAP`], or more than
/// [`MAX_SPANS`] spans needed.
pub fn fit_pcurve(
    eval: &SurfaceEvaluator,
    curve: &solidcore_record::brep::Curve,
    interval: [f64; 2],
    tolerance: f64,
    domain: [[f64; 2]; 2],
) -> Result<Curve2, String> {
    let c = ExactCurve::new(curve).map_err(|e| e.to_string())?;
    let [t0, t1] = interval;
    let raw_range = knot_range(eval);
    let max_gap = MAX_EDGE_GAP.max(tolerance);
    let periods = periods(eval, tolerance);
    let gap = edge_gap(eval, &c, interval, tolerance, max_gap, raw_range, &periods)?;
    let mut fit_tol = tolerance.max(1.5 * gap);
    // Gauss-Newton stays inside a spline's range only along a direction that does not close
    let range = raw_range.map(|mut r| {
        for d in 0..2 {
            if periods[d].is_some() {
                r[d] = [f64::NEG_INFINITY, f64::INFINITY];
            }
        }
        r
    });
    let lift = |uv: [f64; 2]| eval_wrapped(eval, uv, raw_range, &periods).map(|(p, _, _)| p);
    let mut ts = seeds(curve, interval);
    let mut uvs = follow(eval, &c, &ts, fit_tol, max_gap, raw_range, &periods)?;
    for (&t, uv) in ts.iter().zip(&uvs) {
        if let (Some(p), Some(q)) = (c.point(t).map(<[f64; 3]>::from), lift(*uv)) {
            fit_tol = fit_tol.max(1.5 * dist3(p, q));
        }
    }
    unwrap(&mut uvs, &periods, domain);
    // the edge's point at `t`, projected from `from`: its parameters, if within the gap
    let on = |t: f64, from: [f64; 2]| -> Option<[f64; 2]> {
        let p: [f64; 3] = c.point(t)?.into();
        let best = |cand: [f64; 2]| lift(cand).map(|q| (cand, dist3(p, q)));
        let newton_cand = newton(eval, p, from, range, raw_range, &periods).and_then(best);
        if let Some((uv, d)) = newton_cand {
            if d <= fit_tol {
                return Some(uv);
            }
        }
        let proj_cand = eval
            .project(p, fit_tol)
            .or_else(|| eval.project(p, max_gap))
            .and_then(|rough| {
                let rough = unwrap_near(rough, from, &periods);
                newton(eval, p, rough, range, raw_range, &periods)
                    .and_then(best)
                    .or_else(|| best(rough))
            });
        match (newton_cand, proj_cand) {
            (Some((u1, d1)), Some((u2, d2))) => {
                let (uv, d) = if d2 < d1 { (u2, d2) } else { (u1, d1) };
                (d <= max_gap).then_some(uv)
            }
            (Some((uv, d)), None) | (None, Some((uv, d))) => (d <= max_gap).then_some(uv),
            (None, None) => None,
        }
    };
    // a span fits when the pcurve lies within the tolerance of the edge's projection at its
    // quarter points and middle (a middle alone passes an S-shaped miss)
    let at =
        |a: f64, i: usize, ts: &[f64], uvs: &[[f64; 2]]| -> Result<(f64, [f64; 2], bool), String> {
            let t = ts[i] + a * (ts[i + 1] - ts[i]);
            let lin = [
                uvs[i][0] + a * (uvs[i + 1][0] - uvs[i][0]),
                uvs[i][1] + a * (uvs[i + 1][1] - uvs[i][1]),
            ];
            let uv = on(t, lin).ok_or_else(|| {
                format!("the edge at {t} lies more than {max_gap} mm off the face")
            })?;
            let fits =
                matches!((lift(lin), lift(uv)), (Some(m), Some(q)) if dist3(m, q) <= fit_tol);
            Ok((t, uv, fits))
        };
    let mut i = 0;
    while i + 1 < ts.len() {
        let (tm, uv, mid_fits) = at(0.5, i, &ts, &uvs)?;
        if mid_fits && at(0.25, i, &ts, &uvs)?.2 && at(0.75, i, &ts, &uvs)?.2 {
            i += 1;
            continue;
        }
        if ts.len() > MAX_SPANS || !(tm > ts[i] && tm < ts[i + 1]) {
            return Err(format!("no fit within {MAX_SPANS} spans"));
        }
        ts.insert(i + 1, tm);
        uvs.insert(i + 1, uv);
    }
    // degree 1: each knot once inside, twice at the ends
    let mut knots = Vec::with_capacity(ts.len() + 2);
    knots.push(t0);
    knots.extend_from_slice(&ts);
    knots.push(t1);
    Ok(Curve2::Spline { knots, points: uvs })
}

/// The parameters a fit starts from: 16 spans, and for a spline edge four in each of its
/// knot spans, so that a curve that winds (a helix of a thread) is not sampled below its
/// own turns. Exact `[t0, t1]` endpoints are always preserved regardless of IEEE 754 rounding.
fn seeds(curve: &solidcore_record::brep::Curve, [t0, t1]: [f64; 2]) -> Vec<f64> {
    use solidcore_record::brep::Curve;
    if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
        return vec![t0, t1];
    }
    let eps = 1e-12 * (t1 - t0);
    let mut interior: Vec<f64> = (1..16)
        .map(|i| t0 + (t1 - t0) * f64::from(i) / 16.0)
        .collect();
    if let Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. } = curve {
        for w in knots.windows(2) {
            let (a, b) = (w[0].max(t0), w[1].min(t1));
            if b > a {
                interior.extend((0..4).map(|k| a + (b - a) * f64::from(k) / 4.0));
            }
        }
    }
    interior.retain(|&t| t > t0 + eps && t < t1 - eps);
    interior.sort_by(f64::total_cmp);
    interior.dedup_by(|a, b| (*a - *b).abs() <= eps);
    let mut ts = Vec::with_capacity(interior.len() + 2);
    ts.push(t0);
    ts.extend(interior);
    ts.push(t1);
    ts
}

/// Most spans of a fitted pcurve.
pub const MAX_SPANS: usize = 1 << 16;

/// Largest gap an edge use may leave to its face (mm) before `solidcore-step`'s own
/// `raise_edges` check measures the lifted pcurve and covers the edge's tolerance (up to
/// `MAX_TOLERANCE` = 1.0 mm with `SURFACE_GAP_MARGIN` = 3.0, i.e. 1/3 mm). Writers
/// approximate a B-spline edge separately from its spline face so the two can drift past
/// 0.01 mm; `fit_pcurve` still fits tight edges to `tolerance.max(1.5 * gap)`.
pub const MAX_EDGE_GAP: f64 = 1.0 / solidcore_ops::pcurve::SURFACE_GAP_MARGIN;

/// Largest distance (mm) of 65 points of the edge from the face, by projection.
///
/// # Errors
///
/// A point that does not project within `max_accept`.
fn edge_gap(
    eval: &SurfaceEvaluator,
    c: &ExactCurve,
    [t0, t1]: [f64; 2],
    tight_accept: f64,
    max_accept: f64,
    raw_range: Option<[[f64; 2]; 2]>,
    periods: &[Option<f64>; 2],
) -> Result<f64, String> {
    let ts: Vec<f64> = (0..=64)
        .map(|i| match i {
            0 => t0,
            64 => t1,
            _ => t0 + (t1 - t0) * f64::from(i) / 64.0,
        })
        .collect();
    let uvs = follow(eval, c, &ts, tight_accept, max_accept, raw_range, periods)?;
    let mut gap: f64 = 0.0;
    for (&t, uv) in ts.iter().zip(uvs) {
        if let (Some(p), Some((q, _, _))) = (
            c.point(t).map(<[f64; 3]>::from),
            eval_wrapped(eval, uv, raw_range, periods),
        ) {
            gap = gap.max(dist3(p, q));
        }
    }
    Ok(gap)
}

/// The face parameters of the edge's points at `ts`, each within `max_accept` (mm) of its
/// point. The edge is followed: each point is projected from the parameters of the one
/// before it (Gauss–Newton on the squared distance), and only where that does not reach the
/// face from the kernel's search over the whole surface (preferring `tight_accept` first). A
/// surface that winds back on itself (a helical scroll, a thread) has a nearer-looking start
/// on the wrong turn; following the edge stays on its own.
///
/// # Errors
///
/// A point that does not project within `max_accept`.
fn follow(
    eval: &SurfaceEvaluator,
    c: &ExactCurve,
    ts: &[f64],
    tight_accept: f64,
    max_accept: f64,
    raw_range: Option<[[f64; 2]; 2]>,
    periods: &[Option<f64>; 2],
) -> Result<Vec<[f64; 2]>, String> {
    let range = raw_range.map(|mut r| {
        for d in 0..2 {
            if periods[d].is_some() {
                r[d] = [f64::NEG_INFINITY, f64::INFINITY];
            }
        }
        r
    });
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(ts.len());
    for &t in ts {
        let p = c
            .point(t)
            .map(<[f64; 3]>::from)
            .ok_or("no point on the edge")?;
        let near = out
            .last()
            .and_then(|&h| newton(eval, p, h, range, raw_range, periods))
            .and_then(|uv| {
                eval_wrapped(eval, uv, raw_range, periods).map(|(q, _, _)| (uv, dist3(p, q)))
            });
        let uv = match near {
            Some((uv, d)) if d <= tight_accept => uv,
            other => {
                let proj = eval
                    .project(p, tight_accept)
                    .or_else(|| eval.project(p, max_accept))
                    .and_then(|rough| {
                        let rough = match out.last() {
                            Some(&prev) => unwrap_near(rough, prev, periods),
                            None => rough,
                        };
                        newton(eval, p, rough, range, raw_range, periods)
                            .and_then(|uv| {
                                eval_wrapped(eval, uv, raw_range, periods)
                                    .map(|(q, _, _)| (uv, dist3(p, q)))
                            })
                            .or_else(|| {
                                eval_wrapped(eval, rough, raw_range, periods)
                                    .map(|(q, _, _)| (rough, dist3(p, q)))
                            })
                    });
                match (other, proj) {
                    (Some((u1, d1)), Some((u2, d2))) if d1 <= max_accept || d2 <= max_accept => {
                        if d2 < d1 {
                            u2
                        } else {
                            u1
                        }
                    }
                    (Some((uv, d)), None) | (None, Some((uv, d))) if d <= max_accept => uv,
                    _ => {
                        return Err(format!(
                            "{p:?} does not lie within {max_accept} mm of the face"
                        ));
                    }
                }
            }
        };
        out.push(uv);
    }
    Ok(out)
}

/// Evaluates `eval.derivs` after wrapping any periodic direction back into `raw_range`.
fn eval_wrapped(
    eval: &SurfaceEvaluator,
    mut uv: [f64; 2],
    raw_range: Option<[[f64; 2]; 2]>,
    periods: &[Option<f64>; 2],
) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    if let Some(rr) = raw_range {
        for d in 0..2 {
            if let Some(p) = periods[d] {
                let [lo, hi] = rr[d];
                if p > 0.0 && (uv[d] < lo || uv[d] > hi) {
                    uv[d] -= ((uv[d] - lo) / p).floor() * p;
                    uv[d] = uv[d].clamp(lo, hi);
                }
            }
        }
    }
    eval.derivs(uv[0], uv[1])
}

/// Shifts periodic coordinates of `uv` by whole periods to lie nearest `near`.
fn unwrap_near(mut uv: [f64; 2], near: [f64; 2], periods: &[Option<f64>; 2]) -> [f64; 2] {
    for d in 0..2 {
        if let Some(p) = periods[d] {
            uv[d] -= ((uv[d] - near[d]) / p).round() * p;
        }
    }
    uv
}

/// A spline surface's parameter range along u and v (inside its end knots), else `None`.
fn knot_range(eval: &SurfaceEvaluator) -> Option<[[f64; 2]; 2]> {
    let n = eval.net()?;
    let r = |d: usize| -> Option<[f64; 2]> {
        let k = &n.knots[d];
        Some([
            *k.get(n.degree[d])?,
            *k.get(k.len().checked_sub(n.degree[d] + 1)?)?,
        ])
    };
    Some([r(0)?, r(1)?])
}

/// The parameters of the surface point nearest `p`, by Gauss–Newton with backtracking from
/// `start`, kept in `range` when bounded. Handles singular derivatives (such as sphere
/// poles) without discarding the current iterate.
fn newton(
    eval: &SurfaceEvaluator,
    p: [f64; 3],
    start: [f64; 2],
    range: Option<[[f64; 2]; 2]>,
    raw_range: Option<[[f64; 2]; 2]>,
    periods: &[Option<f64>; 2],
) -> Option<[f64; 2]> {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let dist2 = |a: [f64; 3], b: [f64; 3]| {
        (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
    };
    let clamp_uv = |mut uv: [f64; 2]| {
        if let Some(rg) = range {
            for k in 0..2 {
                uv[k] = uv[k].clamp(rg[k][0], rg[k][1]);
            }
        }
        uv
    };
    let mut uv = clamp_uv(start);
    for _ in 0..24 {
        let (q, su, sv) = eval_wrapped(eval, uv, raw_range, periods)?;
        let cur_d2 = dist2(q, p);
        let r = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let (a, b, d) = (dot(su, su), dot(su, sv), dot(sv, sv));
        let det = a * d - b * b;
        let (gu, gv) = (dot(r, su), dot(r, sv));
        let (du, dv) = if det.is_finite() && det > 1e-14 * (a * d) && det > 1e-300 {
            (-(d * gu - b * gv) / det, -(a * gv - b * gu) / det)
        } else if a > 1e-300 && a >= d {
            (-gu / a, 0.0)
        } else if d > 1e-300 {
            (0.0, -gv / d)
        } else {
            break;
        };
        if !(du.is_finite() && dv.is_finite()) {
            break;
        }
        let mut scale = 1.0;
        let mut accepted = None;
        for _ in 0..8 {
            let cand = clamp_uv([uv[0] + scale * du, uv[1] + scale * dv]);
            if cand[0].is_finite() && cand[1].is_finite() {
                if let Some((cq, _, _)) = eval_wrapped(eval, cand, raw_range, periods) {
                    if dist2(cq, p) < cur_d2 {
                        accepted = Some(cand);
                        break;
                    }
                }
            }
            scale *= 0.5;
        }
        let Some(next) = accepted else {
            break;
        };
        let step_u = next[0] - uv[0];
        let step_v = next[1] - uv[1];
        uv = next;
        // a step below a nanometre along the surface
        if (step_u * step_u * a + step_v * step_v * d + 2.0 * step_u * step_v * b).abs() < 1e-18 {
            break;
        }
    }
    Some(uv)
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The surface's periods along u and v: its knot range where lifting a parameter and the
/// parameter shifted by it give the same point (checked at three places), else `None`.
fn periods(eval: &SurfaceEvaluator, tolerance: f64) -> [Option<f64>; 2] {
    let Some(net) = eval.net() else {
        return [None, None];
    };
    let range = |d: usize| -> Option<[f64; 2]> {
        let k = &net.knots[d];
        let p = net.degree[d];
        Some([*k.get(p)?, *k.get(k.len().checked_sub(p + 1)?)?])
    };
    let (Some(ru), Some(rv)) = (range(0), range(1)) else {
        return [None, None];
    };
    let close = |a: Option<[f64; 3]>, b: Option<[f64; 3]>| match (a, b) {
        (Some(a), Some(b)) => {
            (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt() <= tolerance
        }
        _ => false,
    };
    let lift = |u: f64, v: f64| eval.derivs(u, v).map(|(p, _, _)| p);
    let mut out = [None, None];
    for (d, r) in [ru, rv].into_iter().enumerate() {
        let period = r[1] - r[0];
        if period <= 0.0 {
            continue;
        }
        let other = if d == 0 { rv } else { ru };
        let periodic = [0.2, 0.5, 0.8].iter().all(|f| {
            let w = other[0] + f * (other[1] - other[0]);
            if d == 0 {
                close(lift(r[0], w), lift(r[1], w))
            } else {
                close(lift(w, r[0]), lift(w, r[1]))
            }
        });
        if periodic {
            out[d] = Some(period);
        }
    }
    out
}

/// Shifts parameters by whole periods so that consecutive ones are within half a period,
/// starting on the turn of `domain`.
fn unwrap(uvs: &mut [[f64; 2]], periods: &[Option<f64>; 2], domain: [[f64; 2]; 2]) {
    for d in 0..2 {
        let Some(p) = periods[d] else { continue };
        if let Some(first) = uvs.first_mut() {
            let lo = domain[d][0];
            first[d] -= ((first[d] - lo) / p).floor() * p;
            // keep it in the domain's turn when the domain reaches past one period
            if first[d] > domain[d][1] && first[d] - p >= lo - p * 1e-9 {
                first[d] -= p;
            }
        }
        for i in 1..uvs.len() {
            let prev = uvs[i - 1][d];
            uvs[i][d] -= ((uvs[i][d] - prev) / p).round() * p;
        }
    }
}

/// Why the text is no STEP file, as something to act on, with the reader's own words after it.
/// A whole file closes with `END-ISO-10303-21;` (ISO 10303-21 §5).
fn unparsed(e: &p21::Error, text: &str) -> ImportError {
    let whole = text.trim_end().ends_with("END-ISO-10303-21;");
    ImportError::Parse(match e {
        p21::Error::Syntax { line, .. } if whole => {
            format!("the file is damaged at line {line}; export it again ({e})")
        }
        p21::Error::Syntax { line, .. } => format!(
            "the file is incomplete, it breaks off at line {line}; copy or export it again ({e})"
        ),
        p21::Error::NotStep => "this is no STEP file, it does not begin with ISO-10303-21".into(),
        p21::Error::MissingEnd => {
            "the file is incomplete, its end is missing; copy or export it again".into()
        }
        _ => format!("the file is too large ({e})"),
    })
}

/// Why no solid came out of a file that parses.
fn no_solid(failures: &[String]) -> String {
    if failures.is_empty() {
        return "the file holds no solid; export the part as a solid, not as surfaces, lines or a \
                drawing"
            .into();
    }
    let detail = failures.join("; ");
    format!(
        "the solid in the file has a form this program does not know; export it again as STEP \
         AP214 or AP242, or as STL ({detail})"
    )
}

/// Reads every solid of a STEP file's text and meshes it.
///
/// # Errors
///
/// [`ImportError::Parse`] when the text is not an ISO 10303-21 exchange structure,
/// [`ImportError::NoBody`] when no body could be read.
pub fn read_step(text: &str, options: &StepOptions) -> Result<StepModel, ImportError> {
    let mut ex = tracing::info_span!("step.parse")
        .in_scope(|| p21::parse(text))
        .map_err(|e| unparsed(&e, text))?;
    crate::closed_faces::close_tori(&mut ex);
    let brep_span = tracing::info_span!("step.brep").entered();
    let read = read_solids_with(&ex, &KernelTrims);
    let mut failures: Vec<String> = read
        .failures
        .iter()
        .map(|f| format!("#{}: {}", f.item, f.message))
        .collect();
    let placements = placements(&ex, &mut failures);
    let mut callouts = crate::pmi::tolerance_callouts(&ex);
    let mut gdt = crate::pmi::geometric_specification(&ex);
    let mut wanted: Vec<u64> = callouts
        .iter()
        .flat_map(|c| &c.faces)
        .chain(gdt.tolerances.iter().flat_map(|t| &t.faces))
        .chain(gdt.datums.iter().flat_map(|d| &d.faces))
        .copied()
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    // per body: the STEP face ids found in its B-rep, with every local face index that
    // matches
    let mut links: Vec<Vec<(u64, Vec<usize>)>> = Vec::new();
    let mut bodies = Vec::new();
    drop(brep_span);
    for s in read.solids {
        let size = body_size(&s.brep);
        let tess_span = tracing::info_span!("step.tessellate").entered();
        let mesh = solidcore_tess::plan(&s.brep, &MeshTolerance::chord(options.chord), size)
            .map_err(|e| e.to_string())
            .and_then(|(plan, stats)| {
                plan.welded()
                    .map(|(w, refused)| (w, refused, stats))
                    .map_err(|e| e.to_string())
            });
        drop(tess_span);
        match mesh {
            Ok((welded, mut refused, stats)) => {
                // faces the planner left out whole (no triangles) or only filled leniently
                // are holes or defects in the body, as much as those the evaluation refused
                refused.extend(stats.unmeshed);
                refused.extend(stats.lenient);
                let mut m = TriMesh::new();
                m.positions = welded
                    .positions
                    .iter()
                    .map(|p| DVec3::new(p.x, p.y, p.z))
                    .collect();
                m.triangles = welded.triangles;
                let found = link_faces(&ex, &s.brep, &wanted, length_factor(&ex, s.item));
                let mut analytic_faces =
                    tracing::info_span!("step.faces").in_scope(|| extract_analytic_faces(&s.brep));
                inner_points_from_mesh(&mut analytic_faces, &m, &welded.tri_face);
                let body = Body {
                    name: s.name,
                    item: s.item,
                    mesh: m,
                    analytic_faces,
                    solid: !s.sheet,
                    left_out_faces: refused
                        .iter()
                        .map(|r| format!("face {}: {}", r.face, r.reason))
                        .collect(),
                    notes: s.notes,
                };
                match placements.get(&s.item) {
                    Some(list) => {
                        for t in list {
                            bodies.push(placed(&body, t));
                            links.push(found.clone());
                        }
                    }
                    None => {
                        bodies.push(body);
                        links.push(found);
                    }
                }
            }
            Err(e) => failures.push(format!("#{} {}: not meshed: {e}", s.item, s.name)),
        }
    }
    // parts given as triangles (AP242 tessellated geometry): a mesh without exact faces
    for (t, skipped) in crate::tessellated::tessellated_solids(&ex) {
        if t.triangles.is_empty() {
            failures.push(format!(
                "#{} {}: tessellated solid without triangles",
                t.item, t.name
            ));
            continue;
        }
        let mut m = TriMesh::new();
        m.positions = t
            .points
            .iter()
            .map(|p| DVec3::new(p[0], p[1], p[2]))
            .collect();
        m.triangles = t.triangles;
        let mut notes = vec![format!(
            "#{}: tessellated geometry (no exact faces; sections from the triangles)",
            t.item
        )];
        if skipped > 0 {
            notes.push(format!(
                "#{}: {skipped} items that are not triangulated faces left out",
                t.item
            ));
        }
        let body = Body {
            name: t.name,
            item: t.item,
            mesh: m,
            analytic_faces: Vec::new(),
            solid: true,
            left_out_faces: Vec::new(),
            notes,
        };
        match placements.get(&t.item) {
            Some(list) => {
                for tr in list {
                    bodies.push(placed(&body, tr));
                    links.push(Vec::new());
                }
            }
            None => {
                bodies.push(body);
                links.push(Vec::new());
            }
        }
    }
    if bodies.is_empty() {
        return Err(ImportError::NoBody(no_solid(&failures)));
    }
    // face indices as `exact_faces` numbers them: each body's after the faces of the
    // bodies before it; a face of a body placed twice is linked in both places
    let offsets = face_offsets(&bodies);
    let resolve = |faces: &[u64]| {
        let mut indices: Vec<usize> = Vec::new();
        for (l, off) in links.iter().zip(&offsets) {
            for id in faces {
                let Some((_, hits)) = l.iter().find(|x| x.0 == *id) else {
                    continue;
                };
                // faces with the same vertices (the two halves of a split cylinder) cannot
                // be told apart: they are linked only when the callout names as many such
                // faces as there are, so it names them all
                let alike = faces
                    .iter()
                    .filter(|o| l.iter().any(|x| x.0 == **o && x.1 == *hits))
                    .count();
                if hits.len() == 1 || alike >= hits.len() {
                    for h in hits {
                        if !indices.contains(&(off + h)) {
                            indices.push(off + h);
                        }
                    }
                }
            }
        }
        indices
    };
    for c in &mut callouts {
        c.face_indices = resolve(&c.faces);
    }
    for t in &mut gdt.tolerances {
        t.face_indices = resolve(&t.faces);
    }
    for d in &mut gdt.datums {
        d.face_indices = resolve(&d.faces);
    }
    Ok(StepModel {
        bodies,
        failures,
        callouts,
        gdt,
        materials: stated_materials(&ex),
    })
}

/// The different materials a file states for its parts or solids, by the CAx-IF recommended
/// practices for material identification and density (`solidcore_step::material`). The
/// kernel gives the description of a `DESCRIPTIVE_REPRESENTATION_ITEM` as the name; the item's
/// own name is the identifier, where Open CASCADE writes the grade, so both are kept.
fn stated_materials(ex: &p21::Exchange) -> Vec<StatedMaterial> {
    let texts = |e: &p21::Entity| -> Option<[String; 2]> {
        let p = e.record("DESCRIPTIVE_REPRESENTATION_ITEM")?;
        let text = |i: usize| {
            let t = p.get(i).and_then(p21::Param::as_str).unwrap_or_default();
            t.trim().to_string()
        };
        Some([text(0), text(1)])
    };
    let mut found: Vec<StatedMaterial> = Vec::new();
    for s in solidcore_step::material::read(ex) {
        let mut names: Vec<String> = Vec::new();
        if let Some(name) = s.name {
            let mut ids = ex
                .entities
                .values()
                .filter_map(texts)
                .filter(|[_, description]| *description == name)
                .map(|[id, _]| id)
                .filter(|id| !id.is_empty() && *id != name)
                .collect::<Vec<_>>();
            ids.sort_unstable();
            ids.dedup();
            // one description of two identifiers does not say which is meant
            if ids.len() == 1 {
                names.append(&mut ids);
            }
            names.push(name);
        }
        let stated = StatedMaterial {
            names,
            density: s.density,
        };
        if !found.contains(&stated) {
            found.push(stated);
        }
    }
    found
}

/// The exact B-rep records of every solid of a STEP file's text (named as in the file,
/// each in its own item's frame, millimetres; the product structure's placements are not
/// applied), for machine models that place the parts themselves.
///
/// # Errors
///
/// [`ImportError::Parse`] when the text is not an ISO 10303-21 exchange structure,
/// [`ImportError::NoBody`] when no solid could be read.
pub fn read_step_breps(text: &str) -> Result<Vec<(String, Brep)>, ImportError> {
    let solids = read_step_solids(text)?;
    Ok(solids.into_iter().map(|s| (s.name, s.brep)).collect())
}

/// A solid of a STEP file, in its own item's frame, mm, and where the file has it.
#[derive(Debug, Clone)]
pub struct StepSolid {
    /// Its name in the file.
    pub name: String,
    /// The exact solid.
    pub brep: Brep,
    /// Where the product structure places it, once per occurrence; as it is when the file
    /// has no assembly.
    pub at: Vec<DMat4>,
}

/// [`read_step_breps`] with the places of the solids in the file's assembly.
///
/// # Errors
///
/// As [`read_step_breps`], or when the product structure cannot be followed.
pub fn read_step_solids(text: &str) -> Result<Vec<StepSolid>, ImportError> {
    let mut ex = p21::parse(text).map_err(|e| unparsed(&e, text))?;
    crate::closed_faces::close_tori(&mut ex);
    let read = read_solids_with(&ex, &KernelTrims);
    if read.solids.is_empty() {
        let failures = read.failures.iter();
        let failures: Vec<_> = failures
            .map(|f| format!("#{}: {}", f.item, f.message))
            .collect();
        return Err(ImportError::NoBody(no_solid(&failures)));
    }
    let mut lost = Vec::new();
    let placements = placements(&ex, &mut lost);
    if !lost.is_empty() {
        return Err(ImportError::Parse(lost.join("; ")));
    }
    let solids = read.solids.into_iter();
    Ok(solids
        .map(|s| StepSolid {
            // glam's columns are the images of the axes, i.e. the rows here
            at: placements.get(&s.item).map_or_else(
                || vec![DMat4::IDENTITY],
                |p| p.iter().map(DMat4::from_cols_array_2d).collect(),
            ),
            name: s.name,
            brep: s.brep,
        })
        .collect())
}

/// The welded triangle mesh of a B-rep record, its chords at most `chord` mm off the
/// surfaces (`solidcore-tess`), as [`read_step`] meshes the solids it reads.
///
/// # Errors
///
/// The mesher's reason when the record cannot be meshed whole.
pub fn mesh_brep(brep: &Brep, chord: f64) -> Result<TriMesh, String> {
    let size = body_size(brep);
    let (plan, stats) = solidcore_tess::plan(brep, &MeshTolerance::chord(chord), size)
        .map_err(|e| e.to_string())?;
    let (welded, mut refused) = plan.welded().map_err(|e| e.to_string())?;
    refused.extend(stats.unmeshed);
    refused.extend(stats.lenient);
    if !refused.is_empty() {
        return Err(refused
            .iter()
            .map(|r| format!("face {}: {}", r.face, r.reason))
            .collect::<Vec<_>>()
            .join("; "));
    }
    let mut m = TriMesh::new();
    m.positions = welded
        .positions
        .iter()
        .map(|p| DVec3::new(p.x, p.y, p.z))
        .collect();
    m.triangles = welded.triangles;
    Ok(m)
}

/// What a 3D view shows of the B-reps of one part: points on their exact surfaces with the
/// exact normals, the triangles between them at most `chord` mm off, and the edges to be
/// drawn (`solidcore-tess`). For distances use [`mesh_brep`], whose faces share vertices.
///
/// # Errors
///
/// The mesher's reason when a B-rep cannot be shown whole.
pub fn surface_of(breps: &[Brep], chord: f64) -> Result<SurfaceMesh, String> {
    let mut out = SurfaceMesh::default();
    for brep in breps {
        let (plan, stats) =
            solidcore_tess::plan(brep, &MeshTolerance::display(chord), body_size(brep))
                .map_err(|e| e.to_string())?;
        let (mesh, mut refused) = plan.evaluate();
        refused.extend(stats.unmeshed);
        if let Some(r) = refused.first() {
            return Err(format!("face {}: {}", r.face, r.reason));
        }
        let first = u32::try_from(out.positions.len()).map_err(|e| e.to_string())?;
        out.positions
            .extend(mesh.positions.iter().map(|p| DVec3::new(p.x, p.y, p.z)));
        out.normals
            .extend(mesh.normals.iter().map(|n| DVec3::new(n.x, n.y, n.z)));
        out.triangles
            .extend(mesh.triangles.iter().map(|t| t.map(|i| first + i)));
        out.edges.extend(
            (0..mesh.edges.len())
                .filter(|&i| mesh.shaded_edge_visible(i))
                .map(|i| {
                    mesh.edges[i]
                        .iter()
                        .map(|p| DVec3::new(p.x, p.y, p.z))
                        .collect()
                }),
        );
    }
    Ok(out)
}

/// Largest distance (file units) between a STEP vertex and the B-rep's for the faces to
/// be the same: the 12 digits STEP writers print, with some room.
const LINK_TOL: f64 = 1e-7;

/// Which B-rep faces each `ADVANCED_FACE` in `wanted` may be, as `(entity id,
/// face_indices)`; faces with no partner are left out.
///
/// The solidcore reader does not keep the source entity id per B-rep face, so the face is
/// found by geometry: the `VERTEX_POINT`s on its boundary loops must be the same point set
/// as a face's of the B-rep (within [`LINK_TOL`]) and, for a `CYLINDRICAL_SURFACE`, the
/// radius must be the same. A face bounded by whole circles, such as a cylinder without a
/// seam, gets a seam and more vertices from the reader; where no face has the same points,
/// one that has them all and else only points the file does not know is the partner (#647).
/// More than one partner is possible: the two halves of a
/// cylinder split along two seams have the same four vertices.
///
/// `scale` is the solid's length unit in mm ([`length_factor`]): the reader gives the
/// B-rep in mm, the STEP vertices are in the file's unit.
fn link_faces(
    ex: &p21::Exchange,
    brep: &Brep,
    wanted: &[u64],
    scale: f64,
) -> Vec<(u64, Vec<usize>)> {
    let tol = LINK_TOL * scale.max(1.0);
    let near = |a: &[f64; 3], b: &[f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= tol);
    let same = |a: &[[f64; 3]], b: &[[f64; 3]]| {
        !a.is_empty()
            && a.iter().all(|p| b.iter().any(|q| near(p, q)))
            && b.iter().all(|q| a.iter().any(|p| near(p, q)))
    };
    // every vertex of the file, collected when a face needs it
    let mut known: Option<Vec<[f64; 3]>> = None;
    let mut out = Vec::new();
    for &id in wanted {
        if out.iter().any(|l: &(u64, Vec<usize>)| l.0 == id) {
            continue;
        }
        let (pts, radius) = crate::pmi::face_vertices(ex, id);
        let pts: Vec<[f64; 3]> = pts.iter().map(|p| p.map(|v| v * scale)).collect();
        let radius = radius.map(|r| r * scale);
        let faces_with = |fits: &dyn Fn(&[[f64; 3]]) -> bool| -> Vec<usize> {
            brep.faces
                .iter()
                .enumerate()
                .filter(|(_, f)| {
                    let radius_ok = match (radius, &f.surface) {
                        (Some(r), Surface::Cylinder { radius, .. }) => {
                            (r - radius).abs() <= LINK_TOL
                        }
                        (Some(_), _) => false,
                        _ => true,
                    };
                    radius_ok && fits(&face_vertex_points(brep, f))
                })
                .map(|(i, _)| i)
                .collect()
        };
        let mut hits = faces_with(&|q| same(&pts, q));
        if hits.is_empty() && !pts.is_empty() {
            let known = known.get_or_insert_with(|| {
                let points = crate::pmi::vertex_points(ex).into_iter();
                points.map(|p| p.map(|v| v * scale)).collect()
            });
            hits = faces_with(&|q| {
                pts.iter().all(|p| q.iter().any(|x| near(p, x)))
                    && q.iter().all(|x| {
                        pts.iter().any(|p| near(p, x)) || !known.iter().any(|k| near(k, x))
                    })
            });
        }
        if !hits.is_empty() {
            out.push((id, hits));
        }
    }
    out
}

/// The length unit (mm) of the representation context of solid `item`: the context of a
/// representation that lists it (ISO 10303-43), as the solidcore reader scales the solid
/// by. 1 when none is found. NIST's STC 9 and FTC 8 AP242 files are in inches.
fn length_factor(ex: &p21::Exchange, item: u64) -> f64 {
    for e in ex.entities.values() {
        for r in &e.records {
            if !r.name.ends_with("REPRESENTATION") {
                continue;
            }
            let lists = r
                .params
                .get(1)
                .and_then(p21::Param::as_list)
                .is_some_and(|l| l.iter().any(|i| i.as_ref_id() == Some(item)));
            if let (true, Some(ctx)) = (lists, r.params.get(2).and_then(p21::Param::as_ref_id)) {
                return solidcore_step::units::context(ex, ctx).units.len;
            }
        }
    }
    1.0
}

fn frame_axis(frame: &Frame) -> DVec3 {
    DVec3::from_array(frame.x_axis)
        .cross(DVec3::from_array(frame.y_axis))
        .normalize_or_zero()
}

fn face_vertex_points(brep: &Brep, face: &solidcore_record::brep::Face) -> Vec<[f64; 3]> {
    let mut pts = Vec::new();
    for lp in &face.loops {
        match lp {
            Loop::Edges { edges } => {
                for oe in edges {
                    if let Some(edge) = brep.edges.get(oe.edge as usize) {
                        for &vid in &edge.vertices {
                            if let Some(v) = brep.vertices.get(vid as usize) {
                                pts.push(v.point);
                            }
                        }
                    }
                }
            }
            Loop::Vertex { vertex } => {
                if let Some(v) = brep.vertices.get(*vertex as usize) {
                    pts.push(v.point);
                }
            }
        }
    }
    pts
}

fn face_axial_range(
    origin: [f64; 3],
    axis: DVec3,
    pts: &[[f64; 3]],
    domain_v: [f64; 2],
) -> [f64; 2] {
    if pts.is_empty() {
        return [domain_v[0].min(domain_v[1]), domain_v[0].max(domain_v[1])];
    }
    let orig = DVec3::from_array(origin);
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &p in pts {
        let t = (DVec3::from_array(p) - orig).dot(axis);
        if t.is_finite() {
            lo = lo.min(t);
            hi = hi.max(t);
        }
    }
    if lo <= hi && lo.is_finite() && hi.is_finite() {
        [lo, hi]
    } else {
        [domain_v[0].min(domain_v[1]), domain_v[0].max(domain_v[1])]
    }
}

/// `frame.origin + radius (cos v (cos u x + sin u y) + sin v z)` at the middle of `domain`
/// (solidcore `Surface::Sphere`; ISO 10303-42 `spherical_surface`).
fn sphere_point(frame: &Frame, radius: f64, domain: [[f64; 2]; 2]) -> Option<[f64; 3]> {
    let u = 0.5 * (domain[0][0] + domain[0][1]);
    let v = 0.5 * (domain[1][0] + domain[1][1]);
    let c = radius * v.cos();
    frame_point(frame, c * u.cos(), c * u.sin(), radius * v.sin())
}

/// `origin + (R + r cos w)(cos u x + sin u y) + r sin w z`, `w = v + tube_start`, at the
/// middle of `domain` (ISO 10303-42 `toroidal_surface`).
fn torus_point(
    frame: &Frame,
    major: f64,
    minor: f64,
    tube_start: f64,
    domain: [[f64; 2]; 2],
) -> Option<[f64; 3]> {
    let u = 0.5 * (domain[0][0] + domain[0][1]);
    let w = 0.5 * (domain[1][0] + domain[1][1]) + tube_start;
    let c = major + minor * w.cos();
    frame_point(frame, c * u.cos(), c * u.sin(), minor * w.sin())
}

/// A `PlacedRevolution` (solidcore: `profile` revolved about `origin` and `axis`, then mapped
/// by the column-major affine `matrix`) as the exact face it is: a circle in a plane through
/// the axis gives a torus or a sphere (ISO 10303-42 `toroidal_surface`, `spherical_surface`),
/// a line, polyline or B-spline the [`AnalyticFace::Revolution`] of that curve. `None` for
/// other swept curves (ellipse, intersection curve).
fn revolution_face(
    face_index: usize,
    profile: &solidcore_record::brep::Curve,
    origin: [f64; 3],
    axis: [f64; 3],
    matrix: &[[f64; 4]; 4],
    span: [f64; 2],
    pts: &[[f64; 3]],
) -> Option<AnalyticFace> {
    use intuicam_geom::exact::Generatrix;
    use solidcore_record::brep::Curve;
    // column-major: matrix[c] is column c, matrix[3] the translation
    let lin = |p: [f64; 3]| -> [f64; 3] {
        std::array::from_fn(|i| (0..3).map(|j| matrix[j][i] * p[j]).sum::<f64>())
    };
    let map = |p: [f64; 3]| -> [f64; 3] {
        let q = lin(p);
        std::array::from_fn(|i| q[i] + matrix[3][i])
    };
    let map_h = |q: [f64; 4]| -> [f64; 4] {
        let w = q[3];
        let p = map([q[0] / w, q[1] / w, q[2] / w]);
        [p[0] * w, p[1] * w, p[2] * w, w]
    };
    let o = map(origin);
    let ax = DVec3::from_array(lin(axis)).normalize_or_zero();
    if ax == DVec3::ZERO || !span.iter().all(|t| t.is_finite()) {
        return None;
    }
    let (knots, points) = match profile {
        Curve::Line { start, end } => {
            let at = |t: f64| std::array::from_fn(|i| start[i] + t * (end[i] - start[i]));
            let (a, b) = (map(at(span[0])), map(at(span[1])));
            (
                vec![span[0], span[0], span[1], span[1]],
                vec![[a[0], a[1], a[2], 1.0], [b[0], b[1], b[2], 1.0]],
            )
        }
        Curve::Polyline { points } => {
            let n = points.len();
            let mut k = vec![0.0];
            k.extend((0..n).map(|i| i as f64));
            k.push((n.max(1) - 1) as f64);
            let pw = points
                .iter()
                .map(|p| {
                    let q = map(*p);
                    [q[0], q[1], q[2], 1.0]
                })
                .collect();
            (k, pw)
        }
        Curve::Spline { knots, points } => (
            knots.clone(),
            points
                .iter()
                .map(|p| {
                    let q = map(*p);
                    [q[0], q[1], q[2], 1.0]
                })
                .collect(),
        ),
        Curve::RationalSpline { knots, homogeneous } => (
            knots.clone(),
            homogeneous.iter().map(|q| map_h(*q)).collect(),
        ),
        Curve::Circle { frame, radius } => {
            // the circle's plane must hold the axis
            let c = DVec3::from_array(map(frame.origin));
            let ex = DVec3::from_array(lin(frame.x_axis));
            let ey = DVec3::from_array(lin(frame.y_axis));
            let n = ex.cross(ey).normalize_or_zero();
            let (s, oo) = (ex.length(), DVec3::from_array(o));
            if n == DVec3::ZERO
                || (ey.length() - s).abs() > 1e-12 * s
                || n.dot(ax).abs() > 1e-9
                || n.dot(c - oo).abs() > 1e-9
            {
                return None;
            }
            let t = 0.5 * (span[0] + span[1]);
            let mid = c + (ex * t.cos() + ey * t.sin()) * radius;
            let r = radius * s;
            let foot = oo + ax * (c - oo).dot(ax);
            let major = (c - foot).length();
            return Some(if major < intuicam_geom::exact::EXACT_TOL {
                AnalyticFace::Sphere {
                    face_index,
                    center: foot.to_array(),
                    radius: r,
                    vertices: pts.to_vec(),
                    interior: Some(mid.to_array()),
                }
            } else {
                AnalyticFace::Torus {
                    face_index,
                    center: foot.to_array(),
                    axis: ax.to_array(),
                    major_radius: major,
                    minor_radius: r,
                    vertices: pts.to_vec(),
                    interior: Some(mid.to_array()),
                }
            });
        }
        Curve::Ellipse { .. } | Curve::SurfaceIntersection { .. } => return None,
    };
    let generatrix = Generatrix {
        knots,
        points,
        range: span,
    };
    generatrix.degree()?;
    Some(AnalyticFace::Revolution {
        face_index,
        origin: o,
        axis: ax.to_array(),
        generatrix,
        vertices: pts.to_vec(),
    })
}

fn frame_point(frame: &Frame, x: f64, y: f64, z: f64) -> Option<[f64; 3]> {
    let (ex, ey) = (
        DVec3::from_array(frame.x_axis),
        DVec3::from_array(frame.y_axis),
    );
    let ez = ex.cross(ey).normalize_or_zero();
    let p = DVec3::from_array(frame.origin) + ex * x + ey * y + ez * z;
    p.is_finite().then(|| p.to_array())
}

/// Gives a sphere or torus face without an inner point one: the middle of its largest
/// triangle. A file with NURBS trims says nothing of the face's own parameter range, and
/// without the point an arc of half a turn or more comes out as its other side (#595).
fn inner_points_from_mesh(faces: &mut [AnalyticFace], mesh: &TriMesh, tri_face: &[u32]) {
    let mut largest = vec![(0.0_f64, None); faces.len()];
    for (t, face) in mesh.triangles.iter().zip(tri_face) {
        let Some(best) = largest.get_mut(*face as usize) else {
            continue;
        };
        let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
        let area = (b - a).cross(c - a).length();
        if area > best.0 {
            *best = (area, Some(((a + b + c) / 3.0).to_array()));
        }
    }
    for (face, (_, middle)) in faces.iter_mut().zip(largest) {
        if let AnalyticFace::Sphere { interior, .. } | AnalyticFace::Torus { interior, .. } = face {
            *interior = interior.or(middle);
        }
    }
}

fn extract_analytic_faces(brep: &Brep) -> Vec<AnalyticFace> {
    brep.faces
        .iter()
        .enumerate()
        .map(|(face_index, face)| {
            let pts = face_vertex_points(brep, face);
            match &face.surface {
                Surface::Plane {
                    origin,
                    u_axis,
                    v_axis,
                } => {
                    let normal = DVec3::from_array(*u_axis)
                        .cross(DVec3::from_array(*v_axis))
                        .normalize_or_zero()
                        .to_array();
                    AnalyticFace::Plane {
                        face_index,
                        origin: *origin,
                        normal,
                        vertices: pts.clone(),
                    }
                }
                Surface::PlaneThrough {
                    origin,
                    u_point,
                    v_point,
                } => {
                    let o = DVec3::from_array(*origin);
                    let normal = (DVec3::from_array(*u_point) - o)
                        .cross(DVec3::from_array(*v_point) - o)
                        .normalize_or_zero()
                        .to_array();
                    AnalyticFace::Plane {
                        face_index,
                        origin: *origin,
                        normal,
                        vertices: pts.clone(),
                    }
                }
                Surface::Cylinder { frame, radius } => {
                    let axis = frame_axis(frame);
                    let axial_range = face_axial_range(frame.origin, axis, &pts, face.domain[1]);
                    AnalyticFace::Cylinder {
                        face_index,
                        origin: frame.origin,
                        axis: axis.to_array(),
                        radius: *radius,
                        axial_range,
                        vertices: pts.clone(),
                    }
                }
                Surface::Cone {
                    frame,
                    radius_at_origin,
                    half_angle,
                } => {
                    let axis = frame_axis(frame);
                    let axial_range = face_axial_range(frame.origin, axis, &pts, face.domain[1]);
                    AnalyticFace::Cone {
                        face_index,
                        origin: frame.origin,
                        axis: axis.to_array(),
                        radius_at_origin: *radius_at_origin,
                        half_angle_rad: *half_angle,
                        axial_range,
                        vertices: pts.clone(),
                    }
                }
                Surface::Sphere { frame, radius } => AnalyticFace::Sphere {
                    face_index,
                    center: frame.origin,
                    radius: *radius,
                    vertices: pts.clone(),
                    interior: if face.nurbs.is_none() {
                        sphere_point(frame, *radius, face.domain)
                    } else {
                        None
                    },
                },
                Surface::BallPatch { center, radius } => AnalyticFace::Sphere {
                    face_index,
                    center: *center,
                    radius: *radius,
                    vertices: pts.clone(),
                    interior: None,
                },
                Surface::Torus {
                    frame,
                    major_radius,
                    minor_radius,
                    tube_start,
                } => AnalyticFace::Torus {
                    face_index,
                    center: frame.origin,
                    axis: frame_axis(frame).to_array(),
                    major_radius: *major_radius,
                    minor_radius: *minor_radius,
                    vertices: pts.clone(),
                    interior: if face.nurbs.is_none() {
                        torus_point(
                            frame,
                            *major_radius,
                            *minor_radius,
                            *tube_start,
                            face.domain,
                        )
                    } else {
                        None
                    },
                },
                Surface::Spline { .. } => AnalyticFace::Freeform {
                    face_index,
                    surface_kind: "spline".into(),
                },
                Surface::RationalSpline { .. } => AnalyticFace::Freeform {
                    face_index,
                    surface_kind: "rational_spline".into(),
                },
                Surface::PlacedRevolution {
                    profile,
                    origin,
                    axis,
                    matrix,
                    forward,
                } => revolution_face(
                    face_index,
                    profile,
                    *origin,
                    *axis,
                    matrix,
                    if *forward {
                        face.domain[0]
                    } else {
                        face.domain[1]
                    },
                    &pts,
                )
                .unwrap_or_else(|| AnalyticFace::Freeform {
                    face_index,
                    surface_kind: "placed_revolution".into(),
                }),
                Surface::Blend { .. } => AnalyticFace::Freeform {
                    face_index,
                    surface_kind: "blend".into(),
                },
                Surface::Sweep { .. } => AnalyticFace::Freeform {
                    face_index,
                    surface_kind: "sweep".into(),
                },
            }
        })
        .collect()
}

/// A 4×4 affine matrix in the row-vector convention (`p' = p·A + t`, row 3 the translation).
type Matrix4 = [[f64; 4]; 4];

/// Every body item's placements in the file's world frame, from the product structure
/// (ISO 10303-44 `NEXT_ASSEMBLY_USAGE_OCCURRENCE` with its
/// `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`, ISO 10303-43 `MAPPED_ITEM`). An item the
/// structure does not reach is left where the file has it.
fn placements(
    ex: &p21::Exchange,
    failures: &mut Vec<String>,
) -> std::collections::HashMap<u64, Vec<Matrix4>> {
    let mut out: std::collections::HashMap<u64, Vec<Matrix4>> = std::collections::HashMap::new();
    let placed =
        solidcore_record::step::product::read(ex).and_then(|ps| solidcore_ops::placed_bodies(&ps));
    match placed {
        Ok(list) => {
            for b in list {
                out.entry(b.entity).or_default().push(b.transform);
            }
        }
        Err(e) => failures.push(format!("product structure not applied: {e}")),
    }
    out
}

fn transform_point(p: [f64; 3], t: &Matrix4) -> [f64; 3] {
    [
        p[0] * t[0][0] + p[1] * t[1][0] + p[2] * t[2][0] + t[3][0],
        p[0] * t[0][1] + p[1] * t[1][1] + p[2] * t[2][1] + t[3][1],
        p[0] * t[0][2] + p[1] * t[1][2] + p[2] * t[2][2] + t[3][2],
    ]
}

fn transform_dir(d: [f64; 3], t: &Matrix4) -> [f64; 3] {
    DVec3::new(
        d[0] * t[0][0] + d[1] * t[1][0] + d[2] * t[2][0],
        d[0] * t[0][1] + d[1] * t[1][1] + d[2] * t[2][1],
        d[0] * t[0][2] + d[1] * t[1][2] + d[2] * t[2][2],
    )
    .normalize_or_zero()
    .to_array()
}

fn move_points(points: &mut [[f64; 3]], t: &Matrix4) {
    for p in points {
        *p = transform_point(*p, t);
    }
}

impl AnalyticFace {
    /// The face as the host-independent [`intuicam_geom::exact::ExactFace`] of
    /// `intuicam_geom::exact::exact_section`; `None` for a freeform face.
    #[must_use]
    pub fn to_exact(&self) -> Option<intuicam_geom::exact::ExactFace> {
        use intuicam_geom::exact::{ExactFace, ExactSurface};
        let (face_index, surface, vertices, interior) = match self {
            AnalyticFace::Plane {
                face_index,
                origin,
                normal,
                vertices,
            } => (
                *face_index,
                ExactSurface::Plane {
                    origin: *origin,
                    normal: *normal,
                },
                vertices,
                None,
            ),
            AnalyticFace::Cylinder {
                face_index,
                origin,
                axis,
                radius,
                vertices,
                ..
            } => (
                *face_index,
                ExactSurface::Cylinder {
                    origin: *origin,
                    axis: *axis,
                    radius: *radius,
                },
                vertices,
                None,
            ),
            AnalyticFace::Cone {
                face_index,
                origin,
                axis,
                radius_at_origin,
                half_angle_rad,
                vertices,
                ..
            } => (
                *face_index,
                ExactSurface::Cone {
                    origin: *origin,
                    axis: *axis,
                    radius_at_origin: *radius_at_origin,
                    half_angle_rad: *half_angle_rad,
                },
                vertices,
                None,
            ),
            AnalyticFace::Sphere {
                face_index,
                center,
                radius,
                vertices,
                interior,
            } => (
                *face_index,
                ExactSurface::Sphere {
                    center: *center,
                    radius: *radius,
                },
                vertices,
                *interior,
            ),
            AnalyticFace::Torus {
                face_index,
                center,
                axis,
                major_radius,
                minor_radius,
                vertices,
                interior,
            } => (
                *face_index,
                ExactSurface::Torus {
                    center: *center,
                    axis: *axis,
                    major_radius: *major_radius,
                    minor_radius: *minor_radius,
                },
                vertices,
                *interior,
            ),
            AnalyticFace::Revolution {
                face_index,
                origin,
                axis,
                generatrix,
                vertices,
            } => (
                *face_index,
                ExactSurface::Revolution {
                    origin: *origin,
                    axis: *axis,
                    generatrix: generatrix.clone(),
                },
                vertices,
                None,
            ),
            AnalyticFace::Freeform { .. } => return None,
        };
        Some(ExactFace {
            face_index,
            surface,
            vertices: vertices.clone(),
            interior,
            body: 0,
        })
    }
}

/// Where each body's faces start in the numbering of [`exact_faces`].
fn face_offsets(bodies: &[Body]) -> Vec<usize> {
    bodies
        .iter()
        .scan(0, |n, b| {
            let o = *n;
            *n += b.analytic_faces.len();
            Some(o)
        })
        .collect()
}

/// The exact faces ([`AnalyticFace::to_exact`]) of all bodies, numbered across the file:
/// a body's face `i` is `face_index` = `i` plus the faces of the bodies before it, and
/// carries the body's position as `body`. Freeform faces are left out (their numbers stay
/// used). PMI `face_indices` use the same numbering.
#[must_use]
pub fn exact_faces(bodies: &[Body]) -> Vec<intuicam_geom::exact::ExactFace> {
    bodies
        .iter()
        .zip(face_offsets(bodies))
        .enumerate()
        .flat_map(|(k, (b, off))| {
            b.analytic_faces.iter().filter_map(move |f| {
                f.to_exact().map(|mut e| {
                    e.face_index += off;
                    e.body = k;
                    e
                })
            })
        })
        .collect()
}

/// `body` moved by `t`; a mirroring placement turns its triangles so they still face out.
fn placed(body: &Body, t: &Matrix4) -> Body {
    let mut b = body.clone();
    for p in &mut b.mesh.positions {
        let q = transform_point([p.x, p.y, p.z], t);
        *p = DVec3::new(q[0], q[1], q[2]);
    }
    let scale = DVec3::new(t[0][0], t[0][1], t[0][2]).length();
    let s = if (scale - 1.0).abs() > 1e-12 && scale > 0.0 {
        scale
    } else {
        1.0
    };
    for face in &mut b.analytic_faces {
        match face {
            AnalyticFace::Plane {
                origin,
                normal,
                vertices,
                ..
            } => {
                *origin = transform_point(*origin, t);
                *normal = transform_dir(*normal, t);
                move_points(vertices, t);
            }
            AnalyticFace::Cylinder {
                origin,
                axis,
                radius,
                axial_range,
                vertices,
                ..
            } => {
                move_points(vertices, t);
                *origin = transform_point(*origin, t);
                *axis = transform_dir(*axis, t);
                *radius *= s;
                axial_range[0] *= s;
                axial_range[1] *= s;
            }
            AnalyticFace::Cone {
                origin,
                axis,
                radius_at_origin,
                axial_range,
                vertices,
                ..
            } => {
                move_points(vertices, t);
                *origin = transform_point(*origin, t);
                *axis = transform_dir(*axis, t);
                *radius_at_origin *= s;
                axial_range[0] *= s;
                axial_range[1] *= s;
            }
            AnalyticFace::Sphere {
                center,
                radius,
                vertices,
                interior,
                ..
            } => {
                move_points(vertices, t);
                if let Some(p) = interior {
                    *p = transform_point(*p, t);
                }
                *center = transform_point(*center, t);
                *radius *= s;
            }
            AnalyticFace::Torus {
                center,
                axis,
                major_radius,
                minor_radius,
                vertices,
                interior,
                ..
            } => {
                move_points(vertices, t);
                if let Some(p) = interior {
                    *p = transform_point(*p, t);
                }
                *center = transform_point(*center, t);
                *axis = transform_dir(*axis, t);
                *major_radius *= s;
                *minor_radius *= s;
            }
            AnalyticFace::Revolution {
                origin,
                axis,
                generatrix,
                vertices,
                ..
            } => {
                move_points(vertices, t);
                *origin = transform_point(*origin, t);
                *axis = transform_dir(*axis, t);
                for q in &mut generatrix.points {
                    let w = q[3];
                    let p = transform_point([q[0] / w, q[1] / w, q[2] / w], t);
                    *q = [p[0] * w, p[1] * w, p[2] * w, w];
                }
            }
            AnalyticFace::Freeform { .. } => {}
        }
    }
    let r = |i: usize| DVec3::new(t[i][0], t[i][1], t[i][2]);
    if r(0).cross(r(1)).dot(r(2)) < 0.0 {
        for tri in &mut b.mesh.triangles {
            tri.swap(1, 2);
        }
    }
    b
}

/// Box diagonal of a record's vertices (mm), the size the mesher scales its limits by.
fn body_size(b: &solidcore_record::brep::Brep) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for v in &b.vertices {
        for k in 0..3 {
            lo[k] = lo[k].min(v.point[k]);
            hi[k] = hi[k].max(v.point[k]);
        }
    }
    let d = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
    if d.is_finite() && d > 0.0 {
        d
    } else {
        100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::brep::{Curve, Frame, Surface};

    // Reference: IEEE 754-2019 binary64 rounding and ISO 10303-42 `pcurve` same-parameter
    // range matching (solidcore_kernel::eval::pcurve::own_pcurve requires exact [t0, t1]).
    #[test]
    fn seeds_always_keep_exact_interval_endpoints() {
        let cases = [
            // Exact parameter intervals from NIST ctc_04, ftc_07, stc_07, stc_08 (#359).
            (
                Curve::Line {
                    start: [0.0; 3],
                    end: [1.0, 0.0, 0.0],
                },
                [4.0055306333, 12.0165919],
            ),
            (
                Curve::Line {
                    start: [0.0; 3],
                    end: [1.0, 0.0, 0.0],
                },
                [-1.5533430343, 0.121570967],
            ),
            (
                Curve::Line {
                    start: [0.0; 3],
                    end: [1.0, 0.0, 0.0],
                },
                [-0.4999986035695879, 0.0000016360193256237388],
            ),
            (
                Curve::Spline {
                    knots: vec![0.0, 0.0, 1e-13, 0.5, 1.0 - 1e-13, 1.0, 1.0],
                    points: vec![[0.0; 3]; 5],
                },
                [0.0, 1.0],
            ),
        ];
        for (curve, interval @ [t0, t1]) in cases {
            let ts = seeds(&curve, interval);
            assert!(ts.len() >= 2, "{interval:?}: {ts:?}");
            assert_eq!(ts.first(), Some(&t0), "{interval:?}: {ts:?}");
            assert_eq!(ts.last(), Some(&t1), "{interval:?}: {ts:?}");
            assert!(
                ts.windows(2).all(|w| w[0] < w[1]),
                "non-increasing seeds for {interval:?}: {ts:?}"
            );
        }
    }

    // Reference: closed-form sphere |p - c| = R (R = 25 mm); great circles passing through
    // the pole (singular ∂S/∂u = 0) and tilted across meridians must fit within tolerance.
    #[test]
    fn fit_pcurve_handles_sphere_pole_and_tilted_great_circle() {
        let sphere = Surface::Sphere {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 25.0,
        };
        let eval = SurfaceEvaluator::new(&sphere).expect("sphere evaluator");
        let domain = [
            [0.0, std::f64::consts::TAU],
            [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2],
        ];
        let pole_meridian = Curve::Circle {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [0.0, 0.0, 1.0],
                y_axis: [1.0, 0.0, 0.0],
            },
            radius: 25.0,
        };
        let tilted_circle = Curve::Circle {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [
                    0.0,
                    std::f64::consts::FRAC_1_SQRT_2,
                    std::f64::consts::FRAC_1_SQRT_2,
                ],
            },
            radius: 25.0,
        };
        let interval = [0.0, std::f64::consts::FRAC_PI_2];
        for curve in [pole_meridian, tilted_circle] {
            let pc = fit_pcurve(&eval, &curve, interval, 0.001, domain).expect("fit sphere arc");
            assert_eq!(pc.interval(), Some(interval));
            let c = ExactCurve::new(&curve).expect("curve");
            for k in 0..=64 {
                let t = if k == 64 {
                    interval[1]
                } else {
                    interval[0] + (interval[1] - interval[0]) * f64::from(k) / 64.0
                };
                let p: [f64; 3] = c.point(t).expect("point").into();
                let uv = solidcore_ops::pcurve::eval(&pc, t).expect("pcurve eval");
                let (q, _, _) = eval.derivs(uv[0], uv[1]).expect("surface eval");
                assert!(
                    dist3(p, q) <= 0.005,
                    "t={t}: pcurve {uv:?} lifted {q:?} is {} mm off {p:?}",
                    dist3(p, q)
                );
            }
        }
    }

    // Reference: analytic cylinder x² + y² = R² (R = 10 mm) and solidcore-step's
    // MAX_TOLERANCE / SURFACE_GAP_MARGIN (1/3 mm) edge-gap cap (#356).
    #[test]
    fn fit_pcurve_accepts_slightly_drifted_spline_and_refuses_detached_edge() {
        let cyl = Surface::Cylinder {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let eval = SurfaceEvaluator::new(&cyl).expect("cylinder evaluator");
        let domain = [[0.0, std::f64::consts::TAU], [0.0, 10.0]];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let drifted = Curve::Spline {
            knots: knots.clone(),
            points: vec![
                [10.0, 0.0, 0.0],
                [10.02, 0.0, 3.0],
                [10.02, 0.0, 7.0],
                [10.0, 0.0, 10.0],
            ],
        };
        let pc = fit_pcurve(&eval, &drifted, [0.0, 1.0], 0.005, domain)
            .expect("slightly drifted spline within MAX_EDGE_GAP");
        assert_eq!(pc.interval(), Some([0.0, 1.0]));

        let detached = Curve::Spline {
            knots,
            points: vec![
                [11.0, 0.0, 0.0],
                [11.0, 0.0, 3.0],
                [11.0, 0.0, 7.0],
                [11.0, 0.0, 10.0],
            ],
        };
        fit_pcurve(&eval, &detached, [0.0, 1.0], 0.005, domain)
            .expect_err("detached edge 1.0 mm off cylinder must be refused");
    }
}
