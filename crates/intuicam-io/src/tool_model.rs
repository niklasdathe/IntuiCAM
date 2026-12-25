//! The Paulimot and Intui standard tools as solids: their SolidCraft models
//! (`assets/tools/solidcraft/step/`, made by SolidCraft's CLI from the caliper measurements,
//! and `assets/tools/standard/step/`, from makers' data), tessellated and stood on the
//! machine.
//!
//! Frame: the machine-part frame of ISO 841 / DIN 66217 (`+Z` towards the tailstock, `+X`
//! towards the cross slide, `−Y` up), about the tool's reference point.

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};
use serde::{Deserialize, Serialize};

use crate::StepOptions;

/// Chord of the tool tessellation, mm (a 0.4 mm nose radius stays round).
pub const TOOL_CHORD: f64 = 0.02;

/// Largest [`ToolSolids::fit_mm`] (mm) of a model that stands right: a wrong stand is off
/// by millimetres, the rounded tooth of a small thread bar by a few hundredths.
pub const MAX_FIT: f64 = 0.1;

/// The SolidCraft model of a library tool, as SolidCraft's CLI writes it.
#[must_use]
pub fn tool_step(id: &str) -> Option<&'static str> {
    Some(match id {
        "is-bore" => include_str!("../../../assets/tools/standard/step/is-bore.step"),
        "is-centre" => include_str!("../../../assets/tools/standard/step/is-centre.step"),
        "is-centre-1.6" => {
            include_str!("../../../assets/tools/standard/step/is-centre-1.6.step")
        }
        "is-drill" => include_str!("../../../assets/tools/standard/step/is-drill.step"),
        "is-drill-2.5" => include_str!("../../../assets/tools/standard/step/is-drill-2.5.step"),
        "is-drill-3.3" => include_str!("../../../assets/tools/standard/step/is-drill-3.3.step"),
        "is-drill-4.2" => include_str!("../../../assets/tools/standard/step/is-drill-4.2.step"),
        "is-drill-5.0" => include_str!("../../../assets/tools/standard/step/is-drill-5.0.step"),
        "is-drill-6.8" => include_str!("../../../assets/tools/standard/step/is-drill-6.8.step"),
        "is-drill-8.5" => include_str!("../../../assets/tools/standard/step/is-drill-8.5.step"),
        "is-drill-2.0" => include_str!("../../../assets/tools/standard/step/is-drill-2.0.step"),
        "is-drill-2.3" => include_str!("../../../assets/tools/standard/step/is-drill-2.3.step"),
        "is-drill-2.6" => include_str!("../../../assets/tools/standard/step/is-drill-2.6.step"),
        "is-drill-7.5" => include_str!("../../../assets/tools/standard/step/is-drill-7.5.step"),
        "is-drill-7.8" => include_str!("../../../assets/tools/standard/step/is-drill-7.8.step"),
        "is-groove-in" => include_str!("../../../assets/tools/standard/step/is-groove-in.step"),
        "is-neutral" => include_str!("../../../assets/tools/standard/step/is-neutral.step"),
        "is-spot" => include_str!("../../../assets/tools/standard/step/is-spot.step"),
        "is-thread-m2.5" => include_str!("../../../assets/tools/standard/step/is-thread-m2.5.step"),
        "is-part" => include_str!("../../../assets/tools/standard/step/is-part.step"),
        "is-thread-in" => include_str!("../../../assets/tools/standard/step/is-thread-in.step"),
        "is-thread-m2" => include_str!("../../../assets/tools/standard/step/is-thread-m2.step"),
        "is-thread-m20" => include_str!("../../../assets/tools/standard/step/is-thread-m20.step"),
        "is-thread-m3" => include_str!("../../../assets/tools/standard/step/is-thread-m3.step"),
        "is-thread-m5" => include_str!("../../../assets/tools/standard/step/is-thread-m5.step"),
        "is-thread-m8" => include_str!("../../../assets/tools/standard/step/is-thread-m8.step"),
        "is-thread-out" => include_str!("../../../assets/tools/standard/step/is-thread-out.step"),
        "is-turn" => include_str!("../../../assets/tools/standard/step/is-turn.step"),
        "ln-12" => include_str!("../../../assets/tools/solidcraft/step/ln-12.step"),
        "lw-1212" => include_str!("../../../assets/tools/solidcraft/step/lw-1212.step"),
        "qa-1212" => include_str!("../../../assets/tools/solidcraft/step/qa-1212.step"),
        "sclcl-1212" => include_str!("../../../assets/tools/solidcraft/step/sclcl-1212.step"),
        "sclcr-1212" => include_str!("../../../assets/tools/solidcraft/step/sclcr-1212.step"),
        "sdjcr-1212" => include_str!("../../../assets/tools/solidcraft/step/sdjcr-1212.step"),
        "sdncn-1212" => include_str!("../../../assets/tools/solidcraft/step/sdncn-1212.step"),
        "ssscr-1215" => include_str!("../../../assets/tools/solidcraft/step/ssscr-1215.step"),
        "swucr-1012" => include_str!("../../../assets/tools/solidcraft/step/swucr-1012.step"),
        _ => return None,
    })
}

