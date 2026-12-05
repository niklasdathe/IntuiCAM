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
//! Explicit limits (`tolerance_value`) on the same dimension are returned alongside, so a
//! caller can compare them with ISO 286.

use serde::{Deserialize, Serialize};
use solidcore_step::p21::{Entity, Exchange, Param};
use solidcore_step::units::{unit_factor, UnitKind};

/// A size with an ISO 286 class in a STEP file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToleranceCallout {
    /// The size's name in the file (`diameter`, `radius`, …).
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
}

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
        let Some(grade) = text(2)
            .trim_start_matches("IT")
            .trim_start_matches("it")
            .parse::<u8>()
            .ok()
        else {
            continue;
        };
        let raw = text(0);
        if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_alphabetic()) {
            continue;
        }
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
        });
    }
    out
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
