//! The profile IntuiSCAN measured on a turned part, and its comparison with the planned one.
//!
//! IntuiSCAN (the optical profile scanner of the Intui lathe toolchain) writes the
//! silhouette of a turning part as `profile-v1.json`. The format is its
//! `docs/formats/edges-v1.md`, section "profile-v1.json"; IntuiCAM reads it with
//! [`MeasuredProfile::from_json`] and compares it with the plan in
//! [`Job::compare_scan`](crate::Job::compare_scan).
//!
//! What counts and what does not:
//!
//! * A sample with **any** flag set is never used, whatever the bit means, so a bit a later
//!   scanner adds is respected too. The same goes for a sample with a value missing.
//! * A sample next to a step of the *planned* contour, outside the part or on a thread is
//!   left out as well: there is no single planned radius to compare it with.
//! * Every sample left out is counted with its reason ([`Use`]).
//!
//! Each outside diameter is judged by the ISO 14253-1:2017 §5.2–5.4 decision rules
//! ([`ToleranceZone::evaluate`]) with the sample's own expanded uncertainty. The scanner
//! sees the outside only, so bores are never judged.
//!
//! A size without a modifier is a **two-point size** (ISO 14405-1, the ISO default
//! specification operator for linear size): every local diameter has to lie within the
//! limits. The file has no local diameters, only the mean, smallest and largest *radius* of
//! a section about the spindle axis. A local diameter is `r(θ) + r(θ + 180°)`, so
//!
//! * their mean over the section is `2·r_mean`: a mean proved outside a limit proves that
//!   local diameters are outside it, and
//! * none is below `2·r_min` or above `2·r_max`: the size is proved when both are inside.
//!
//! Anything between is not proved. The radii include the run-out, which a local diameter
//! does not. Newer files give the form of the section without it ([`SectionForm`]); then
//! the bounds are `2·(r_mean + form_min)` and `2·(r_mean + form_max)`.
//!
//! **No machine correction is made or proposed.** The format keeps automatic corrections
//! off during the scanner's prototype validation, and forbids them from flagged samples.

use crate::gdt::{DatumPlace, GeometryCheck};
use intuicam_analysis::features::Side;
use intuicam_analysis::{Feature, FeatureKind, TurnProfile};
use intuicam_cam::{outside_diameter_zone, Decision, FitRequest, ToleranceZone};
use intuicam_geom::Zr;
use intuicam_tooling::Quality;
use serde::{Deserialize, Serialize};

/// `format` of the files this build reads.
pub const PROFILE_FORMAT: &str = "intuiscan-profile-v1";

/// Largest change (mm) of the planned radius within one sample spacing of a sample that
/// still gives it one planned radius: IntuiSCAN's own shoulder threshold (20 µm, its
/// `ProfileOptions::shoulder_um`), above which it flags a transition itself.
pub(crate) const STEP_MM: f64 = 0.020;

/// Spacing (mm) taken when the file names none and has too few samples to show it:
/// IntuiSCAN's default bin.
const DEFAULT_DZ: f64 = 0.1;

/// Why a file is not a profile this build can use.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProfileError {
    /// Not JSON, or not the format's fields.
    #[error("not a measured profile: {0}")]
    Json(String),
    /// Another format or version.
    #[error("format \"{0}\" is not supported (this version reads \"{PROFILE_FORMAT}\")")]
    Format(String),
    /// Another length unit than the format's.
    #[error("units \"{0}\" are not supported (the format is in \"mm\")")]
    Units(String),
    /// Other axes than the format's.
    #[error("axes \"{0}\" are not supported (the format is in ISO 841 axes)")]
    Axes(String),
}

/// One axial position of the measured profile. A value the scanner could not compute is
/// `null` in the file and `None` here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Position along the spindle (mm, ISO 841, 0 on the finished front face).
    pub z: Option<f64>,
    /// Mean radius over a revolution (mm).
    pub r_mean: Option<f64>,
    /// Smallest radius seen (mm).
    pub r_min: Option<f64>,
    /// Largest radius seen (mm).
    pub r_max: Option<f64>,
    /// Circular run-out (mm, ISO 1101).
    pub runout: Option<f64>,
    /// Frames averaged.
    pub n: u64,
    /// Expanded uncertainty (k = 2) of the **diameter** `2·r_mean` (µm).
    pub u95_um: Option<f64>,
    /// 0 for a reliable sample; every other value says why it is not.
    pub flags: u32,
    /// Angle (rad) of the centre of the section, `runout / 2` off the spindle axis.
    #[serde(default)]
    pub ecc_phase: Option<f64>,
    /// The section's form, where the scanner saw it from enough angles.
    #[serde(default, flatten, skip_serializing_if = "Option::is_none")]
    pub form: Option<SectionForm>,
}

