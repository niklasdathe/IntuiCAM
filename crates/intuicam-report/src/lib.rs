//! The measurement report of a turned part.
//!
//! [`Report::new`] puts what IntuiSCAN measured ([`intuicam_project::scan`]) and what was
//! measured by hand ([`HandMeasurement`]) beside every characteristic the drawing asks for,
//! and [`Report::to_pdf`] prints it: the part drawn with its numbered sizes, the list of
//! results, and how they were obtained.
//!
//! No single standard fixes the look of a measurement report. What governs its parts:
//!
//! | Part | Standard |
//! |---|---|
//! | what a report has to say | ISO/IEC 17025:2017 §7.8.2, §7.8.3, §7.8.6 |
//! | the decision on each size | ISO 14253-1:2017 §5.2–5.4 |
//! | what "size" means | ISO 14405-1 (two-point size by default), ISO 8015 |
//! | limits | ISO 286-1/-2, ISO 2768-1 |
//! | geometrical tolerances and datums | ISO 1101, ISO 5459 ([`intuicam_project::gdt`]) |
//! | the drawing | ISO 128-2, ISO 128-3, ISO 129-1, ISO 6410-1, ISO 5455 (scales) |
//! | sheet and title block | ISO 5457 (A4), ISO 7200:2004 Tables 1–3, §6 |
//!
//! The clauses of ISO/IEC 17025, ISO 7200 and ISO 14405-1 were read from public summaries
//! and previews; those of ISO 128, 129-1, 5457 and 6410-1 are **unverified** against the
//! texts, as are those of ISO 1101 and 5459.
//!
//! The report never says more than was measured: a characteristic nobody measured is listed
//! as such and keeps the part from being declared conforming, a field nobody filled in reads
//! "not given", and simulated data is marked on every page.
//!
//! Host-independent: no clock and no files. The caller passes the date.

mod frame;
mod layout;
mod lettering;
mod pdf;

use intuicam_analysis::features::Side;
use intuicam_analysis::TurnProfile;
use intuicam_project::gdt::GeometryCheck;
use intuicam_project::scan::{MeasuredProfile, ScanReport, Use};
use intuicam_project::{
    Characteristic, Decision, DimensionKind, Job, JobError, ToleranceSource, ToleranceZone,
};
use intuicam_words::Language;
use serde::{Deserialize, Serialize};

/// What the report needs to know beyond the part and its measurements. Every field may stay
/// empty; the report then says "not given", and [`Report::missing`] names those the
/// standards require.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Header {
    /// Unique number of this report (ISO 7200 identification number).
    pub number: String,
    /// Date of issue, ISO 8601.
    pub issued: String,
    /// When the part was measured, ISO 8601.
    pub measured_on: String,
    /// Who issues the report: name and address (ISO 7200 legal owner).
    pub owner: String,
    /// Where the part was measured, if not at the owner's address.
    pub place: String,
    /// Name and contact of the customer.
    pub customer: String,
    /// Order the part belongs to.
    pub order: String,
    /// Drawing number.
    pub drawing: String,
    /// Revision of the drawing.
    pub revision: String,
    /// Serial or batch number of the very part measured.
    pub serial: String,
    /// Who made the report (ISO 7200 creator).
    pub creator: String,
    /// Who authorises it (ISO 7200 approval person).
    pub approved_by: String,
    /// Serial number of the scanner.
    pub scanner: String,
    /// Temperature of the part while it was measured (°C).
    pub temperature_c: Option<f64>,
    /// Remarks printed as they are.
    pub remarks: String,
    /// The scan comes from a simulation, whether or not its file says so.
    pub simulated: bool,
}

/// A characteristic measured by hand: with a caliper, a micrometer, a roughness tester.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandMeasurement {
    /// Its number in the report.
    pub characteristic: usize,
    /// Its nominal value, repeated so that a result cannot land on another characteristic
    /// after the drawing changed.
    pub nominal: f64,
    /// Every reading taken; none for a gauged thread.
    #[serde(default)]
    pub readings: Vec<f64>,
    /// Expanded uncertainty (k = 2) of a reading, in the unit of the characteristic.
    #[serde(default)]
    pub uncertainty: f64,
    /// For a thread: whether it passed its go and no-go gauges.
    #[serde(default)]
    pub gauge_passed: Option<bool>,
    /// The instrument, with its number.
    pub instrument: String,
}

