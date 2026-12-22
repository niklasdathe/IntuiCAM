//! What the web app asks its kernel worker (`crates/intuicam-app/web/kernel-worker.js`)
//! for. The CAD kernel is two thirds of the app's code and only needed to read a model or
//! draw the machine in 3D, so the page starts without it (issue #423), and a long import
//! does not freeze the page.
//!
//! Requests and results cross as JSON; a model file's bytes cross as they are.

use intuicam_geom::lathe::Zr;
use intuicam_io::tool_model::{tool_solids, tool_step};
use intuicam_tooling::MachineProfile;
use serde::{Deserialize, Serialize};

/// Something the worker does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Read the model file passed along: gives an [`intuicam_io::Model`].
    ReadModel {
        /// Its file name, which tells the format.
        name: String,
    },
    /// The machine's solids: gives a `MachineAssembly`.
    Machine {
        /// The machine.
        machine: Box<MachineProfile>,
        /// Radius of the bar in the chuck, mm.
        bar_radius: f64,
        /// Chord of the tessellation, mm.
        chord: f64,
    },
    /// A tool's solids on the plan's outlines: gives a
    /// [`ToolSolids`](intuicam_io::tool_model::ToolSolids).
    Tool {
        /// The library tool.
        id: String,
        /// The insert's outline about the reference point.
        outline: Vec<Zr>,
        /// The holder's convex parts.
        holder: Vec<Vec<Zr>>,
    },
}

/// Does `request` (JSON of a [`Request`]) with the file `bytes` and gives the result as
/// JSON.
///
/// # Errors
///
/// What went wrong, as text for the user.
pub fn run(request: &str, bytes: &[u8]) -> Result<String, String> {
    fn json<T: Serialize>(v: &T) -> Result<String, String> {
        serde_json::to_string(v).map_err(|e| e.to_string())
    }
    match serde_json::from_str(request).map_err(|e| e.to_string())? {
        Request::ReadModel { name } => {
            json(&intuicam_io::read_model(&name, bytes).map_err(|e| e.to_string())?)
        }
        Request::Machine {
            machine,
            bar_radius,
            chord,
        } => json(
            &intuicam_io::machine_model::assembly_for(&machine, bar_radius, None, chord)
                .map_err(|e| e.to_string())?,
        ),
        Request::Tool {
            id,
            outline,
            holder,
        } => {
            let step = tool_step(&id).ok_or_else(|| format!("no model of tool {id}"))?;
            json(&tool_solids(step, &outline, &holder)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: `intuicam_io::read_model` itself, whose reading of this file is checked
    // against Open CASCADE in `intuicam-io`; crossing to the page must not change it.
    #[test]
    fn a_model_crosses_to_the_page_unchanged() {
        let step = include_bytes!("../../../assets/models/collar_shaft.step");
        let request = Request::ReadModel {
            name: "collar_shaft.step".into(),
        };
        let json = run(&serde_json::to_string(&request).unwrap(), step).unwrap();
        let got: intuicam_io::Model = serde_json::from_str(&json).unwrap();
        assert_eq!(
            got,
            intuicam_io::read_model("collar_shaft.step", step).unwrap()
        );
    }

    // No outside reference: a refusal must reach the page as text, not stop the worker.
    #[test]
    fn a_file_that_is_no_model_is_refused_with_a_reason() {
        let request = Request::ReadModel {
            name: "part.step".into(),
        };
        let e = run(&serde_json::to_string(&request).unwrap(), b"no STEP").unwrap_err();
        assert!(!e.is_empty());
    }
}
