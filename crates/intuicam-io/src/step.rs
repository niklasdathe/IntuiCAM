//! STEP (ISO 10303-21 exchange structure, ISO 10303-42 geometry and topology) through
//! the solidcore kernel: `solidcore-step` reads the solids into B-rep records, the
//! kernel makes the pcurves a file leaves out, and `solidcore-tess` meshes each record.

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;
use serde::{Deserialize, Serialize};
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::pcurve::{exact_pcurves, pcurves_within, EdgeUse, TrimFace, Trims};
use solidcore_ops::probe::SurfaceEvaluator;
use solidcore_record::brep::Curve2;
use solidcore_step::p21;
use solidcore_step::topology::read_solids_with;
use solidcore_tess::MeshTolerance;

use crate::ImportError;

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

/// One body read from a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// The body's or its product's name.
    pub name: String,
    /// Triangle mesh in the file's coordinates, in millimetres (placements of
    /// assemblies are not applied).
    pub mesh: TriMesh,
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

/// A pcurve of `curve` on `interval` (in the curve's own parameter and direction) on the
/// surface `eval`: the piecewise-linear (u, v) curve through the projections of points of
/// the edge, halving its spans until each span's midpoint, lifted onto the surface, lies
/// within `tolerance` of the edge's point there. The lifted curve then follows the edge to
/// the tolerance at every sample and every span midpoint.
///
/// On a closed (periodic) surface the projections are unwrapped across the seam by the
/// surface's period (its knot range, confirmed by lifting both parameters to the same
/// point), and the curve starts on the turn of the face's `domain`.
///
/// # Errors
///
/// A point that does not project within the tolerance, or no fit within 4096 spans.
pub fn fit_pcurve(
    eval: &SurfaceEvaluator,
    curve: &solidcore_record::brep::Curve,
    interval: [f64; 2],
    tolerance: f64,
    domain: [[f64; 2]; 2],
) -> Result<Curve2, String> {
    const MAX_SPANS: usize = 4096;
    let c = ExactCurve::new(curve).map_err(|e| e.to_string())?;
    let [t0, t1] = interval;
    let at = |t: f64| -> Result<([f64; 3], [f64; 2]), String> {
        let p = c.point(t).ok_or("no point on the edge")?;
        let uv = eval
            .project(p, tolerance)
            .ok_or_else(|| format!("{p:?} does not lie on the face"))?;
        Ok((p, uv))
    };
    let lift = |uv: [f64; 2]| eval.derivs(uv[0], uv[1]).map(|(p, _, _)| p);
    let dist = |a: [f64; 3], b: [f64; 3]| {
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    let periods = periods(eval, tolerance);
    let mut n = 16;
    while n <= MAX_SPANS {
        let ts: Vec<f64> = (0..=n)
            .map(|i| t0 + (t1 - t0) * i as f64 / n as f64)
            .collect();
        let mut uvs = ts
            .iter()
            .map(|&t| at(t).map(|x| x.1))
            .collect::<Result<Vec<_>, _>>()?;
        unwrap(&mut uvs, &periods, domain);
        let fits = (0..n).all(|i| {
            let tm = 0.5 * (ts[i] + ts[i + 1]);
            let mid = [
                0.5 * (uvs[i][0] + uvs[i + 1][0]),
                0.5 * (uvs[i][1] + uvs[i + 1][1]),
            ];
            match (c.point(tm), lift(mid)) {
                (Some(p), Some(q)) => dist(p, q) <= tolerance,
                _ => false,
            }
        });
        if fits {
            // degree 1: each knot once inside, twice at the ends
            let mut knots = Vec::with_capacity(n + 3);
            knots.push(t0);
            knots.extend_from_slice(&ts);
            knots.push(t1);
            return Ok(Curve2::Spline { knots, points: uvs });
        }
        n *= 2;
    }
    Err(format!("no fit within {MAX_SPANS} spans"))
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

/// Reads every solid of a STEP file's text and meshes it.
///
/// # Errors
///
/// [`ImportError::Parse`] when the text is not an ISO 10303-21 exchange structure,
/// [`ImportError::NoBody`] when no body could be read.
pub fn read_step(text: &str, options: &StepOptions) -> Result<StepModel, ImportError> {
    let ex = p21::parse(text).map_err(|e| ImportError::Parse(e.to_string()))?;
    let read = read_solids_with(&ex, &KernelTrims);
    let mut failures: Vec<String> = read
        .failures
        .iter()
        .map(|f| format!("#{}: {}", f.item, f.message))
        .collect();
    let mut bodies = Vec::new();
    for s in read.solids {
        let size = body_size(&s.brep);
        let mesh = solidcore_tess::plan(&s.brep, &MeshTolerance::chord(options.chord), size)
            .map_err(|e| e.to_string())
            .and_then(|(plan, _)| plan.welded().map_err(|e| e.to_string()));
        match mesh {
            Ok((welded, refused)) => {
                let mut m = TriMesh::new();
                m.positions = welded
                    .positions
                    .iter()
                    .map(|p| DVec3::new(p.x, p.y, p.z))
                    .collect();
                m.triangles = welded.triangles;
                bodies.push(Body {
                    name: s.name,
                    mesh: m,
                    solid: !s.sheet,
                    left_out_faces: refused
                        .iter()
                        .map(|r| format!("face {}: {}", r.face, r.reason))
                        .collect(),
                    notes: s.notes,
                });
            }
            Err(e) => failures.push(format!("#{} {}: not meshed: {e}", s.item, s.name)),
        }
    }
    if bodies.is_empty() {
        return Err(ImportError::NoBody(failures.join("; ")));
    }
    Ok(StepModel {
        bodies,
        failures,
        callouts: crate::pmi::tolerance_callouts(&ex),
    })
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
