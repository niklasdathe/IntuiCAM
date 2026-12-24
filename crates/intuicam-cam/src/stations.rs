//! Findings on the physical station assignment of a plan's tools.
//!
//! The library tool number (the `T` word) is not a station: see
//! [`intuicam_tooling::station`] for the T/P model (LinuxCNC tool table) and sources.

use intuicam_tooling::{
    DerivedStations, HandChange, MachineProfile, StationAssignment, StationLayout, Tool,
    ToolLibrary, ToolStationMap,
};

use crate::finding::Finding;
use crate::plan::Operation;
use crate::workpiece::Workpiece;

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

/// The station of every tool the operations use: where the library puts it
/// ([`ToolLibrary::stations`]), else the first station that takes it.
#[must_use]
pub fn plan_stations(
    operations: &[Operation],
    library: &ToolLibrary,
    machine: &MachineProfile,
) -> DerivedStations {
    let used: Vec<u32> = operations.iter().map(|o| o.tool_number).collect();
    ToolStationMap::for_library(&StationLayout::for_machine(machine), library, &used)
}

/// Seconds the tool changes of the operations take, the first tool included
/// ([`MachineProfile::tool_change_s`]), the changes by hand of tools that share a station
/// ([`MachineProfile::HAND_CHANGE_S`]), and the way from the radius `clear_r` out to the
/// machine's tool-change X and back at the rapid rate ([`MachineProfile::tool_change_x`]).
#[must_use]
pub fn tool_change_seconds(
    operations: &[Operation],
    library: &ToolLibrary,
    machine: &MachineProfile,
    clear_r: f64,
) -> f64 {
    let way = machine
        .tool_change_x(clear_r)
        .map_or(0.0, |x| (x - clear_r) / machine.rapid_rate * 60.0);
    let map = plan_stations(operations, library, machine).with_swaps();
    let mut last: Option<&Operation> = None;
    let mut sum = 0.0;
    for o in operations {
        if last.is_none_or(|l| l.tool_id != o.tool_id) {
            sum += machine.tool_change_s(
                last.and_then(|l| map.pocket_of(l.tool_number)),
                map.pocket_of(o.tool_number),
            );
            // out with the last tool, back in with the new one
            sum += if last.is_some() { 2.0 * way } else { way };
        }
        last = Some(o);
    }
    #[allow(clippy::cast_precision_loss)]
    let by_hand = map
        .hand_changes(operations.iter().map(|o| o.tool_number))
        .len() as f64;
    sum + by_hand * MachineProfile::HAND_CHANGE_S
}

/// The tools of the plan that share a turret station with another of its tools, each with
/// that station: the operator changes one for the other during the program
/// ([`ToolStationMap::hand_changes`]).
#[must_use]
pub fn shared_stations(
    operations: &[Operation],
    library: &ToolLibrary,
    machine: &MachineProfile,
) -> Vec<StationAssignment> {
    let d = plan_stations(operations, library, machine);
    let shared = |p: u32| d.hand_swaps.iter().any(|a| a.pocket == p);
    let mut all = d.with_swaps().assignments;
    all.retain(|a| shared(a.pocket));
    all
}

/// The tools to change by hand between two setups: the stations that `first` leaves with
/// another tool than `second` calls there first. `before` counts from the start of `first`.
#[must_use]
pub fn changes_between(
    first: &[Operation],
    second: &[Operation],
    library: &ToolLibrary,
    machine: &MachineProfile,
) -> Vec<HandChange> {
    let both: Vec<Operation> = first.iter().chain(second).cloned().collect();
    let map = plan_stations(&both, library, machine).with_swaps();
    let used = |ops: &[Operation], pocket: u32| {
        ops.iter()
            .any(|o| map.pocket_of(o.tool_number) == Some(pocket))
    };
    let mut changes = map.hand_changes(both.iter().map(|o| o.tool_number));
    // from the first call in `second` on, its own program stops for the change
    changes.retain(|c| c.before >= first.len() && !used(&both[first.len()..c.before], c.pocket));
    changes
}

/// What the turret means for the plan: tools that fit in no station, swap parts to mount
/// before the start or to change by hand during the program, and tools beside the cutting
/// one that would hit the chuck, the work or the tailstock centre
/// ([`crate::neighbours`]).
#[must_use]
pub fn turret_findings(
    operations: &[Operation],
    library: &ToolLibrary,
    machine: &MachineProfile,
    workpiece: &Workpiece,
) -> Vec<Finding> {
    let layout = StationLayout::for_machine(machine);
    let d = plan_stations(operations, library, machine);
    let mut out: Vec<Finding> = d
        .unplaced
        .iter()
        .map(|t| {
            Finding::incomplete(format!(
                "tool T{t} fits in no free compatible station of the {} stations",
                layout.len()
            ))
        })
        .collect();
    for a in &d.map.assignments {
        let usual = library.at_station(a.pocket).next().map(|t| t.number);
        if library.station_of(a.tool) == Some(a.pocket) && usual != Some(a.tool) {
            out.push(Finding::info(format!(
                "mount tool T{} in station {} in place of T{}",
                a.tool,
                a.pocket,
                usual.unwrap_or_default()
            )));
        }
    }
    let used = operations.iter().map(|o| o.tool_number);
    for c in d.with_swaps().hand_changes(used) {
        out.push(Finding::info(format!(
            "tools T{} and T{} share station {}: the program stops before operation {} to \
             change T{0} for T{1} by hand",
            c.out,
            c.into,
            c.pocket,
            c.before + 1
        )));
    }
    out.extend(crate::neighbours::neighbour_findings(
        operations, library, machine, workpiece, &d,
    ));
    out
}
