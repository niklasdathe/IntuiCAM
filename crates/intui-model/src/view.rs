//! Questions to a part: what makes a surface, which line cuts it, what it has to be and became,
//! and what is out of date.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::words::words;
use crate::{
    convert, Choice, Design, Digest, Expected, Facts, Id, Input, Inspection, Job, Lines, Link,
    Measurement, Operation, Part, Piece, Place, Problem, Program, Refused, Requirement, Run, Setup,
    Shape, Step, Stock, Surface, Time, Want,
};

/// A part that holds together, with its answers.
#[derive(Debug, Clone)]
pub struct View<'a> {
    part: &'a Part,
    designs: Vec<Id<Design>>,
    /// Of each of `designs`.
    shapes: Vec<BTreeMap<Id<Surface>, Shape>>,
    now: BTreeMap<Id<Surface>, (Shape, Origin)>,
}

words! {
    /// Where a value comes from. Each kind has a place of its own in the record, so none can
    /// overwrite another.
    Origin {
        Drawing = "drawing",
        Typed = "typed",
        Template = "template",
        /// Found in a program without a drawing.
        Recognised = "recognised",
        Calculated = "calculated",
        Simulated = "simulated",
        Measured = "measured",
    }
}

/// A step where it stands.
#[derive(Debug, Clone, Copy)]
pub struct StepAt<'a> {
    pub job: &'a Job,
    /// The job was run or came from elsewhere; else it is only planned.
    pub kept: bool,
    pub setup: &'a Setup,
    pub program: &'a Program,
    pub step: &'a Step,
}

impl<'a> StepAt<'a> {
    /// The lines of the program that belong to the step.
    pub fn lines(&self) -> impl Iterator<Item = &'a Lines> {
        let id = self.step.id;
        self.program
            .lines
            .iter()
            .filter(move |l| l.step == Some(id))
    }

    /// The surfaces it finishes or roughs.
    #[must_use]
    pub fn surfaces(&self) -> BTreeSet<Id<Surface>> {
        self.lines()
            .flat_map(|l| l.finishes.iter().chain(&l.roughs))
            .copied()
            .collect()
    }
}

/// A step that serves a surface.
#[derive(Debug, Clone)]
pub struct MadeBy<'a> {
    pub at: StepAt<'a>,
    /// Lines that give it its final shape.
    pub finishes: Vec<&'a Lines>,
    /// Lines that only come near it.
    pub roughs: Vec<&'a Lines>,
}

/// What is wanted of a surface.
#[derive(Debug, Clone, Default)]
pub struct Wanted<'a> {
    /// Of this surface, or of one it replaced.
    pub own: Vec<(Id<Requirement>, &'a Requirement)>,
    /// Of the whole part, as far as the surface has none of the same kind itself.
    pub part: Vec<(Id<Requirement>, &'a Requirement)>,
}

/// A size that a job's check calculated.
#[derive(Debug, Clone, Copy)]
pub struct ExpectedAt<'a> {
    pub job: &'a Job,
    pub expected: &'a Expected,
    /// The surface had another shape when the job was made.
    pub before_change: bool,
}

/// A result of an inspection.
#[derive(Debug, Clone, Copy)]
pub struct MeasuredAt<'a> {
    pub id: Id<Measurement>,
    pub measurement: &'a Measurement,
    pub inspection: &'a Inspection,
    /// The surface was made for another shape than it has now.
    pub before_change: bool,
}

/// Something that happened to a piece.
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    /// A program was run, in this clamping.
    Run {
        id: Id<Run>,
        run: &'a Run,
        setup: &'a Setup,
    },
    Inspection {
        id: Id<Inspection>,
        inspection: &'a Inspection,
    },
}

