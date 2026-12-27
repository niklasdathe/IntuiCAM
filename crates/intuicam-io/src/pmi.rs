//! Toleranced sizes from a STEP file's semantic PMI (ISO 10303-242): the ISO 286
//! classes a drawing callout such as `Ø20 h6` carries in the model, and the explicit
//! limits of a size toleranced as `Ø20 ±0.02`, `Ø20 +0.05/−0.10` or `Ø34.8–35.2`.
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
//! A size with explicit limit deviations has a `plus_minus_tolerance` whose range is a
//! `tolerance_value` (lower bound, upper bound: measures relative to the nominal value).
//! A limit dimension has no tolerance entity: its representation holds measures named
//! `'lower limit'` and `'upper limit'` (CAx-IF recommended practice, value ranges). Both
//! are returned as `limits`, also alongside a class, so a caller can compare them with
//! ISO 286. A size with neither (a basic or reference dimension) is left out.

use solidcore_step::p21::{Entity, Exchange, Param};
use solidcore_step::units::{unit_factor, UnitKind};

/// A metre in mm, less what rounding may take off.
const METRE: f64 = 999.0;

pub use intuicam_geom::exact::{
    DatumFeature, DatumModifiers, GeometricCharacteristic, GeometricSpecification,
    GeometricTolerance, ToleranceCallout,
};

/// The toleranced sizes of an exchange structure, in file order: those with an ISO 286
/// class, those with explicit limit deviations only (`Ø20 ±0.02`), and limit dimensions
/// (`Ø34.8–35.2`). Sizes whose name, nominal value or tolerance cannot be read are left
/// out, as are sizes with no tolerance (basic or reference dimensions).
#[must_use]
pub fn tolerance_callouts(ex: &Exchange) -> Vec<ToleranceCallout> {
    // the plus_minus_tolerances of each dimension, in file order
    let mut tolerances: std::collections::HashMap<u64, Vec<(u64, &Entity)>> =
        std::collections::HashMap::new();
    for (id, e) in &ex.entities {
        let Some(p) = e.record("PLUS_MINUS_TOLERANCE") else {
            continue;
        };
        let (Some(range), Some(dim)) = (
            p.first().and_then(Param::as_ref_id),
            p.get(1).and_then(Param::as_ref_id),
        ) else {
            continue;
        };
        if let Some(r) = ex.get(range) {
            tolerances.entry(dim).or_default().push((*id, r));
        }
    }
    let mut out = Vec::new();
    for (dim, e) in &ex.entities {
        let dim = *dim;
        let Some((_, size)) = size_record(e) else {
            continue;
        };
        let Some(values) = size_values(ex, dim) else {
            continue;
        };
        let Some(nominal) = values.nominal else {
            continue;
        };
        let ranges = tolerances.get(&dim).map_or(&[][..], Vec::as_slice);
        let class = ranges.iter().find_map(|(_, r)| {
            let laf = r.record("LIMITS_AND_FITS")?;
            let text = |i: usize| laf.get(i).and_then(Param::as_str).unwrap_or("").trim();
            let (raw, grade) = class(text(0), text(2))?;
            let letter = match text(1).to_ascii_lowercase().as_str() {
                "hole" => raw.to_ascii_uppercase(),
                "shaft" => raw.to_ascii_lowercase(),
                _ => raw.clone(),
            };
            Some((letter, grade))
        });
        let explicit = ranges.iter().find_map(|(_, r)| {
            let t = r.record("TOLERANCE_VALUE")?;
            let bound = |i: usize| measure(ex, ex.get(t.get(i)?.as_ref_id()?)?);
            let (lo, hi) = (bound(0)?, bound(1)?);
            (lo <= hi).then_some((lo, hi))
        });
        let limits = explicit.or_else(|| {
            let (lo, hi) = (values.lower?, values.upper?);
            (lo <= hi).then_some((lo - nominal, hi - nominal))
        });
        let (letter, grade) = match (class, limits) {
            (Some(c), _) => c,
            (None, Some(_)) => (String::new(), 0),
            (None, None) => continue,
        };
        out.push(ToleranceCallout {
            size: size.to_string(),
            nominal,
            letter,
            grade,
            limits,
            faces: attached_faces(ex, dim),
            face_indices: Vec::new(),
        });
    }
    out
}

