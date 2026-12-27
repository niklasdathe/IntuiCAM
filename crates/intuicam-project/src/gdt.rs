//! Geometrical tolerances judged on the profile IntuiSCAN measured.
//!
//! The scanner sees the outside of the part while it still turns in the chuck. For each
//! section it gives the mean radius, the centre of its least-squares circle and the form
//! left over ([`SectionForm`](crate::scan::SectionForm)). That is enough for what ISO
//! 1101:2017 defines on outside cylinders:
//!
//! | Characteristic | What is computed |
//! |---|---|
//! | roundness | between `p / (1 + 4/π)` and the peak-to-valley height `p` of the form |
//! | coaxiality, concentricity | twice the largest distance `d` of a section's centre from the datum axis |
//! | circular run-out | between `π/2·d` (and `p − 2·d`) and `2·d + p` in each section |
//! | total run-out | between the largest circular run-out (and the spread of the mean radii) and `max(r + d + form_max) − min(r − d + form_min)` over all sections |
//! | cylindricity | the same about the feature's own axis |
//!
//! The bounds are closed form. A section's outline about a point `d` off its centre is
//! `g(θ) = r + d·cos θ + f(θ)`, with `f` free of the first harmonic. Then
//! `∫ g·cos θ dθ = π·d`, and `∫ |cos θ| dθ = 4` gives a range of at least `π·d/2`; the
//! triangle inequality gives the upper bound. `p` is taken from single points, so their
//! noise adds to it; the lower bounds use `p` less six standard deviations of it. For roundness, moving the centre by `δ` to
//! the smallest zone `m` gives `δ ≤ 2·m/π`, hence `p ≤ m + 2·δ`.
//!
//! Differences from the standards, all of them stated in the report:
//!
//! * The datum axis is the least-squares line through the section centres of the datum
//!   feature, not the axis of the associated cylinder of ISO 5459.
//! * Nothing is filtered. ISO 12181-2 asks for 7 points per wave, 105 angles for 15 waves
//!   per turn (**unverified** against the text); nothing conforms with fewer.
//! * The error motion of the lathe's spindle is part of every value.
//!
//! Decisions follow ISO 14253-1:2017 §5.2–5.4: conforming when the upper bound and its
//! uncertainty are inside, not conforming when the lower bound is outside by more than its
//! own.

use std::f64::consts::PI;

use intuicam_analysis::features::Side;
use intuicam_analysis::TurnProfile;
use intuicam_cam::Decision;
use intuicam_geom::exact::{
    ExactSection, GeometricCharacteristic as G, GeometricSpecification, GeometricTolerance,
    SectionShape,
};
use serde::{Deserialize, Serialize};

use crate::scan::{radius_range, SectionForm, Station, Use};

/// Widest gap between neighbouring angles that still shows 15 waves per turn with 7
/// points each (module docs).
pub const FORM_GAP: f64 = 2.0 * PI / 105.0;

/// How far the planned radius may be from the modelled one, whose diameter is machined to
/// the middle of its tolerance (mm).
pub(crate) const SAME_RADIUS: f64 = 0.1;

/// A tolerance above this part of the diameter is taken for a wrong unit in the file: Open
/// CASCADE writes millimetre values with the unit metre.
const WIDEST: f64 = 0.1;

/// One geometrical tolerance judged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeometryCheck {
    /// The tolerance as the model gives it.
    pub tolerance: GeometricTolerance,
    /// The cylinder it is on: front end, back end and radius (mm).
    pub on: Option<[f64; 3]>,
    /// Whether that cylinder is outside or in a bore.
    pub side: Side,
    /// The value (mm): the upper bound where there are bounds.
    pub value_mm: Option<f64>,
    /// Lower and upper bound (mm); `None` for a coaxiality, which is measured itself.
    pub bounds_mm: Option<[f64; 2]>,
    /// Expanded uncertainty (k = 2) of the value (mm).
    pub uncertainty_mm: Option<f64>,
    /// Sections it was computed from.
    pub sections: usize,
    /// The ISO 14253-1 decision.
    pub decision: Decision,
    /// Why it was not measured or not proved.
    pub note: Option<String>,
}

impl GeometryCheck {
    /// As in words: `circular run-out 0.02 A`, `coaxiality Ø0.008 A`.
    #[must_use]
    pub fn label(&self) -> String {
        label(&self.tolerance)
    }
}