impl Facts {
    /// The surfaces of a design for which it is certain which they are, with their shapes.
    ///
    /// # Errors
    /// If the outline of the design does not close.
    pub fn shapes_in(&self, design: Id<Design>) -> Result<BTreeMap<Id<Surface>, Shape>, Problem> {
        if let Some(Design::Profile(p)) = self.designs.get(&design) {
            return p.shapes();
        }
        let certain = |s: &Surface| s.certain_shape(Place::Design(design)).cloned();
        Ok(self
            .surfaces
            .iter()
            .filter_map(|(i, s)| Some((*i, certain(s)?)))
            .collect())
    }
}

impl Surface {
    fn certain_shape(&self, place: Place) -> Option<&Shape> {
        let seen = self.seen.get(&place)?;
        (seen.state == crate::Certainty::Certain)
            .then_some(seen.shape.as_ref())
            .flatten()
    }
}

impl Want {
    /// The word for its kind.
    #[must_use]
    pub fn kind(&self) -> &str {
        match self {
            Self::Size { .. } => "size",
            Self::Thread { .. } => "thread",
            Self::Finish { .. } => "finish",
            Self::Edge { .. } => "edge",
            Self::Geometric { .. } => "geometric",
            Self::Datum { .. } => "datum",
            Self::Purpose(_) => "purpose",
            Self::Keep => "keep",
            Self::GeneralTolerance { .. } => "general_tolerance",
            Self::Other(u) => &u.kind,
        }
    }
}

impl<'a> View<'a> {
    pub(crate) fn new(part: &'a Part) -> Result<Self, Refused> {
        let facts = &part.facts;
        let one = |e| Refused(vec![e]);
        let designs = facts.design_line().map_err(one)?;
        let shapes: Vec<_> = designs
            .iter()
            .map(|d| facts.shapes_in(*d))
            .collect::<Result<_, _>>()
            .map_err(one)?;
        let mut view = Self {
            part,
            designs,
            shapes,
            now: BTreeMap::new(),
        };
        view.now = match (view.designs.last(), view.shapes.last()) {
            (Some(design), Some(shapes)) => shapes
                .iter()
                .map(|(i, s)| (*i, (s.clone(), view.drawn_by(*design, *i))))
                .collect(),
            _ => {
                let seen = |s| view.last_seen(s);
                facts
                    .surfaces
                    .iter()
                    .filter_map(|(i, s)| Some((*i, seen(s)?)))
                    .collect()
            }
        };
        Ok(view)
    }

