//! Holds JSON against the schemas of `docs/format`, which are the authority on the saved form.
//!
//! Only the words of JSON Schema 2020-12 that those schemas use are known here. One that is not
//! is an error of its own, so that a schema cannot ask for something nobody checks;
//! `tests/schema.rs` compares every verdict with an independent validator.

use std::sync::LazyLock;
use std::{collections::BTreeMap, sync::Mutex};

use regex::Regex;
use serde_json::{Map, Value};

use crate::Problem;

/// One of the schemas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    /// `manifest.json`
    Manifest,
    /// `record.json`
    Record,
    /// `.intuijob`, version 3
    Job,
}

static COMMON: LazyLock<Value> =
    LazyLock::new(|| schema(include_str!("../../../docs/format/common.schema.json")));
static MANIFEST: LazyLock<Value> =
    LazyLock::new(|| schema(include_str!("../../../docs/format/manifest.schema.json")));
static RECORD: LazyLock<Value> =
    LazyLock::new(|| schema(include_str!("../../../docs/format/record.schema.json")));
static JOB: LazyLock<Value> =
    LazyLock::new(|| schema(include_str!("../../../docs/format/job.schema.json")));
/// Extensions described with the format, by name.
static EXTENSIONS: LazyLock<[(&str, Value); 2]> = LazyLock::new(|| {
    [
        (
            "milling",
            schema(include_str!(
                "../../../docs/format/extensions/milling.schema.json"
            )),
        ),
        (
            "turning",
            schema(include_str!(
                "../../../docs/format/extensions/turning.schema.json"
            )),
        ),
    ]
});

#[allow(clippy::expect_used)]
fn schema(text: &str) -> Value {
    serde_json::from_str(text).expect("the schemas are checked by the tests")
}

/// Everything in `value` that `schema` does not allow; empty when it is good. Objects of an
/// extension that is described with the format are held against its schema too.
#[must_use]
pub fn problems(schema: Schema, value: &Value) -> Vec<Problem> {
    let root = match schema {
        Schema::Manifest => &*MANIFEST,
        Schema::Record => &*RECORD,
        Schema::Job => &*JOB,
    };
    let mut bad = Vec::new();
    Check { root }.value(root, value, "", &mut bad);
    extensions(value, "", &mut bad);
    bad
}

fn extensions(value: &Value, at: &str, bad: &mut Vec<Problem>) {
    match value {
        Value::Object(map) => {
            let described = |name: &str| EXTENSIONS.iter().find(|(n, _)| *n == name);
            let word = |key| map.get(key).and_then(Value::as_str)?.split_once(':');
            if let Some((_, root)) = word("kind").and_then(|(name, _)| described(name)) {
                Check { root }.value(root, value, at, bad);
            }
            // of the kinds the schema itself speaks, of the rest its `$defs`
            let operation =
                word("operation").map(|(name, _)| (name, "operation", &map["operation"]));
            let added = map.get("extensions").and_then(Value::as_object);
            let added = added.into_iter().flatten();
            let added = added.map(|(name, v)| (name.as_str(), "extension", v));
            for (name, part, v) in operation.into_iter().chain(added) {
                let Some((_, root)) = described(name) else {
                    continue;
                };
                if let Some(schema) = root.pointer(&format!("/$defs/{part}")) {
                    let at = match part {
                        "operation" => format!("{at}/operation"),
                        _ => format!("{at}/extensions/{name}"),
                    };
                    Check { root }.value(schema, v, &at, bad);
                }
            }
            for (key, v) in map {
                extensions(v, &format!("{at}/{key}"), bad);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                extensions(v, &format!("{at}/{i}"), bad);
            }
        }
        _ => {}
    }
}

struct Check {
    /// The schema `#/…` points into.
    root: &'static Value,
}

impl Check {
    fn value(&self, schema: &'static Value, value: &Value, at: &str, bad: &mut Vec<Problem>) {
        let Value::Object(words) = schema else {
            bad.push(wrong(at, "the schema itself is not understood"));
            return;
        };
        for (word, want) in words {
            self.word(word, want, words, value, at, bad);
        }
    }