/// [`GeometryCheck::label`] of a tolerance.
pub(crate) fn label(t: &GeometricTolerance) -> String {
    let zone = if t.diametral { "Ø" } else { "" };
    let mut s = format!("{} {zone}{}", t.characteristic.name(), t.value);
    for d in &t.datums {
        s.push(' ');
        s.push_str(d);
    }
    s
}

/// Where a datum of the model is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatumPlace {
    /// Its letter.
    pub letter: String,
    /// Its first cylinder: front end, back end and radius (mm); `None` for another face.
    pub on: Option<[f64; 3]>,
    /// Whether that cylinder is outside or in a bore.
    pub side: Side,
}

/// The datums of `spec` on the part.
#[must_use]
pub fn datums(
    spec: &GeometricSpecification,
    section: Option<&ExactSection>,
    planned: &TurnProfile,
) -> Vec<DatumPlace> {
    spec.datums
        .iter()
        .map(|d| {
            let c = cylinders(&d.face_indices, section, planned).ok();
            let c = c.as_ref().and_then(|c| c.first());
            DatumPlace {
                letter: d.letter.clone(),
                on: c.map(|c| [c.front, c.back, c.radius]),
                side: c.map_or(Side::Outer, |c| c.side),
            }
        })
        .collect()
}

/// A cylinder of the part.
pub(crate) struct Cylinder {
    pub(crate) front: f64,
    pub(crate) back: f64,
    pub(crate) radius: f64,
    pub(crate) side: Side,
}

/// The cylinders of these faces, or what the faces are instead.
pub(crate) fn cylinders(
    faces: &[usize],
    section: Option<&ExactSection>,
    planned: &TurnProfile,
) -> Result<Vec<Cylinder>, &'static str> {
    let Some(section) = section else {
        return Err("the part has no exact faces");
    };
    let mut out: Vec<Cylinder> = Vec::new();
    let mut other = "a face that was not found in the part";
    for p in section
        .pieces
        .iter()
        .filter(|p| faces.contains(&p.face_index))
    {
        let SectionShape::Line { a, b } = p.shape else {
            other = "a rounded face";
            continue;
        };
        if (a.r - b.r).abs() > 1e-6 {
            other = if (a.z - b.z).abs() < 1e-6 {
                "an end face"
            } else {
                "a cone"
            };
            continue;
        }
        let (front, back) = (a.z.max(b.z), a.z.min(b.z));
        let mid = 0.5 * (front + back);
        let outside = radius_range(&planned.outer, mid, mid)
            .is_some_and(|(_, r)| (r - a.r).abs() < SAME_RADIUS);
        let c = Cylinder {
            front,
            back,
            radius: a.r,
            side: if outside { Side::Outer } else { Side::Inner },
        };
        // the two halves of a split cylinder are one
        let known = |o: &Cylinder| {
            (o.front - c.front).abs() < 1e-6
                && (o.back - c.back).abs() < 1e-6
                && (o.radius - c.radius).abs() < 1e-6
        };
        if !out.iter().any(known) {
            out.push(c);
        }
    }
    if out.is_empty() {
        Err(other)
    } else {
        Ok(out)
    }
}

/// A section the scanner measured completely.
#[derive(Clone, Copy)]
struct Section {
    z: f64,
    r: f64,
    /// Standard uncertainty of `r` (mm).
    u_r: f64,
    c: [f64; 2],
    /// Standard uncertainty of the centre in each direction (mm).
    u_c: f64,
    form: SectionForm,
}

impl Section {
    fn height(&self) -> f64 {
        self.form.form_max - self.form.form_min
    }

    /// The height without what the noise of single points adds to two extremes.
    fn surely(&self) -> f64 {
        (self.height() - 6.0 * self.noise()).max(0.0)
    }

    fn noise(&self) -> f64 {
        self.form.sigma_um * 1e-3
    }

    fn fine(&self) -> bool {
        self.form.theta_gap <= FORM_GAP + 1e-9
    }
}

