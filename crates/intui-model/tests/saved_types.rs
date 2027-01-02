//! `src/saved.rs` is written by this file from the schemas of `docs/format`:
//!
//! ```text
//! INTUI_WRITE_SAVED=1 cargo test -p intui-model --test saved_types
//! ```
//!
//! After a change of a schema the test below fails until that has been run, and the compiler
//! then points at every place in `src/convert` that has to follow.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

const HEAD: &str = "\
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
";

#[derive(Default)]
struct Writer {
    types: BTreeMap<String, String>,
    /// Put before the names of this file's own `$defs`.
    prefix: &'static str,
}

fn pascal(s: &str) -> String {
    s.split('_')
        .map(|w| {
            let (first, rest) = w.split_at(1);
            first.to_uppercase() + rest
        })
        .collect()
}

fn doc(schema: &Value, indent: &str) -> String {
    schema["description"]
        .as_str()
        .map_or(String::new(), |d| format!("{indent}/// {d}\n"))
}

impl Writer {
    /// The Rust type of `schema`; one that needs a definition gets it under `name`.
    fn of(&mut self, schema: &Value, name: &str, root: &Value, common: &Value) -> String {
        if let Some(target) = schema["$ref"].as_str() {
            let (file, pointer) = target.split_once('#').unwrap();
            let def = pointer.rsplit('/').next().unwrap();
            if def == "extensions" {
                return "Extensions".into();
            }
            let (from, prefix) = if file.is_empty() {
                (root, self.prefix)
            } else {
                (common, "")
            };
            let schema = from.pointer(pointer).unwrap().clone();
            let was = std::mem::replace(&mut self.prefix, prefix);
            let out = self.of(&schema, &format!("{prefix}{}", pascal(def)), from, common);
            self.prefix = was;
            return out;
        }
        if let Some(of) = schema["oneOf"].as_array() {
            return self.choice(schema, of, name, root, common);
        }
        match schema["type"].as_str() {
            Some("string") => "String".into(),
            Some("number") => "f64".into(),
            Some("integer") => "u64".into(),
            Some("boolean") => "bool".into(),
            Some("array") => {
                let item = self.of(&schema["items"], name, root, common);
                match (&schema["minItems"], &schema["maxItems"]) {
                    (a, b) if !b.is_null() && a == b => format!("[{item}; {a}]"),
                    _ => format!("Vec<{item}>"),
                }
            }
            Some("object") if schema["properties"].is_object() => {
                self.object(schema, name, root, common)
            }
            Some("object") if schema["additionalProperties"].is_object() => {
                let item = self.of(&schema["additionalProperties"], name, root, common);
                format!("BTreeMap<String, {item}>")
            }
            Some("object") => "Map<String, Value>".into(),
            _ if schema["const"].is_boolean() => "bool".into(),
            _ if schema["const"].is_u64() => "u64".into(),
            _ if schema["const"].is_string() => "String".into(),
            _ if schema["enum"][0].is_number() => {
                let below = schema["enum"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| !v.is_u64());
                if below { "i64" } else { "u64" }.into()
            }
            _ if schema["enum"].is_array() || schema["anyOf"].is_array() => "String".into(),
            // a number or a text
            _ if schema["type"].is_array() => "Value".into(),
            _ => panic!("no type for {name}: {schema}"),
        }
    }

    fn object(&mut self, schema: &Value, name: &str, root: &Value, common: &Value) -> String {
        if self
            .types
            .insert(name.into(), String::new())
            .is_some_and(|t| t.is_empty())
        {
            return name.into(); // being written further up
        }
        let required: Vec<&str> = schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut text = doc(schema, "");
        text += "#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\n";
        text += &format!("pub struct {name} {{\n");
        let fields: BTreeMap<&String, &Value> =
            schema["properties"].as_object().unwrap().iter().collect();
        for (key, field) in fields {
            if key == "kind" {
                continue; // says which variant this is
            }
            let mut ty = self.of(field, &format!("{name}{}", pascal(key)), root, common);
            text += &doc(field, "    ");
            if !required.contains(&key.as_str()) {
                let many = ["Vec", "BTreeMap", "Map", "Extensions"];
                if let Some(many) = many.iter().find(|m| ty.starts_with(**m)) {
                    let many = many.replace("Extensions", "BTreeMap");
                    let of = if many == "Map" {
                        "Map::<String, Value>"
                    } else {
                        &many
                    };
                    text += &format!(
                        "    #[serde(default, skip_serializing_if = \"{of}::is_empty\")]\n"
                    );
                } else {
                    text += "    #[serde(default, skip_serializing_if = \"Option::is_none\")]\n";
                    ty = format!("Option<{ty}>");
                }
            }
            let raw = if key == "use" { "r#" } else { "" };
            text += &format!("    pub {raw}{key}: ");
            text += &format!("{ty},\n");
        }
        self.types.insert(name.into(), text + "}\n");
        name.into()
    }

    fn choice(
        &mut self,
        schema: &Value,
        of: &[Value],
        name: &str,
        root: &Value,
        common: &Value,
    ) -> String {
        let by_kind = of[0]["properties"]["kind"].is_object();
        let mut text = doc(schema, "");
        text += "#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]\n";
        text += if by_kind {
            "#[serde(tag = \"kind\")]\n"
        } else {
            "#[serde(untagged)]\n"
        };
        text += &format!("pub enum {name} {{\n");
        for one in of {
            if one["$ref"].is_string() {
                text += "    /// A kind of an extension, as it is written.\n";
                text += "    #[serde(untagged)]\n    Other(Map<String, Value>),\n";
                continue;
            }
            let variant = if by_kind {
                let kind = one["properties"]["kind"]["const"].as_str().unwrap();
                text += &format!("    #[serde(rename = \"{kind}\")]\n");
                pascal(kind)
            } else {
                // named after what only this one must have
                let own = one["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str);
                let others: Vec<&Value> = of
                    .iter()
                    .filter(|o| *o != one)
                    .flat_map(|o| o["required"].as_array().unwrap())
                    .collect();
                pascal(
                    own.into_iter()
                        .find(|k| !others.iter().any(|o| *o == k))
                        .unwrap(),
                )
            };
            let ty = self.of(one, &format!("{name}{variant}"), root, common);
            text += &format!("    {variant}({ty}),\n");
        }
        self.types.insert(name.into(), text + "}\n");
        name.into()
    }
}

#[test]
fn the_saved_types_are_those_of_the_schemas() {
    // Reference: docs/format, which is the authority on the saved form
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let load = |name: &str| -> Value {
        let path = here.join(format!("../../docs/format/{name}.schema.json"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    };
    let common = load("common");
    let mut writer = Writer::default();
    for (file, prefix, name) in [
        ("record", "", "Record"),
        ("job", "Job", "Job"),
        ("manifest", "Manifest", "Manifest"),
    ] {
        let root = load(file);
        writer.prefix = prefix;
        writer.of(&root, name, &root, &common);
    }
    let text = writer
        .types
        .values()
        .fold(HEAD.to_owned(), |out, t| out + "\n" + t);
    let path = here.join("src/saved.rs");
    if std::env::var_os("INTUI_WRITE_SAVED").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let now = std::fs::read_to_string(&path).unwrap();
    assert!(
        now == text,
        "src/saved.rs is not what the schemas say: see the head of this file"
    );
}
