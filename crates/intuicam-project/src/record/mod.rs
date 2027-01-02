//! The job as the record of a part ([`intui_model::Part`]) and as an `.intui` file (issue #757).
//!
//! [`Job::save`] writes the settings into the record as facts: what the part is, what is wanted
//! of it and what a person decided about the making. What has no place there, the data of
//! machine, tools and material, goes into one file of IntuiCAM's own, [`LIBRARY`]. The part
//! itself is its original drawing. [`Opened`] is the way back. What another program wrote and
//! IntuiCAM has no use for stays in the record, and the IDs of its facts stay the same.
//!
//! `docs/format/README.md` describes the file, and its `why.md` where each setting goes.

mod choices;
mod picture;
mod wants;

use std::collections::BTreeMap;
use std::sync::Arc;

use intui_model::{
    canonical, Design, Digest, Drawing, Extensions, Facts, Frame, Id, Part, Problem, Refused,
    Stock, Thing,
};
use intui_package::{entry_name, Limits, Package, PREVIEW};
use intuicam_analysis::{
    add_drawing, placement, surfaces, AnalysisError, AnalysisOptions, Found, Recognised,
    StockOptions,
};
use intuicam_geom::exact::{ExactFace, FaceLabel, GeometricSpecification, ToleranceCallout};
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;
use intuicam_tooling::material::{builtin_materials, material_designated};
use intuicam_tooling::workholding::StockForm;
use intuicam_tooling::{MachineProfile, Material, ToolLibrary};
use serde::{Deserialize, Serialize};

use crate::{Job, JobError, Settings};
use choices::Chosen;
use wants::{Surfaces, Wanted};

pub use choices::operation;

/// Ending of the file's name.
pub const EXTENSION: &str = intui_package::EXTENSION;
/// The data of machine, tools and material, in IntuiCAM's own format.
pub const LIBRARY: &str = "resources/intuicam/library.json";
/// Number of that format. A file of another one still opens: machine and tools are then chosen
/// again.
const LIBRARY_VERSION: u32 = 1;
/// Extensions this program can work with.
const UNDERSTOOD: [&str; 1] = [choices::TURNING];

/// Two axes closer than this (the sine of their angle) are the same.
const SAME_AXIS: f64 = 1e-6;
/// The axis found from the mesh may be this far from the one of the exact faces.
const FOUND_AXIS: f64 = 1e-3;
/// Two places closer than this (mm) are the same: what a model is accurate to.
const SAME_PLACE: f64 = 1e-3;

/// Why the part cannot be written as a record, or a file not be opened.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RecordError {
    /// A part that was made here and not read from a file.
    #[error("the part was not read from a drawing, so there is nothing to save")]
    NoDrawing,
    /// The part cannot be analysed.
    #[error(transparent)]
    Job(#[from] JobError),
    /// Something in the file is wrong.
    #[error(transparent)]
    Refused(#[from] Refused),
    /// The file holds no drawing that could be worked with.
    #[error("{0}")]
    Design(String),
}

impl From<Problem> for RecordError {
    fn from(p: Problem) -> Self {
        Self::Refused(Refused(vec![p]))
    }
}

impl From<AnalysisError> for RecordError {
    fn from(e: AnalysisError) -> Self {
        Self::Job(e.into())
    }
}

/// A file as it came.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Original {
    name: String,
    bytes: Vec<u8>,
}

/// An `.intui` file, written.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    /// The file.
    pub bytes: Vec<u8>,
    /// What could not be saved, for the user.
    pub notes: Vec<String>,
}

/// [`LIBRARY`].
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Library {
    format: String,
    version: u32,
    material: Material,
    machine: MachineProfile,
    tools: ToolLibrary,
    /// Rules for choosing the bar. A size that a person gave is in the record.
    stock: StockOptions,
    /// Which tool of `tools` each one of the record is.
    tool_ids: BTreeMap<String, String>,
}

const LIBRARY_FORMAT: &str = "intuicam-library";

impl Library {
    fn read(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes)
            .ok()
            .filter(|l: &Self| l.format == LIBRARY_FORMAT && l.version == LIBRARY_VERSION)
    }
}

/// Something that is to be in the record, on the surfaces `on`.
struct Wish<V, O> {
    /// Tells it apart from the others, for its first ID.
    place: String,
    value: V,
    on: O,
}

