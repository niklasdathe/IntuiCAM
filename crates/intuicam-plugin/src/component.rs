//! The WebAssembly component: SolidCraft's `exporter-plugin` world.

wit_bindgen::generate!({ path: "wit", world: "exporter-plugin" });

use craft::plugin::commands;
use craft::plugin::types::{FieldFailure, PluginError};
use exports::craft::plugin::formats_provider::Guest;
use serde_json::{json, Value};

use crate::{choose_body, parse_options, program, settings, slot_dialect, ExportError, MeshReply};

struct Plugin;

impl From<ExportError> for PluginError {
    fn from(e: ExportError) -> Self {
        match e {
            ExportError::Invalid(field, reason) => PluginError::InvalidInput(FieldFailure {
                field: field.into(),
                reason,
            }),
            ExportError::Unsupported(why) => PluginError::Unsupported(why),
        }
    }
}

fn bad(field: &'static str, e: impl ToString) -> PluginError {
    ExportError::Invalid(field, e.to_string()).into()
}

impl Guest for Plugin {
    fn export_file(slot: String, options: String) -> Result<Vec<u8>, PluginError> {
        let dialect =
            slot_dialect(&slot).ok_or_else(|| bad("slot", format!("no slot '{slot}'")))?;
        let options = parse_options(&options)?;
        let settings = settings(&options, dialect)?;

        let inspect: Value =
            serde_json::from_str(&commands::run("document.inspect", r#"{"bodies":"names"}"#)?)
                .map_err(|e| bad("document.inspect", e))?;
        let names: Vec<String> = inspect["bodies"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let body = choose_body(&options, &names)?;

        // finest first; SolidCraft refuses a mesh over its transfer budget, then coarser
        let mut last = None;
        for tolerance in [options.mesh_tolerance, 0.02, 0.05, 0.1] {
            let args = json!({"body": body, "tolerance": tolerance}).to_string();
            match commands::run("model.mesh", &args) {
                Ok(reply) => {
                    let mesh: MeshReply =
                        serde_json::from_str(&reply).map_err(|e| bad("model.mesh", e))?;
                    let text = program(&body, mesh.to_mesh(), settings)?;
                    return Ok(text.into_bytes());
                }
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap_or_else(|| bad("model.mesh", "no mesh")))
    }
}

export!(Plugin);