/// What the mean radius and the eccentricity of a section leave over (IntuiSCAN's
/// `docs/formats/edges-v1.md`, "Form of a section").
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SectionForm {
    /// Lowest point below the mean circle (mm, not above 0).
    pub form_min: f64,
    /// Highest point over it (mm, not below 0).
    pub form_max: f64,
    /// Standard uncertainty of the eccentricity (µm).
    pub u_ecc_um: f64,
    /// Standard uncertainty of a single point (µm).
    pub sigma_um: f64,
    /// Largest gap between the angles it was seen from (rad).
    pub theta_gap: f64,
}

/// A `profile-v1.json` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasuredProfile {
    /// [`PROFILE_FORMAT`].
    pub format: String,
    /// `mm`.
    pub units: String,
    /// The axes in words; starts with `ISO 841`.
    pub axes: String,
    /// Identifier of the calibration used, `none` without one.
    pub calibration: String,
    /// Axial spacing of the samples (mm), when the writer names it.
    #[serde(default)]
    pub dz: Option<f64>,
    /// The samples.
    pub samples: Vec<Sample>,
    /// What the scanner warns about.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Where the frames came from: `sim` (simulated, not a measurement) or `sensor`;
    /// absent when unknown.
    #[serde(default)]
    pub source: Option<String>,
    /// Known error sources that `u95_um` does not contain. Absent in older files, which
    /// contain none of them ([`MeasuredProfile::excluded`]).
    #[serde(default)]
    pub u95_excludes: Option<Vec<String>>,
    /// What a contact measurement of this surface would read more, when the scanner was
    /// told its roughness. The samples do not contain it.
    #[serde(default)]
    pub surface: Option<Surface>,
    /// The flat faces square to the spindle, and the ends of the part where the scan went on
    /// past them. Absent in older files.
    #[serde(default)]
    pub faces: Vec<Face>,
    /// The uncertainty along Z that all faces share. Without it no length is judged.
    #[serde(default)]
    pub axial: Option<Axial>,
}

/// A flat face the scanner found.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Face {
    /// Its position along the spindle (mm).
    pub z: f64,
    /// Radius at smaller `z` beside it (mm), 0 beyond the end of the part.
    pub r_before: f64,
    /// Radius at larger `z` beside it (mm), 0 beyond the end of the part.
    pub r_after: f64,
    /// Standard uncertainty (k = 1) of its position by itself (µm).
    pub u_um: f64,
}

/// What a scan says about its Z axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Axial {
    /// Standard uncertainty (k = 1) of a length per millimetre of it (µm/mm).
    pub u_per_mm_um: f64,
    /// Error sources it leaves out.
    #[serde(default)]
    pub excludes: Vec<String>,
}

/// A length between two scanned faces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScannedLength {
    /// The length (mm).
    pub length_mm: f64,
    /// Its expanded uncertainty (k = 2, mm).
    pub uncertainty_mm: f64,
}

/// The expected difference between a contact measurement (a micrometer on the peaks) and
/// the scan (the mean line of the feed marks) on a turned surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    /// Roughness Ra (µm, ISO 21920-2) given to the scanner.
    pub ra_um: f64,
    /// To add to a scanned diameter (µm).
    pub contact_minus_optical_um: f64,
    /// Standard uncertainty (k = 1) of that offset (µm).
    pub u_um: f64,
}

/// The error sources the format names for `u95_excludes`.
const ERROR_SOURCES: [&str; 3] = ["guideway", "datum-drift", "surface"];

impl MeasuredProfile {
    /// The error sources a comparison with it leaves out: those its uncertainty does not
    /// contain, less the surface when the file gives its offset (then [`compare`] applies
    /// it); all the known ones when the file does
    /// not say.
    #[must_use]
    pub fn excluded(&self) -> Vec<String> {
        let mut left_out = self
            .u95_excludes
            .clone()
            .unwrap_or_else(|| ERROR_SOURCES.map(String::from).to_vec());
        if self.surface.is_some() {
            left_out.retain(|e| e != "surface");
        }
        left_out
    }