/// The sections on `on`: those that show the form where there are at least two, else all.
fn sections(on: &[Cylinder], stations: &[Station]) -> Vec<Section> {
    let all: Vec<Section> = stations
        .iter()
        .filter(|s| s.used == Use::Compared)
        .filter(|s| on.iter().any(|c| s.z <= c.front && s.z >= c.back))
        .filter_map(|s| {
            Some(Section {
                z: s.z,
                r: 0.5 * s.measured_mm?,
                u_r: 0.25 * s.uncertainty_mm?,
                c: s.centre_mm?,
                u_c: s.form?.u_ecc_um * 1e-3,
                form: s.form?,
            })
        })
        .collect();
    let fine: Vec<Section> = all.iter().copied().filter(Section::fine).collect();
    if fine.len() >= 2 {
        fine
    } else {
        all
    }
}

/// The least-squares line through section centres.
struct Axis {
    z: f64,
    at: [f64; 2],
    slope: [f64; 2],
    n: f64,
    szz: f64,
    /// Standard deviation of a centre from the line (mm).
    s: f64,
}

impl Axis {
    /// `None` when the sections do not span a line.
    #[allow(clippy::cast_precision_loss)]
    fn through(sections: &[Section]) -> Option<Self> {
        let n = sections.len() as f64;
        let mean = |f: &dyn Fn(&Section) -> f64| sections.iter().map(f).sum::<f64>() / n;
        let z = mean(&|s| s.z);
        let szz = sections.iter().map(|s| (s.z - z).powi(2)).sum::<f64>();
        if sections.len() < 2 || szz < 1e-6 {
            return None;
        }
        let at = [mean(&|s| s.c[0]), mean(&|s| s.c[1])];
        let slope = [0, 1].map(|k| {
            sections
                .iter()
                .map(|s| (s.z - z) * (s.c[k] - at[k]))
                .sum::<f64>()
                / szz
        });
        let mut axis = Self {
            z,
            at,
            slope,
            n,
            szz,
            s: 0.0,
        };
        let left: f64 = sections.iter().map(|s| axis.distance(s).powi(2)).sum();
        // two directions of n centres, less the four numbers of the line
        let scatter = left / (2.0 * n - 4.0).max(1.0);
        axis.s = scatter.max(mean(&|s| s.u_c.powi(2))).sqrt();
        Some(axis)
    }

    fn distance(&self, s: &Section) -> f64 {
        let off = [0, 1].map(|k| s.c[k] - self.at[k] - self.slope[k] * (s.z - self.z));
        off[0].hypot(off[1])
    }

    /// Standard uncertainty of [`Axis::distance`] (mm).
    fn uncertainty(&self, s: &Section) -> f64 {
        let line = self.s.powi(2) * (1.0 / self.n + (s.z - self.z).powi(2) / self.szz);
        (line + s.u_c.powi(2)).sqrt()
    }
}

/// A bound with its expanded uncertainty (mm).
#[derive(Clone, Copy, Default)]
struct Bound {
    v: f64,
    u: f64,
}

/// The bound that says most: the one whose value less its uncertainty is largest.
fn strongest(b: impl IntoIterator<Item = Bound>) -> Bound {
    b.into_iter().fold(
        Bound::default(),
        |a, b| if b.v - b.u > a.v - a.u { b } else { a },
    )
}

fn largest(b: impl IntoIterator<Item = Bound>) -> Bound {
    b.into_iter().fold(
        Bound::default(),
        |a, b| if b.v + b.u > a.v + a.u { b } else { a },
    )
}

/// Lower bound of the smallest roundness zone of a section.
fn roundness_low(s: &Section) -> Bound {
    let k = 1.0 + 4.0 / PI;
    Bound {
        v: s.surely() / k,
        u: 2.0 * 2f64.sqrt() * s.noise() / k,
    }
}

/// Bounds of the circular run-out of a section about `axis`.
fn runout(s: &Section, axis: &Axis) -> [Bound; 2] {
    let (d, u) = (axis.distance(s), axis.uncertainty(s));
    let ends = 2f64.sqrt() * s.noise();
    let both = 2.0 * (2.0 * u).hypot(ends);
    let low = strongest([
        Bound {
            v: 0.5 * PI * d,
            u: PI * u,
        },
        Bound {
            v: (s.surely() - 2.0 * d).max(0.0),
            u: both,
        },
    ]);
    let up = Bound {
        v: 2.0 * d + s.height(),
        u: both,
    };
    [low, up]
}

