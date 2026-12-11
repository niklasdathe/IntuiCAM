//! Findings on the physical station assignment of a plan's tools.
//!
//! The library tool number (the `T` word) is not a station: see
//! [`intuicam_tooling::station`] for the T/P model (LinuxCNC tool table) and sources.

use intuicam_tooling::{StationLayout, Tool, ToolStationMap};

use crate::finding::Finding;
use crate::plan::Operation;

/// Findings on how the plan's tools sit in the machine's stations.
///
/// With a `map`, every problem in it (a missing station, a shared pocket, an
/// incompatible station kind, a tool the program calls but nobody mounted) is
/// critical: the program must not reference a station that does not hold that tool.
/// Without one, a default assignment is derived; tools that fit nowhere make the
/// plan incomplete.
#[must_use]
pub fn station_findings(
    operations: &[Operation],
    library: &[Tool],
    layout: &StationLayout,
    map: Option<&ToolStationMap>,
) -> Vec<Finding> {
    let used: Vec<u32> = operations.iter().map(|o| o.tool_number).collect();
    match map {
        Some(m) => m
            .validate(layout, library, &used)
            .iter()
            .map(|i| Finding::critical(i.message()))
            .collect(),
        None => {
            let d = ToolStationMap::derive_default(layout, library, &used);
            d.unplaced
                .iter()
                .map(|t| {
                    Finding::incomplete(format!(
                        "tool T{t} fits in no free compatible station of the {} stations",
                        layout.len()
                    ))
                })
                .collect()
        }
    }
}
