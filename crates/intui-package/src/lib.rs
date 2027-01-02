//! # intui-package
//!
//! The `.intui` file: a part ([`Part`]) with its drawings, scans, programs and resources in one
//! ZIP, as `docs/format/README.md` describes it (issue #757). Bytes in, bytes out: no files,
//! clocks or screens, so that it runs in the browser.
//!
//! - [`Package::read`] refuses what is damaged, changed, missing, too large or badly named, and
//!   says which entry it is.
//! - What a reader does not know stays: entries nobody asked about, and what extensions added.
//!   An extension that is *required* and not understood refuses the file.
//! - The same content gives the same bytes from this writer, and the same
//!   [`fingerprint`](Package::fingerprint) from every one.

mod png;
mod zip;

use std::collections::{BTreeMap, BTreeSet};

use intui_model::saved::{Manifest, ManifestEntries, Writer};
use intui_model::{
    canonical, schema, Design, Digest, Extensions, Id, Job, Part, Problem, Refused, Schema, DRAFT,
};
pub use png::png;
use serde_json::Value;

/// Ending of the file's name.
pub const EXTENSION: &str = "intui";
/// The picture for file lists.
pub const PREVIEW: &str = "preview.png";
const MANIFEST: &str = "manifest.json";
const RECORD: &str = "record.json";
const JOB_ENDING: &str = ".intuijob";
const RESULTS: &str = "results/";
const JOBS: &str = "jobs/";
/// Where entries of a part may be added; jobs have [`Package::add_program`].
const FOLDERS: [&str; 4] = ["design/", "scans/", "resources/", RESULTS];

/// The most that is read, in bytes unpacked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Of one entry.
    pub entry: usize,
    /// Of all together.
    pub total: usize,
}

impl Default for Limits {
    /// 256 MiB an entry, 1 GiB in all.
    fn default() -> Self {
        Self {
            entry: 256 << 20,
            total: 1 << 30,
        }
    }
}

/// What the manifest says of an entry besides its size and fingerprint.
#[derive(Debug, Clone, PartialEq)]
struct About {
    media_type: String,
    extensions: Extensions,
}

/// An `.intui` file, opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    /// The facts and the results.
    pub part: Part,
    /// Extensions without which nobody must work with the file.
    pub extensions_required: BTreeSet<String>,
    /// What extensions added to the manifest.
    pub extensions: Extensions,
    /// Every entry but the manifest, the record and the job files.
    files: BTreeMap<String, Vec<u8>>,
    /// Where each job lies.
    jobs: BTreeMap<Id<Job>, String>,
    /// For entries that were read.
    about: BTreeMap<String, About>,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(vec![Problem(why.into())]))
}

/// Whether the format allows `name` for an entry (`path` of `common.schema.json`).
#[must_use]
pub fn is_entry_name(name: &str) -> bool {
    name.len() <= 200
        && name.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
}

/// `name` of a file as part of an entry's name: what the format does not allow becomes `-`.
#[must_use]
pub fn entry_name(name: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let clean: String = name
        .chars()
        .map(|c| if ok(c) { c } else { '-' })
        .collect::<String>()
        .trim_start_matches(['.', '-'])
        .into();
    // the ending stays when a long name is cut
    let cut = clean.len().saturating_sub(100);
    let clean = clean[cut..].trim_start_matches(['.', '-']);
    if clean.is_empty() {
        "file".into()
    } else {
        clean.into()
    }
}

