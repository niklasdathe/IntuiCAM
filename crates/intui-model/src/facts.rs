//! The facts about a part: what cannot be worked out again.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::words::words;
use crate::{Extensions, Frame, Id, KeptJob, Operation, Profile, Shape, Side, Thing};

/// Things by their ID.
pub type Things<T> = BTreeMap<Id<T>, T>;

/// An object of a kind that the format does not describe: kept as it is written, and named
/// where it matters.
#[derive(Debug, Clone, PartialEq)]
pub struct Unknown {
    /// Extension, colon, kind: `milling:flat`.
    pub kind: String,
    /// Everything else in it.
    pub rest: Map<String, Value>,
}

/// A moment, in UTC and whole seconds (RFC 3339): `2027-01-02T10:00:00Z`. Earlier is less.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(String);

impl Time {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let shape = "0000-00-00T00:00:00Z";
        let fits = |(a, b): (u8, u8)| {
            if b == b'0' {
                a.is_ascii_digit()
            } else {
                a == b
            }
        };
        (text.len() == shape.len() && text.bytes().zip(shape.bytes()).all(fits))
            .then(|| Self(text.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Everything about a part that cannot be worked out again. This, with the jobs that were run,
/// is what a saved part must never lose; what a program finds out by itself is in
/// [`Results`](crate::Results), which does not fit in here:
///
/// ```compile_fail,E0308
/// # use intui_model::{Facts, Job};
/// fn keep(facts: &mut Facts, planned: Job) {
///     facts.jobs.insert(planned.id, planned); // a plan nobody ran is no fact
/// }
/// ```
///
/// The maps are open to read and to fill. What they say together is checked when the record is
/// asked something or saved ([`Part::problems`](crate::Part::problems)).
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub id: Id<Facts>,
    /// What people call the part.
    pub name: String,
    pub part_number: Option<String>,
    pub material: Option<Material>,
    /// States of the wanted shape, joined by [`Link::ReplacesDesign`].
    pub designs: Things<Design>,
    pub surfaces: Things<Surface>,
    pub requirements: Things<Requirement>,
    /// What a person decided about the making.
    pub making: Making,
    pub pieces: Things<Piece>,
    pub runs: Things<Run>,
    pub inspections: Things<Inspection>,
    pub measurements: Things<Measurement>,
    /// Jobs that were run, and programs that came from elsewhere.
    pub jobs: BTreeMap<Id<crate::Job>, KeptJob>,
    /// Every relation that is not a field. What an extension adds to a link stands beside it.
    pub links: BTreeMap<Link, Extensions>,
    pub extensions: Extensions,
}

impl Facts {
    #[must_use]
    pub fn new(id: Id<Self>, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            part_number: None,
            material: None,
            designs: Things::new(),
            surfaces: Things::new(),
            requirements: Things::new(),
            making: Making::default(),
            pieces: Things::new(),
            runs: Things::new(),
            inspections: Things::new(),
            measurements: Things::new(),
            jobs: BTreeMap::new(),
            links: BTreeMap::new(),
            extensions: Extensions::new(),
        }
    }

    /// Adds a link; one that is there already stays as it is.
    pub fn link(&mut self, link: Link) {
        self.links.entry(link).or_default();
    }
}

/// Usual name of the material and, where it has one, its designation in a standard.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Material {
    pub name: String,
    /// `EN 10027-2`
    pub standard: Option<String>,
    /// `1.0503`
    pub designation: Option<String>,
    pub extensions: Extensions,
}

/// One state of the wanted shape. The one that no other replaces counts.
#[derive(Debug, Clone, PartialEq)]
pub enum Design {
    /// A drawing as it came, never changed.
    Drawing(Drawing),
    /// An outline that can be edited.
    Profile(Profile),
    Other(Unknown),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// Its entry in the `.intui` file: `design/shaft.step`.
    pub file: String,
    pub part_frame: Frame,
    pub original_name: Option<String>,
    /// Length of one unit of the file, where the file does not say it (STL).
    pub unit_mm: Option<f64>,
    pub extensions: Extensions,
}

/// A surface of the part. It has no size of its own: that is in the designs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Surface {
    pub name: Option<String>,
    /// Where it was found. A profile names its surfaces itself and is not here.
    pub seen: BTreeMap<Place, Sighting>,
    pub extensions: Extensions,
}

