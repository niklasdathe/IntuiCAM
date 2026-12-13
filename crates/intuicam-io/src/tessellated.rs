//! Tessellated solids of AP242 (ISO 10303-42 tessellated geometry): a part given as
//! triangles instead of a B-rep, as in NIST's `nist_ftc_08_asme1_ap242-e1-tg.stp`.
//!
//! A `tessellated_solid` lists its items; the faces read here are `triangulated_face`
//! (`triangles`) and `complex_triangulated_face` (`triangle_strips`, `triangle_fans`).
//! Their indices are 1-based into `pnindex` when it is not empty, else into the
//! `coordinates_list` itself. A strip `(p1, p2, p3, p4, ...)` gives `(p1, p2, p3)`, then
//! each further point a triangle with the two before it, every second one reversed so
//! the strip keeps one orientation; a fan `(p1, p2, p3, p4, ...)` gives `(p1, p2, p3)`,
//! `(p1, p3, p4)`, ... (CAx-IF Recommended Practices for 3D Tessellated Geometry, the
//! usual strip and fan conventions). Checked against the B-rep file of the same part.

use solidcore_step::p21::{Exchange, Param};

/// Millimetres per length unit of the representation that holds item `id` (1 when the
/// file does not say).
fn length_unit(ex: &Exchange, id: u64) -> f64 {
    for e in ex.entities.values() {
        for kind in ["TESSELLATED_SHAPE_REPRESENTATION", "SHAPE_REPRESENTATION"] {
            let Some(p) = e.record(kind) else { continue };
            let holds = p
                .get(1)
                .and_then(Param::as_list)
                .is_some_and(|l| l.iter().any(|i| i.as_ref_id() == Some(id)));
            if let (true, Some(ctx)) = (holds, p.get(2).and_then(Param::as_ref_id)) {
                return solidcore_step::units::context(ex, ctx).units.len;
            }
        }
    }
    1.0
}

/// A tessellated solid: its entity id, name, points (mm) and triangles (indices into
/// points).
#[derive(Debug, Clone, PartialEq)]
pub struct TessellatedSolid {
    /// The `tessellated_solid` entity id.
    pub item: u64,
    /// Its name.
    pub name: String,
    /// Points (mm).
    pub points: Vec<[f64; 3]>,
    /// Triangles, indices into `points`.
    pub triangles: Vec<[u32; 3]>,
}

/// The `tessellated_solid`s of an exchange structure, in file order, with how many of
/// their items were not faces this reader knows.
#[must_use]
pub fn tessellated_solids(ex: &Exchange) -> Vec<(TessellatedSolid, usize)> {
    let mut ids: Vec<u64> = ex
        .entities
        .iter()
        .filter(|(_, e)| e.record("TESSELLATED_SOLID").is_some())
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids.into_iter()
        .filter_map(|id| {
            let p = ex.get(id)?.record("TESSELLATED_SOLID")?;
            let name = p.first().and_then(Param::as_str).unwrap_or("").to_string();
            let items = p.get(1).and_then(Param::as_list)?;
            let mut solid = TessellatedSolid {
                item: id,
                name,
                points: Vec::new(),
                triangles: Vec::new(),
            };
            // coordinates_list id -> offset of its points in `solid.points`
            let mut lists: Vec<(u64, u32)> = Vec::new();
            let mut skipped = 0;
            for item in items.iter().filter_map(Param::as_ref_id) {
                if !face(ex, item, &mut solid, &mut lists) {
                    skipped += 1;
                }
            }
            let scale = length_unit(ex, id);
            for p in &mut solid.points {
                *p = p.map(|v| v * scale);
            }
            Some((solid, skipped))
        })
        .collect()
}

fn indices(p: Option<&Param>) -> Vec<usize> {
    p.and_then(Param::as_list)
        .unwrap_or(&[])
        .iter()
        .filter_map(Param::as_i64)
        .filter_map(|i| usize::try_from(i).ok())
        .collect()
}

fn lists_of_indices(p: Option<&Param>) -> Vec<Vec<usize>> {
    p.and_then(Param::as_list)
        .unwrap_or(&[])
        .iter()
        .map(|l| indices(Some(l)))
        .collect()
}

