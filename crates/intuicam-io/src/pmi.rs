//! Toleranced sizes from a STEP file's semantic PMI (ISO 10303-242): the ISO 286
//! classes a drawing callout such as `Ø20 h6` carries in the model.
//!
//! AP242 gives a size a class with a `plus_minus_tolerance` whose range is a
//! `limits_and_fits` and whose toleranced dimension is a `dimensional_size` (named
//! `'diameter'` for a diameter, per the CAx-IF recommended practice for PMI, 5.2.5). Its
//! attributes are `form_variance` (the fundamental deviation letter), `zone_variance`
//! (`'hole'` or `'shaft'`), `grade` (the IT grade) and `source`. NIST's STEP File
//! Analyzer and Viewer reports the class as `form_variance` followed by `grade`
//! (`sfa-dimtol.tcl`), and Open CASCADE's reader takes `grade` as the IT number; some
//! writers prefix it with `IT`. The nominal size is the `'nominal value'` measure of the
//! `dimensional_characteristic_representation` of the same dimension.
//!
//! Linkage to faces follows the same recommended practice (semantic PMI linkage): the
//! `dimensional_size.applies_to` is a `shape_aspect` (or a subtype such as
//! `all_around_shape_aspect` or `composite_shape_aspect`), and a
//! `geometric_item_specific_usage` with that aspect as `definition` names the
//! `advanced_face`s as `identified_item`. A composite aspect reaches its members through
//! `shape_aspect_relationship` (relating = the composite).
//!
//! Explicit limits (`tolerance_value`) on the same dimension are returned alongside, so a
//! caller can compare them with ISO 286.

use solidcore_step::p21::{Entity, Exchange, Param};
use solidcore_step::units::{unit_factor, UnitKind};

pub use intuicam_geom::exact::ToleranceCallout;

/// The ISO 286 classes on the sizes of an exchange structure, in file order. Classes
/// whose size, letter or grade cannot be read are left out.
#[must_use]
pub fn tolerance_callouts(ex: &Exchange) -> Vec<ToleranceCallout> {
    let mut out = Vec::new();
    for e in ex.entities.values() {
        let Some(p) = e.record("PLUS_MINUS_TOLERANCE") else {
            continue;
        };
        let (Some(range), Some(dim)) = (
            p.first().and_then(Param::as_ref_id),
            p.get(1).and_then(Param::as_ref_id),
        ) else {
            continue;
        };
        let Some(laf) = ex.get(range).and_then(|r| r.record("LIMITS_AND_FITS")) else {
            continue;
        };
        let text = |i: usize| laf.get(i).and_then(Param::as_str).unwrap_or("").trim();
        let Some(size) = ex
            .get(dim)
            .and_then(|d| d.record("DIMENSIONAL_SIZE"))
            .and_then(|d| d.get(1))
            .and_then(Param::as_str)
        else {
            continue;
        };
        let Some(nominal) = nominal_value(ex, dim) else {
            continue;
        };
        let Some((raw, grade)) = class(text(0), text(2)) else {
            continue;
        };
        let letter = match text(1).to_ascii_lowercase().as_str() {
            "hole" => raw.to_ascii_uppercase(),
            "shaft" => raw.to_ascii_lowercase(),
            _ => raw.to_string(),
        };
        out.push(ToleranceCallout {
            size: size.to_string(),
            nominal,
            letter,
            grade,
            limits: explicit_limits(ex, dim),
            faces: attached_faces(ex, dim),
            face_indices: Vec::new(),
        });
    }
    out
}

/// The deviation letter and IT grade of a `limits_and_fits`: `form_variance` holds the
/// letter and `grade` the number (CAx-IF recommended practice for PMI; `IT` prefix
/// allowed), or, where `grade` is empty, `form_variance` holds both as in the drawing
/// (`'G6'`: the AP242 edition 2 file of NIST's FTC 10 writes it this way, while the
/// STC 10 file of the same part splits it into `'G'` and `'6'`).
fn class(form_variance: &str, grade: &str) -> Option<(String, u8)> {
    let (letter, grade) = if grade.is_empty() {
        let split = form_variance.find(|c: char| c.is_ascii_digit())?;
        form_variance.split_at(split)
    } else {
        (form_variance, grade)
    };
    let grade = grade
        .trim_start_matches("IT")
        .trim_start_matches("it")
        .parse::<u8>()
        .ok()?;
    if letter.is_empty() || !letter.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some((letter.to_string(), grade))
}