/// The shape aspect a size applies to and its name: a `dimensional_size`
/// (`applies_to`, `name`) or a `dimensional_size_with_datum_feature`, which is its own
/// shape aspect (`shape_aspect` attributes first, then `applies_to` and `name`; ISO
/// 10303-242 and the NIST STC 07 file).
fn size_record(e: &Entity) -> Option<(u64, &str)> {
    let (p, at) = if let Some(p) = e.record("DIMENSIONAL_SIZE") {
        (p, 0)
    } else {
        (e.record("DIMENSIONAL_SIZE_WITH_DATUM_FEATURE")?, 4)
    };
    Some((
        p.get(at).and_then(Param::as_ref_id)?,
        p.get(at + 1).and_then(Param::as_str)?,
    ))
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
/// a bare number, in its unit): a complex instance with a `measure_with_unit` record, or
/// a simple `length_measure_with_unit` (as NIST's FTC 10 and STC 07 files write the
/// bounds of a `tolerance_value`).
fn measure(ex: &Exchange, e: &Entity) -> Option<f64> {
    let m = e
        .record("MEASURE_WITH_UNIT")
        .or_else(|| e.record("LENGTH_MEASURE_WITH_UNIT"))?;
    let v = match m.first()? {
        Param::Typed(_, inner) => inner.first()?.as_f64()?,
        other => other.as_f64()?,
    };
    Some(v * length_unit(ex, e).unwrap_or(1.0))
}

/// Millimetres per unit of a measure item, `None` when it names no length unit.
fn length_unit(ex: &Exchange, e: &Entity) -> Option<f64> {
    let m = e
        .record("MEASURE_WITH_UNIT")
        .or_else(|| e.record("LENGTH_MEASURE_WITH_UNIT"))?;
    match unit_factor(ex, m.get(1).and_then(Param::as_ref_id)?)? {
        (UnitKind::Length, f) => Some(f),
        _ => None,
    }
}

/// Whether some shape of the file is in metres (or a larger unit): the unit of the
/// representation context (ISO 10303-43) of its shape representations.
fn shape_in_metres(ex: &Exchange) -> bool {
    ex.entities.values().any(|e| {
        e.records.iter().any(|r| {
            r.name.ends_with("SHAPE_REPRESENTATION")
                && r.params
                    .get(2)
                    .and_then(Param::as_ref_id)
                    .is_some_and(|c| solidcore_step::units::context(ex, c).units.len >= METRE)
        })
    })
}

/// The values of a size's `dimensional_characteristic_representation` (mm): its
/// `'nominal value'` and, for a limit dimension, its `'lower limit'` and `'upper limit'`
/// (CAx-IF Recommended Practices for PMI (AP242), dimension values and value ranges).
#[derive(Default)]
struct SizeValues {
    nominal: Option<f64>,
    lower: Option<f64>,
    upper: Option<f64>,
}

/// The values of dimension `dim`, `None` if it has no representation. With a single
/// unnamed measure that measure is the nominal value; with only the two limits the
/// nominal value is their mean.
fn size_values(ex: &Exchange, dim: u64) -> Option<SizeValues> {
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
            .filter(|i| i.has("MEASURE_WITH_UNIT") || i.has("LENGTH_MEASURE_WITH_UNIT"))
            .collect();
        let named = |name: &str| {
            items
                .iter()
                .find(|i| {
                    i.record("REPRESENTATION_ITEM")
                        .and_then(|r| r.first())
                        .and_then(Param::as_str)
                        == Some(name)
                })
                .and_then(|i| measure(ex, i))
        };
        let mut v = SizeValues {
            nominal: named("nominal value"),
            lower: named("lower limit"),
            upper: named("upper limit"),
        };
        if v.nominal.is_none() {
            v.nominal = match (items.as_slice(), v.lower, v.upper) {
                (_, Some(lo), Some(hi)) => Some((lo + hi) / 2.0),
                ([only], _, _) => measure(ex, only),
                _ => None,
            };
        }
        return Some(v);
    }
    None
}

/// STEP ids of the `ADVANCED_FACE`s dimension `dim` applies to, in file order.
fn attached_faces(ex: &Exchange, dim: u64) -> Vec<u64> {
    ex.get(dim)
        .and_then(size_record)
        .map_or_else(Vec::new, |(aspect, _)| faces_of_aspect(ex, aspect))
}