fn media_type(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    match ending.to_ascii_lowercase().as_str() {
        "json" | "intuijob" => "application/json",
        "ngc" | "nc" | "tap" => "text/plain",
        "csv" => "text/csv",
        "step" | "stp" => "model/step",
        "stl" => "model/stl",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

/// The folder of an entry, with its slash.
fn folder(name: &str) -> &str {
    name.rfind('/').map_or("", |i| &name[..=i])
}

impl Package {
    /// A new file of `part`.
    #[must_use]
    pub fn new(part: Part) -> Self {
        Self {
            part,
            extensions_required: BTreeSet::new(),
            extensions: Extensions::new(),
            files: BTreeMap::new(),
            jobs: BTreeMap::new(),
            about: BTreeMap::new(),
        }
    }

    /// Opens a file. `understood` names the extensions the program can work with.
    ///
    /// # Errors
    /// Why it is refused, naming the entry.
    pub fn read(file: &[u8], understood: &[&str], limits: Limits) -> Result<Self, Refused> {
        let mut files = zip::read(file, limits, is_entry_name)
            .or_else(|why| refuse(format!("not opened: {why}")))?;
        let Some(manifest) = files.remove(MANIFEST) else {
            return refuse("no manifest.json: not an .intui file");
        };
        let manifest = read_manifest(&manifest, understood)?;
        let mut bad = Vec::new();
        for (name, m) in &manifest.entries {
            match files.get(name) {
                None => bad.push(format!("{name}: missing, the manifest lists it")),
                Some(b) if b.len() as u64 != m.bytes || Digest::of(b).hex() != m.sha256 => {
                    bad.push(format!("{name}: changed since the file was written"));
                }
                Some(_) => {}
            }
        }
        for name in files.keys().filter(|n| !manifest.entries.contains_key(*n)) {
            bad.push(format!("{name}: not in the manifest"));
        }
        if !bad.is_empty() {
            return Err(Refused(bad.into_iter().map(Problem).collect()));
        }
        let Some(record) = files.remove(RECORD) else {
            return refuse("no record.json in the file");
        };
        let is_job = |n: &String| n.ends_with(JOB_ENDING);
        let names: Vec<String> = files.keys().filter(|n| is_job(n)).cloned().collect();
        let (mut jobs, mut kept, mut planned) = (BTreeMap::new(), Vec::new(), Vec::new());
        for name in names {
            let bytes = files.remove(&name).unwrap_or_default();
            let id = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|j| Id::parse(j.get("id")?.as_str()?));
            let Some(id) = id else {
                return refuse(format!("{name}: no job"));
            };
            if name.starts_with(RESULTS) {
                planned.push(bytes);
            } else if name.starts_with(JOBS) {
                kept.push(bytes);
            } else {
                return refuse(format!("{name}: a job belongs in jobs/ or results/"));
            }
            jobs.insert(id, name);
        }
        fn refs(v: &[Vec<u8>]) -> Vec<&[u8]> {
            v.iter().map(Vec::as_slice).collect()
        }
        let part = Part::read(&record, &refs(&kept), &refs(&planned))?;
        let about = |(name, m): (String, ManifestEntries)| {
            let about = About {
                media_type: m.media_type,
                extensions: m.extensions,
            };
            (name, about)
        };
        let package = Self {
            part,
            extensions_required: manifest.extensions_required.into_iter().collect(),
            extensions: manifest.extensions,
            files,
            jobs,
            about: manifest.entries.into_iter().map(about).collect(),
        };
        package.check()?;
        Ok(package)
    }

    /// As a file, saying that `writer` in `version` wrote it. The same content gives the same
    /// bytes.
    ///
    /// # Errors
    /// Everything that is wrong: nothing is written that could not be read again.
    pub fn write(&mut self, writer: &str, version: &str) -> Result<Vec<u8>, Refused> {
        self.place_jobs();
        self.check()?;
        let entries = self.entries()?;
        let manifest = self.manifest(&entries, writer, version)?;
        let mut all = vec![(MANIFEST, manifest.as_bytes())];
        all.extend(entries.iter().map(|(n, b)| (n.as_str(), b.as_slice())));
        zip::write(&all).or_else(refuse)
    }

    /// The fingerprint of the part: of its facts only, so neither the ZIP nor the writer, the
    /// results or the picture count.
    ///
    /// # Errors
    /// As [`Self::write`].
    pub fn fingerprint(&mut self) -> Result<Digest, Refused> {
        self.place_jobs();
        self.check()?;
        let facts = self
            .entries()?
            .into_iter()
            .filter(|(n, _)| !n.starts_with(RESULTS) && n != PREVIEW)
            .map(|(n, b)| (n, Value::from(Digest::of(&b).hex())))
            .collect();
        Ok(Digest::of_json(&Value::Object(facts)))
    }

    /// The bytes of an entry, as they were put in.
    #[must_use]
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files.get(name).map(Vec::as_slice)
    }

    /// Puts a file into `design/`, `scans/`, `resources/` or `results/`, or the
    /// [preview](PREVIEW), in the place of one of that name.
    ///
    /// # Errors
    /// If the name does not fit, or if it would change a drawing or a scan that is there: both
    /// stay as they came.
    pub fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), Problem> {
        let folder_ok = name == PREVIEW || FOLDERS.iter().any(|f| name.starts_with(f));
        if !folder_ok || !is_entry_name(name) || name.ends_with(JOB_ENDING) {
            return Err(Problem(format!("{name}: no name for such a file")));
        }
        let fixed = name.starts_with("design/") || name.starts_with("scans/");
        if fixed && self.files.get(name).is_some_and(|b| *b != bytes) {
            return Err(Problem(format!(
                "{name}: is there already and is never changed"
            )));
        }
        self.files.insert(name.into(), bytes);
        Ok(())
    }

    /// Takes a file out of `resources/`.
    pub fn remove_resource(&mut self, name: &str) {
        if name.starts_with("resources/") {
            self.files.remove(name);
            self.about.remove(name);
        }
    }

    /// Puts the text of a program beside its job.
    ///
    /// # Errors
    /// If the part has no such job or program, or `text` is not the program that was checked.
    pub fn add_program(
        &mut self,
        job: Id<Job>,
        program: &str,
        text: Vec<u8>,
    ) -> Result<(), Problem> {
        self.place_jobs();
        let name = self
            .job(job)
            .and_then(|j| j.program(program))
            .map(|(_, p)| p.problems(&text))
            .ok_or_else(|| Problem(format!("the job {job} has no program {program}")))
            .and_then(|bad| bad.into_iter().next().map_or(Ok(()), Err))
            .map(|()| format!("{}{program}", folder(&self.jobs[&job])))?;
        self.files.insert(name, text);
        Ok(())
    }

    /// The text of a program of a job.
    #[must_use]
    pub fn program(&self, job: Id<Job>, program: &str) -> Option<&[u8]> {
        self.file(&format!("{}{program}", folder(self.jobs.get(&job)?)))
    }

    /// Leaves out everything that can be made again.
    pub fn drop_results(&mut self) {
        self.part.results = Default::default();
        self.files.retain(|n, _| !n.starts_with(RESULTS));
        self.about.retain(|n, _| !n.starts_with(RESULTS));
        self.jobs.retain(|_, n| !n.starts_with(RESULTS));
    }

    fn job(&self, id: Id<Job>) -> Option<&Job> {
        let kept = self.part.facts.jobs.get(&id).map(|j| &**j);
        kept.or_else(|| self.part.results.jobs.get(&id))
    }

    /// Gives each job its place: one that was run for the first time moves from `results/` to
    /// `jobs/` with its programs, and a new one gets a folder named by its ID.
    fn place_jobs(&mut self) {
        let facts = &self.part.facts.jobs;
        let all: Vec<(Id<Job>, bool)> = facts
            .keys()
            .map(|i| (*i, true))
            .chain(self.part.results.jobs.keys().map(|i| (*i, false)))
            .collect();
        self.jobs.retain(|id, _| all.iter().any(|(i, _)| i == id));
        let mut left = Vec::new();
        for (id, run) in all {
            let top = if run { JOBS } else { RESULTS };
            let new = format!("{top}{id}/job{JOB_ENDING}");
            match self.jobs.get(&id).cloned() {
                None => {
                    self.jobs.insert(id, new);
                }
                Some(old) if !old.starts_with(top) => {
                    let programs: Vec<String> = self
                        .job(id)
                        .iter()
                        .flat_map(|j| j.setups.iter().flat_map(|s| &s.programs))
                        .map(|p| p.file.clone())
                        .collect();
                    for p in programs {
                        let from = format!("{}{p}", folder(&old));
                        if let Some(text) = self.files.get(&from).cloned() {
                            self.files.insert(format!("{}{p}", folder(&new)), text);
                            left.push(from);
                        }
                    }
                    if let Some(about) = self.about.remove(&old) {
                        self.about.insert(new.clone(), about);
                    }
                    self.jobs.insert(id, new);
                }
                Some(_) => {}
            }
        }
        // a job that lay beside the one that moved may have the same program
        let used: BTreeSet<String> = self
            .jobs
            .iter()
            .filter_map(|(id, name)| Some((self.job(*id)?, name)))
            .flat_map(|(job, name)| {
                let programs = job.setups.iter().flat_map(|s| &s.programs);
                programs.map(move |p| format!("{}{}", folder(name), p.file))
            })
            .collect();
        for name in left.iter().filter(|n| !used.contains(*n)) {
            self.files.remove(name);
            self.about.remove(name);
        }
    }

    /// That every file the facts speak of is there, and each program is the one that was
    /// checked.
    fn check(&self) -> Result<(), Refused> {
        let f = &self.part.facts;
        let mut bad = Vec::new();
        let mut need = |name: &str, top: &str, what: &str| {
            if !name.starts_with(top) {
                bad.push(Problem(format!("{what}: {name} is not in {top}")));
            } else if !self.files.contains_key(name) {
                bad.push(Problem(format!("{what}: no {name} in the file")));
            }
        };
        for (id, d) in &f.designs {
            if let Design::Drawing(d) = d {
                need(&d.file, "design/", &format!("design {id}"));
            }
        }
        for (id, i) in &f.inspections {
            if let Some(file) = &i.file {
                need(file, "scans/", &format!("inspection {id}"));
            }
        }
        for name in &f.making.libraries {
            need(name, "resources/", "libraries");
        }
        for (id, name) in &self.jobs {
            let programs = self.job(*id).into_iter().flat_map(|j| &j.setups);
            for p in programs.flat_map(|s| &s.programs) {
                match self.program(*id, &p.file) {
                    Some(text) => bad.extend(p.problems(text)),
                    None => bad.push(Problem(format!(
                        "{name}: its program {} is missing",
                        p.file
                    ))),
                }
            }
        }
        if bad.is_empty() {
            Ok(())
        } else {
            Err(Refused(bad))
        }
    }

    /// Every entry but the manifest, by name.
    fn entries(&self) -> Result<BTreeMap<String, Vec<u8>>, Refused> {
        let written = self.part.write()?;
        let mut all = self.files.clone();
        all.insert(RECORD.into(), written.record);
        for (id, job) in written.kept_jobs.into_iter().chain(written.planned_jobs) {
            let Some(name) = self.jobs.get(&id) else {
                return refuse(format!("the job {id} has no place in the file"));
            };
            if all.insert(name.clone(), job).is_some() {
                return refuse(format!("{name}: two things of that name"));
            }
        }
        Ok(all)
    }

    fn manifest(
        &self,
        entries: &BTreeMap<String, Vec<u8>>,
        writer: &str,
        version: &str,
    ) -> Result<String, Refused> {
        let used = self.part.facts.extensions_used()?;
        if let Some(name) = self.extensions_required.iter().find(|n| !used.contains(*n)) {
            return refuse(format!("the extension {name} is required and not used"));
        }
        let entry = |(name, bytes): (&String, &Vec<u8>)| {
            let about = self.about.get(name);
            let entry = ManifestEntries {
                bytes: bytes.len() as u64,
                extensions: about.map(|a| a.extensions.clone()).unwrap_or_default(),
                media_type: about.map_or(media_type(name), |a| &a.media_type).into(),
                sha256: Digest::of(bytes).hex(),
            };
            (name.clone(), entry)
        };
        let manifest = Manifest {
            draft: Some(DRAFT),
            entries: entries.iter().map(entry).collect(),
            extensions: self.extensions.clone(),
            extensions_required: self.extensions_required.iter().cloned().collect(),
            extensions_used: used.into_iter().collect(),
            format: "intui".into(),
            version: 1,
            writer: Writer {
                extensions: Extensions::new(),
                name: writer.into(),
                version: version.into(),
            },
        };
        let value = serde_json::to_value(manifest).or_else(|e| refuse(e.to_string()))?;
        match schema::problems(Schema::Manifest, &value) {
            bad if bad.is_empty() => Ok(canonical(&value)),
            bad => Err(Refused(bad)),
        }
    }
}