struct Settled<T, V, O> {
    /// To be written; the ID is that of the fact it replaces, or a new one.
    set: Vec<(Id<T>, Wish<V, O>)>,
    gone: Vec<Id<T>>,
}

/// Which facts stay, change or go, so that an ID stays with what it was given for. `used` are
/// the facts there are with what they mean. One that means the same stays untouched; one that
/// is `alike` on the same surfaces is changed in its place.
fn settle<T: Thing, V, O: PartialEq, M: PartialEq>(
    used: &[(Id<T>, O, M)],
    wishes: Vec<Wish<V, O>>,
    meaning: impl Fn(&Wish<V, O>) -> Option<M>,
    alike: impl Fn(&M, &M) -> bool,
    id: impl Fn(&str) -> Id<T>,
    taken: impl Fn(&Id<T>) -> bool,
) -> Settled<T, V, O> {
    let mut old: Vec<&(Id<T>, O, M)> = used.iter().collect();
    let mut open = Vec::new();
    for wish in wishes {
        let m = meaning(&wish);
        let same = |(_, on, o): &&(Id<T>, O, M)| *on == wish.on && Some(o) == m.as_ref();
        match old.iter().position(same) {
            Some(i) => drop(old.swap_remove(i)),
            None => open.push((wish, m)),
        }
    }
    let mut set: Vec<(Id<T>, Wish<V, O>)> = Vec::new();
    for (wish, m) in open {
        let near =
            |(_, on, o): &&(Id<T>, O, M)| *on == wish.on && m.as_ref().is_some_and(|m| alike(o, m));
        let new = match old.iter().position(near) {
            Some(i) => old.swap_remove(i).0,
            None => (1..)
                .map(|n| match n {
                    1 => id(&wish.place),
                    n => id(&format!("{}/{n}", wish.place)),
                })
                .find(|id| !taken(id) && set.iter().all(|(other, _)| other != id))
                .expect("there is always a next number"),
        };
        set.push((new, wish));
    }
    Settled {
        set,
        gone: old.into_iter().map(|(id, ..)| *id).collect(),
    }
}

/// A length to a millionth of a µm, so that `1.5 × 0.2` is written as 0.3.
fn round9(v: f64) -> f64 {
    (v * 1e9).round() / 1e9
}

fn vector(v: [f64; 3]) -> DVec3 {
    DVec3::from_array(v)
}

/// Whether two parts' frames are the same but for the turn about the axis, which turning does
/// not see.
fn same_frame(a: &Frame, b: &Frame) -> bool {
    same_axis(vector(a.z_axis), vector(b.z_axis), SAME_AXIS)
        && (vector(a.origin_mm) - vector(b.origin_mm)).length() <= SAME_PLACE
}

fn same_axis(a: DVec3, b: DVec3, within: f64) -> bool {
    a.dot(b) > 0.0 && a.cross(b).length() <= within
}

/// The newest design, if there is one.
fn newest(facts: &Facts) -> Result<Option<(Id<Design>, &Design)>, Refused> {
    let line = facts.design_line().map_err(|p| Refused(vec![p]))?;
    Ok(line.last().map(|id| (*id, &facts.designs[id])))
}

/// The bar a person asked for, and the rules that are left when it is written.
fn stock_of(options: &StockOptions) -> (Option<Stock>, StockOptions) {
    let extensions = Extensions::new();
    let mut rules = options.clone();
    let stock = match options.form {
        StockForm::HexBar { across_flats } if across_flats > 0.0 => Stock::HexagonBar {
            across_flats_mm: across_flats,
            length_mm: options.length,
            extensions,
        },
        StockForm::RoundBar | StockForm::Tube { .. } => {
            let Some(diameter_mm) = options.diameter.filter(|_| !options.finished_outside) else {
                return (None, rules);
            };
            rules.diameter = None;
            Stock::Bar {
                diameter_mm,
                bore_mm: match options.form {
                    StockForm::Tube { inner_diameter } => Some(inner_diameter),
                    _ => None,
                },
                length_mm: options.length,
                extensions,
            }
        }
        StockForm::HexBar { .. } => return (None, rules),
    };
    rules.form = StockForm::RoundBar;
    rules.length = None;
    (Some(stock), rules)
}