/// The geometrical tolerances of an exchange structure and its datum features (ISO
/// 10303-242 `geometric_tolerance`, `datum_system`, `datum`; CAx-IF Recommended Practices
/// for PMI (AP242), 6). Their `face_indices` are left empty.
#[must_use]
pub fn geometric_specification(ex: &Exchange) -> GeometricSpecification {
    use GeometricCharacteristic as G;
    const KINDS: [(&str, G); 15] = [
        ("STRAIGHTNESS_TOLERANCE", G::Straightness),
        ("FLATNESS_TOLERANCE", G::Flatness),
        ("ROUNDNESS_TOLERANCE", G::Roundness),
        ("CYLINDRICITY_TOLERANCE", G::Cylindricity),
        ("LINE_PROFILE_TOLERANCE", G::LineProfile),
        ("SURFACE_PROFILE_TOLERANCE", G::SurfaceProfile),
        ("PARALLELISM_TOLERANCE", G::Parallelism),
        ("PERPENDICULARITY_TOLERANCE", G::Perpendicularity),
        ("ANGULARITY_TOLERANCE", G::Angularity),
        ("POSITION_TOLERANCE", G::Position),
        ("CONCENTRICITY_TOLERANCE", G::Concentricity),
        ("COAXIALITY_TOLERANCE", G::Coaxiality),
        ("SYMMETRY_TOLERANCE", G::Symmetry),
        ("CIRCULAR_RUNOUT_TOLERANCE", G::CircularRunout),
        ("TOTAL_RUNOUT_TOLERANCE", G::TotalRunout),
    ];
    // tolerances whose zone is round
    let mut round = Vec::new();
    for e in ex.entities.values() {
        let Some(z) = e.record("TOLERANCE_ZONE") else {
            continue;
        };
        let form = z
            .get(5)
            .and_then(Param::as_ref_id)
            .and_then(|f| ex.get(f))
            .and_then(|f| f.record("TOLERANCE_ZONE_FORM"))
            .and_then(|f| f.first())
            .and_then(Param::as_str);
        if form.is_some_and(|f| f.starts_with("cylindrical") || f.starts_with("spherical")) {
            let of = z.get(4).and_then(Param::as_list).unwrap_or(&[]);
            round.extend(of.iter().filter_map(Param::as_ref_id));
        }
    }
    let mut out = GeometricSpecification::default();
    let metres_are_usual = shape_in_metres(ex);
    for (id, e) in &ex.entities {
        if let Some((record, characteristic)) = KINDS.iter().find(|k| e.has(k.0)) {
            // name, description, magnitude, toleranced aspect; then, on a simple instance,
            // the datum systems
            let own = e.record("GEOMETRIC_TOLERANCE").or_else(|| e.record(record));
            let magnitude = own
                .and_then(|p| p.get(2))
                .and_then(Param::as_ref_id)
                .and_then(|m| ex.get(m));
            let value = magnitude.and_then(|m| measure(ex, m));
            let (Some(own), Some(value)) = (own, value.filter(|v| *v >= 0.0)) else {
                continue;
            };
            let unit = magnitude.and_then(|m| length_unit(ex, m));
            let aspect = own.get(3).and_then(Param::as_ref_id);
            // on a dimension: on what that dimension applies to
            let aspect = aspect.map(|a| {
                ex.get(a)
                    .filter(|d| d.has("DIMENSIONAL_SIZE"))
                    .and_then(size_record)
                    .map_or(a, |(of, _)| of)
            });
            let mut modifiers = Vec::new();
            if let Some(p) = e.record("GEOMETRIC_TOLERANCE_WITH_MODIFIERS") {
                enumerations(p, &mut modifiers);
            }
            let systems = e
                .record("GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE")
                .and_then(|p| p.first())
                .or_else(|| own.get(4))
                .and_then(Param::as_list)
                .unwrap_or(&[]);
            let (mut datums, mut datum_modifiers) = (Vec::new(), Vec::new());
            for s in systems.iter().filter_map(|s| ex.get(s.as_ref_id()?)) {
                let Some(parts) = s.record("DATUM_SYSTEM").and_then(|p| p.get(4)) else {
                    continue;
                };
                for c in parts.as_list().unwrap_or(&[]) {
                    datums.push(datum_letters(ex, c, &mut datum_modifiers, 0).join("-"));
                }
            }
            out.tolerances.push(GeometricTolerance {
                characteristic: *characteristic,
                value,
                unit_doubtful: !metres_are_usual && unit.is_some_and(|u| u >= METRE),
                diametral: round.contains(id),
                datums,
                modifiers,
                datum_modifiers,
                faces: aspect.map_or_else(Vec::new, |a| faces_of_aspect(ex, a)),
                face_indices: Vec::new(),
            });
        } else if let Some(letter) = datum_letter(e) {
            // its features: `shape_aspect_relationship` (feature, datum)
            let mut faces = Vec::new();
            for r in ex.entities.values() {
                let Some(r) = r.record("SHAPE_ASPECT_RELATIONSHIP") else {
                    continue;
                };
                if r.get(3).and_then(Param::as_ref_id) == Some(*id) {
                    if let Some(feature) = r.get(2).and_then(Param::as_ref_id) {
                        faces.extend(faces_of_aspect(ex, feature));
                    }
                }
            }
            out.datums.push(DatumFeature {
                letter: letter.to_string(),
                faces,
                face_indices: Vec::new(),
            });
        }
    }
    out
}