fn read_manifest(bytes: &[u8], understood: &[&str]) -> Result<Manifest, Refused> {
    let value: Value = serde_json::from_slice(bytes)
        .or_else(|e| refuse(format!("manifest.json: no JSON ({e})")))?;
    if value.get("format").and_then(Value::as_str) != Some("intui") {
        return refuse("manifest.json: not of an .intui file");
    }
    // the version first: another one may have other keys
    let number = |key| value.get(key).and_then(Value::as_u64);
    if number("version") != Some(1) || number("draft") != Some(DRAFT) {
        let of = |key| {
            value
                .get(key)
                .map_or_else(|| "none".into(), Value::to_string)
        };
        return refuse(format!(
            "written in version {}, draft {} of the format; this program reads version 1, draft \
             {DRAFT}. Until version 1 is fixed, files of another draft have to be made again from \
             the drawing in them (design/)",
            of("version"),
            of("draft"),
        ));
    }
    let bad = schema::problems(Schema::Manifest, &value);
    if !bad.is_empty() {
        let named = |Problem(why)| Problem(format!("manifest.json: {why}"));
        return Err(Refused(bad.into_iter().map(named).collect()));
    }
    let manifest: Manifest =
        serde_json::from_value(value).or_else(|e| refuse(format!("manifest.json: {e}")))?;
    let unknown: Vec<&str> = manifest
        .extensions_required
        .iter()
        .map(String::as_str)
        .filter(|n| !understood.contains(n))
        .collect();
    if unknown.is_empty() {
        Ok(manifest)
    } else {
        refuse(format!(
            "must not be worked with by a program that does not know {}",
            unknown.join(", ")
        ))
    }
}