/// Upper bound of the zone of all sections together about `axis`, and the lower one from
/// their mean radii.
fn zone(sections: &[Section], axis: &Axis) -> [Bound; 2] {
    let of = |key: &dyn Fn(&Section) -> f64| {
        sections
            .iter()
            .copied()
            .max_by(|a, b| key(a).total_cmp(&key(b)))
            .expect("not empty")
    };
    let out = |s: &Section| s.r + axis.distance(s) + s.form.form_max;
    let within = |s: &Section| s.r - axis.distance(s) + s.form.form_min;
    let (o, i) = (of(&out), of(&|s| -within(s)));
    let var = |s: &Section| s.u_r.powi(2) + axis.uncertainty(s).powi(2) + s.noise().powi(2);
    let up = Bound {
        v: out(&o) - within(&i),
        u: 2.0 * (var(&o) + var(&i)).sqrt(),
    };
    let (large, small) = (of(&|s| s.r), of(&|s| -s.r));
    let low = Bound {
        v: large.r - small.r,
        u: 2.0 * large.u_r.hypot(small.u_r),
    };
    [low, up]
}

/// Judges the tolerances of `spec` on the measured `stations`. `guideway` says whether the
/// uncertainty covers the straightness of the Z slide.
#[must_use]
pub fn evaluate(
    spec: &GeometricSpecification,
    section: Option<&ExactSection>,
    planned: &TurnProfile,
    stations: &[Station],
    guideway: bool,
) -> Vec<GeometryCheck> {
    spec.tolerances
        .iter()
        .map(|t| {
            let on = if t.faces.is_empty() {
                Err("an edge, an axis or a thread of the model, not on a face")
            } else {
                cylinders(&t.face_indices, section, planned)
            };
            let place = on.as_ref().ok().and_then(|c| c.first());
            let mut check = GeometryCheck {
                on: place.map(|c| [c.front, c.back, c.radius]),
                side: place.map_or(Side::Outer, |c| c.side),
                tolerance: t.clone(),
                value_mm: None,
                bounds_mm: None,
                uncertainty_mm: None,
                sections: 0,
                decision: Decision::Unmeasured,
                note: None,
            };
            let on = on.map_err(|what| format!("it is on {what}"));
            if let Err(why) =
                on.and_then(|on| judge(&mut check, &on, spec, section, planned, stations, guideway))
            {
                check.note = Some(why);
            }
            check
        })
        .collect()
}

/// Why the value of `t` cannot be trusted: a tight tolerance 1000 times too large can stay
/// under [`WIDEST`] and would pass a bad part (#646).
pub(crate) fn doubtful_unit(t: &GeometricTolerance) -> Option<String> {
    // without the noise of the conversion to mm
    let value = (t.value * 1e6).round() / 1e9;
    t.unit_doubtful.then(|| {
        format!(
            "the file gives it as {value} m although the part is in a smaller unit, so it \
             probably means {value} mm; correct the unit in the file"
        )
    })
}