/// What a surface can be found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Place {
    Design(Id<Design>),
    Inspection(Id<Inspection>),
    Job(Id<crate::Job>),
}

/// A surface in one drawing, scan or job.
#[derive(Debug, Clone, PartialEq)]
pub struct Sighting {
    pub state: Certainty,
    pub shape: Option<Shape>,
    /// Why it was taken for this surface.
    pub evidence: Vec<Evidence>,
    pub extensions: Extensions,
}

words! {
    /// How sure it is that this is the surface.
    Certainty {
        Certain = "certain",
        /// Two fit equally well, or none fits well: nothing is released until a person has said
        /// which it is.
        Check = "check",
        /// It is no longer there.
        Gone = "gone",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Evidence {
    /// Lasting name the drawing program gave the face.
    FaceName {
        value: String,
        extensions: Extensions,
    },
    /// UUID of the face in the drawing (AP242 `uuid_attribute`), lower case.
    Uuid {
        value: String,
        extensions: Extensions,
    },
    /// Kind, place, size and neighbours fit.
    Shape {
        extensions: Extensions,
    },
    /// A person said so.
    Person {
        extensions: Extensions,
    },
    Other(Unknown),
}

/// Something that is wanted of the surfaces it [constrains](Link::Constrains); of the whole part
/// if there is none.
#[derive(Debug, Clone, PartialEq)]
pub struct Requirement {
    pub want: Want,
    /// `None` only for a [`Want::Other`] that does not say it.
    pub origin: Option<WantedBy>,
    /// The design with which it came. Needed as soon as there is a design.
    pub since: Option<Id<Design>>,
    /// The first design for which it no longer holds.
    pub until: Option<Id<Design>>,
    /// Its text on the drawing, for people.
    pub as_written: Option<String>,
    pub name: Option<String>,
    pub extensions: Extensions,
}

impl Requirement {
    /// `want`, from `origin`, holding since `since`.
    #[must_use]
    pub fn new(want: Want, origin: WantedBy, since: Option<Id<Design>>) -> Self {
        Self {
            want,
            origin: Some(origin),
            since,
            until: None,
            as_written: None,
            name: None,
            extensions: Extensions::new(),
        }
    }
}

words! {
    /// Who asks for a requirement. Something recognised, calculated or measured is none.
    WantedBy { Drawing = "drawing", Typed = "typed", Template = "template", }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// A size with its tolerance. The nominal size is that of the design; it is here only where
    /// the drawing names another than it draws.
    Size {
        characteristic: SizeKind,
        tolerance: Tolerance,
        nominal_mm: Option<f64>,
        nominal_deg: Option<f64>,
    },
    /// In the words of its standard: ISO 965-1, `M24x1.5-6g`.
    Thread {
        standard: String,
        designation: String,
        /// Usable length from the front end of the surface; all of it without.
        length_mm: Option<f64>,
    },
    /// Surface texture (ISO 21920).
    Finish {
        parameter: Texture,
        max_um: f64,
    },
    /// State of an edge (ISO 13715): negative is material missing, positive is material left.
    Edge {
        lower_mm: f64,
        upper_mm: f64,
    },
    /// Geometrical tolerance (ISO 1101); its datums are [links](Link::RefersTo).
    Geometric {
        characteristic: Geometry,
        zone_mm: f64,
        zone_shape: Option<ZoneShape>,
        material_condition: Option<MaterialCondition>,
    },
    /// Datum feature (ISO 5459).
    Datum {
        label: String,
    },
    Purpose(Purpose),
    /// The surface stays as it is.
    Keep,
    /// For every size without its own: ISO 2768-1, `m`.
    GeneralTolerance {
        standard: String,
        class: String,
    },
    Other(Unknown),
}

words! {
    SizeKind {
        Diameter = "diameter", Length = "length", Radius = "radius", Angle = "angle",
        Depth = "depth",
    }
}

words! {
    Texture { Ra = "Ra", Rz = "Rz", }
}

words! {
    /// Characteristics of ISO 1101.
    Geometry {
        Straightness = "straightness", Flatness = "flatness", Roundness = "roundness",
        Cylindricity = "cylindricity", LineProfile = "line_profile",
        SurfaceProfile = "surface_profile", Parallelism = "parallelism",
        Perpendicularity = "perpendicularity", Angularity = "angularity", Position = "position",
        Concentricity = "concentricity", Coaxiality = "coaxiality", Symmetry = "symmetry",
        CircularRunOut = "circular_run_out", TotalRunOut = "total_run_out",
    }
}

words! {
    ZoneShape { Parallel = "parallel", Cylinder = "cylinder", }
}

words! {
    MaterialCondition { Maximum = "maximum", Least = "least", }
}

words! {
    /// What a surface is for.
    Purpose {
        Bearing = "bearing", Sliding = "sliding", Sealing = "sealing", Press = "press",
        Clearance = "clearance", Free = "free",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tolerance {
    /// Tolerance class of ISO 286: `h6`, `H7`.
    Class {
        class: String,
        extensions: Extensions,
    },
    /// Deviations from the nominal size.
    Limits {
        lower_mm: f64,
        upper_mm: f64,
        extensions: Extensions,
    },
    /// Deviations of an angle.
    Angle {
        lower_deg: f64,
        upper_deg: f64,
        extensions: Extensions,
    },
}

impl Tolerance {
    #[must_use]
    pub fn class(class: impl Into<String>) -> Self {
        Self::Class {
            class: class.into(),
            extensions: Extensions::new(),
        }
    }
}

/// How the part is to be made, as far as a person decided it. What nobody decided is a result.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Making {
    pub stock: Option<Stock>,
    /// Name of the lathe.
    pub machine: Option<String>,
    pub tools: Things<Tool>,
    pub choices: Things<Choice>,
    /// Files in `resources/` with machine and tool data in the writing program's own format.
    pub libraries: Vec<String>,
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stock {
    Bar {
        diameter_mm: f64,
        bore_mm: Option<f64>,
        length_mm: Option<f64>,
        extensions: Extensions,
    },
    HexagonBar {
        across_flats_mm: f64,
        length_mm: Option<f64>,
        extensions: Extensions,
    },
    /// A part that exists and is changed; `design` is its shape before.
    Part {
        design: Id<Design>,
        extensions: Extensions,
    },
    Other(Unknown),
}

/// A tool a person chose or that a choice names.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tool {
    pub name: String,
    /// Its place on the machine.
    pub number: Option<u64>,
    /// By standard: ISO 1832, ISO 5608.
    pub designations: BTreeMap<String, String>,
    /// A number (mm, degrees) or a text by its ISO 13399 symbol: `RE`, `KAPR`.
    pub properties: BTreeMap<String, Value>,
    pub extensions: Extensions,
}

/// Something a person decided about the making, on the surfaces it [steers](Link::Steers).
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// Changed values of one operation.
    Operation(OperationChoice),
    /// In how many clampings the part is made, 1 or 2.
    Clampings {
        count: u64,
        extensions: Extensions,
    },
    /// Slender work is held in the tailstock centre when that is needed, or never.
    Tailstock {
        when_needed: bool,
        reading_mm: Option<f64>,
        extensions: Extensions,
    },
    /// Pull the bar out against a stop on the turret, or not.
    BarStop {
        pull_to_stop: bool,
        extensions: Extensions,
    },
    PartOff {
        /// As a program of its own.
        separately: bool,
        /// Leave a web where no blade reaches the middle.
        leave_web: bool,
        extensions: Extensions,
    },
    /// How programs are written; the options belong to the dialect.
    Program {
        dialect: String,
        options: Map<String, Value>,
        extensions: Extensions,
    },
    Other(Unknown),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OperationChoice {
    pub operation: Operation,
    pub side: Option<Side>,
    /// 1 for the first clamping, 2 after the part is turned round.
    pub clamping: Option<u64>,
    pub tool: Option<Id<Tool>>,
    pub cutting_speed_m_per_min: Option<f64>,
    pub feed_mm_per_rev: Option<f64>,
    pub depth_of_cut_mm: Option<f64>,
    pub allowance_mm: Option<f64>,
    pub leave_out: bool,
    pub extensions: Extensions,
}

impl OperationChoice {
    /// Nothing changed yet.
    #[must_use]
    pub fn new(operation: Operation) -> Self {
        Self {
            operation,
            side: None,
            clamping: None,
            tool: None,
            cutting_speed_m_per_min: None,
            feed_mm_per_rev: None,
            depth_of_cut_mm: None,
            allowance_mm: None,
            leave_out: false,
            extensions: Extensions::new(),
        }
    }
}

/// One part of metal.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Piece {
    /// What stands on it, or how people call it.
    pub label: Option<String>,
    pub extensions: Extensions,
}

/// One program run on one piece.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub piece: Id<Piece>,
    pub job: Id<crate::Job>,
    /// File name of the program in the job.
    pub program: String,
    pub origin: RunOn,
    pub outcome: Outcome,
    pub started: Option<Time>,
    pub ended: Option<Time>,
    pub machine: Option<String>,
    /// The last step that was finished.
    pub last_step: Option<Id<crate::Step>>,
    pub extensions: Extensions,
}

words! {
    RunOn { Machine = "machine", Simulated = "simulated", }
}

words! {
    Outcome { Running = "running", Completed = "completed", Stopped = "stopped", }
}

/// One occasion of measuring.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspection {
    pub piece: Id<Piece>,
    pub origin: MeasuredOn,
    pub instrument: String,
    pub at: Option<Time>,
    /// What the instrument wrote: `scans/1.json`.
    pub file: Option<String>,
    pub part_frame: Option<Frame>,
    /// The run after which it was measured.
    pub after: Option<Id<Run>>,
    /// Stretches where nothing was seen. Their shape is not known, and nothing may be read into
    /// it.
    pub unseen: Vec<Unseen>,
    pub extensions: Extensions,
}