/// Why a report cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error(transparent)]
    Job(#[from] JobError),
    #[error("measured by hand: there is no characteristic {0}")]
    NoSuchCharacteristic(usize),
    #[error("measured by hand: characteristic {no} is {is}, not {given}")]
    OtherNominal { no: usize, is: f64, given: f64 },
    #[error("measured by hand: characteristic {0} is given twice")]
    Twice(usize),
    #[error("measured by hand: characteristic {0} needs readings, an uncertainty above 0 and the instrument")]
    Incomplete(usize),
    #[error("measured by hand: characteristic {0} is a thread: give \"gauge_passed\" and the instrument, no readings")]
    NeedsGauge(usize),
}

/// What a characteristic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A diameter, outside or in the bore.
    Diameter,
    /// The diameter at the bottom of a groove.
    Groove,
    /// A distance from the front face.
    Length,
    /// A metric thread.
    Thread,
    /// The roughness Ra of the turned surfaces.
    Roughness,
    /// A geometrical tolerance.
    Geometry,
}

/// A measured value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Value {
    /// Mean; for a geometrical tolerance the deviation, or the most it can be.
    pub mean: f64,
    /// Smallest and largest local value; for a geometrical tolerance the bounds.
    pub range: Option<[f64; 2]>,
    /// Expanded uncertainty (k = 2).
    pub uncertainty: f64,
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Its number, the same in the drawing and in the list.
    pub no: usize,
    /// What it is.
    pub kind: Kind,
    /// Outside, or in the bore.
    pub side: Side,
    /// As on a drawing: `Ø20 h6`, `30 ±0.2`, `M20x1.5-6g`, `Ra 1.6`.
    pub label: String,
    /// Where the limits come from.
    pub source: String,
    /// Smallest and largest permitted value; `None` for a side without a limit.
    pub limits: [Option<f64>; 2],
    /// Nominal size; the limit itself for a roughness.
    pub nominal: f64,
    /// Where it is on the axis (mm, front and back end), if at one place.
    pub at: Option<[f64; 2]>,
    /// The result.
    pub value: Option<Value>,
    /// How it was measured, or why not.
    pub method: String,
    /// The decision.
    pub decision: Decision,
    /// The geometrical tolerance, as the model gives it, and where it is.
    pub geometry: Option<GeometryCheck>,
    /// Letter of the datum its cylinder is.
    pub datum: Option<String>,
}

/// The report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Who, when and where.
    pub header: Header,
    /// Name of the part.
    pub part: String,
    /// Its material.
    pub material: String,
    /// The lathe.
    pub machine: String,
    /// The characteristics.
    pub items: Vec<Item>,
    /// The scan the diameters come from.
    pub scan: ScanReport,
    /// Whether the data is simulated; `None` when the scanner's file does not say.
    pub simulated: Option<bool>,
    /// General tolerance (`ISO 2768-m`) for the notes.
    pub general_tolerance: String,
    #[serde(skip)]
    drawing: Drawing,
}

/// What is drawn of the part.
#[derive(Debug, Clone, Default, PartialEq)]
struct Drawing {
    outer: Vec<(f64, f64)>,
    section: Vec<(f64, f64)>,
    bored: bool,
    length: f64,
    radius: f64,
    /// Threads: side, then front, back and the radius of the root.
    threads: Vec<(Side, [f64; 3])>,
}

impl Drawing {
    fn new(p: &TurnProfile) -> Self {
        let pairs = |v: Vec<intuicam_geom::Zr>| v.iter().map(|p| (p.z, p.r)).collect::<Vec<_>>();
        Self {
            outer: pairs(p.outer.clone()),
            section: pairs(p.finished_section()),
            bored: !(p.inner.is_empty() && p.back_inner.is_empty()),
            length: p.length,
            radius: p.max_radius,
            threads: Vec::new(),
        }
    }
}

/// A number as on a drawing: at most `places` decimals, no trailing zeros.
fn trimmed(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        &s
    };
    if s == "-0" { "0" } else { s }.to_string()
}

/// The size as ISO 129-1 writes it, with its class or limit deviations.
fn label(prefix: &str, zone: &ToleranceZone) -> String {
    let n = trimmed(zone.nominal_mm, 3);
    let (lo, up) = (zone.lower_dev_mm, zone.upper_dev_mm);
    match &zone.source {
        ToleranceSource::Iso286(class) => format!("{prefix}{n} {class}"),
        _ if (lo + up).abs() < 1e-9 => format!("{prefix}{n} ±{}", trimmed(up, 4)),
        _ => {
            let dev = |v: f64| {
                let s = trimmed(v, 4);
                if v > 0.0 {
                    format!("+{s}")
                } else {
                    s
                }
            };
            format!("{prefix}{n} {}/{}", dev(up), dev(lo))
        }
    }
}