    /// Reads a `profile-v1.json`.
    ///
    /// # Errors
    ///
    /// [`ProfileError`] when it is not JSON, or not this format, unit or axes.
    pub fn from_json(text: &str) -> Result<Self, ProfileError> {
        #[derive(Deserialize)]
        struct Head {
            format: String,
        }
        let json = |e: serde_json::Error| ProfileError::Json(e.to_string());
        // the format first: another version may have other fields
        let head: Head = serde_json::from_str(text).map_err(json)?;
        if head.format != PROFILE_FORMAT {
            return Err(ProfileError::Format(head.format));
        }
        let p: Self = serde_json::from_str(text).map_err(json)?;
        if p.units != "mm" {
            return Err(ProfileError::Units(p.units));
        }
        if !p.axes.starts_with("ISO 841") {
            return Err(ProfileError::Axes(p.axes));
        }
        let axial = p.axial.iter().map(|a| a.u_per_mm_um);
        let mut along = p.faces.iter().map(|f| f.u_um).chain(axial);
        if !along.all(|u| u.is_finite() && u >= 0.0) || !p.faces.iter().all(|f| f.z.is_finite()) {
            return Err(ProfileError::Json(
                "its faces need a place and an uncertainty that is not negative".into(),
            ));
        }
        if let Some(s) = p.surface {
            let numbers = [s.ra_um, s.contact_minus_optical_um, s.u_um];
            if !numbers.iter().all(|v| v.is_finite() && *v >= 0.0) {
                return Err(ProfileError::Json(
                    "its surface values must not be negative".into(),
                ));
            }
        }
        Ok(p)
    }

    /// Whether the uncertainty contains the straightness of the Z slide, so that radii at
    /// different places can be compared with it.
    #[must_use]
    pub fn guideway_known(&self) -> bool {
        self.u95_excludes
            .as_ref()
            .is_some_and(|e| !e.iter().any(|s| s == "guideway"))
    }

    /// The axial spacing of the samples (mm): the file's, else the smallest one found.
    #[must_use]
    pub fn spacing(&self) -> f64 {
        if let Some(dz) = self.dz.filter(|d| d.is_finite() && *d > 0.0) {
            return dz;
        }
        let mut z: Vec<f64> = self
            .samples
            .iter()
            .filter_map(|s| s.z)
            .filter(|z| z.is_finite())
            .collect();
        z.sort_by(f64::total_cmp);
        let gap = z
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|d| *d > 1e-6)
            .fold(f64::INFINITY, f64::min);
        if gap.is_finite() {
            gap
        } else {
            DEFAULT_DZ
        }
    }
}

/// Whether a sample was compared, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    /// Compared with the plan.
    Compared,
    /// The scanner flagged it as unreliable.
    Flagged,
    /// A value it needs is missing or not a number.
    Incomplete,
    /// In front of or behind the part.
    OffPart,
    /// The planned contour steps within one sample spacing.
    AtStep,
    /// On a thread, whose silhouette is not a plain diameter.
    OnThread,
}

/// One sample beside the plan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Station {
    /// Position along the spindle (mm).
    pub z: f64,
    /// Measured diameter (mm), with the offset of [`ScanReport::surface`] added.
    pub measured_mm: Option<f64>,
    /// Planned diameter (mm), where the plan has one.
    pub planned_mm: Option<f64>,
    /// Bounds of the section's local (two-point) diameters (mm): from its form where the
    /// scanner gives it, else twice its smallest and largest radius.
    pub local_mm: Option<[f64; 2]>,
    /// Expanded uncertainty (k = 2) of the measured diameter (mm).
    pub uncertainty_mm: Option<f64>,
    /// Run-out (mm).
    pub runout_mm: Option<f64>,
    /// Centre of the section, across the spindle axis (mm).
    #[serde(default)]
    pub centre_mm: Option<[f64; 2]>,
    /// The section's form.
    #[serde(default)]
    pub form: Option<SectionForm>,
    /// Whether it was compared.
    pub used: Use,
}

impl Station {
    /// Measured minus planned diameter (mm): positive where material is left. `None` for a
    /// sample that was not compared.
    #[must_use]
    pub fn deviation_mm(&self) -> Option<f64> {
        (self.used == Use::Compared).then(|| Some(self.measured_mm? - self.planned_mm?))?
    }
}

