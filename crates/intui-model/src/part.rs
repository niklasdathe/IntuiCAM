//! A part as a whole: facts and results, read, checked and written.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    canonical, convert, schema, Design, Facts, Id, Input, Job, KeptJob, Link, Place, Problem,
    Refused, Requirement, Run, Schema, Shape, SizeKind, SizedBy, Stock, Surface, Thing, Things,
    View, Want,
};

/// The draft of version 1 that is read and written; a file of another one is refused.
pub const DRAFT: u64 = 2;

/// The record of one part.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub facts: Facts,
    pub results: Results,
}

/// What a program worked out and can work out again. None of it is among the [`Facts`], and no
/// fact points at it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Results {
    /// Jobs that nobody ran yet.
    pub jobs: Things<Job>,
}

/// A part as it is saved, each file in the form of RFC 8785.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// `record.json`
    pub record: Vec<u8>,
    /// For `jobs/`.
    pub kept_jobs: BTreeMap<Id<Job>, Vec<u8>>,
    /// For `results/`.
    pub planned_jobs: BTreeMap<Id<Job>, Vec<u8>>,
}

impl Part {
    #[must_use]
    pub fn new(facts: Facts) -> Self {
        Self {
            facts,
            results: Results::default(),
        }
    }

    /// From `record.json`, the jobs of `jobs/` and those of `results/`.
    ///
    /// # Errors
    /// Everything that is wrong with it, if anything is.
    pub fn read(record: &[u8], kept: &[&[u8]], planned: &[&[u8]]) -> Result<Self, Refused> {
        let mut bad = Vec::new();
        let mut jobs = |files: &[&[u8]]| {
            let mut out = Things::new();
            for file in files {
                match Job::read(file) {
                    Ok(job) => {
                        let id = job.id;
                        if out.insert(id, job).is_some() {
                            bad.push(Problem(format!("the job {id} is there twice")));
                        }
                    }
                    Err(Refused(why)) => bad.extend(why),
                }
            }
            out
        };
        let kept = jobs(kept)
            .into_iter()
            .map(|(i, j)| (i, KeptJob::run(j)))
            .collect();
        let planned = jobs(planned);
        let record = match load(Schema::Record, record) {
            Ok(record) => record,
            Err(Refused(why)) => {
                bad.extend(why);
                return Err(Refused(bad));
            }
        };
        if !bad.is_empty() {
            return Err(Refused(bad));
        }
        let facts = convert::facts(record, kept, &planned).map_err(Refused)?;
        let part = Self {
            facts,
            results: Results { jobs: planned },
        };
        part.view()?;
        Ok(part)
    }

    /// As it is saved.
    ///
    /// # Errors
    /// Everything that is wrong with it: nothing is written that could not be read again.
    pub fn write(&self) -> Result<Written, Refused> {
        self.view()?;
        let kept = self.facts.jobs.iter().map(|(i, j)| Ok((*i, j.write()?)));
        let planned = self.results.jobs.iter().map(|(i, j)| Ok((*i, j.write()?)));
        Ok(Written {
            record: save(Schema::Record, &convert::record_out(&self.facts))?,
            kept_jobs: kept.collect::<Result<_, Refused>>()?,
            planned_jobs: planned.collect::<Result<_, Refused>>()?,
        })
    }

