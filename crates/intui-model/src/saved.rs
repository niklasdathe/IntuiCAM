//! The saved form, one type for each object of the schemas in `docs/format`.
//!
//! Written by `tests/saved_types.rs` out of the schemas; not to be changed by hand. Nothing but
//! the conversion and whoever packs files works with these types: a program works with those of
//! the crate itself. What a type cannot say (ranges, patterns, nothing empty) is checked by
//! `schema` before reading and after writing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What extensions add to an object, by name.
pub type Extensions = BTreeMap<String, Value>;

/// What a person decided about the making. What nobody decided is the program's to choose and is not written here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Choice {
    #[serde(rename = "operation")]
    Operation(ChoiceOperation),
    #[serde(rename = "clampings")]
    Clampings(ChoiceClampings),
    #[serde(rename = "tailstock")]
    Tailstock(ChoiceTailstock),
    #[serde(rename = "bar_stop")]
    BarStop(ChoiceBarStop),
    #[serde(rename = "part_off")]
    PartOff(ChoicePartOff),
    #[serde(rename = "program")]
    Program(ChoiceProgram),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// Pull the bar out against a stop on the turret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceBarStop {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub r#use: String,
}

/// In how many clampings the part is made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceClampings {
    pub count: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
}

/// Changed values of one operation on the linked surfaces, on all of them without a link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceOperation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowance_mm: Option<f64>,
    /// 1 for the first clamping, 2 after the part is turned round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamping: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutting_speed_m_per_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_of_cut_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_mm_per_rev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_out: Option<bool>,
    pub operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    /// A tool of making.tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

/// Parting off as a program of its own; leave a web where no blade reaches the middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoicePartOff {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_web: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separately: Option<bool>,
}

/// How programs are written. The options belong to the dialect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceProgram {
    pub dialect: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Map::<String, Value>::is_empty")]
    pub options: Map<String, Value>,
}

/// Whether slender work is held in the tailstock centre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceTailstock {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_mm: Option<f64>,
    pub r#use: String,
}

/// One state of the wanted shape. The newest, which no other replaces, is the one that counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Design {
    #[serde(rename = "file")]
    File(DesignFile),
    #[serde(rename = "profile")]
    Profile(DesignProfile),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// A drawing as it came. It is never changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignFile {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
    pub part_frame: PartFrame,
    /// Length of one unit of the file in mm, only where the file does not say it (STL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_mm: Option<f64>,
}

/// A turned outline that can be edited: one closed loop from the front face over the outside to the back face, then through the bores back to the front.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignProfile {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub pieces: Vec<Piece>,
}

/// How the work stands in the chuck: lengths in mm, z in the coordinates of the program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bore_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_z_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jaw_face_z_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stick_out_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<HoldingStop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailstock: Option<HoldingTailstock>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoldingStop {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub loose_stick_out_mm: f64,
    pub tool: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoldingTailstock {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub quill_out_mm: f64,
    pub reading_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports: Option<bool>,
}

/// One occasion of measuring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inspection {
    /// The run after which it was measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// What the instrument wrote, unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub instrument: String,
    /// Only measured proves anything.
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_frame: Option<PartFrame>,
    pub piece: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unseen: Vec<InspectionUnseen>,
}

/// Nothing was measured here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InspectionUnseen {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub side: String,
    pub z_back_mm: f64,
    pub z_front_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// The design it was made for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<String>,
    /// As in manifest.json.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<JobFinding>,
    pub format: String,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<Material>,
    /// foreign: the programs came from outside.
    pub origin: String,
    /// Name of the part.
    pub part: String,
    /// The record it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<String>,
    pub setups: Vec<JobSetup>,
    /// Copy of what the screen of the machine needs, as it was when the job was made.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub surfaces: BTreeMap<String, JobSurface>,
    pub version: u64,
    pub writer: Writer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobFinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<JobFindingAction>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub message: String,
    pub severity: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobFindingAction {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub text: String,
    pub when: String,
}

/// Lines of the program file, counted from 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobLines {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Surfaces that have their final shape where these lines cut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub finishes: Vec<String>,
    pub first: u64,
    pub last: u64,
    /// Surfaces these lines only come near.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roughs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProgram {
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle_time_s: Option<f64>,
    pub dialect: String,
    /// Where a clamping has two programs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub does: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub file: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<JobFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<JobLines>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_unverified: Option<bool>,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<JobProgramSteps>,
    /// In the words of the dialect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_offset: Option<String>,
}

/// One workingstep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProgramSteps {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub id: String,
    /// Fingerprint of each fact this was made from, by its ID, or by material, stock, machine.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub made_from: BTreeMap<String, String>,
    pub operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<u64>,
}