/// One outside diameter judged against its tolerance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiameterCheck {
    /// `Ø20.000` or `groove Ø17.000`.
    pub label: String,
    /// Front end (mm).
    pub z_front: f64,
    /// Back end (mm).
    pub z_back: f64,
    /// Its tolerance.
    pub zone: ToleranceZone,
    /// Samples compared on it.
    pub compared: usize,
    /// Share (0–1) of its length these samples stand for.
    pub covered: f64,
    /// Smallest mean diameter of a section (mm).
    pub min_mm: Option<f64>,
    /// Mean measured diameter (mm).
    pub mean_mm: Option<f64>,
    /// Largest mean diameter of a section (mm).
    pub max_mm: Option<f64>,
    /// Bounds of the local (two-point) diameters over all samples (mm). `None` when a
    /// sample does not give them.
    pub local_mm: Option<[f64; 2]>,
    /// Largest expanded uncertainty (k = 2) of the samples (mm).
    pub uncertainty_mm: Option<f64>,
    /// Largest run-out of the samples (mm).
    pub runout_mm: Option<f64>,
    /// The ISO 14253-1 decision on the samples compared. It says nothing about the rest of
    /// the length ([`DiameterCheck::covered`]).
    pub decision: Decision,
}

impl DiameterCheck {
    /// How far (mm) the samples lie outside the limits: positive too large, negative too small.
    /// 0 inside them.
    fn outside_mm(&self) -> f64 {
        let ends = |[lo, hi]: [f64; 2]| {
            let (over, under) = (hi - self.zone.upper_limit(), self.zone.lower_limit() - lo);
            if over.max(under) <= 0.0 {
                0.0
            } else if over >= under {
                over
            } else {
                -under
            }
        };
        // the mean of a section is what a tool correction changes; a part that is only oval or
        // off-centre has it inside
        let means = self.min_mm.zip(self.max_mm).map(|(lo, hi)| ends([lo, hi]));
        match (means, self.local_mm) {
            (Some(by), _) if by != 0.0 => by,
            (_, Some(local)) => ends(local),
            (by, None) => by.unwrap_or(0.0),
        }
    }

    /// Its name without zeros at the end: `Ø20`.
    fn short(&self) -> String {
        let (name, size) = self.label.split_once('Ø').unwrap_or(("", &self.label));
        let size = match size.split_once('.') {
            Some((whole, part)) => match part.trim_end_matches('0') {
                "" => whole.to_string(),
                part => format!("{whole}.{part}"),
            },
            None => size.to_string(),
        };
        format!("{name}Ø{size}")
    }
}

/// What a scan says about the part, for someone who wants to know whether it is good
/// ([`ScanReport::verdict`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The colour of the line: conform, not certain, out of tolerance, or nothing measured. What
    /// was not checked does not count here, unlike in [`ScanReport::decision`].
    pub decision: Decision,
    /// The first line: good, or what is wrong and by how much.
    pub headline: String,
    /// What the scan does not tell; `None` when it covers everything.
    pub not_checked: Option<String>,
}

/// A size measured over less than this share of its length is named as only partly checked. A
/// choice of ours, no standard.
const MOSTLY: f64 = 0.5;

/// Half of the samples differ from the plan by more than this (mm, on the diameter) in the
/// scan of another part ([`ScanReport::another_part`]). A finishing cut leaves tenths at most.
/// A choice of ours, no standard.
const ANOTHER_PART: f64 = 1.0;

/// What a person reads in place of a verdict where [`ScanReport::another_part`] holds.
pub const LOOKS_LIKE_ANOTHER_PART: &str = "This looks like the scan of another part";

/// The measured profile beside the planned one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanReport {
    /// The scanner's calibration identifier.
    pub calibration: String,
    /// Axial spacing of the samples (mm).
    pub spacing_mm: f64,
    /// Every sample, front to back.
    pub stations: Vec<Station>,
    /// Samples without a position, which cannot be placed at all.
    pub unplaced: usize,
    /// The outside diameters, front to back.
    pub diameters: Vec<DiameterCheck>,
    /// The model's geometrical tolerances, in its order.
    #[serde(default)]
    pub geometry: Vec<GeometryCheck>,
    /// The model's datums.
    #[serde(default)]
    pub datums: Vec<DatumPlace>,
    /// Bores and internal grooves of the part: out of the scanner's sight, not judged.
    pub inside_not_seen: usize,
    /// The scanner's own warnings.
    pub warnings: Vec<String>,
    /// [`MeasuredProfile::source`].
    pub source: Option<String>,
    /// [`MeasuredProfile::excluded`]: the decisions do not allow for these.
    pub uncertainty_excludes: Vec<String>,
    /// The surface offset added to every diameter; its uncertainty is combined with each
    /// sample's (GUM, JCGM 100:2008, 5.1.2 and 6.2.1).
    pub surface: Option<Surface>,
    /// The planned part's outside faces the scan found: where the plan has them (mm), and what
    /// was found.
    #[serde(default)]
    pub faces: Vec<(f64, Face)>,
    /// [`MeasuredProfile::axial`].
    #[serde(default)]
    pub axial: Option<Axial>,
}