    fn facts(&self) -> &'a Facts {
        &self.part.facts
    }

    fn drawn_by(&self, design: Id<Design>, surface: Id<Surface>) -> Origin {
        let Some(Design::Profile(p)) = self.facts().designs.get(&design) else {
            return Origin::Drawing;
        };
        match p
            .segments
            .iter()
            .find(|s| s.surface == Some(surface))
            .and_then(|s| s.origin)
        {
            Some(crate::SizedBy::Typed) => Origin::Typed,
            Some(crate::SizedBy::Template) => Origin::Template,
            Some(crate::SizedBy::Measured) => Origin::Measured,
            Some(crate::SizedBy::Drawing) | None => Origin::Drawing,
        }
    }

    /// Without a design: what the last scan or run that saw the surface says.
    fn last_seen(&self, surface: &Surface) -> Option<(Shape, Origin)> {
        let f = self.facts();
        let (place, shape) = surface
            .seen
            .keys()
            .filter_map(|p| Some((p, surface.certain_shape(*p)?)))
            .max_by_key(|(place, _)| {
                let when = match place {
                    Place::Design(_) => None,
                    Place::Inspection(i) => f.inspections.get(i).and_then(|i| i.at.as_ref()),
                    Place::Job(j) => f
                        .runs
                        .values()
                        .filter(|r| r.job == *j)
                        .filter_map(Run::time)
                        .max(),
                };
                // without a time a scan tells more than a program; then any order that lasts
                (when, matches!(place, Place::Inspection(_)), **place)
            })?;
        let origin =
            match place {
                Place::Inspection(i) => f.inspections.get(i).map_or(Origin::Measured, |i| match i
                    .origin
                {
                    crate::MeasuredOn::Measured => Origin::Measured,
                    crate::MeasuredOn::Simulated => Origin::Simulated,
                }),
                _ => Origin::Recognised,
            };
        Some((shape.clone(), origin))
    }

    /// The designs, oldest first. The last one counts.
    #[must_use]
    pub fn designs(&self) -> &[Id<Design>] {
        &self.designs
    }

    /// The design that counts.
    #[must_use]
    pub fn design(&self) -> Option<Id<Design>> {
        self.designs.last().copied()
    }

    /// The surfaces of one design, with their shapes.
    #[must_use]
    pub fn shapes_in(&self, design: Id<Design>) -> Option<&BTreeMap<Id<Surface>, Shape>> {
        self.shapes
            .get(self.designs.iter().position(|d| *d == design)?)
    }

    /// The surfaces the part has now: those of the design that counts, or without one as they
    /// were last seen. Each with its shape and where that comes from.
    pub fn surfaces(&self) -> impl Iterator<Item = (Id<Surface>, &Shape, Origin)> {
        self.now
            .iter()
            .map(|(i, (shape, origin))| (*i, shape, *origin))
    }

    /// The shape of a surface now.
    #[must_use]
    pub fn shape(&self, surface: Id<Surface>) -> Option<&Shape> {
        self.now.get(&surface).map(|(shape, _)| shape)
    }

    /// Surfaces a person has to point out first. Nothing may be released while there are any.
    pub fn to_check(&self) -> impl Iterator<Item = Id<Surface>> + '_ {
        let here = self.design().map(Place::Design);
        self.facts().surfaces.iter().filter_map(move |(i, s)| {
            let open = s.seen.iter().any(|(place, seen)| {
                seen.state == crate::Certainty::Check && here.is_none_or(|h| h == *place)
            });
            open.then_some(*i)
        })
    }

    /// The surface and all that it replaced: what is wanted of those holds for it.
    #[must_use]
    pub fn family(&self, surface: Id<Surface>) -> BTreeSet<Id<Surface>> {
        let mut out = BTreeSet::from([surface]);
        let mut left = vec![surface];
        while let Some(s) = left.pop() {
            for link in self.facts().links.keys() {
                match *link {
                    Link::ReplacesSurface { new, old } if new == s && out.insert(old) => {
                        left.push(old);
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Whether a requirement holds for the design that counts.
    #[must_use]
    pub fn holds(&self, requirement: &Requirement) -> bool {
        let at = |d: Option<Id<Design>>| d.and_then(|d| self.designs.iter().position(|x| *x == d));
        let Some(now) = self.designs.len().checked_sub(1) else {
            return requirement.until.is_none();
        };
        at(requirement.since).unwrap_or(0) <= now
            && at(requirement.until).is_none_or(|until| now < until)
    }

    /// What a surface has to be.
    #[must_use]
    pub fn wanted(&self, surface: Id<Surface>) -> Wanted<'a> {
        let f = self.facts();
        let family = self.family(surface);
        let mut out = Wanted::default();
        for (id, r) in f.requirements.iter().filter(|(_, r)| self.holds(r)) {
            let mut on = self.constrained_by(*id).peekable();
            if on.peek().is_none() {
                out.part.push((*id, r));
            } else if on.any(|s| family.contains(&s)) {
                out.own.push((*id, r));
            }
        }
        let own = &out.own;
        out.part
            .retain(|(_, p)| !own.iter().any(|(_, r)| r.want.kind() == p.want.kind()));
        out.own.sort_by_key(|(id, r)| (r.want.kind(), *id));
        out.part.sort_by_key(|(id, r)| (r.want.kind(), *id));
        out
    }

    fn constrained_by(&self, id: Id<Requirement>) -> impl Iterator<Item = Id<Surface>> + 'a {
        self.facts().links.keys().filter_map(move |l| match *l {
            Link::Constrains {
                requirement,
                surface,
            } if requirement == id => Some(surface),
            _ => None,
        })
    }

    /// Datums of a geometrical tolerance, in their order.
    #[must_use]
    pub fn datums(&self, tolerance: Id<Requirement>) -> Vec<(u64, Id<Requirement>)> {
        let mut out: Vec<_> = self
            .facts()
            .links
            .keys()
            .filter_map(|l| match *l {
                Link::RefersTo {
                    requirement,
                    datum,
                    order,
                } if requirement == tolerance => Some((order, datum)),
                _ => None,
            })
            .collect();
        out.sort_unstable();
        out
    }

    /// Whether the part exists and this surface is to stay as it is, because the design changed
    /// nothing in it.
    #[must_use]
    pub fn stays(&self, surface: Id<Surface>) -> bool {
        let Some(Stock::Part { design: before, .. }) = self.facts().making.stock else {
            return false;
        };
        let said = |d: Id<Design>| match self.facts().designs.get(&d) {
            // what the piece says itself: its ends may move with its neighbours
            Some(Design::Profile(p)) => p
                .segments
                .iter()
                .find(|s| s.surface == Some(surface))
                .map(|s| Said::Piece(&s.kind)),
            _ => self.shapes_in(d)?.get(&surface).map(Said::Shape),
        };
        let was = said(before);
        was.is_some() && was == self.design().and_then(said)
    }

    /// Every job, those that were run or came from elsewhere first.
    pub fn jobs(&self) -> impl Iterator<Item = (&'a Job, bool)> {
        let kept = self.part.facts.jobs.values().map(|j| (&**j, true));
        kept.chain(self.part.results.jobs.values().map(|j| (j, false)))
    }

    /// Every step of every job.
    pub fn steps(&self) -> impl Iterator<Item = StepAt<'a>> {
        self.jobs().flat_map(|(job, kept)| {
            job.setups.iter().flat_map(move |setup| {
                setup.programs.iter().flat_map(move |program| {
                    program.steps.iter().map(move |step| StepAt {
                        job,
                        kept,
                        setup,
                        program,
                        step,
                    })
                })
            })
        })
    }

    /// The steps that make a surface, with their lines.
    #[must_use]
    pub fn made_by(&self, surface: Id<Surface>) -> Vec<MadeBy<'a>> {
        let family = self.family(surface);
        let of = |ids: &[Id<Surface>]| ids.iter().any(|s| family.contains(s));
        self.steps()
            .filter_map(|at| {
                let finishes: Vec<_> = at.lines().filter(|l| of(&l.finishes)).collect();
                let roughs: Vec<_> = at.lines().filter(|l| of(&l.roughs)).collect();
                let any = !finishes.is_empty() || !roughs.is_empty();
                any.then_some(MadeBy {
                    at,
                    finishes,
                    roughs,
                })
            })
            .collect()
    }

    /// What the check of each job expects the surface to become.
    #[must_use]
    pub fn expected(&self, surface: Id<Surface>) -> Vec<ExpectedAt<'a>> {
        let family = self.family(surface);
        let mut out = Vec::new();
        for (job, _) in self.jobs() {
            for s in job
                .surfaces
                .iter()
                .filter(|(i, _)| family.contains(i))
                .map(|(_, s)| s)
            {
                let now = self.shape(surface);
                let before_change = s.shape.is_some() && s.shape.as_ref() != now;
                out.extend(s.expected.iter().map(|expected| ExpectedAt {
                    job,
                    expected,
                    before_change,
                }));
            }
        }
        out
    }

    /// Everything that was measured on the surface, or of a geometrical tolerance on it.
    #[must_use]
    pub fn measured(&self, surface: Id<Surface>) -> Vec<MeasuredAt<'a>> {
        let f = self.facts();
        let family = self.family(surface);
        let geometric: BTreeSet<_> = self
            .wanted(surface)
            .own
            .iter()
            .filter(|(_, r)| matches!(r.want, Want::Geometric { .. }))
            .map(|(id, _)| *id)
            .collect();
        // for each measurement, whether it is of the surface itself and not of an older one
        let mut found: BTreeMap<Id<Measurement>, bool> = BTreeMap::new();
        for link in f.links.keys() {
            let (id, own) = match *link {
                Link::MeasuresSurface {
                    measurement,
                    surface: s,
                } if family.contains(&s) => (measurement, s == surface),
                Link::MeasuresRequirement {
                    measurement,
                    requirement,
                } if geometric.contains(&requirement) => (measurement, true),
                _ => continue,
            };
            *found.entry(id).or_default() |= own;
        }
        let mut out = Vec::new();
        for (id, own) in found {
            let Some(measurement) = f.measurements.get(&id) else {
                continue;
            };
            let Some(inspection) = f.inspections.get(&measurement.inspection) else {
                continue;
            };
            let then = inspection
                .after
                .and_then(|r| f.runs.get(&r))
                .and_then(|r| f.jobs.get(&r.job))
                .and_then(|j| j.surfaces.get(&surface)?.shape.as_ref());
            let before_change = !own || then.is_some() && then != self.shape(surface);
            out.push(MeasuredAt {
                id,
                measurement,
                inspection,
                before_change,
            });
        }
        out
    }

    /// The fingerprint of a fact as it is now: itself and the links that start at it, without
    /// texts for people. `None` if it is not there.
    #[must_use]
    pub fn fingerprint(&self, of: Input) -> Option<Digest> {
        let f = self.facts();
        let value = match of {
            Input::Material => {
                serde_json::to_value(convert::material_out(f.material.as_ref()?)).ok()?
            }
            Input::Stock => {
                serde_json::to_value(convert::stock_out(f.making.stock.as_ref()?)).ok()?
            }
            Input::Machine => Value::from(f.making.machine.as_deref()?),
            Input::Fact(id) => {
                if let Some(shape) = self.shape(Id::from_uuid(id)) {
                    serde_json::to_value(convert::shape_out(shape)).ok()?
                } else if let Some(r) = f.requirements.get(&Id::from_uuid(id)) {
                    self.with_links(convert::requirement_json(r).ok()?, |l| match *l {
                        Link::Constrains { requirement, .. }
                        | Link::RefersTo { requirement, .. } => requirement.uuid() == id,
                        _ => false,
                    })?
                } else {
                    let choice = f.making.choices.get(&Id::from_uuid(id))?;
                    self.with_links(
                        convert::choice_json(choice).ok()?,
                        |l| matches!(l, Link::Steers { choice, .. } if choice.uuid() == id),
                    )?
                }
            }
        };
        Some(Digest::of_json(&value))
    }

    fn with_links(&self, mut fact: Value, starts: impl Fn(&Link) -> bool) -> Option<Value> {
        let map = fact.as_object_mut()?;
        for text in ["name", "as_written", "until"] {
            map.remove(text);
        }
        let links = self.facts().links.iter().filter(|(l, _)| starts(l));
        let links: Result<Vec<Value>, _> = links
            .map(|(l, e)| serde_json::to_value(convert::link_out(l, e.clone())))
            .collect();
        Some(json!({ "fact": fact, "links": links.ok()? }))
    }

    /// Everything a step with this `operation` on these surfaces has to be made from, as it is
    /// now: what a planner writes into [`Step::made_from`].
    #[must_use]
    pub fn made_from(
        &self,
        operation: &Operation,
        surfaces: &BTreeSet<Id<Surface>>,
    ) -> BTreeMap<Input, Digest> {
        let f = self.facts();
        let mut all = BTreeSet::from([Input::Material, Input::Stock, Input::Machine]);
        let mut family = BTreeSet::new();
        for s in surfaces {
            all.insert(Input::of(*s));
            family.append(&mut self.family(*s));
            let wanted = self.wanted(*s);
            for (id, _) in wanted.own.iter().chain(&wanted.part) {
                all.insert(Input::of(*id));
                all.extend(self.datums(*id).iter().map(|(_, d)| Input::of(*d)));
            }
        }
        for (id, choice) in &f.making.choices {
            let of = match choice {
                Choice::Operation(o) => Some(o.operation.word()),
                Choice::Other(u) => u.rest.get("operation").and_then(Value::as_str),
                _ => None,
            };
            let mut on = f
                .links
                .keys()
                .filter_map(|l| match l {
                    Link::Steers { choice, surface } if choice == id => Some(surface),
                    _ => None,
                })
                .peekable();
            let here = on.peek().is_none() || on.any(|s| family.contains(s));
            if here && of.is_none_or(|o| o == operation.word()) {
                all.insert(Input::of(*id));
            }
        }
        all.into_iter()
            .filter_map(|i| Some((i, self.fingerprint(i)?)))
            .collect()
    }

    /// What makes a step out of date: facts that changed since, that are gone, and new ones.
    /// Empty if it still holds, `None` if the step does not say what it was made from.
    #[must_use]
    pub fn out_of_date(&self, at: &StepAt<'_>) -> Option<Vec<Input>> {
        let was = &at.step.made_from;
        if was.is_empty() {
            return None;
        }
        let now = self.made_from(&at.step.operation, &at.surfaces());
        let all: BTreeSet<_> = was.keys().chain(now.keys()).copied().collect();
        Some(
            all.into_iter()
                .filter(|i| was.get(i) != now.get(i))
                .collect(),
        )
    }

    /// What happened to a piece, in its order: by time, and a scan after the run it followed.
    #[must_use]
    pub fn history(&self, piece: Id<Piece>) -> Vec<Event<'a>> {
        let f = self.facts();
        let mut runs: Vec<_> = f
            .runs
            .iter()
            .filter(|(_, r)| r.piece == piece)
            .filter_map(|(id, run)| {
                let (setup, _) = f.jobs.get(&run.job)?.program(&run.program)?;
                Some(Event::Run {
                    id: *id,
                    run,
                    setup,
                })
            })
            .collect();
        runs.sort_by_key(|e| match e {
            Event::Run { id, run, setup } => (run.time(), setup.number, *id),
            Event::Inspection { .. } => (None, 0, Id::from_uuid(uuid::Uuid::nil())),
        });
        let mut inspections: Vec<_> = f
            .inspections
            .iter()
            .filter(|(_, i)| i.piece == piece)
            .collect();
        inspections.sort_by_key(|(id, i)| (i.at.as_ref(), **id));
        let mut out = runs;
        for (id, inspection) in inspections {
            let after = out
                .iter()
                .position(|e| matches!(e, Event::Run { id, .. } if Some(*id) == inspection.after));
            let place = match (after, &inspection.at) {
                // behind the scans that followed the same run
                (Some(run), _) => {
                    let more = out[run + 1..]
                        .iter()
                        .take_while(|e| matches!(e, Event::Inspection { .. }))
                        .count();
                    run + 1 + more
                }
                (None, Some(at)) => out
                    .iter()
                    .position(|e| e.time() > Some(at))
                    .unwrap_or(out.len()),
                (None, None) => 0,
            };
            out.insert(
                place,
                Event::Inspection {
                    id: *id,
                    inspection,
                },
            );
        }
        out
    }
}

/// What a design itself says of a surface.
#[derive(PartialEq)]
enum Said<'a> {
    Piece(&'a crate::SegmentKind),
    Shape(&'a Shape),
}

impl Run {
    fn time(&self) -> Option<&Time> {
        self.ended.as_ref().or(self.started.as_ref())
    }
}

impl Event<'_> {
    fn time(&self) -> Option<&Time> {
        match self {
            Self::Run { run, .. } => run.time(),
            Self::Inspection { inspection, .. } => inspection.at.as_ref(),
        }
    }
}

impl Job {
    /// What a line of a program belongs to, counted from 1: its step and the surfaces it cuts.
    #[must_use]
    pub fn line(&self, program: &str, line: u64) -> Option<&Lines> {
        let lines = &self.program(program)?.1.lines;
        lines.iter().find(|l| (l.first..=l.last).contains(&line))
    }
}