/// One clamping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSetup {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holding: Option<Holding>,
    pub number: u64,
    pub part_frame: PartFrame,
    pub programs: Vec<JobProgram>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<JobSetupTools>,
    /// The work as the first program finds it, in the coordinates of the program.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work_mm: Vec<Vec<[f64; 2]>>,
}

/// A tool the program calls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSetupTools {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub name: String,
    pub nose_radius_mm: f64,
    pub number: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline_mm: Vec<[f64; 2]>,
    /// From the middle of the nose to the programmed point, [z, x] in nose radii.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub programmed_point: Option<[i64; 2]>,
}

/// A surface as the job was made for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSurface {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected: Vec<JobSurfaceExpected>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wanted: Vec<JobSurfaceWanted>,
}

/// What the check of the program found the surface to become. Calculated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSurfaceExpected {
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub value_mm: f64,
}

/// A requirement as it stood then, with its limits worked out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSurfaceWanted {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_mm: Option<f64>,
    pub requirement: String,
    /// For people: Ø20 h6.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_mm: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Link {
    #[serde(rename = "constrains")]
    Constrains(LinkConstrains),
    #[serde(rename = "refers_to")]
    RefersTo(LinkRefersTo),
    #[serde(rename = "steers")]
    Steers(LinkSteers),
    #[serde(rename = "replaces")]
    Replaces(LinkReplaces),
    #[serde(rename = "comes_from")]
    ComesFrom(LinkComesFrom),
    #[serde(rename = "measures")]
    Measures(LinkMeasures),
}

/// Design to the inspection or job it was made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkComesFrom {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub from: String,
    pub to: String,
}

/// Requirement to surface. It also holds for surfaces that replace that one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkConstrains {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub from: String,
    pub to: String,
}

/// Measurement to surface (two of them for a length), or to a geometrical tolerance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkMeasures {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub from: String,
    pub to: String,
}

/// Geometrical tolerance to datum; order 1 is the primary one, equal orders are a common datum.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkRefersTo {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub from: String,
    pub order: u64,
    pub to: String,
}

/// Later to earlier: design to design, or surface to surface where one was split or merged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkReplaces {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub from: String,
    pub to: String,
}

/// Choice to surface. It also holds for surfaces that replace that one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkSteers {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub from: String,
    pub to: String,
}

/// How the part is to be made, as far as a person decided it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Making {
    /// Decisions, by ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub choices: BTreeMap<String, Choice>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Files in resources/ with the machine and tool data of the program that wrote this, in its own format. Who cannot read them chooses machine and tools again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<String>,
    /// Name of the lathe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<Stock>,
    /// Tools, by ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, MakingTools>,
}

/// A tool a person chose or that the choices name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MakingTools {
    /// By standard: ISO 1832, ISO 5608.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub designations: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub name: String,
    /// Its place on the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    /// Values by their ISO 13399 symbol, in mm and degrees.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Version 1 is not fixed yet. A reader takes only the draft it was written for, so this file may become unreadable. Left out once version 1 is fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<u64>,
    /// Every other file in the ZIP, by its name.
    pub entries: BTreeMap<String, ManifestEntries>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Those without which the file must not be worked with. Each is in extensions_used too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions_required: Vec<String>,
    /// Every extension that occurs in the facts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions_used: Vec<String>,
    pub format: String,
    pub version: u64,
    pub writer: Writer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestEntries {
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub media_type: String,
    pub sha256: String,
}

/// Material of the part: its usual name and, where it has one, the designation in a standard (EN 10027-2, 1.0503).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Material {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designation: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard: Option<String>,
}

/// One result. Several for one surface are all kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Measurement {
    ValueMm(MeasurementValueMm),
    ValueDeg(MeasurementValueDeg),
    ValueUm(MeasurementValueUm),
    Passed(MeasurementPassed),
    NotMeasured(MeasurementNotMeasured),
}

/// It was tried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasurementNotMeasured {
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub inspection: String,
    pub not_measured: String,
}