    /// The part to ask about.
    ///
    /// # Errors
    /// What does not hold together; a record like that has no answers.
    pub fn view(&self) -> Result<View<'_>, Refused> {
        let bad = self.problems();
        if bad.is_empty() {
            View::new(self)
        } else {
            Err(Refused(bad))
        }
    }

    /// A program of a job is run on a piece. What was run is a fact: a job that was only
    /// planned becomes one.
    ///
    /// # Errors
    /// If the job, its program or the piece does not exist, or `id` is taken.
    pub fn start(&mut self, id: Id<Run>, run: Run) -> Result<(), Problem> {
        let facts = &self.facts;
        let Some(job) = facts
            .jobs
            .get(&run.job)
            .map(|j| &**j)
            .or_else(|| self.results.jobs.get(&run.job))
        else {
            return Err(Problem(format!("there is no job {}", run.job)));
        };
        if job.program(&run.program).is_none() {
            return Err(Problem(format!("the job has no program {}", run.program)));
        }
        if !facts.pieces.contains_key(&run.piece) {
            return Err(Problem(format!("there is no piece {}", run.piece)));
        }
        if facts.runs.contains_key(&id) {
            return Err(Problem(format!("the run {id} is there already")));
        }
        if let Some(job) = self.results.jobs.remove(&run.job) {
            self.facts.jobs.insert(run.job, KeptJob::run(job));
        }
        self.facts.runs.insert(id, run);
        Ok(())
    }

    /// Everything that does not hold together: links and fields that lead nowhere, IDs given
    /// twice, designs without a newest one, outlines that do not close. Empty when it is good.
    #[must_use]
    pub fn problems(&self) -> Vec<Problem> {
        let mut c = Check {
            facts: &self.facts,
            jobs: &self.results.jobs,
            bad: Vec::new(),
        };
        c.ids();
        c.links();
        c.designs();
        c.surfaces();
        c.requirements();
        c.making();
        c.history();
        c.jobs();
        c.bad
    }
}

impl Facts {
    /// The designs from the oldest to the one that counts.
    ///
    /// # Errors
    /// If they are not one line.
    pub fn design_line(&self) -> Result<Vec<Id<Design>>, Problem> {
        let mut older = BTreeMap::new();
        let mut replaced = BTreeSet::new();
        for link in self.links.keys() {
            if let Link::ReplacesDesign { new, old } = *link {
                if older.insert(new, old).is_some() || !replaced.insert(old) {
                    return Err(Problem(format!("the designs fork at {new} and {old}")));
                }
            }
        }
        let mut newest = self.designs.keys().filter(|d| !replaced.contains(d));
        let Some(&last) = newest.next() else {
            return if self.designs.is_empty() {
                Ok(Vec::new())
            } else {
                Err(Problem("the designs replace each other in a circle".into()))
            };
        };
        if newest.next().is_some() {
            return Err(Problem(
                "more than one design counts: none of them replaces the other".into(),
            ));
        }
        let mut line = vec![last];
        while let Some(&old) = line.last().and_then(|d| older.get(d)) {
            line.push(old);
        }
        line.reverse();
        // one that none of these replaced is in a circle of its own
        if line.len() == self.designs.len() {
            Ok(line)
        } else {
            Err(Problem("the designs are not one line".into()))
        }
    }

    /// Names of the extensions that occur, for `extensions_used` of the manifest.
    ///
    /// # Errors
    /// If the record cannot be written.
    pub fn extensions_used(&self) -> Result<BTreeSet<String>, Refused> {
        fn walk(value: &Value, found: &mut BTreeSet<String>) {
            match value {
                Value::Object(map) => {
                    for key in ["kind", "operation"] {
                        let word = map.get(key).and_then(Value::as_str);
                        found.extend(word.and_then(|w| w.split_once(':')).map(|w| w.0.to_owned()));
                    }
                    if let Some(Value::Object(by_name)) = map.get("extensions") {
                        found.extend(by_name.keys().cloned());
                    }
                    map.values().for_each(|v| walk(v, found));
                }
                Value::Array(items) => items.iter().for_each(|v| walk(v, found)),
                _ => {}
            }
        }
        let mut found = BTreeSet::new();
        walk(&to_value(&convert::record_out(self))?, &mut found);
        Ok(found)
    }
}

impl Job {
    /// From an `.intuijob` file, version 3. The screen of a machine reads one without the record.
    ///
    /// # Errors
    /// Everything that is wrong with it.
    pub fn read(file: &[u8]) -> Result<Self, Refused> {
        let job = convert::job::job(load(Schema::Job, file)?).map_err(|e| Refused(vec![e]))?;
        refuse(job.problems())?;
        Ok(job)
    }

    /// As it is saved, in the form of RFC 8785.
    ///
    /// # Errors
    /// Everything that is wrong with it.
    pub fn write(&self) -> Result<Vec<u8>, Refused> {
        refuse(self.problems())?;
        save(Schema::Job, &convert::job::job_out(self))
    }