fn item(c: &Characteristic, scan: &ScanReport) -> Item {
    let (kind, prefix) = match c.kind {
        DimensionKind::OuterDiameter | DimensionKind::InnerDiameter => (Kind::Diameter, "Ø"),
        DimensionKind::GrooveDiameter => (Kind::Groove, "Ø"),
        DimensionKind::OverallLength | DimensionKind::ShoulderPosition => (Kind::Length, ""),
    };
    let checked = (kind != Kind::Length && c.side == Side::Outer)
        .then(|| {
            scan.diameters.iter().find(|d| {
                (d.z_front - c.z_front).abs() < 1e-6 && (d.z_back - c.z_back).abs() < 1e-6
            })
        })
        .flatten();
    let length = (kind == Kind::Length && c.side == Side::Outer)
        .then(|| scan.length(c.z_front, c.z_back))
        .flatten();
    let value = checked.and_then(|d| {
        Some(Value {
            mean: d.mean_mm?,
            range: d.local_mm,
            uncertainty: d.uncertainty_mm?,
        })
    });
    let value = value.or(length.map(|l| Value {
        mean: l.length_mm,
        range: None,
        uncertainty: l.uncertainty_mm,
    }));
    let method = match (checked, kind, c.side) {
        (Some(d), ..) if d.compared > 0 => format!(
            "optical scan, {} sections over {:.0} % of the length",
            d.compared,
            // rounded down: 99.6 % is not all of it
            (d.covered * 100.0 + 1e-6).floor()
        ),
        (_, Kind::Length, _) if length.is_some() => {
            let left_out = scan.axial_excluded_text();
            if left_out.is_empty() {
                "optical scan, between two faces".into()
            } else {
                format!("optical scan, between two faces; U leaves out {left_out}")
            }
        }
        (_, _, Side::Inner) => "not measured: the scanner sees the outside only".into(),
        (_, Kind::Length, _) if scan.axial.is_none() => {
            "not measured: the scan states no uncertainty along the axis".into()
        }
        (_, Kind::Length, _) => "not measured: the scan does not show both faces".into(),
        _ => "not measured: no usable sample of the scan lies on it".into(),
    };
    let datum = scan.datums.iter().find(|d| {
        kind == Kind::Diameter
            && d.side == c.side
            && d.on.is_some_and(|[front, back, r]| {
                // chamfers and radii shorten the one or the other
                let mid = 0.5 * (front + back);
                mid <= c.z_front && mid >= c.z_back && (2.0 * r - c.zone.nominal_mm).abs() < 0.1
            })
    });
    Item {
        no: 0,
        kind,
        side: c.side,
        label: label(prefix, &c.zone),
        source: match c.zone.source {
            ToleranceSource::Iso286(_) => "ISO 286-2".into(),
            _ => c.zone.source.to_string(),
        },
        limits: [Some(c.zone.lower_limit()), Some(c.zone.upper_limit())],
        nominal: c.zone.nominal_mm,
        at: Some([c.z_front, c.z_back]),
        decision: match (&value, checked, length) {
            (Some(_), Some(d), _) => d.decision,
            (_, _, Some(l)) => c.zone.evaluate(l.length_mm, l.length_mm, l.uncertainty_mm),
            _ => Decision::Unmeasured,
        },
        value,
        method,
        geometry: None,
        datum: datum.map(|d| d.letter.clone()),
    }
}

fn geometry_item(c: &GeometryCheck) -> Item {
    let t = &c.tolerance;
    let value = c.value_mm.zip(c.uncertainty_mm).map(|(v, u)| Value {
        mean: v,
        range: c.bounds_mm,
        uncertainty: u,
    });
    let mut method = match (&value, &c.note) {
        (Some(_), _) => format!("optical scan, {} sections", c.sections),
        (None, Some(why)) => format!("not measured: {why}"),
        (None, None) => "not measured".into(),
    };
    if let (Some(_), Some(why)) = (&value, &c.note) {
        method.push_str("; ");
        method.push_str(why);
    }
    let words = |m: &String| m.to_lowercase().replace('_', " ");
    let mut names: Vec<String> = t.modifiers.iter().map(words).collect();
    for d in &t.datum_modifiers {
        let of_datum = |m| format!("{} ({})", words(m), d.datum);
        names.extend(d.modifiers.iter().map(of_datum));
    }
    if !names.is_empty() {
        method.push_str(&format!("; modifiers of the model: {}", names.join(", ")));
    }
    Item {
        no: 0,
        kind: Kind::Geometry,
        side: c.side,
        label: c.label(),
        source: t.characteristic.name().into(),
        limits: [None, Some(t.value)],
        nominal: t.value,
        at: c.on.map(|[front, back, _]| [front, back]),
        value,
        method,
        decision: c.decision,
        geometry: Some(c.clone()),
        datum: None,
    }
}

