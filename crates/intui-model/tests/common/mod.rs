#![allow(dead_code, clippy::unwrap_used)]
use std::path::{Path, PathBuf};

use intui_model::{Id, Part, Refused, Surface};
use serde_json::Value;

pub const EXAMPLES: [&str; 6] = [
    "1-collar-shaft",
    "2-two-sides",
    "3-scanned-shaft",
    "4-foreign-program",
    "5-flat-and-cross-hole",
    "6-inch-changed-drawing",
];

pub fn format_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format")
}

/// An example of docs/format/examples, as it lies there.
pub struct Example {
    pub record: Value,
    pub kept: Vec<Value>,
    pub planned: Vec<Value>,
    /// Folder of the one job each example has.
    pub programs: PathBuf,
}

pub fn example(name: &str) -> Example {
    let dir = format_dir().join("examples").join(name);
    let json = |p: &Path| serde_json::from_slice::<Value>(&std::fs::read(p).unwrap()).unwrap();
    let mut out = Example {
        record: json(&dir.join("record.json")),
        kept: Vec::new(),
        planned: Vec::new(),
        programs: PathBuf::new(),
    };
    for (top, kept) in [("jobs", true), ("results", false)] {
        for folder in std::fs::read_dir(dir.join(top)).into_iter().flatten() {
            let folder = folder.unwrap().path();
            for file in std::fs::read_dir(&folder).unwrap() {
                let file = file.unwrap().path();
                if file.extension().is_some_and(|e| e == "intuijob") {
                    if kept {
                        &mut out.kept
                    } else {
                        &mut out.planned
                    }
                    .push(json(&file));
                    out.programs.clone_from(&folder);
                }
            }
        }
    }
    out
}

impl Example {
    pub fn read(&self) -> Result<Part, Refused> {
        let bytes = |v: &[Value]| {
            v.iter()
                .map(|j| j.to_string().into_bytes())
                .collect::<Vec<_>>()
        };
        let (kept, planned) = (bytes(&self.kept), bytes(&self.planned));
        fn refs(v: &[Vec<u8>]) -> Vec<&[u8]> {
            v.iter().map(Vec::as_slice).collect()
        }
        Part::read(
            self.record.to_string().as_bytes(),
            &refs(&kept),
            &refs(&planned),
        )
    }
}

pub fn part(name: &str) -> Part {
    example(name).read().unwrap()
}

pub fn surface(part: &Part, name: &str) -> Id<Surface> {
    let mut all = part.facts.surfaces.iter();
    *all.find(|(_, s)| s.name.as_deref() == Some(name))
        .unwrap()
        .0
}