    /// The program in the file `name`, with its clamping.
    #[must_use]
    pub fn program(&self, name: &str) -> Option<(&crate::Setup, &crate::Program)> {
        self.setups
            .iter()
            .flat_map(|s| s.programs.iter().map(move |p| (s, p)))
            .find(|(_, p)| p.file == name)
    }

    /// What does not hold together in the job alone.
    #[must_use]
    pub fn problems(&self) -> Vec<Problem> {
        let mut bad = Vec::new();
        let mut no = |why: String| bad.push(Problem(format!("job {}: {why}", self.id)));
        let mut files = BTreeSet::new();
        let all: BTreeSet<_> = self
            .setups
            .iter()
            .flat_map(|s| s.programs.iter().flat_map(|p| &p.steps))
            .map(|s| s.id)
            .collect();
        for setup in &self.setups {
            if !setup.part_frame.is_square() {
                no(format!(
                    "the axes of setup {} are not square unit vectors",
                    setup.number
                ));
            }
            for program in &setup.programs {
                let file = &program.file;
                if !files.insert(file) {
                    no(format!("{file} is there twice"));
                }
                let mut steps = BTreeSet::new();
                for step in &program.steps {
                    if !steps.insert(step.id) {
                        no(format!("{file} has the step {} twice", step.id));
                    }
                    let tools = &setup.tools;
                    if let Some(tool) = step.tool {
                        if !tools.is_empty() && !tools.iter().any(|t| t.number == tool) {
                            no(format!(
                                "{file} calls tool {tool}, which the setup does not have"
                            ));
                        }
                    }
                }
                let mut last = 0;
                for l in &program.lines {
                    if l.first <= last || l.last < l.first {
                        no(format!(
                            "lines {} to {} of {file} are out of order",
                            l.first, l.last
                        ));
                    }
                    last = l.last;
                    if l.step.is_some_and(|s| !steps.contains(&s)) {
                        no(format!(
                            "line {} of {file} is of a step it does not have",
                            l.first
                        ));
                    }
                    for s in l.finishes.iter().chain(&l.roughs) {
                        if !self.surfaces.contains_key(s) {
                            no(format!(
                                "line {} of {file} cuts the surface {s}, which the job does not list",
                                l.first
                            ));
                        }
                    }
                }
            }
        }
        let programs = self.setups.iter().flat_map(|s| &s.programs);
        for finding in self
            .findings
            .iter()
            .chain(programs.flat_map(|p| &p.findings))
        {
            if let Some(s) = finding
                .surfaces
                .iter()
                .find(|s| !self.surfaces.contains_key(s))
            {
                no(format!(
                    "a finding on the surface {s}, which the job does not list"
                ));
            }
            if let Some(s) = finding.steps.iter().find(|s| !all.contains(s)) {
                no(format!(
                    "a finding on the step {s}, which the job does not have"
                ));
            }
        }
        bad
    }
}

struct Check<'a> {
    facts: &'a Facts,
    jobs: &'a Things<Job>,
    bad: Vec<Problem>,
}

impl<'a> Check<'a> {
    fn no(&mut self, why: impl Into<String>) {
        self.bad.push(Problem(why.into()));
    }

    fn need<T: Thing, V>(
        &mut self,
        map: &BTreeMap<Id<T>, V>,
        id: Id<T>,
        what: impl FnOnce() -> String,
    ) {
        if !map.contains_key(&id) {
            self.no(format!("{}: there is no {} {id}", what(), T::KIND));
        }
    }

    fn need_job(&mut self, id: Id<Job>, what: impl FnOnce() -> String) {
        if self.job(id).is_none() {
            self.no(format!("{}: there is no job {id}", what()));
        }
    }