/// A measure item's value in mm (`LENGTH_MEASURE(20.)`, `POSITIVE_LENGTH_MEASURE(20.)` or
/// a bare number, in its unit).
fn measure(ex: &Exchange, e: &Entity) -> Option<f64> {
    let m = e.record("MEASURE_WITH_UNIT")?;
    let v = match m.first()? {
        Param::Typed(_, inner) => inner.first()?.as_f64()?,
        other => other.as_f64()?,
    };
    let scale = match m
        .get(1)
        .and_then(Param::as_ref_id)
        .and_then(|u| unit_factor(ex, u))
    {
        Some((UnitKind::Length, f)) => f,
        _ => 1.0,
    };
    Some(v * scale)
}

/// The nominal value of dimension `dim`: the item named `nominal value` of its
/// `dimensional_characteristic_representation`, or its only measure.
fn nominal_value(ex: &Exchange, dim: u64) -> Option<f64> {
    for e in ex.entities.values() {
        let Some(d) = e.record("DIMENSIONAL_CHARACTERISTIC_REPRESENTATION") else {
            continue;
        };
        if d.first().and_then(Param::as_ref_id) != Some(dim) {
            continue;
        }
        let items: Vec<&Entity> = d
            .get(1)
            .and_then(Param::as_ref_id)
            .and_then(|r| ex.get(r))
            .and_then(|r| r.record("SHAPE_DIMENSION_REPRESENTATION"))
            .and_then(|r| r.get(1))
            .and_then(Param::as_list)
            .unwrap_or(&[])
            .iter()
            .filter_map(|i| ex.get(i.as_ref_id()?))
            .filter(|i| i.has("MEASURE_WITH_UNIT"))
            .collect();
        let named = items.iter().find(|i| {
            i.record("REPRESENTATION_ITEM")
                .and_then(|r| r.first())
                .and_then(Param::as_str)
                == Some("nominal value")
        });
        let item = match (named, items.as_slice()) {
            (Some(i), _) => *i,
            (None, [only]) => *only,
            _ => continue,
        };
        return measure(ex, item);
    }
    None
}

/// The `tolerance_value` limits of dimension `dim` (lower, upper; mm), if it has one.
fn explicit_limits(ex: &Exchange, dim: u64) -> Option<(f64, f64)> {
    ex.entities.values().find_map(|e| {
        let p = e.record("PLUS_MINUS_TOLERANCE")?;
        if p.get(1).and_then(Param::as_ref_id) != Some(dim) {
            return None;
        }
        let t = ex.get(p.first()?.as_ref_id()?)?.record("TOLERANCE_VALUE")?;
        let bound = |i: usize| measure(ex, ex.get(t.get(i)?.as_ref_id()?)?);
        Some((bound(0)?, bound(1)?))
    })
}

/// STEP ids of the `ADVANCED_FACE`s dimension `dim` applies to, in file order: those that
/// `geometric_item_specific_usage` attaches to its `applies_to` shape aspect or, for a
/// composite aspect, to its members.
fn attached_faces(ex: &Exchange, dim: u64) -> Vec<u64> {
    let Some(aspect) = ex
        .get(dim)
        .and_then(|d| d.record("DIMENSIONAL_SIZE"))
        .and_then(|d| d.first())
        .and_then(Param::as_ref_id)
    else {
        return Vec::new();
    };
    let mut aspects = vec![aspect];
    let mut i = 0;
    while i < aspects.len() && aspects.len() < 64 {
        let a = aspects[i];
        i += 1;
        for e in ex.entities.values() {
            if let Some(r) = e.record("SHAPE_ASPECT_RELATIONSHIP") {
                if r.get(2).and_then(Param::as_ref_id) == Some(a) {
                    if let Some(m) = r.get(3).and_then(Param::as_ref_id) {
                        if !aspects.contains(&m) {
                            aspects.push(m);
                        }
                    }
                }
            }
        }
    }
    let mut faces = Vec::new();
    for e in ex.entities.values() {
        let Some(g) = e.record("GEOMETRIC_ITEM_SPECIFIC_USAGE") else {
            continue;
        };
        if !g
            .get(2)
            .and_then(Param::as_ref_id)
            .is_some_and(|d| aspects.contains(&d))
        {
            continue;
        }
        let items: Vec<u64> = match g.get(4) {
            Some(Param::List(l)) => l.iter().filter_map(Param::as_ref_id).collect(),
            Some(p) => p.as_ref_id().into_iter().collect(),
            None => Vec::new(),
        };
        for id in items {
            if ex.get(id).is_some_and(|f| f.has("ADVANCED_FACE")) && !faces.contains(&id) {
                faces.push(id);
            }
        }
    }
    faces
}