words! {
    /// Only `Measured` proves anything.
    MeasuredOn { Measured = "measured", Simulated = "simulated", }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Unseen {
    pub side: Side,
    pub z_front_mm: f64,
    pub z_back_mm: f64,
    pub extensions: Extensions,
}

/// One result of an inspection, of the surfaces or the geometrical tolerance it
/// [measures](Link::MeasuresSurface). It never replaces a wanted size.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub inspection: Id<Inspection>,
    /// `diameter`, `length`, `coaxiality`
    pub characteristic: String,
    pub result: Reading,
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Value(Measured),
    /// A gauge.
    Passed(bool),
    /// It was tried.
    Not(NotMeasured),
}

/// A value with its uncertainty (JCGM 100:2008), all in `unit`.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    pub unit: Unit,
    pub value: f64,
    pub expanded_uncertainty: Option<f64>,
    pub coverage_factor: Option<f64>,
    pub smallest: Option<f64>,
    pub largest: Option<f64>,
    /// Known sources the uncertainty leaves out.
    pub excludes: Vec<String>,
}

words! {
    Unit { Mm = "mm", Deg = "deg", Um = "um", }
}

words! {
    NotMeasured { NotSeen = "not_seen", NotReached = "not_reached", Unreliable = "unreliable", }
}