/// ISO 14253-1:2017 §5.2–5.4 on readings whose limits may be one-sided.
fn judge(limits: [Option<f64>; 2], lo: f64, hi: f64, u: f64) -> Decision {
    let lower = limits[0].unwrap_or(f64::NEG_INFINITY);
    let upper = limits[1].unwrap_or(f64::INFINITY);
    if lo < lower - u || hi > upper + u {
        Decision::NonConform
    } else if lo >= lower + u && hi <= upper - u {
        Decision::Conform
    } else {
        Decision::Indeterminate
    }
}

impl Report {
    /// Collects the report of `job`'s part from its scan and what was measured by hand.
    ///
    /// The numbers run through the diameters front to back, the lengths, the threads, the
    /// roughness and the geometrical tolerances, and depend on the drawing only, not on what was measured.
    ///
    /// # Errors
    ///
    /// Those of [`Job::compare_scan`], and a hand measurement that does not fit
    /// ([`ReportError`]).
    pub fn new(
        job: &mut Job,
        measured: &MeasuredProfile,
        header: Header,
        by_hand: &[HandMeasurement],
    ) -> Result<Self, ReportError> {
        let scan = job.compare_scan(measured)?;
        let mut items: Vec<Item> = job
            .characteristics()?
            .iter()
            .map(|c| item(c, &scan))
            .collect();
        let mut drawing = Drawing::new(&job.finished()?.profile);
        let zones = job.thread_zones()?;
        for (t, zone) in job.settings.threads.iter().zip(zones) {
            let at = zone.map(|[back, front, ..]| [front, back]);
            let side = if t.thread.internal {
                Side::Inner
            } else {
                Side::Outer
            };
            if let Some([f, b]) = at {
                let root = if t.thread.internal {
                    t.thread.diameter
                } else {
                    t.thread.minor_diameter()
                };
                drawing.threads.push((side, [f, b, 0.5 * root]));
            }
            items.push(Item {
                no: 0,
                kind: Kind::Thread,
                side,
                label: t.thread.designation(),
                source: "ISO 965-1, limits of the pitch diameter".into(),
                limits: t
                    .thread
                    .pitch_diameter_limits()
                    .map_or([None; 2], |l| l.map(Some)),
                nominal: t.thread.diameter,
                at,
                value: None,
                method: if at.is_some() {
                    "not measured: needs a thread gauge (go and no-go)".into()
                } else {
                    "not measured: the part has no cylinder for it".into()
                },
                decision: Decision::Unmeasured,
                geometry: None,
                datum: None,
            });
        }
        let ra = job.settings.quality.roughness_ra_um;
        items.push(Item {
            no: 0,
            kind: Kind::Roughness,
            side: Side::Outer,
            label: format!("Ra {}", trimmed(ra, 3)),
            source: "all turned surfaces, µm".into(),
            limits: [None, Some(ra)],
            nominal: ra,
            at: None,
            value: None,
            method: "not measured: needs a roughness tester".into(),
            decision: Decision::Unmeasured,
            geometry: None,
            datum: None,
        });
        items.extend(scan.geometry.iter().map(geometry_item));
        for (i, it) in items.iter_mut().enumerate() {
            it.no = i + 1;
        }
        for (i, m) in by_hand.iter().enumerate() {
            let no = m.characteristic;
            if by_hand[..i].iter().any(|o| o.characteristic == no) {
                return Err(ReportError::Twice(no));
            }
            let it = no
                .checked_sub(1)
                .and_then(|i| items.get_mut(i))
                .ok_or(ReportError::NoSuchCharacteristic(no))?;
            apply(it, m)?;
        }
        let q = job.settings.quality;
        let simulated = match measured.source.as_deref() {
            _ if header.simulated => Some(true),
            Some(s) => Some(s == "sim"),
            None => None,
        };
        Ok(Self {
            part: job.part_name().to_string(),
            material: job.settings.material.name.clone(),
            machine: job.settings.machine.name.clone(),
            general_tolerance: ToleranceSource::Iso2768(q.general_tolerance).to_string(),
            header,
            items,
            scan,
            simulated,
            drawing,
        })
    }