/// Adds one face item's triangles; `false` if it is not a face read here.
fn face(ex: &Exchange, id: u64, solid: &mut TessellatedSolid, lists: &mut Vec<(u64, u32)>) -> bool {
    let Some(e) = ex.get(id) else { return false };
    // (coordinates, pnindex, triangles) per face kind; the parameters are
    // name, coordinates, pnmax, normals, geometric_link, pnindex, then the triangles
    let (coords, pnindex, tris) = if let Some(p) = e.record("TRIANGULATED_FACE") {
        let tris: Vec<[usize; 3]> = lists_of_indices(p.get(6))
            .into_iter()
            .filter(|t| t.len() == 3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        (p.get(1).and_then(Param::as_ref_id), indices(p.get(5)), tris)
    } else if let Some(p) = e.record("COMPLEX_TRIANGULATED_FACE") {
        let mut tris = Vec::new();
        for s in lists_of_indices(p.get(6)) {
            for k in 2..s.len() {
                if k % 2 == 0 {
                    tris.push([s[k - 2], s[k - 1], s[k]]);
                } else {
                    tris.push([s[k - 1], s[k - 2], s[k]]);
                }
            }
        }
        for f in lists_of_indices(p.get(7)) {
            for k in 2..f.len() {
                tris.push([f[0], f[k - 1], f[k]]);
            }
        }
        (p.get(1).and_then(Param::as_ref_id), indices(p.get(5)), tris)
    } else {
        return false;
    };
    let Some(coords) = coords else { return false };
    let offset = match lists.iter().find(|(c, _)| *c == coords) {
        Some(&(_, o)) => o,
        None => {
            let Some(pts) = ex
                .get(coords)
                .and_then(|c| c.record("COORDINATES_LIST"))
                .and_then(|p| p.get(2))
                .and_then(Param::as_list)
            else {
                return false;
            };
            let o = u32::try_from(solid.points.len()).unwrap_or(u32::MAX);
            for pt in pts {
                let v: Vec<f64> = pt
                    .as_list()
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(Param::as_f64)
                    .collect();
                solid.points.push([
                    v.first().copied().unwrap_or(0.0),
                    v.get(1).copied().unwrap_or(0.0),
                    v.get(2).copied().unwrap_or(0.0),
                ]);
            }
            lists.push((coords, o));
            o
        }
    };
    let end = solid.points.len();
    let to_point = |i: usize| -> Option<u32> {
        let j = if pnindex.is_empty() {
            i
        } else {
            *pnindex.get(i.checked_sub(1)?)?
        };
        let k = offset as usize + j.checked_sub(1)?;
        (k < end).then(|| u32::try_from(k).ok()).flatten()
    };
    for t in tris {
        if let (Some(a), Some(b), Some(c)) = (to_point(t[0]), to_point(t[1]), to_point(t[2])) {
            if a != b && b != c && a != c {
                solid.triangles.push([a, b, c]);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: a unit right tetrahedron, volume 1/6 (closed form), written once as a
    // triangulated_face with pnindex and once as a complex_triangulated_face with one
    // strip and one fan; the usual strip/fan conventions must give the same outward
    // triangles (positive signed volume).
    #[test]
    fn strips_and_fans_close_a_tetrahedron() {
        let text = "ISO-10303-21;HEADER;FILE_DESCRIPTION((''),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('X'));ENDSEC;DATA;
#1=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)));
#2=TRIANGULATED_FACE('',#1,4,(),$,(4,3,2,1),((4,2,3),(4,3,1),(4,1,2),(3,2,1)));
#3=TESSELLATED_SOLID('a',(#2),$);
#4=COMPLEX_TRIANGULATED_FACE('',#1,4,(),$,(),((1,3,2,4)),((4,1,2),(4,3,1)));
#5=TESSELLATED_SOLID('b',(#4),$);
ENDSEC;END-ISO-10303-21;";
        let ex = solidcore_step::p21::parse(text).unwrap();
        let solids = tessellated_solids(&ex);
        assert_eq!(solids.len(), 2);
        for (s, skipped) in solids {
            assert_eq!(skipped, 0);
            assert_eq!(s.triangles.len(), 4, "{}", s.name);
            let vol: f64 = s
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| s.points[i as usize]);
                    (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                        + a[2] * (b[0] * c[1] - b[1] * c[0]))
                        / 6.0
                })
                .sum();
            assert!((vol - 1.0 / 6.0).abs() < 1e-12, "{}: {vol}", s.name);
        }
    }
}