/// Fills `check`, or says why the scan cannot judge it.
fn judge(
    check: &mut GeometryCheck,
    on: &[Cylinder],
    spec: &GeometricSpecification,
    exact: Option<&ExactSection>,
    planned: &TurnProfile,
    stations: &[Station],
    guideway: bool,
) -> Result<(), String> {
    let t = check.tolerance.clone();
    let about_datum = match t.characteristic {
        G::Roundness | G::Cylindricity => false,
        G::Coaxiality | G::Concentricity | G::CircularRunout | G::TotalRunout => true,
        _ => return Err("the scan is not evaluated for it".into()),
    };
    if on.iter().any(|c| c.side == Side::Inner) {
        return Err("it is in a bore, which the scanner does not see".into());
    }
    if let Some(why) = doubtful_unit(&t) {
        return Err(why);
    }
    if on.iter().any(|c| t.value > WIDEST * 2.0 * c.radius) {
        return Err(
            "it is over a tenth of the diameter; check the unit of tolerances in the file".into(),
        );
    }
    // material requirements widen the zone by the size: only "conforms" stays sure
    let material = |m: &String| {
        matches!(
            m.as_str(),
            "MAXIMUM_MATERIAL_REQUIREMENT" | "LEAST_MATERIAL_REQUIREMENT"
        )
    };
    if let Some(other) = t.all_modifiers().find(|m| !material(m)) {
        return Err(format!(
            "the modifier {} is not evaluated",
            other.to_lowercase().replace('_', " ")
        ));
    }
    let own = sections(on, stations);
    if own.is_empty() {
        return Err("the scan has no usable section on it, or not from enough angles".into());
    }
    let own_axis;
    let axis = if about_datum {
        own_axis = datum_axis(&t.datums, spec, exact, planned, stations)?;
        Some(&own_axis)
    } else if t.characteristic == G::Cylindricity {
        own_axis = Axis::through(&own).ok_or("the scan has only one section on it")?;
        Some(&own_axis)
    } else {
        None
    };
    let fine = own.iter().filter(|s| s.fine()).count() >= 2;
    let circular =
        |axis: &Axis, k: usize| own.iter().map(|s| runout(s, axis)[k]).collect::<Vec<_>>();
    let (low, up, bounded) = match (t.characteristic, axis) {
        (G::Coaxiality | G::Concentricity, Some(axis)) => {
            let v = largest(own.iter().map(|s| Bound {
                v: 2.0 * axis.distance(s),
                u: 4.0 * axis.uncertainty(s),
            }));
            (v, v, false)
        }
        (G::CircularRunout, Some(axis)) => (
            strongest(circular(axis, 0)),
            largest(circular(axis, 1)),
            true,
        ),
        (kind, Some(axis)) => {
            let [spread, up] = zone(&own, axis);
            let mut low = if kind == G::TotalRunout {
                circular(axis, 0)
            } else {
                own.iter().map(roundness_low).collect()
            };
            if guideway {
                low.push(spread);
            }
            (strongest(low), up, true)
        }
        (_, None) => {
            let up = largest(own.iter().map(|s| Bound {
                v: s.height(),
                u: 2.0 * 2f64.sqrt() * s.noise(),
            }));
            (strongest(own.iter().map(roundness_low)), up, true)
        }
    };
    check.sections = own.len();
    check.value_mm = Some(up.v);
    check.bounds_mm = bounded.then_some([low.v.min(up.v), up.v]);
    check.uncertainty_mm = Some(up.u);
    // the centre of a section needs fewer angles than its form
    let needs_form = !matches!(t.characteristic, G::Coaxiality | G::Concentricity);
    let compares_radii = matches!(t.characteristic, G::TotalRunout | G::Cylindricity);
    check.decision = if low.v - low.u > t.value {
        if t.all_modifiers().next().is_none() {
            Decision::NonConform
        } else {
            check.note = Some("the material requirement may allow more".into());
            Decision::Indeterminate
        }
    } else if up.v + up.u > t.value {
        Decision::Indeterminate
    } else if own.len() < 2 || (needs_form && !fine) {
        check.note = Some(
            "it needs two sections seen from at least 105 angles; stop the carriage there".into(),
        );
        Decision::Indeterminate
    } else if compares_radii && !guideway {
        check.note =
            Some("the scanner's uncertainty leaves out the straightness of the Z slide".into());
        Decision::Indeterminate
    } else {
        Decision::Conform
    };
    Ok(())
}

/// The axis of a datum system of one datum, single or common.
fn datum_axis(
    datums: &[String],
    spec: &GeometricSpecification,
    exact: Option<&ExactSection>,
    planned: &TurnProfile,
    stations: &[Station],
) -> Result<Axis, String> {
    let [only] = datums else {
        return Err(if datums.is_empty() {
            "it names no datum".into()
        } else {
            "a system of several datums is not evaluated".into()
        });
    };
    let mut on = Vec::new();
    for letter in only.split('-') {
        let d = spec
            .datums
            .iter()
            .find(|d| d.letter == letter)
            .ok_or_else(|| format!("the model has no datum {letter}"))?;
        let c = cylinders(&d.face_indices, exact, planned)
            .map_err(|what| format!("datum {letter} is on {what}"))?;
        if c.iter().any(|c| c.side == Side::Inner) {
            return Err(format!(
                "datum {letter} is in a bore, which the scanner does not see"
            ));
        }
        on.extend(c);
    }
    Axis::through(&sections(&on, stations))
        .ok_or_else(|| format!("the scan has too few usable sections on datum {only}"))
}