impl ScanReport {
    /// The length between the faces the plan has at `z_front` and `z_back` (mm), where the
    /// scan found both and states its uncertainty along the axis. The faces' own uncertainties
    /// and the scale of the Z axis over the length are independent (GUM, JCGM 100:2008,
    /// 5.1.2); an error of the work zero cancels (IntuiSCAN `docs/formats/edges-v1.md`, Faces).
    #[must_use]
    pub fn length(&self, z_front: f64, z_back: f64) -> Option<ScannedLength> {
        let axial = self.axial.as_ref()?;
        let at = |z: f64| self.faces.iter().find(|(p, _)| (p - z).abs() < 1e-3);
        let (a, b) = (at(z_front)?.1, at(z_back)?.1);
        let length_mm = (a.z - b.z).abs();
        let scale = axial.u_per_mm_um * length_mm;
        let u_um = 2.0 * (a.u_um.powi(2) + b.u_um.powi(2) + scale.powi(2)).sqrt();
        Some(ScannedLength {
            length_mm,
            uncertainty_mm: u_um * 1e-3,
        })
    }

    /// What the uncertainty of [`Self::length`] leaves out, in words.
    #[must_use]
    pub fn axial_excluded_text(&self) -> String {
        let names = self.axial.iter().flat_map(|a| &a.excludes);
        let words: Vec<&str> = names
            .map(|e| match e.as_str() {
                "beam-tilt" => "a beam out of square",
                "z-scale" => "the scale of the Z axis",
                "temperature" => "the temperature of the part",
                other => other,
            })
            .collect();
        words.join(", ")
    }

    /// What the uncertainty leaves out, in words; a name this build does not know stays as
    /// written. Empty when nothing is.
    #[must_use]
    pub fn excluded_text(&self) -> String {
        let words: Vec<&str> = self
            .uncertainty_excludes
            .iter()
            .map(|e| match e.as_str() {
                "guideway" => "straightness of the Z slide",
                "datum-drift" => "drift since the datum was measured",
                "surface" => {
                    "surface finish (turned surfaces scan smaller than a micrometer reads)"
                }
                other => other,
            })
            .collect();
        words.join(", ")
    }

    /// Whether the profile was simulated, and so says nothing about a real part.
    #[must_use]
    pub fn simulated(&self) -> bool {
        self.source.as_deref() == Some("sim")
    }

    /// Number of samples with this outcome.
    #[must_use]
    pub fn count(&self, used: Use) -> usize {
        self.stations.iter().filter(|s| s.used == used).count()
    }

    /// Whether the scan looks like that of another part (#684): half of the compared samples
    /// are off by more than a millimetre, and that by different amounts. A wrong tool offset
    /// moves every diameter by about the same amount, which is judged.
    #[must_use]
    pub fn another_part(&self) -> bool {
        let mut off: Vec<f64> = (self.stations.iter())
            .filter_map(Station::deviation_mm)
            .collect();
        if off.is_empty() {
            return false;
        }
        let middle = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let shift = middle(&mut off);
        let far = |from: f64| {
            let mut d: Vec<f64> = off.iter().map(|x| (x - from).abs()).collect();
            middle(&mut d) > ANOTHER_PART
        };
        far(0.0) && far(shift)
    }

    /// The decision on all outside diameters and geometrical tolerances together: nothing is
    /// judged on the scan of another part ([`Self::another_part`]); non-conforming when one is, else
    /// unmeasured when one was not measured (or there is none), else indeterminate when
    /// one is, else conforming.
    #[must_use]
    pub fn decision(&self) -> Decision {
        let has = |d| {
            self.diameters.iter().any(|c| c.decision == d)
                || self.geometry.iter().any(|c| c.decision == d)
        };
        if self.another_part() {
            Decision::Unmeasured
        } else if has(Decision::NonConform) {
            Decision::NonConform
        } else if self.diameters.is_empty() || has(Decision::Unmeasured) {
            Decision::Unmeasured
        } else if has(Decision::Indeterminate) {
            Decision::Indeterminate
        } else {
            Decision::Conform
        }
    }