/// A gauge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasurementPassed {
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub inspection: String,
    pub passed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasurementValueDeg {
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_factor: Option<f64>,
    /// Known sources the uncertainty leaves out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excludes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded_uncertainty_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub inspection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub largest_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smallest_deg: Option<f64>,
    pub value_deg: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasurementValueMm {
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_factor: Option<f64>,
    /// Known sources the uncertainty leaves out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excludes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded_uncertainty_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub inspection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub largest_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smallest_mm: Option<f64>,
    pub value_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasurementValueUm {
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_factor: Option<f64>,
    /// Known sources the uncertainty leaves out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excludes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded_uncertainty_um: Option<f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub inspection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub largest_um: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smallest_um: Option<f64>,
    pub value_um: f64,
}

/// Where the part's frame lies, in the coordinates of the thing that carries this (a drawing, a scan, a program). Unit vectors; y = z × x. A point (x, y, z) of the part is origin + x·x_axis + y·y + z·z_axis there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartFrame {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub origin_mm: [f64; 3],
    pub x_axis: [f64; 3],
    pub z_axis: [f64; 3],
}

/// One piece of the outline. It says only what it is itself; where it ends follows from its neighbours.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Piece {
    #[serde(rename = "face")]
    Face(PieceFace),
    #[serde(rename = "cylinder")]
    Cylinder(PieceCylinder),
    #[serde(rename = "cone")]
    Cone(PieceCone),
    #[serde(rename = "chamfer")]
    Chamfer(PieceChamfer),
    #[serde(rename = "round")]
    Round(PieceRound),
    #[serde(rename = "axis")]
    Axis(PieceAxis),
    #[serde(rename = "unseen")]
    Unseen(PieceUnseen),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// The outline runs along the axis here: a solid end, or the bottom of a blind bore.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceAxis {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
}

/// Between a cylinder and a face: width along the cylinder, angle against the axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceChamfer {
    pub angle_deg: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Where the sizes of this piece come from.
    pub origin: String,
    pub surface: String,
    pub width_mm: f64,
}

/// Cone through two places. It ends where its neighbours cut it, not at these places.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceCone {
    pub back: Point,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub front: Point,
    /// Where the sizes of this piece come from.
    pub origin: String,
    pub surface: String,
}

/// Cylinder about the axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceCylinder {
    pub diameter_mm: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Where the sizes of this piece come from.
    pub origin: String,
    pub surface: String,
}

/// Plane square to the axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceFace {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Where the sizes of this piece come from.
    pub origin: String,
    pub surface: String,
    pub z_mm: f64,
}

/// One part of metal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceReal {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// What stands on it, or how people call it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Arc that touches the piece before and the piece after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceRound {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Where the sizes of this piece come from.
    pub origin: String,
    pub radius_mm: f64,
    pub surface: String,
}

/// Nobody knows the shape between these places.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PieceUnseen {
    pub back: Point,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub front: Point,
}

/// A place on the turned outline, in the part's frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub diameter_mm: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub z_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// States of the wanted shape.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub designs: BTreeMap<String, Design>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub id: String,
    /// When and how was measured.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inspections: BTreeMap<String, Inspection>,
    /// Sorted by kind, from, to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub making: Option<Making>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<Material>,
    /// What was measured.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub measurements: BTreeMap<String, Measurement>,
    /// What people call the part.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
    /// Parts of metal.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pieces: BTreeMap<String, PieceReal>,
    /// What is wanted.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub requirements: BTreeMap<String, Requirement>,
    /// What was run.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub runs: BTreeMap<String, Run>,
    /// Surfaces.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub surfaces: BTreeMap<String, Surface>,
}

/// What is wanted. One that no link ties to a surface is for the whole part and gives way to one of the same kind on a surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Requirement {
    #[serde(rename = "size")]
    Size(RequirementSize),
    #[serde(rename = "thread")]
    Thread(RequirementThread),
    #[serde(rename = "finish")]
    Finish(RequirementFinish),
    #[serde(rename = "edge")]
    Edge(RequirementEdge),
    #[serde(rename = "geometric")]
    Geometric(RequirementGeometric),
    #[serde(rename = "datum")]
    Datum(RequirementDatum),
    #[serde(rename = "purpose")]
    Purpose(RequirementPurpose),
    #[serde(rename = "keep")]
    Keep(RequirementKeep),
    #[serde(rename = "general_tolerance")]
    GeneralTolerance(RequirementGeneralTolerance),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// Datum feature (ISO 5459).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementDatum {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// State of an edge (ISO 13715): negative is material missing, positive is material left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementEdge {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub lower_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    pub upper_mm: f64,
}

/// Surface texture (ISO 21920).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementFinish {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub max_um: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    pub parameter: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// For every size without its own (ISO 2768-1, m).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementGeneralTolerance {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    pub class: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    pub standard: String,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// Geometrical tolerance (ISO 1101).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementGeometric {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    pub zone_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_shape: Option<String>,
}