/// `rules` with the bar of the record; `None` if it is none.
fn with_stock(stock: Option<&Stock>, rules: StockOptions) -> Option<StockOptions> {
    Some(match stock {
        None => rules,
        Some(Stock::Bar {
            diameter_mm,
            bore_mm,
            length_mm,
            ..
        }) => StockOptions {
            form: bore_mm.map_or(StockForm::RoundBar, |inner_diameter| StockForm::Tube {
                inner_diameter,
            }),
            diameter: Some(*diameter_mm),
            length: *length_mm,
            finished_outside: false,
            ..rules
        },
        Some(Stock::HexagonBar {
            across_flats_mm,
            length_mm,
            ..
        }) => StockOptions {
            form: StockForm::HexBar {
                across_flats: *across_flats_mm,
            },
            length: *length_mm,
            finished_outside: false,
            ..rules
        },
        Some(_) => return None,
    })
}

fn material_of(m: &Material) -> intui_model::Material {
    let (standard, designation) = m.standard_designation().unzip();
    intui_model::Material {
        name: m.name.clone(),
        standard: standard.map(Into::into),
        designation: designation.map(Into::into),
        extensions: Extensions::new(),
    }
}

/// The cutting data for a material of the record: `own`, if it has that name, or what is built in.
fn known_material(m: &intui_model::Material, own: Option<Material>) -> Option<Material> {
    own.filter(|o| o.name == m.name)
        .or_else(|| builtin_materials().into_iter().find(|b| b.name == m.name))
        .or_else(|| m.designation.as_deref().and_then(material_designated))
        .or_else(|| material_designated(&m.name))
}

impl Job {
    /// Loads a part as its drawing was read; every stage starts over.
    pub fn set_model(&mut self, name: impl Into<String>, model: Model) {
        let Model {
            mesh,
            faces,
            labels,
            callouts,
            gdt,
        } = model;
        self.set_part_with_faces(name, mesh, faces);
        self.labels = labels;
        self.callouts = callouts;
        self.gdt = gdt;
    }

    /// Says which file the part was read from, as it is: what [`Job::save`] keeps of the part.
    /// To be called after the part is set.
    pub fn set_drawing(&mut self, name: impl Into<String>, bytes: Vec<u8>) {
        self.original = Some(Arc::new(Original {
            name: name.into(),
            bytes,
        }));
        self.package = None;
    }

    /// Whether the part came from a file, so that it can be saved.
    #[must_use]
    pub fn has_drawing(&self) -> bool {
        self.original.is_some()
    }

    /// Takes over the record of `job`, a copy of this one that was saved, so that the IDs stay.
    pub fn keep_record_of(&mut self, job: &Self) {
        self.package.clone_from(&job.package);
    }

    /// The part with its settings as the record other programs read. The settings are written
    /// into the one there is, so the IDs stay the same from call to call.
    ///
    /// # Errors
    ///
    /// [`RecordError`]: there is no drawing, or the part cannot be analysed.
    pub fn record(&mut self) -> Result<&Part, RecordError> {
        self.write_record()?;
        Ok(&self.package.as_ref().expect("written above").part)
    }

    /// The `.intui` file of the job. The same content gives the same bytes.
    ///
    /// # Errors
    ///
    /// Those of [`Job::record`].
    pub fn save(&mut self) -> Result<Saved, RecordError> {
        let notes = self.write_record()?;
        let preview = picture::preview(&self.analysis()?.profile);
        let package = Arc::make_mut(self.package.as_mut().expect("written above"));
        package.put(PREVIEW, preview)?;
        let bytes = package.write("IntuiCAM", env!("CARGO_PKG_VERSION"))?;
        Ok(Saved { bytes, notes })
    }