    /// Whether the part is good, in one line, and what was not checked in another (#679). The
    /// decisions are those of ISO 14253-1 in the tables.
    #[must_use]
    pub fn verdict(&self) -> Verdict {
        let say = |decision, headline: String, not_checked| Verdict {
            decision,
            headline,
            not_checked,
        };
        if self.another_part() {
            return say(
                Decision::Unmeasured,
                LOOKS_LIKE_ANOTHER_PART.to_string(),
                None,
            );
        }
        // two of the same diameter are told apart by their place
        let name = |c: &DiameterCheck| {
            let same = self.diameters.iter().filter(|o| o.label == c.label);
            if same.count() > 1 {
                format!("{} (z {:.0} to {:.0})", c.short(), c.z_front, c.z_back)
            } else {
                c.short()
            }
        };
        let names = |of: Decision| -> Vec<String> {
            let sizes = self.diameters.iter().filter(|c| c.decision == of);
            let forms = self.geometry.iter().filter(|c| c.decision == of);
            sizes
                .map(name)
                .chain(forms.map(GeometryCheck::label))
                .collect()
        };
        let mut open = names(Decision::Unmeasured);
        open.extend(
            (self.diameters.iter())
                .filter(|c| c.decision == Decision::Conform && c.covered < MOSTLY)
                .map(|c| format!("part of {}", name(c))),
        );
        let open = (!open.is_empty()).then(|| format!("Not checked: {}", open.join(", ")));
        let bad = (self.diameters.iter()).filter(|c| c.decision == Decision::NonConform);
        let mut wrong: Vec<String> = bad
            .map(|c| {
                let (name, by) = (name(c), c.outside_mm());
                if by >= 0.0 {
                    format!("{name} is {by:.3} mm too large")
                } else {
                    format!("{name} is {:.3} mm too small", -by)
                }
            })
            .collect();
        let forms = (self.geometry.iter()).filter(|c| c.decision == Decision::NonConform);
        wrong.extend(forms.map(|c| format!("{} is not met", c.label())));
        if !wrong.is_empty() {
            let wrong = wrong.join(", ");
            let unsure = names(Decision::Indeterminate).join(", ");
            let unsure = (!unsure.is_empty()).then(|| format!("Not certain: {unsure}"));
            let open = match (unsure, open) {
                (Some(a), Some(b)) => Some(format!("{a}. {b}")),
                (a, b) => a.or(b),
            };
            return say(Decision::NonConform, format!("Not good: {wrong}"), open);
        }
        let unsure = names(Decision::Indeterminate);
        let good = names(Decision::Conform).len();
        let all = good + unsure.len();
        if all == 0 {
            return say(Decision::Unmeasured, "Nothing was measured".into(), open);
        }
        if unsure.is_empty() {
            let line = format!("Good: {good} of {all} measured sizes inside their tolerance");
            return say(Decision::Conform, line, open);
        }
        let unsure = unsure.join(", ");
        let line = format!("Not certain: {unsure} may lie outside the tolerance");
        say(Decision::Indeterminate, line, open)
    }
}

/// How far (mm) a scanned face may lie from the planned one it is taken for. A choice of ours,
/// no standard: more than any general tolerance of ISO 2768-1 on lengths up to 120 mm.
const FACE_REACH: f64 = 1.0;

/// The faces of `found` that belong to an outside face or an end of the plan: the nearest one
/// that steps the same way by at least half as much (a small chamfer beside a face can read as
/// one of its own), unless it lies nearer to another such face of the plan.
fn matched_faces(found: &[Face], planned: &TurnProfile) -> Vec<(f64, Face)> {
    // where the plan steps, and by how much the radius grows towards the tailstock
    let radius = |z| radius_range(&planned.outer, z, z).map_or(0.0, |(_, r)| r);
    let back = -planned.length;
    let mut steps = vec![(0.0, -radius(0.0)), (back, radius(back))];
    let outer = &planned.outer;
    let front_first = outer.first().map(|p| p.z) >= outer.last().map(|p| p.z);
    for w in outer.windows(2) {
        let (front, rear) = if front_first {
            (w[0], w[1])
        } else {
            (w[1], w[0])
        };
        let inside = front.z < -1e-6 && front.z > back + 1e-6;
        if inside && (front.z - rear.z).abs() < 1e-6 && (front.r - rear.r).abs() > 1e-6 {
            steps.push((front.z, front.r - rear.r));
        }
    }
    let same = |f: &Face, step: f64| (f.r_after - f.r_before) / step >= 0.5;
    let near = |f: &Face, z: f64| (f.z - z).abs();
    let mut out: Vec<(f64, Face)> = Vec::new();
    for &(z, step) in &steps {
        let others = || steps.iter().filter(|s| (s.0 - z).abs() > 1e-6);
        let face = (found.iter())
            .filter(|f| same(f, step) && near(f, z) <= FACE_REACH)
            .filter(|f| !others().any(|s| same(f, s.1) && near(f, s.0) < near(f, z)))
            .min_by(|a, b| near(a, z).total_cmp(&near(b, z)));
        if let Some(f) = face {
            out.push((z, *f));
        }
    }
    out
}