    fn word(
        &self,
        word: &str,
        want: &'static Value,
        words: &'static Map<String, Value>,
        value: &Value,
        at: &str,
        bad: &mut Vec<Problem>,
    ) {
        let mut no = |what: String| bad.push(wrong(at, what));
        match word {
            "$schema" | "$id" | "$defs" | "title" | "description" => {}
            "$ref" => match self.find(want.as_str().unwrap_or_default()) {
                Some((check, schema)) => check.value(schema, value, at, bad),
                None => no(format!("the schema points at {want}, which is not there")),
            },
            "type" => {
                let fits = |t: &Value| match t.as_str().unwrap_or_default() {
                    "object" => value.is_object(),
                    "array" => value.is_array(),
                    "string" => value.is_string(),
                    "boolean" => value.is_boolean(),
                    "number" => value.is_number(),
                    // 1.0 is an integer too (JSON Schema, 6.1.1)
                    "integer" => value.as_f64().is_some_and(|x| x.fract() == 0.0),
                    _ => false,
                };
                if !want
                    .as_array()
                    .map_or_else(|| fits(want), |all| all.iter().any(fits))
                {
                    no(format!("{} is no {want}", short(value)));
                }
            }
            "const" if !same(want, value) => no(format!("{} instead of {want}", short(value))),
            "enum"
                if !want
                    .as_array()
                    .is_some_and(|all| all.iter().any(|w| same(w, value))) =>
            {
                no(format!("{} is none of {want}", short(value)));
            }
            "const" | "enum" => {}
            "minimum" | "exclusiveMinimum" | "exclusiveMaximum" => {
                if let (Some(x), Some(limit)) = (value.as_f64(), want.as_f64()) {
                    let good = match word {
                        "minimum" => x >= limit,
                        "exclusiveMinimum" => x > limit,
                        _ => x < limit,
                    };
                    if !good {
                        no(format!("{x} is out of range ({word} {limit})"));
                    }
                }
            }
            "minLength" | "maxLength" | "pattern" => {
                if let Some(text) = value.as_str() {
                    let length = text.chars().count() as u64;
                    let good = match word {
                        "minLength" => want.as_u64().is_some_and(|n| length >= n),
                        "maxLength" => want.as_u64().is_some_and(|n| length <= n),
                        _ => matches(want.as_str().unwrap_or_default(), text),
                    };
                    if !good {
                        no(format!("{} is not allowed ({word} {want})", short(value)));
                    }
                }
            }
            "minItems" | "maxItems" => {
                if let Some(items) = value.as_array() {
                    let (n, limit) = (items.len() as u64, want.as_u64().unwrap_or(0));
                    if if word == "minItems" {
                        n < limit
                    } else {
                        n > limit
                    } {
                        no(format!("{n} entries ({word} {limit})"));
                    }
                }
            }
            "uniqueItems" => {
                if let Some(items) = value.as_array() {
                    let mut all: Vec<String> = items.iter().map(crate::canonical).collect();
                    all.sort();
                    if all.windows(2).any(|w| w[0] == w[1]) {
                        no("the same entry twice".into());
                    }
                }
            }
            "items" => {
                for (i, item) in value.as_array().into_iter().flatten().enumerate() {
                    self.value(want, item, &format!("{at}/{i}"), bad);
                }
            }
            "minProperties" => {
                if let Some(map) = value.as_object() {
                    if (map.len() as u64) < want.as_u64().unwrap_or(0) {
                        no("empty; what is not there is not written".into());
                    }
                }
            }
            "required" => {
                if let Some(map) = value.as_object() {
                    for key in want
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if !map.contains_key(key) {
                            no(format!("{key} is missing"));
                        }
                    }
                }
            }
            "properties" => {
                if let (Some(map), Some(known)) = (value.as_object(), want.as_object()) {
                    for (key, schema) in known {
                        if let Some(v) = map.get(key) {
                            self.value(schema, v, &format!("{at}/{key}"), bad);
                        }
                    }
                }
            }
            "propertyNames" => {
                for key in value.as_object().into_iter().flat_map(Map::keys) {
                    self.value(
                        want,
                        &Value::from(key.as_str()),
                        &format!("{at}/{key}"),
                        bad,
                    );
                }
            }
            "additionalProperties" => {
                let known = words.get("properties").and_then(Value::as_object);
                for (key, v) in value.as_object().into_iter().flatten() {
                    if known.is_some_and(|k| k.contains_key(key)) {
                        continue;
                    }
                    if want == &Value::Bool(false) {
                        bad.push(wrong(at, format!("{key} is unknown here")));
                    } else {
                        self.value(want, v, &format!("{at}/{key}"), bad);
                    }
                }
            }
            "oneOf" | "anyOf" => {
                let all: Vec<&'static Value> = want.as_array().into_iter().flatten().collect();
                let verdicts: Vec<Vec<Problem>> = all
                    .iter()
                    .map(|schema| {
                        let mut bad = Vec::new();
                        self.value(schema, value, at, &mut bad);
                        bad
                    })
                    .collect();
                let good = verdicts.iter().filter(|v| v.is_empty()).count();
                if good == 0 {
                    // say what is wrong with the one that was meant, not with all of them
                    let meant = all.iter().position(|s| self.names_kind_of(s, value));
                    let meant = meant.or_else(|| (0..all.len()).min_by_key(|&i| verdicts[i].len()));
                    if let Some(i) = meant {
                        bad.extend(verdicts[i].iter().cloned());
                    }
                } else if good > 1 && word == "oneOf" {
                    no("fits more than one description".into());
                }
            }
            _ => no(format!(
                "the schema asks for {word}, which is not checked here"
            )),
        }
    }

    /// Whether `schema` describes the kind that `value` says it is.
    fn names_kind_of(&self, schema: &Value, value: &Value) -> bool {
        let kind = value.get("kind");
        kind.is_some() && schema.pointer("/properties/kind/const") == kind
    }

    fn find(&self, target: &str) -> Option<(Self, &'static Value)> {
        let (file, pointer) = target.split_once('#')?;
        let root = match file {
            "" => self.root,
            "common.schema.json" => &*COMMON,
            _ => return None,
        };
        Some((Self { root }, root.pointer(pointer)?))
    }
}

fn wrong(at: &str, what: impl std::fmt::Display) -> Problem {
    Problem(if at.is_empty() {
        what.to_string()
    } else {
        format!("{}: {what}", &at[1..])
    })
}

/// JSON Schema compares numbers by value: 1 and 1.0 are the same.
fn same(a: &Value, b: &Value) -> bool {
    a == b || (a.is_number() && b.is_number() && a.as_f64() == b.as_f64())
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() <= 60 {
        return text;
    }
    text.chars().take(57).chain("...".chars()).collect()
}

fn matches(pattern: &str, text: &str) -> bool {
    static KNOWN: Mutex<BTreeMap<String, Option<Regex>>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    known
        .entry(pattern.to_owned())
        .or_insert_with(|| Regex::new(pattern).ok())
        .as_ref()
        .is_some_and(|r| r.is_match(text))
}