    /// Brings the record up to date with the settings; gives back what has no place in it.
    fn write_record(&mut self) -> Result<Vec<String>, RecordError> {
        // every setting by name, so that a new one cannot be forgotten here
        let Settings {
            material,
            machine,
            tools,
            quality,
            analysis:
                AnalysisOptions {
                    axis_direction: _, // in the frame of the design
                    flip: _,
                    stock,
                },
            dialect,
            post,
            threads,
            fits,
            edges,
            overrides,
            op2_overrides,
            release_unverified: _, // to be decided again for every program
            partial_parting,
            part_off_separately,
            setup_strategy,
            tailstock,
            bar_stop,
        } = self.settings.clone();
        let original = self.original.clone().ok_or(RecordError::NoDrawing)?;
        if self.is_pending() {
            // the results come from elsewhere and are not there yet; this one is needed now
            self.analysis = None;
        }
        let features = self.analysis()?.all_features();
        let found = self.found()?;
        let sha = Digest::of(&original.bytes).0;
        let mut package = match &self.package {
            Some(p) => Package::clone(p),
            None => Package::new(Part::new(Facts::new(
                Id::of_import(&sha, "part"),
                self.part_name.clone(),
            ))),
        };
        let (design, seen) = place_drawing(&mut package, &original, &found, &sha)?;

        let mut library = package.file(LIBRARY).and_then(Library::read);
        let mut tool_ids = library.take().map(|l| l.tool_ids).unwrap_or_default();
        let facts = &mut package.part.facts;
        facts.name.clone_from(&self.part_name);
        if facts.name.is_empty() {
            facts.name = "part".into();
        }
        // the name somebody gave it stays as long as it is this material
        let same = |m| known_material(m, None).is_some_and(|k| k.name == material.name);
        let there = facts.material.as_ref();
        if !there.is_some_and(|m| m.name == material.name || same(m)) {
            facts.material = Some(material_of(&material));
        }
        facts.making.machine = Some(machine.name.clone()).filter(|n| !n.is_empty());
        let (bar, rules) = stock_of(&stock);
        let of_record = with_stock(facts.making.stock.as_ref(), rules.clone());
        match (&facts.making.stock, bar) {
            // another kind of stock stays until somebody chooses a bar
            (Some(_), None) if of_record.is_none() => {}
            (Some(_), Some(_)) if of_record.as_ref() == Some(&stock) => {}
            (_, bar) => facts.making.stock = bar,
        }
        let wanted = Wanted {
            quality,
            edges,
            fits,
            threads,
        };
        let notes = wants::write(
            facts,
            design,
            (&found, &seen),
            &features,
            &self.callouts,
            &wanted,
            &sha,
        );
        let chosen = Chosen {
            overrides: [overrides, op2_overrides],
            setup_strategy,
            tailstock,
            bar_stop,
            partial_parting,
            part_off_separately,
            dialect,
            post,
        };
        choices::write(
            facts,
            &chosen,
            self.settings.dialect(),
            &tools,
            &mut tool_ids,
            &sha,
        );
        if !facts.making.libraries.iter().any(|l| l == LIBRARY) {
            facts.making.libraries.push(LIBRARY.into());
        }
        let library = Library {
            format: LIBRARY_FORMAT.into(),
            version: LIBRARY_VERSION,
            material,
            machine,
            tools,
            stock: rules,
            tool_ids,
        };
        let library = serde_json::to_value(library).expect("settings are JSON");
        package.put(LIBRARY, canonical(&library).into_bytes())?;
        self.package = Some(Arc::new(package));
        Ok(notes)
    }
}

impl Job {
    /// The surfaces of the part as it is drawn.
    fn found(&mut self) -> Result<Found, RecordError> {
        self.analysis()?;
        let cached = self.analysis.as_ref().and_then(|c| c.value.as_ref().ok());
        let analysis = cached.expect("analysed above");
        Ok(surfaces(analysis, &self.exact_faces, &self.labels))
    }
}