/// A tool's solids in the machine frame about its reference point (the origin), as it
/// stands on the machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSolids {
    /// The holder (shank and head).
    pub holder: TriMesh,
    /// The insert.
    pub insert: TriMesh,
    /// How far the plan's insert outline reaches out of the placed insert's plan near
    /// the cutting corner (within 3 mm), mm.
    pub fit_mm: f64,
    /// How far the plan's holder (a clearance envelope) reaches out of the placed
    /// holder's plan, mm.
    pub holder_mm: f64,
}

/// The four ways a SolidCraft model (`x` across the shank, `y` along it with the tip at
/// `y = 0`, `z` up with the cutting edge plane at `z = 0`) can stand in the machine with
/// its top up: proper rotations with `Y = −z` (`−Y` is up), as rows (machine axis in
/// model coordinates).
const STANDS: [[[f64; 3]; 3]; 4] = [
    // external tool, shank along +X
    [[0.0, -1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]],
    // shank along −X
    [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]],
    // shank along −Z
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]],
    // shank along +Z (boring bar into the bore)
    [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, -1.0, 0.0]],
];

fn stand(m: &[[f64; 3]; 3]) -> DMat4 {
    // rows are the machine axes: the matrix maps model to machine coordinates
    DMat4::from_cols_array_2d(&[
        [m[0][0], m[1][0], m[2][0], 0.0],
        [m[0][1], m[1][1], m[2][1], 0.0],
        [m[0][2], m[1][2], m[2][2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// Which way a tool cuts, seen from its reference point (the origin of its outline).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cuts {
    /// Towards the axis: the tip is the least `r`.
    Outside,
    /// Away from the axis, in a bore: the tip is the greatest `r`.
    Inside,
    /// Along the axis: a drill, the same on both sides of it.
    Axial,
}

impl Cuts {
    fn of(outline: &[Zr]) -> Self {
        let lo = outline.iter().map(|p| p.r).fold(f64::INFINITY, f64::min);
        let hi = outline
            .iter()
            .map(|p| p.r)
            .fold(f64::NEG_INFINITY, f64::max);
        if (lo + hi).abs() < 1e-6 {
            Self::Axial
        } else if hi < -lo {
            Self::Inside
        } else {
            Self::Outside
        }
    }
}

/// The cutting corner of an insert's plan.
struct Corner {
    /// The tip's `r` (a drill: its axis).
    r: f64,
    /// The corner's `z`: the plan's bound on that side, or the nose itself where the tip
    /// is a point between both (a threading insert).
    z: f64,
    /// Whether the corner lies on the lower `z` bound; `None` for a tip between both.
    low_z: Option<bool>,
}

impl Corner {
    /// `point`: the tip is known to be a point between the plan's bounds.
    fn of(pts: &[(f64, f64)], cuts: Cuts, point: bool) -> Corner {
        let bound = |f: fn(&(f64, f64)) -> f64| {
            pts.iter()
                .map(f)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                    (lo.min(v), hi.max(v))
                })
        };
        let ((z_lo, z_hi), (r_lo, r_hi)) = (bound(|p| p.0), bound(|p| p.1));
        let r = match cuts {
            Cuts::Axial => {
                return Corner {
                    r: (r_lo + r_hi) / 2.0,
                    z: z_lo,
                    low_z: None,
                }
            }
            Cuts::Outside => r_lo,
            Cuts::Inside => r_hi,
        };
        // the points at the tip: one, or the two ends of a blade's edge
        let tip = pts
            .iter()
            .filter(|p| (p.1 - r).abs() < 1e-3)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.0), hi.max(p.0))
            });
        let (before, behind) = (tip.0 - z_lo, z_hi - tip.1);
        // a blade's edge spans the whole width; its leading corner is the reference
        let blade = tip.1 - tip.0 > 0.5 * (z_hi - z_lo);
        if point || (!blade && before.min(behind) > 0.25 * (z_hi - z_lo)) {
            return Corner {
                r,
                z: (tip.0 + tip.1) / 2.0,
                low_z: None,
            };
        }
        let low = blade || before < behind;
        Corner {
            r,
            z: if low { z_lo } else { z_hi },
            low_z: Some(low),
        }
    }
}

/// Convex hull (Andrew's monotone chain), counter-clockwise.
fn convex_hull(mut p: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut h: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = h.len();
        let it: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 {
            Box::new(p.iter())
        } else {
            Box::new(p.iter().rev())
        };
        for &q in it {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
    }
    h
}