/// The smallest and largest radius of the contour within `[lo, hi]`.
pub(crate) fn radius_range(outer: &[Zr], lo: f64, hi: f64) -> Option<(f64, f64)> {
    let mut range: Option<(f64, f64)> = None;
    for w in outer.windows(2) {
        let (a, b) = if w[0].z <= w[1].z {
            (w[0], w[1])
        } else {
            (w[1], w[0])
        };
        if b.z < lo || a.z > hi {
            continue;
        }
        let ends = if b.z - a.z < 1e-9 {
            [a.r, b.r]
        } else {
            [lo, hi].map(|z| a.lerp(b, ((z - a.z) / (b.z - a.z)).clamp(0.0, 1.0)).r)
        };
        for r in ends {
            range = Some(range.map_or((r, r), |(l, h)| (l.min(r), h.max(r))));
        }
    }
    range
}

fn finite(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

fn station(
    s: &Sample,
    z: f64,
    dz: f64,
    planned: &TurnProfile,
    thread_zones: &[[f64; 4]],
    surface: Option<Surface>,
) -> Station {
    let (offset_um, u_offset_um) =
        surface.map_or((0.0, 0.0), |s| (s.contact_minus_optical_um, s.u_um));
    let on_part = z <= 0.0 && z >= -planned.length;
    // the outermost radius: what a silhouette shows
    let radius = on_part
        .then(|| radius_range(&planned.outer, z, z))
        .flatten()
        .map(|(_, r)| r);
    let u = finite(s.u95_um).filter(|u| *u >= 0.0);
    let measured = finite(s.r_mean).filter(|r| *r > 0.0);
    let on_thread = |r: f64| {
        thread_zones.iter().any(|t| {
            z >= t[0].min(t[1]) - dz
                && z <= t[0].max(t[1]) + dz
                && r >= t[2].min(t[3]) - 0.5
                && r <= t[2].max(t[3]) + 0.5
        })
    };
    let stepped = z + dz > 0.0
        || z - dz < -planned.length
        || radius_range(&planned.outer, z - dz, z + dz).is_none_or(|(lo, hi)| hi - lo > STEP_MM);
    let form = s.form.filter(|f| {
        f.form_min <= 0.0
            && f.form_max >= 0.0
            && [f.form_min, f.form_max].iter().all(|v| v.is_finite())
            && [f.u_ecc_um, f.sigma_um, f.theta_gap]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.0)
    });
    let runout = finite(s.runout).filter(|r| *r >= 0.0);
    let used = if s.flags != 0 {
        Use::Flagged
    } else if measured.is_none() || u.is_none() {
        Use::Incomplete
    } else if let Some(r) = radius {
        if on_thread(r) {
            Use::OnThread
        } else if stepped {
            Use::AtStep
        } else {
            Use::Compared
        }
    } else {
        Use::OffPart
    };
    Station {
        z,
        measured_mm: measured.map(|r| 2.0 * r + offset_um * 1e-3),
        planned_mm: radius.map(|r| 2.0 * r),
        // a local diameter is r(θ) + r(θ + 180°): the eccentricity cancels in it, the form
        // counts at most twice
        local_mm: match (measured, form) {
            (Some(r), Some(f)) => Some([r + f.form_min, r + f.form_max]),
            _ => finite(s.r_min)
                .zip(finite(s.r_max))
                .filter(|(lo, hi)| *lo > 0.0 && lo <= hi)
                .map(|(lo, hi)| [lo, hi]),
        }
        .map(|r| r.map(|r| 2.0 * r + offset_um * 1e-3)),
        // both expanded with k = 2
        uncertainty_mm: u.map(|u| u.hypot(2.0 * u_offset_um) * 1e-3),
        runout_mm: finite(s.runout),
        centre_mm: runout
            .zip(finite(s.ecc_phase))
            .map(|(r, a)| [0.5 * r * a.cos(), 0.5 * r * a.sin()]),
        form,
        used,
    }
}