/// Sees to it that the newest design is the drawing in this frame. A part turned end for end, or
/// turned about another axis, is a new design of the same file: what was measured and made before
/// keeps the frame it was made in.
fn place_drawing(
    package: &mut Package,
    original: &Original,
    found: &Found,
    sha: &[u8; 32],
) -> Result<(Id<Design>, Recognised), RecordError> {
    let facts = &package.part.facts;
    let mut entry = format!("design/{}", entry_name(&original.name));
    let mut extensions = Extensions::new();
    let mut there = None;
    if let Some((id, Design::Drawing(d))) = newest(facts)? {
        if same_frame(&d.part_frame, &found.frame) {
            there = Some((id, d.clone()));
        }
        entry.clone_from(&d.file);
        extensions.clone_from(&d.extensions);
    }
    let facts = &mut package.part.facts;
    if let Some((id, drawing)) = there {
        // changes nothing, and says which surface is which
        let seen = add_drawing(facts, id, drawing, found, sha)?;
        return Ok((id, seen));
    }
    let id = (facts.designs.len() + 1..)
        .map(|n| Id::of_import(sha, &format!("{n}")))
        .find(|id| !facts.designs.contains_key(id))
        .expect("there is always a next number");
    let stl = original.name.to_ascii_lowercase().ends_with(".stl");
    package.put(&entry, original.bytes.clone())?;
    let drawing = Drawing {
        file: entry,
        part_frame: found.frame.clone(),
        original_name: Some(original.name.clone()).filter(|n| !n.is_empty()),
        unit_mm: stl.then_some(1.0),
        extensions,
    };
    let seen = add_drawing(&mut package.part.facts, id, drawing, found, sha)?;
    Ok((id, seen))
}

/// What the reader of drawings found in one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    /// The part (mm).
    pub mesh: TriMesh,
    /// Its exact faces, empty for a mesh.
    pub faces: Vec<ExactFace>,
    /// Name, UUIDs and free side of every face, empty for a mesh.
    pub labels: Vec<FaceLabel>,
    /// Tolerances the drawing gives its sizes.
    pub callouts: Vec<ToleranceCallout>,
    /// Its geometrical tolerances and datums.
    pub gdt: GeometricSpecification,
}

/// An `.intui` file whose drawing is still to be read: the reader of drawings is not part of
/// this crate, and runs elsewhere in a browser.
#[derive(Debug, Clone)]
pub struct Opened {
    package: Package,
    drawing: Drawing,
    design: Id<Design>,
}

/// A job from a file.
#[derive(Debug, Clone)]
pub struct Reopened {
    /// The job.
    pub job: Job,
    /// What IntuiCAM did not use or had to choose itself, for the user.
    pub notes: Vec<String>,
}

impl Opened {
    /// Opens a file.
    ///
    /// # Errors
    ///
    /// What is wrong with it, or that its newest design is no drawing.
    pub fn read(bytes: &[u8]) -> Result<Self, RecordError> {
        let package = Package::read(bytes, &UNDERSTOOD, Limits::default())?;
        let no = |why: &str| Err(RecordError::Design(why.into()));
        let (design, drawing) =
            match newest(&package.part.facts)? {
                Some((id, Design::Drawing(d))) => (id, d.clone()),
                Some((_, Design::Profile(_))) => return no(
                    "the part is an outline that was edited, which IntuiCAM cannot work with yet",
                ),
                Some((_, Design::Other(u))) => {
                    return no(&format!(
                        "the part is a design of the kind {}, which IntuiCAM does not know",
                        u.kind
                    ))
                }
                None => return no("there is no drawing in the file"),
            };
        if drawing.unit_mm.is_some_and(|u| u != 1.0) {
            return no("the drawing is not in millimetres, which IntuiCAM cannot work with yet");
        }
        Ok(Self {
            package,
            drawing,
            design,
        })
    }

    /// The drawing to read: its name, whose ending says what it is, and its bytes.
    #[must_use]
    pub fn drawing(&self) -> (&str, &[u8]) {
        let file = &self.drawing.file;
        let bytes = self.package.file(file).unwrap_or_default();
        (file.rsplit('/').next().unwrap_or(file), bytes)
    }