/// A relation, from the later thing to the earlier. Each kind joins only what it may join. In
/// the order of the saved form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Link {
    /// A design was made from a scan.
    ComesFromInspection {
        design: Id<Design>,
        inspection: Id<Inspection>,
    },
    /// A design was made from a program.
    ComesFromJob {
        design: Id<Design>,
        job: Id<crate::Job>,
    },
    /// It also holds for surfaces that replaced this one.
    Constrains {
        requirement: Id<Requirement>,
        surface: Id<Surface>,
    },
    /// Of a surface; a length has two.
    MeasuresSurface {
        measurement: Id<Measurement>,
        surface: Id<Surface>,
    },
    /// Of a geometrical tolerance.
    MeasuresRequirement {
        measurement: Id<Measurement>,
        requirement: Id<Requirement>,
    },
    /// A geometrical tolerance to a datum; 1 is the primary one, equal orders are a common datum.
    RefersTo {
        requirement: Id<Requirement>,
        datum: Id<Requirement>,
        order: u64,
    },
    /// `new` came after `old`.
    ReplacesDesign { new: Id<Design>, old: Id<Design> },
    /// `old` was split or merged into `new`.
    ReplacesSurface { new: Id<Surface>, old: Id<Surface> },
    /// It also holds for surfaces that replaced this one.
    Steers {
        choice: Id<Choice>,
        surface: Id<Surface>,
    },
}

macro_rules! things {
    ($($kind:ty = $name:literal,)+) => {
        $(impl Thing for $kind { const KIND: &'static str = $name; })+
    };
}
things! {
    Facts = "record",
    Design = "design",
    Surface = "surface",
    Requirement = "requirement",
    Tool = "tool",
    Choice = "choice",
    Piece = "piece",
    Run = "run",
    Inspection = "inspection",
    Measurement = "measurement",
    crate::Job = "job",
    crate::Step = "step",
}
