//! Station findings of a plan.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::stations::station_findings;
use intuicam_cam::{plan, Plan, PlanRequest, Severity};
use intuicam_tooling::{
    builtin_material, MachineProfile, Quality, StationAssignment, StationKind, StationLayout,
    ToolLibrary, ToolStationMap,
};

fn plan_with(lib: &ToolLibrary) -> Plan {
    let machine = MachineProfile::generic_fanuc();
    let mesh = intuicam_cam::samples::collar_shaft_mesh();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan")
}

/// Reference: LinuxCNC tool table (T tool vs P pocket); the generic profile's 12-station
/// turret (`MachineProfile::generic_fanuc`). The default map of a plan on the Paulimot
/// library with drills fits.
#[test]
fn default_map_of_a_paulimot_plan_fits_the_generic_turret() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let p = plan_with(&lib);
    let l = StationLayout::for_machine(&MachineProfile::generic_fanuc());
    assert_eq!(l.len(), 12);
    assert!(station_findings(&p.operations, &lib.tools, &l, None).is_empty());
    let used: Vec<u32> = p.operations.iter().map(|o| o.tool_number).collect();
    let d = ToolStationMap::derive_default(&l, &lib.tools, &used);
    assert!(d.unplaced.is_empty());
    assert!(station_findings(&p.operations, &lib.tools, &l, Some(&d.map)).is_empty());
}

/// Reference: LinuxCNC tool table: a program must not call a tool no pocket holds;
/// Haas profile 3 OD + 3 ID stations (a boring bar belongs in an ID station).
#[test]
fn unmounted_or_misplaced_tools_are_critical() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let p = plan_with(&lib);
    let l = StationLayout::haas_desktop();
    let empty = ToolStationMap::default();
    let f = station_findings(&p.operations, &lib.tools, &l, Some(&empty));
    assert!(!f.is_empty() && f.iter().all(|f| f.severity == Severity::Critical));
    // put every used tool in OD station 1: duplicates and an ID tool in an OD station
    let m = ToolStationMap {
        assignments: p
            .operations
            .iter()
            .map(|o| StationAssignment {
                tool: o.tool_number,
                pocket: 1,
            })
            .collect(),
    };
    let f = station_findings(&p.operations, &lib.tools, &l, Some(&m));
    assert!(
        f.iter().any(|f| f.message.contains("both assigned")),
        "{f:?}"
    );
    assert!(f.iter().all(|f| f.severity == Severity::Critical));
    assert_eq!(l.kind(1), Some(StationKind::Od));
}

/// Reference: Haas profile, three OD stations: a plan needing more external tools than
/// that is incomplete (no critical), as the default map cannot place them.
#[test]
fn default_map_reports_incomplete_when_tools_do_not_fit() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let p = plan_with(&lib);
    let l = StationLayout::uniform(1, StationKind::Universal);
    let f = station_findings(&p.operations, &lib.tools, &l, None);
    assert!(!f.is_empty() && f.iter().all(|f| f.severity == Severity::Incomplete));
}