    /// The job, now that its drawing was read.
    ///
    /// # Errors
    ///
    /// The part cannot be analysed, or does not turn about the axis the file says.
    pub fn into_job(self, model: Model) -> Result<Reopened, RecordError> {
        let Self {
            package,
            drawing,
            design,
        } = self;
        let mut package = package;
        let facts = &package.part.facts;
        let mut settings = Settings::for_new_part();
        let mut notes = Vec::new();
        let (axis_direction, flip) = placed(&model.mesh, &drawing.part_frame)?;
        settings.analysis.axis_direction = axis_direction;
        settings.analysis.flip = flip;

        let library = package.file(LIBRARY).and_then(Library::read);
        let (data, tool_ids) = match library {
            Some(l) => (Some((l.material, l.machine, l.tools, l.stock)), l.tool_ids),
            None => {
                notes.push(
                    "the file has no data of machine and tools that this version reads: check \
                     machine and tools"
                        .into(),
                );
                (None, BTreeMap::new())
            }
        };
        let mut rules = StockOptions::default();
        let mut own_material = None;
        let mut own_machine = None;
        if let Some((material, machine, tools, stock)) = data {
            settings.tools = tools;
            rules = stock;
            own_material = Some(material);
            own_machine = Some(machine);
        }
        // the record counts; the library only has the data of what it names
        match &facts.material {
            Some(m) => match known_material(m, own_material) {
                Some(found) => settings.material = found,
                None => notes.push(format!(
                    "no cutting data for the material {}: {} is used, choose another one",
                    m.name, settings.material.name
                )),
            },
            None => notes.push(format!(
                "the file names no material: {} is used",
                settings.material.name
            )),
        }
        match &facts.making.machine {
            Some(name) => {
                let found = own_machine.filter(|m| m.name == *name);
                let of_library = found.is_some();
                let builtin = || {
                    MachineProfile::builtin()
                        .into_iter()
                        .find(|m| m.name == *name)
                };
                match found.or_else(builtin) {
                    Some(m) if of_library => settings.machine = m,
                    Some(m) => settings.choose_machine(m),
                    None => notes.push(format!(
                        "the machine {name} is not known here: {} is used",
                        settings.machine.name
                    )),
                }
            }
            None => notes.push(format!(
                "the file names no machine: {} is used",
                settings.machine.name
            )),
        }
        settings.analysis.stock = match with_stock(facts.making.stock.as_ref(), rules.clone()) {
            Some(s) => s,
            None => {
                notes.push(
                    "the stock of the file is no bar: IntuiCAM plans with a bar, and the stock \
                     stays in the file"
                        .into(),
                );
                rules
            }
        };
        let (chosen, left) = choices::chosen(facts, &tool_ids, &settings.machine.post);
        notes.extend(left);
        let Chosen {
            overrides: [first, second],
            setup_strategy,
            tailstock,
            bar_stop,
            partial_parting,
            part_off_separately,
            dialect,
            post,
        } = chosen;
        settings.overrides = first;
        settings.op2_overrides = second;
        settings.setup_strategy = setup_strategy;
        settings.tailstock = tailstock;
        settings.bar_stop = bar_stop;
        settings.partial_parting = partial_parting;
        settings.part_off_separately = part_off_separately;
        settings.dialect = dialect;
        settings.post = post;

        let name = facts.name.clone();
        let (file, bytes) = (
            drawing.original_name.clone().unwrap_or_else(|| {
                let file = &drawing.file;
                file.rsplit('/').next().unwrap_or(file).to_owned()
            }),
            package.file(&drawing.file).unwrap_or_default().to_vec(),
        );
        let sha = Digest::of(&bytes).0;
        let mut job = Job::new(settings);
        job.set_model(name, model);
        job.set_drawing(file, bytes);
        let found = job.found()?;
        let facts = &mut package.part.facts;
        let seen = add_drawing(facts, design, drawing, &found, &sha)?;
        let (wanted, left) = Surfaces::new(facts, design, (&found, &seen)).wanted();
        notes.extend(left);
        let Wanted {
            quality,
            edges,
            fits,
            threads,
        } = wanted;
        job.settings.quality = quality;
        job.settings.edges = edges;
        job.settings.fits = fits;
        job.settings.threads = threads;
        job.package = Some(Arc::new(package));
        Ok(Reopened { job, notes })
    }
}

/// The axis and flip that place the part as `frame` does. The automatic choice is tried first, so
/// that it stays one.
fn placed(mesh: &TriMesh, frame: &Frame) -> Result<(Option<DVec3>, bool), RecordError> {
    let z = vector(frame.z_axis);
    for axis in [None, Some(z)] {
        let Ok(setup) = placement(mesh, axis, false) else {
            continue;
        };
        for (flip, found) in [(false, setup.frame.z), (true, -setup.frame.z)] {
            if same_axis(found, z, FOUND_AXIS) {
                return Ok((axis, flip));
            }
        }
    }
    // says why the part cannot be placed at all, if that is it
    placement(mesh, Some(z), false)?;
    Err(RecordError::Design(
        "the drawing does not turn about the axis that the file says".into(),
    ))
}