/// The decision on one section: `d` its mean diameter, `local` the bounds of its two-point
/// diameters, `u` the expanded uncertainty (module docs).
fn judge(zone: &ToleranceZone, d: f64, local: Option<[f64; 2]>, u: f64) -> Decision {
    if zone.evaluate(d, d, u) == Decision::NonConform {
        return Decision::NonConform;
    }
    match local.map(|[lo, hi]| zone.evaluate(lo.min(d), hi.max(d), u)) {
        Some(Decision::Conform) => Decision::Conform,
        _ => Decision::Indeterminate,
    }
}

/// Judges one diameter on the samples that lie on it.
fn check(feat: &Feature, zone: ToleranceZone, stations: &[Station], dz: f64) -> DiameterCheck {
    let mut decision = Decision::Conform;
    let mut sizes = Vec::new();
    let mut largest_u: Option<f64> = None;
    let mut runout: Option<f64> = None;
    let mut local = Some([f64::INFINITY, f64::NEG_INFINITY]);
    for s in stations {
        if s.used != Use::Compared || s.z > feat.z_front || s.z < feat.z_back {
            continue;
        }
        let (Some(d), Some(u)) = (s.measured_mm, s.uncertainty_mm) else {
            continue;
        };
        sizes.push(d);
        local = local
            .zip(s.local_mm)
            .map(|(a, b)| [a[0].min(b[0]), a[1].max(b[1])]);
        largest_u = Some(largest_u.map_or(u, |v| v.max(u)));
        if let Some(r) = s.runout_mm {
            runout = Some(runout.map_or(r, |v| v.max(r)));
        }
        // each sample with its own uncertainty; the worst decision stands
        decision = match (decision, judge(&zone, d, s.local_mm, u)) {
            (Decision::NonConform, _) | (_, Decision::NonConform) => Decision::NonConform,
            (Decision::Conform, Decision::Conform) => Decision::Conform,
            _ => Decision::Indeterminate,
        };
    }
    if sizes.is_empty() {
        decision = Decision::Unmeasured;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = sizes.len() as f64;
    let measured = !sizes.is_empty();
    let prefix = if feat.kind == FeatureKind::Groove {
        "groove Ø"
    } else {
        "Ø"
    };
    DiameterCheck {
        label: format!("{prefix}{:.3}", zone.nominal_mm),
        z_front: feat.z_front,
        z_back: feat.z_back,
        compared: sizes.len(),
        covered: (n * dz / feat.length()).min(1.0),
        min_mm: measured.then(|| sizes.iter().copied().fold(f64::INFINITY, f64::min)),
        mean_mm: measured.then(|| sizes.iter().sum::<f64>() / n),
        max_mm: measured.then(|| sizes.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        local_mm: local.filter(|_| measured),
        uncertainty_mm: largest_u,
        runout_mm: runout,
        zone,
        decision,
    }
}

/// Compares `measured` with the `planned` contour and judges the outside diameters among
/// `features` (module docs). Both are in the setup frame, work zero on the front face.
#[must_use]
pub fn compare(
    measured: &MeasuredProfile,
    planned: &TurnProfile,
    features: &[Feature],
    fits: &[FitRequest],
    thread_zones: &[[f64; 4]],
    quality: Quality,
) -> ScanReport {
    let dz = measured.spacing();
    let mut stations: Vec<Station> = measured
        .samples
        .iter()
        .filter_map(|s| {
            let z = finite(s.z)?;
            Some(station(s, z, dz, planned, thread_zones, measured.surface))
        })
        .collect();
    stations.sort_by(|a, b| b.z.total_cmp(&a.z));
    let mut diameters: Vec<DiameterCheck> = features
        .iter()
        .filter(|f| f.length() > 1e-9)
        .filter_map(|f| {
            let zone = outside_diameter_zone(f, fits, thread_zones, quality)?;
            Some(check(f, zone, &stations, dz))
        })
        .collect();
    diameters.sort_by(|a, b| b.z_front.total_cmp(&a.z_front));
    ScanReport {
        calibration: measured.calibration.clone(),
        spacing_mm: dz,
        unplaced: measured.samples.len() - stations.len(),
        stations,
        diameters,
        geometry: Vec::new(),
        datums: Vec::new(),
        inside_not_seen: features
            .iter()
            .filter(|f| {
                f.side == Side::Inner
                    && matches!(f.kind, FeatureKind::Diameter | FeatureKind::Groove)
            })
            .count(),
        warnings: measured.warnings.clone(),
        source: measured.source.clone(),
        uncertainty_excludes: measured.excluded(),
        faces: matched_faces(&measured.faces, planned),
        axial: measured.axial.clone(),
        surface: measured.surface,
    }
}