    fn job(&self, id: Id<Job>) -> Option<&'a Job> {
        self.facts
            .jobs
            .get(&id)
            .map(|j| &**j)
            .or_else(|| self.jobs.get(&id))
    }

    fn all_jobs(&self) -> impl Iterator<Item = (Id<Job>, &'a Job)> {
        let kept = self.facts.jobs.iter().map(|(i, j)| (*i, &**j));
        kept.chain(self.jobs.iter().map(|(i, j)| (*i, j)))
    }

    /// No two things share one ID.
    fn ids(&mut self) {
        fn take<T, V>(all: &mut Vec<Uuid>, map: &BTreeMap<Id<T>, V>) {
            all.extend(map.keys().map(|i| i.uuid()));
        }
        let f = self.facts;
        let mut all = vec![f.id.uuid()];
        take(&mut all, &f.designs);
        take(&mut all, &f.surfaces);
        take(&mut all, &f.requirements);
        take(&mut all, &f.making.tools);
        take(&mut all, &f.making.choices);
        take(&mut all, &f.pieces);
        take(&mut all, &f.runs);
        take(&mut all, &f.inspections);
        take(&mut all, &f.measurements);
        for (id, job) in self.all_jobs() {
            all.push(id.uuid());
            let programs = job.setups.iter().flat_map(|s| &s.programs);
            all.extend(programs.flat_map(|p| &p.steps).map(|s| s.id.uuid()));
            if job.id != id {
                self.no(format!("the job {} is kept under {id}", job.id));
            }
        }
        all.sort_unstable();
        all.dedup_by(|a, b| {
            let twice = a == b;
            if twice {
                self.no(format!("the ID {a} is given twice"));
            }
            twice
        });
    }

    fn links(&mut self) {
        let f = self.facts;
        for link in f.links.keys() {
            let what = || format!("{link:?}");
            match *link {
                Link::ComesFromInspection { design, inspection } => {
                    self.need(&f.designs, design, what);
                    self.need(&f.inspections, inspection, what);
                }
                Link::ComesFromJob { design, job } => {
                    self.need(&f.designs, design, what);
                    self.need_job(job, what);
                    if self.jobs.contains_key(&job) {
                        self.no(format!("{link:?}: a fact leads to a job nobody ran"));
                    }
                }
                Link::Constrains {
                    requirement,
                    surface,
                } => {
                    self.need(&f.requirements, requirement, what);
                    self.need(&f.surfaces, surface, what);
                }
                Link::MeasuresSurface {
                    measurement,
                    surface,
                } => {
                    self.need(&f.measurements, measurement, what);
                    self.need(&f.surfaces, surface, what);
                }
                Link::MeasuresRequirement {
                    measurement,
                    requirement,
                } => {
                    self.need(&f.measurements, measurement, what);
                    self.is(requirement, "geometrical tolerance", |w| {
                        matches!(w, Want::Geometric { .. } | Want::Other(_))
                    });
                }
                Link::RefersTo {
                    requirement, datum, ..
                } => {
                    self.is(requirement, "geometrical tolerance", |w| {
                        matches!(w, Want::Geometric { .. } | Want::Other(_))
                    });
                    self.is(datum, "datum", |w| matches!(w, Want::Datum { .. }));
                }
                Link::ReplacesDesign { new, old } => {
                    self.need(&f.designs, new, what);
                    self.need(&f.designs, old, what);
                }
                Link::ReplacesSurface { new, old } => {
                    self.need(&f.surfaces, new, what);
                    self.need(&f.surfaces, old, what);
                }
                Link::Steers { choice, surface } => {
                    self.need(&f.making.choices, choice, what);
                    self.need(&f.surfaces, surface, what);
                }
            }
        }
        self.surface_circles();
    }

    fn is(&mut self, id: Id<Requirement>, what: &str, fits: impl Fn(&Want) -> bool) {
        if !self
            .facts
            .requirements
            .get(&id)
            .is_some_and(|r| fits(&r.want))
        {
            self.no(format!("a link to {id}, which is no {what}"));
        }
    }

    /// No surface comes from itself.
    fn surface_circles(&mut self) {
        let mut left: Vec<(Id<Surface>, Id<Surface>)> = self
            .facts
            .links
            .keys()
            .filter_map(|l| match *l {
                Link::ReplacesSurface { new, old } => Some((new, old)),
                _ => None,
            })
            .collect();
        // take away links whose older end replaces nothing, until nothing changes
        loop {
            let news: BTreeSet<_> = left.iter().map(|l| l.0).collect();
            let before = left.len();
            left.retain(|l| news.contains(&l.1));
            if left.len() == before {
                break;
            }
        }
        if let Some((new, _)) = left.first() {
            self.no(format!("the surface {new} replaces itself in a circle"));
        }
    }

    fn designs(&mut self) {
        let f = self.facts;
        let line = match f.design_line() {
            Ok(line) => line,
            Err(Problem(why)) => return self.no(why),
        };
        let mut from_scan = false;
        for id in line {
            from_scan |= f
                .links
                .keys()
                .any(|l| matches!(l, Link::ComesFromInspection { design, .. } if *design == id));
            match &f.designs[&id] {
                Design::Drawing(d) => {
                    if !d.part_frame.is_square() {
                        self.no(format!("design {id}: the axes are not square unit vectors"));
                    }
                }
                Design::Profile(p) => {
                    if let Err(Problem(why)) = p.shapes() {
                        self.no(format!("design {id}: {why}"));
                    }
                    for s in p.segments.iter().filter_map(|s| s.surface) {
                        self.need(&f.surfaces, s, || format!("design {id}"));
                    }
                    let measured = |s: &crate::Segment| s.origin == Some(SizedBy::Measured);
                    if p.segments.iter().any(measured) && !from_scan {
                        self.no(format!(
                            "design {id}: measured sizes, and no inspection they come from"
                        ));
                    }
                }
                Design::Other(_) => {}
            }
        }
    }

    fn surfaces(&mut self) {
        let f = self.facts;
        for (id, surface) in &f.surfaces {
            for place in surface.seen.keys() {
                let what = || format!("surface {id}");
                match *place {
                    Place::Design(d) => {
                        self.need(&f.designs, d, what);
                        if matches!(f.designs.get(&d), Some(Design::Profile(_))) {
                            self.no(format!("surface {id}: a profile names its surfaces itself"));
                        }
                    }
                    Place::Inspection(i) => self.need(&f.inspections, i, what),
                    Place::Job(j) => {
                        self.need_job(j, what);
                        if self.jobs.contains_key(&j) {
                            self.no(format!("surface {id}: seen in a job nobody ran"));
                        }
                    }
                }
            }
        }
    }

    fn requirements(&mut self) {
        let f = self.facts;
        let line = f.design_line().unwrap_or_default();
        let at = |d: Id<Design>| line.iter().position(|x| *x == d);
        let on = |id: Id<Requirement>| {
            f.links.keys().filter_map(move |l| match *l {
                Link::Constrains {
                    requirement,
                    surface,
                } if requirement == id => Some(surface),
                _ => None,
            })
        };
        for (id, r) in &f.requirements {
            let what = || format!("requirement {id}");
            if let (
                Want::Size {
                    characteristic: SizeKind::Diameter,
                    nominal_mm: Some(nominal),
                    ..
                },
                Some(since),
            ) = (&r.want, r.since)
            {
                let shapes = f.shapes_in(since).unwrap_or_default();
                let drawn = |s| matches!(shapes.get(&s), Some(Shape::Cylinder { diameter_mm, .. }) if diameter_mm == nominal);
                if on(*id).any(drawn) {
                    self.no(format!(
                        "requirement {id}: the nominal size is already in the design"
                    ));
                }
            }
            for d in r.since.iter().chain(&r.until) {
                self.need(&f.designs, *d, what);
            }
            if !matches!(r.want, Want::Other(_)) && !f.designs.is_empty() && r.since.is_none() {
                self.no(format!("requirement {id}: since which design?"));
            }
            if let (Some(a), Some(b)) = (r.since.and_then(at), r.until.and_then(at)) {
                if b <= a {
                    self.no(format!("requirement {id}: ends before it begins"));
                }
            }
        }
    }

    fn making(&mut self) {
        let f = self.facts;
        if let Some(Stock::Part { design, .. }) = f.making.stock {
            self.need(&f.designs, design, || "stock".into());
        }
        for (id, choice) in &f.making.choices {
            if let crate::Choice::Operation(o) = choice {
                if let Some(tool) = o.tool {
                    self.need(&f.making.tools, tool, || format!("choice {id}"));
                }
            }
        }
    }

    fn history(&mut self) {
        let f = self.facts;
        for (id, run) in &f.runs {
            let what = || format!("run {id}");
            self.need(&f.pieces, run.piece, what);
            self.need_job(run.job, what);
            if self.jobs.contains_key(&run.job) {
                self.no(format!("run {id}: its job is still among the results"));
            }
            if let Some(job) = self.job(run.job) {
                match job.program(&run.program) {
                    None => self.no(format!("run {id}: the job has no program {}", run.program)),
                    Some((_, p)) => {
                        if run
                            .last_step
                            .is_some_and(|s| !p.steps.iter().any(|x| x.id == s))
                        {
                            self.no(format!("run {id}: the program has no such step"));
                        }
                    }
                }
            }
            if matches!((&run.started, &run.ended), (Some(a), Some(b)) if b < a) {
                self.no(format!("run {id}: ends before it begins"));
            }
        }
        for (id, i) in &f.inspections {
            let what = || format!("inspection {id}");
            self.need(&f.pieces, i.piece, what);
            if let Some(run) = i.after {
                self.need(&f.runs, run, what);
                if f.runs.get(&run).is_some_and(|r| r.piece != i.piece) {
                    self.no(format!("inspection {id}: after a run on another piece"));
                }
            }
            match &i.part_frame {
                Some(frame) if !frame.is_square() => {
                    self.no(format!(
                        "inspection {id}: the axes are not square unit vectors"
                    ));
                }
                None if i.file.is_some() => {
                    self.no(format!(
                        "inspection {id}: where does the scan lie on the part?"
                    ));
                }
                _ => {}
            }
        }
        let of: BTreeSet<_> = f
            .links
            .keys()
            .filter_map(|l| match *l {
                Link::MeasuresSurface { measurement, .. }
                | Link::MeasuresRequirement { measurement, .. } => Some(measurement),
                _ => None,
            })
            .collect();
        for (id, m) in &f.measurements {
            self.need(&f.inspections, m.inspection, || format!("measurement {id}"));
            if !of.contains(id) {
                self.no(format!("measurement {id}: of what?"));
            }
        }
    }

    fn jobs(&mut self) {
        let f = self.facts;
        for (id, job) in self.all_jobs() {
            self.bad.extend(job.problems());
            if job.record.is_some_and(|r| r != f.id) {
                self.no(format!("job {id}: belongs to another part"));
            }
            if let Some(design) = job.design {
                self.need(&f.designs, design, || format!("job {id}"));
            }
            for s in job.surfaces.keys() {
                self.need(&f.surfaces, *s, || format!("job {id}"));
            }
        }
    }
}

fn refuse(bad: Vec<Problem>) -> Result<(), Refused> {
    if bad.is_empty() {
        Ok(())
    } else {
        Err(Refused(bad))
    }
}

fn load<T: DeserializeOwned>(schema: Schema, file: &[u8]) -> Result<T, Refused> {
    let bad = |e: serde_json::Error| Refused(vec![Problem(e.to_string())]);
    let value: Value = serde_json::from_slice(file).map_err(bad)?;
    refuse(schema::problems(schema, &value))?;
    serde_json::from_value(value).map_err(bad)
}

fn to_value(saved: &impl Serialize) -> Result<Value, Refused> {
    serde_json::to_value(saved).map_err(|e| Refused(vec![Problem(e.to_string())]))
}

fn save(schema: Schema, saved: &impl Serialize) -> Result<Vec<u8>, Refused> {
    let value = to_value(saved)?;
    refuse(schema::problems(schema, &value))?;
    Ok(canonical(&value).into_bytes())
}

impl Input {
    /// The input that a thing with an ID is.
    #[must_use]
    pub fn of<T>(id: Id<T>) -> Self {
        Self::Fact(id.uuid())
    }
}