/// The surface stays as it is. On a part that exists this holds for every surface whose piece did not change, without being written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementKeep {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// What the surface is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementPurpose {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    pub purpose: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// A size with its tolerance. Without nominal it is the one the design has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementSize {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    pub characteristic: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nominal_deg: Option<f64>,
    /// Only where the drawing names another size than it draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nominal_mm: Option<f64>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    pub tolerance: RequirementSizeTolerance,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequirementSizeTolerance {
    Class(RequirementSizeToleranceClass),
    LowerMm(RequirementSizeToleranceLowerMm),
    LowerDeg(RequirementSizeToleranceLowerDeg),
}

/// Tolerance class of ISO 286 (h6, H7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementSizeToleranceClass {
    pub class: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
}

/// Deviations of an angle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementSizeToleranceLowerDeg {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub lower_deg: f64,
    pub upper_deg: f64,
}

/// Deviations from the nominal size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementSizeToleranceLowerMm {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub lower_mm: f64,
    pub upper_mm: f64,
}

/// A thread on a cylinder, in the words of its standard (ISO 965-1, M24x1.5-6g).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequirementThread {
    /// Its text on the drawing, for people. Never read by a program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_written: Option<String>,
    pub designation: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// Usable length from the front end of the surface; all of it without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub origin: String,
    /// The design with which it came; it holds from there on. Needed as soon as there is a design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    pub standard: String,
    /// The first design for which it no longer holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// One program run on one piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    /// ID inside the .intuijob file in jobs/.
    pub job: String,
    /// The last step that was finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub origin: String,
    pub outcome: String,
    pub piece: String,
    /// Which program of the job.
    pub program: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
}

/// What a surface looked like where it was seen, in the part's frame. Kept to find the surface again, and for a reader without a CAD kernel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Shape {
    #[serde(rename = "face")]
    Face(ShapeFace),
    #[serde(rename = "cylinder")]
    Cylinder(ShapeCylinder),
    #[serde(rename = "cone")]
    Cone(ShapeCone),
    #[serde(rename = "round")]
    Round(ShapeRound),
    #[serde(rename = "contour")]
    Contour(ShapeContour),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// Cone about the axis, chamfers included.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeCone {
    pub back: Point,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub front: Point,
    pub side: String,
}

/// Any other surface of revolution; its exact shape is in the drawing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeContour {
    pub back: Point,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub front: Point,
    pub side: String,
}

/// Cylinder about the axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeCylinder {
    pub diameter_mm: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub side: String,
    pub z_back_mm: f64,
    pub z_front_mm: f64,
}

/// Plane square to the axis; towards is where its free side looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeFace {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outer_diameter_mm: Option<f64>,
    pub towards: String,
    pub z_mm: f64,
}

/// Torus with a circular arc as outline; bulge out: the material is inside the arc (a rounded edge), in: a fillet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeRound {
    pub back: Point,
    pub bulge: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub front: Point,
    pub radius_mm: f64,
    pub side: String,
}

/// What the part is made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Stock {
    #[serde(rename = "bar")]
    Bar(StockBar),
    #[serde(rename = "hexagon_bar")]
    HexagonBar(StockHexagonBar),
    #[serde(rename = "part")]
    Part(StockPart),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// Round bar or tube.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockBar {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bore_mm: Option<f64>,
    pub diameter_mm: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
}

/// Hexagon bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockHexagonBar {
    pub across_flats_mm: f64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
}

/// A part that exists and is changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockPart {
    /// Its shape before.
    pub design: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
}

/// A surface of the part. It has no size of its own: that is in the designs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// By the ID of the design (of kind file), inspection or job it was found in. In a profile the piece names the surface itself.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen: BTreeMap<String, SurfaceSeen>,
}

/// The surface in one design, scan or job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSeen {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<SurfaceSeenEvidence>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    /// check: two surfaces fit, or none fits well; nothing is released until a person has said which. gone: the surface is no longer there.
    pub state: String,
}

/// Why it is taken for this surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum SurfaceSeenEvidence {
    #[serde(rename = "face_name")]
    FaceName(SurfaceSeenEvidenceFaceName),
    #[serde(rename = "uuid")]
    Uuid(SurfaceSeenEvidenceUuid),
    #[serde(rename = "shape")]
    Shape(SurfaceSeenEvidenceShape),
    #[serde(rename = "person")]
    Person(SurfaceSeenEvidencePerson),
    /// A kind of an extension, as it is written.
    #[serde(untagged)]
    Other(Map<String, Value>),
}

/// Lasting name the drawing program gave the face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSeenEvidenceFaceName {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub value: String,
}

/// A person said so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSeenEvidencePerson {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
}

/// Kind, place, size and neighbours fit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSeenEvidenceShape {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
}

/// UUID of the face in the drawing (AP242 uuid_attribute).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceSeenEvidenceUuid {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub value: String,
}

/// The program that wrote this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Writer {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: Extensions,
    pub name: String,
    pub version: String,
}