    /// The decision on the part: it does not conform when one characteristic does not; it
    /// conforms only when every one was measured and proved.
    #[must_use]
    pub fn decision(&self) -> Decision {
        let has = |d| self.items.iter().any(|i| i.decision == d);
        [
            Decision::NonConform,
            Decision::Unmeasured,
            Decision::Indeterminate,
        ]
        .into_iter()
        .find(|d| has(*d))
        .unwrap_or(Decision::Conform)
    }

    /// Number of characteristics with this decision.
    #[must_use]
    pub fn count(&self, d: Decision) -> usize {
        self.items.iter().filter(|i| i.decision == d).count()
    }

    /// The fields ISO/IEC 17025 §7.8.2.1 or ISO 7200 require that nobody filled in.
    #[must_use]
    pub fn missing(&self) -> Vec<&'static str> {
        let h = &self.header;
        [
            (&h.number, "report number"),
            (&h.issued, "date of issue"),
            (&h.measured_on, "date of measurement"),
            (&h.owner, "issuer (name and address)"),
            (&h.customer, "customer"),
            (&h.serial, "serial or batch number of the part"),
            (&h.creator, "creator"),
            (&h.approved_by, "approval person"),
            (&h.scanner, "serial number of the scanner"),
        ]
        .into_iter()
        .filter(|(v, _)| v.trim().is_empty())
        .map(|(_, name)| name)
        .collect()
    }

    /// Samples of the scan that were not used, with the reason.
    fn left_out(&self) -> Vec<(usize, &'static str)> {
        let n = |u| self.scan.count(u);
        [
            (n(Use::Flagged), "flagged unreliable by the scanner"),
            (
                n(Use::Incomplete) + self.scan.unplaced,
                "with a value missing",
            ),
            (n(Use::AtStep), "next to a step"),
            (n(Use::OnThread), "on a thread"),
            (n(Use::OffPart), "off the part"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .collect()
    }

    /// The report as a PDF file (A4), in English.
    #[must_use]
    pub fn to_pdf(&self) -> Vec<u8> {
        self.to_pdf_in(Language::English)
    }

    /// The report as a PDF file (A4). What the header and the part's file say stays as written.
    #[must_use]
    pub fn to_pdf_in(&self, language: Language) -> Vec<u8> {
        layout::pdf(self, language)
    }
}

/// Enters a hand measurement. It replaces what the scan said, and the line says so.
fn apply(it: &mut Item, m: &HandMeasurement) -> Result<(), ReportError> {
    if (it.nominal - m.nominal).abs() > 5e-4 {
        return Err(ReportError::OtherNominal {
            no: it.no,
            is: it.nominal,
            given: m.nominal,
        });
    }
    if it.kind == Kind::Thread {
        let passed = m
            .gauge_passed
            .filter(|_| m.readings.is_empty() && !m.instrument.trim().is_empty())
            .ok_or(ReportError::NeedsGauge(it.no))?;
        (it.decision, it.method) = if passed {
            (
                Decision::Conform,
                format!("gauged, {}: passed", m.instrument),
            )
        } else {
            (
                Decision::NonConform,
                format!("gauged, {}: failed", m.instrument),
            )
        };
        return Ok(());
    }
    let ok = m.gauge_passed.is_none()
        && !m.readings.is_empty()
        && m.readings.iter().all(|r| r.is_finite())
        && m.uncertainty.is_finite()
        && m.uncertainty > 0.0
        && !m.instrument.trim().is_empty();
    if !ok {
        return Err(ReportError::Incomplete(it.no));
    }
    let lo = m.readings.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = m.readings.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    #[allow(clippy::cast_precision_loss)]
    let mean = m.readings.iter().sum::<f64>() / m.readings.len() as f64;
    let mut method = match m.readings.len() {
        1 => format!("by hand, {}, 1 reading", m.instrument),
        n => format!("by hand, {}, {} readings", m.instrument, n),
    };
    if let Some(v) = &it.value {
        method.push_str(&format!(
            "; replaces the scan ({:.4}, {})",
            v.mean,
            layout::word(it.decision)
        ));
    }
    it.decision = judge(it.limits, lo, hi, m.uncertainty);
    it.value = Some(Value {
        mean,
        range: Some([lo, hi]),
        uncertainty: m.uncertainty,
    });
    it.method = method;
    Ok(())
}