/// The letter of a `datum`: its own attribute, after the four of `shape_aspect`.
fn datum_letter(e: &Entity) -> Option<&str> {
    let p = e.record("DATUM")?;
    p.get(4).or_else(|| p.first())?.as_str()
}

/// The letters behind a compartment or element of a datum system (its `base`: a datum, or
/// the list of a common datum), and the modifiers of each on the way.
fn datum_letters(
    ex: &Exchange,
    p: &Param,
    modifiers: &mut Vec<DatumModifiers>,
    depth: usize,
) -> Vec<String> {
    if depth > 8 {
        return Vec::new();
    }
    if let Param::List(l) | Param::Typed(_, l) = p {
        return l
            .iter()
            .flat_map(|i| datum_letters(ex, i, modifiers, depth + 1))
            .collect();
    }
    let Some(e) = p.as_ref_id().and_then(|i| ex.get(i)) else {
        return Vec::new();
    };
    if let Some(l) = datum_letter(e) {
        return vec![l.to_string()];
    }
    let Some(r) = e
        .record("DATUM_REFERENCE_COMPARTMENT")
        .or_else(|| e.record("DATUM_REFERENCE_ELEMENT"))
    else {
        return Vec::new();
    };
    let letters = r.get(4).map_or_else(Vec::new, |base| {
        datum_letters(ex, base, modifiers, depth + 1)
    });
    let mut own = Vec::new();
    enumerations(r.get(5..).unwrap_or(&[]), &mut own);
    if !own.is_empty() {
        modifiers.push(DatumModifiers {
            datum: letters.join("-"),
            modifiers: own,
        });
    }
    letters
}

/// The enumeration values in `p`, however deep.
fn enumerations(p: &[Param], out: &mut Vec<String>) {
    for i in p {
        match i {
            Param::List(l) | Param::Typed(_, l) => enumerations(l, out),
            Param::Enum(e) => out.push(e.trim_matches('.').to_string()),
            _ => {}
        }
    }
}

/// STEP ids of the `ADVANCED_FACE`s of a shape aspect, in file order: those that
/// `geometric_item_specific_usage` attaches to it or, for a composite aspect, to its
/// members.
fn faces_of_aspect(ex: &Exchange, aspect: u64) -> Vec<u64> {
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

/// The position of the `VERTEX_POINT` `e`, in file units.
fn vertex_point(ex: &Exchange, e: &Entity) -> Option<[f64; 3]> {
    let point = e.record("VERTEX_POINT")?.get(1)?.as_ref_id()?;
    let c = ex
        .get(point)?
        .record("CARTESIAN_POINT")?
        .get(1)?
        .as_list()?;
    Some([
        c.first()?.as_f64()?,
        c.get(1)?.as_f64()?,
        c.get(2)?.as_f64()?,
    ])
}

/// The positions of all `VERTEX_POINT`s of the file, in file units.
#[must_use]
pub fn vertex_points(ex: &Exchange) -> Vec<[f64; 3]> {
    let all = ex.entities.values();
    all.filter_map(|e| vertex_point(ex, e)).collect()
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
    let vertex = |v: u64| vertex_point(ex, ex.get(v)?);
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