/// The positions of the `VERTEX_POINT`s on the boundary loops of `ADVANCED_FACE` `face`,
/// in file units, and the radius of its `CYLINDRICAL_SURFACE` if it has one.
#[must_use]
pub fn face_vertices(ex: &Exchange, face: u64) -> (Vec<[f64; 3]>, Option<f64>) {
    let mut pts: Vec<[f64; 3]> = Vec::new();
    let Some(f) = ex.get(face).and_then(|f| f.record("ADVANCED_FACE")) else {
        return (pts, None);
    };
    let radius = f
        .get(2)
        .and_then(Param::as_ref_id)
        .and_then(|s| ex.get(s))
        .and_then(|s| s.record("CYLINDRICAL_SURFACE"))
        .and_then(|s| s.get(2))
        .and_then(Param::as_f64);
    let vertex = |v: u64| -> Option<[f64; 3]> {
        let cp = ex
            .get(v)?
            .record("VERTEX_POINT")?
            .get(1)?
            .as_ref_id()
            .and_then(|c| ex.get(c))?;
        let c = cp.record("CARTESIAN_POINT")?.get(1)?.as_list()?;
        Some([
            c.first()?.as_f64()?,
            c.get(1)?.as_f64()?,
            c.get(2)?.as_f64()?,
        ])
    };
    for b in f.get(1).and_then(Param::as_list).unwrap_or(&[]) {
        let Some(l) = b
            .as_ref_id()
            .and_then(|b| ex.get(b))
            .and_then(|b| {
                b.record("FACE_BOUND")
                    .or_else(|| b.record("FACE_OUTER_BOUND"))
            })
            .and_then(|b| b.get(1))
            .and_then(Param::as_ref_id)
            .and_then(|l| ex.get(l))
        else {
            continue;
        };
        if let Some(edges) = l
            .record("EDGE_LOOP")
            .and_then(|l| l.get(1))
            .and_then(Param::as_list)
        {
            for oe in edges {
                let Some(ec) = oe
                    .as_ref_id()
                    .and_then(|o| ex.get(o))
                    .and_then(|o| o.record("ORIENTED_EDGE"))
                    .and_then(|o| o.get(3))
                    .and_then(Param::as_ref_id)
                    .and_then(|e| ex.get(e))
                    .and_then(|e| e.record("EDGE_CURVE"))
                else {
                    continue;
                };
                for k in [1, 2] {
                    if let Some(p) = ec.get(k).and_then(Param::as_ref_id).and_then(vertex) {
                        pts.push(p);
                    }
                }
            }
        } else if let Some(v) = l
            .record("VERTEX_LOOP")
            .and_then(|l| l.get(1))
            .and_then(Param::as_ref_id)
            .and_then(vertex)
        {
            pts.push(v);
        }
    }
    (pts, radius)
}

#[cfg(test)]
mod tests {
    use super::class;

    // Reference: CAx-IF Recommended Practices for PMI (AP242), limits_and_fits: letter in
    // form_variance, IT number in grade (`IT` prefix as some writers put it); and the NIST
    // MBE PMI FTC 10 AP242 edition 2 file, which writes the drawing's `G6` whole in
    // form_variance with grade empty (`LIMITS_AND_FITS('G6','hole','','')`).
    #[test]
    fn the_class_reads_split_and_whole() {
        assert_eq!(class("G", "6"), Some(("G".into(), 6)));
        assert_eq!(class("h", "IT6"), Some(("h".into(), 6)));
        assert_eq!(class("G6", ""), Some(("G".into(), 6)));
        assert_eq!(class("js11", ""), Some(("js".into(), 11)));
        assert_eq!(class("H", ""), None);
        assert_eq!(class("", "7"), None);
        assert_eq!(class("6", ""), None);
    }
}