/// How far `q` lies outside the convex polygon `hull` (0 inside).
fn outside(hull: &[(f64, f64)], q: (f64, f64)) -> f64 {
    let n = hull.len();
    if n < 3 {
        return f64::INFINITY;
    }
    let mut inside = true;
    let mut d = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (hull[i], hull[(i + 1) % n]);
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        if ex * (q.1 - a.1) - ey * (q.0 - a.0) < 0.0 {
            inside = false;
        }
        let len2 = ex * ex + ey * ey;
        let t = if len2 > 0.0 {
            (((q.0 - a.0) * ex + (q.1 - a.1) * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        d = d.min(((a.0 + t * ex - q.0).powi(2) + (a.1 + t * ey - q.1).powi(2)).sqrt());
    }
    if inside {
        0.0
    } else {
        d
    }
}

/// Reads the SolidCraft model `step` and stands it on the machine so that its insert,
/// seen along `Y`, covers the plan's insert `outline` (about the tool's reference point):
/// of the four upright stands, with the noses (foremost points) on each other, the one
/// whose insert plan holds the outline best.
///
/// # Errors
///
/// When the file cannot be read or holds no holder and insert.
pub fn tool_solids(
    step: &str,
    outline: &[Zr],
    holder_plan: &[Vec<Zr>],
) -> Result<ToolSolids, String> {
    let model =
        crate::read_step(step, &StepOptions { chord: TOOL_CHORD }).map_err(|e| e.to_string())?;
    let find = |name: &str| {
        model
            .bodies
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(name))
            .map(|b| b.mesh.clone())
            .ok_or_else(|| format!("no {name} in the tool model"))
    };
    let (holder_mesh, insert) = (
        {
            // the holder and what holds it: screw, sleeve, bush, collet
            let mut m = TriMesh::default();
            for b in &model.bodies {
                if !b.name.eq_ignore_ascii_case("Insert") {
                    m.append(&b.mesh);
                }
            }
            if m.triangles.is_empty() {
                return Err("no holder in the tool model".into());
            }
            m
        },
        find("Insert")?,
    );
    let holder = holder_plan;
    let cuts = Cuts::of(outline);
    let flat: Vec<(f64, f64)> = outline.iter().map(|p| (p.z, p.r)).collect();
    let want = Corner::of(&flat, cuts, false);
    let mut best: Option<(f64, DMat4)> = None;
    let mut fit = (f64::INFINITY, f64::INFINITY);
    for (i, s) in STANDS.iter().enumerate() {
        // a drill's shank runs along +Z
        if cuts == Cuts::Axial && i != 3 {
            continue;
        }
        let rot = stand(s);
        let plan = |m: &TriMesh| -> Vec<(f64, f64)> {
            m.positions
                .iter()
                .map(|p| {
                    let q = rot.transform_point3(*p);
                    (q.z, q.x)
                })
                .collect()
        };
        let pts = plan(&insert);
        let got = Corner::of(&pts, cuts, want.low_z.is_none());
        // the cutting corners on each other (the plan's outline may stop short of the
        // insert's far end)
        let (dr, dz) = (want.r - got.r, want.z - got.z);
        let moved = |v: Vec<(f64, f64)>| v.into_iter().map(|(z, r)| (z + dz, r + dr)).collect();
        let hull = convex_hull(moved(pts));
        // the plan's insert outline must lie in the insert's plan at the cutting corner
        // (within 3 mm of it; further out the plan draws the insert's other corners
        // sharp, the model rounds them) ...
        let corner = (want.z, want.r);
        let mut err = outline
            .iter()
            .filter(|p| (p.z - corner.0).hypot(p.r - corner.1) <= 3.0)
            .map(|p| outside(&hull, (p.z, p.r)))
            .fold(0.0_f64, f64::max);
        if want.low_z != got.low_z {
            err = err.max(1.0);
        }
        // ... and its holder in the holder's (which tells the shank's direction)
        let holder_hull = convex_hull(moved(plan(&holder_mesh)));
        let held = holder
            .iter()
            .flatten()
            .map(|p| outside(&holder_hull, (p.z, p.r)))
            .fold(0.0_f64, f64::max);
        // the plan's holder is a clearance envelope (its head front runs flush with the
        // tip): it may stand out of the real holder by a fraction of a millimetre, but a
        // wrong stand puts it tens of millimetres out
        // (a tool without a holder plan, a blade, stands as an external tool unless its
        // insert says otherwise)
        let score = err + held + 1e-6 * i as f64;
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((
                score,
                DMat4::from_translation(DVec3::new(dr, 0.0, dz)) * rot,
            ));
            fit = (err, held);
        }
    }
    let (_, place) = best.ok_or("no stand")?;
    let mut holder = holder_mesh;
    let mut insert = insert;
    holder.transform(&place);
    insert.transform(&place);
    Ok(ToolSolids {
        holder,
        insert,
        fit_mm: fit.0,
        holder_mm: fit.1,
    })
}
