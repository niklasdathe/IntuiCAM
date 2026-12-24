//! Station assignment: library tool number (`T`) versus physical pocket (`P`).

use intuicam_tooling::linuxcnc::parse_tool_table;
use intuicam_tooling::{
    MachineProfile, StationIssue, StationKind, StationLayout, Tool, ToolChanger, ToolLibrary,
    ToolStationMap,
};

fn lib() -> Vec<Tool> {
    ToolLibrary::paulimot_12mm_with_drills().tools
}

fn first_where(f: impl Fn(&Tool) -> bool) -> Tool {
    lib().into_iter().find(f).expect("tool")
}

fn external() -> Tool {
    first_where(|t| t.station_mount() == intuicam_tooling::StationMountKind::TurretRadial)
}

fn boring_bar() -> Tool {
    first_where(|t| t.id == "swucr-1012")
}

fn map(pairs: &[(u32, u32)]) -> ToolStationMap {
    ToolStationMap {
        assignments: pairs
            .iter()
            .map(|&(tool, pocket)| intuicam_tooling::StationAssignment { tool, pocket })
            .collect(),
    }
}

/// Reference: Haas Desktop Lathe profile, six-station drum with three OD and three ID
/// stations (`MachineProfile::haas_desktop_lathe`); ISO 10889-1 location bore (any holder form) vs axial/radial holder forms (ISO 10889-3/-4/-6 titles, unverified).
#[test]
fn haas_layout_matches_the_machine_profile() {
    let m = MachineProfile::haas_desktop_lathe();
    let l = StationLayout::for_machine(&m);
    assert_eq!(l.len(), m.tool_changer.stations() as usize);
    let od = l.kinds.iter().filter(|k| **k == StationKind::Od).count();
    let id = l.kinds.iter().filter(|k| **k == StationKind::Id).count();
    assert_eq!((od, id), (3, 3));
}

/// Reference: Haas profile (OD stations take radial external holders only; ID stations
/// take axial holders); ISO 10889-1 location bore (any holder form) vs axial/radial holder forms (ISO 10889-3/-4/-6 titles, unverified).
#[test]
fn boring_bar_in_an_od_station_is_critical() {
    let (ext, bar) = (external(), boring_bar());
    let l = StationLayout::haas_desktop();
    let m = map(&[(ext.number, 1), (bar.number, 2)]);
    let issues = m.validate(&l, &[ext.clone(), bar.clone()], &[ext.number, bar.number]);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(matches!(
        issues[0],
        StationIssue::Incompatible { tool, pocket: 2, station: StationKind::Od, .. } if tool == bar.number
    ));
    // and the same bar in an ID station is accepted
    let ok = map(&[(ext.number, 1), (bar.number, 4)]);
    assert!(ok
        .validate(&l, &[ext.clone(), bar.clone()], &[ext.number, bar.number])
        .is_empty());
}

/// Reference: LinuxCNC tool table, one tool per pocket `P`; a pocket holds one tool.
#[test]
fn duplicate_pocket_nonexistent_pocket_and_duplicate_tool() {
    let (ext, bar) = (external(), boring_bar());
    let l = StationLayout::uniform(12, StationKind::Universal);
    let tools = [ext.clone(), bar.clone()];
    let used = [ext.number, bar.number];
    let dup = map(&[(ext.number, 3), (bar.number, 3)]);
    assert_eq!(
        dup.validate(&l, &tools, &used),
        vec![StationIssue::DuplicatePocket {
            pocket: 3,
            first: ext.number,
            second: bar.number
        }]
    );
    let far = map(&[(ext.number, 13), (bar.number, 1)]);
    assert!(matches!(
        far.validate(&l, &tools, &used)[0],
        StationIssue::NoSuchStation {
            pocket: 13,
            stations: 12,
            ..
        }
    ));
    let twice = map(&[(ext.number, 1), (ext.number, 2), (bar.number, 3)]);
    assert!(twice
        .validate(&l, &tools, &used)
        .contains(&StationIssue::DuplicateTool { tool: ext.number }));
}

/// Reference: LinuxCNC tool table, `T` (tool number) and `P` (pocket) are separate: a
/// program calling a tool that no pocket holds is wrong, whatever its library number.
#[test]
fn a_called_tool_must_be_mounted_and_known() {
    let (ext, bar) = (external(), boring_bar());
    let l = StationLayout::uniform(12, StationKind::Universal);
    let tools = [ext.clone(), bar.clone()];
    let m = map(&[(ext.number, 1)]);
    let issues = m.validate(&l, &tools, &[ext.number, bar.number, 999]);
    assert_eq!(
        issues,
        vec![
            StationIssue::Unmounted { tool: bar.number },
            StationIssue::UnknownTool { tool: 999 }
        ]
    );
}

/// Reference: LinuxCNC tool table format (`T1 P5`): the pocket is read from `P`, not
/// from the tool number.
#[test]
fn tool_table_pocket_is_not_the_tool_number() {
    let (ext, bar) = (external(), boring_bar());
    let l = StationLayout::uniform(12, StationKind::Universal);
    let text = format!("T{} P5 ;a\nT{} P7 ;b\n", ext.number, bar.number);
    let m = ToolStationMap::from_tool_table(&parse_tool_table(&text, 1.0).unwrap());
    assert_eq!(m.pocket_of(ext.number), Some(5));
    assert_eq!(m.pocket_of(bar.number), Some(7));
    assert!(m
        .validate(&l, &[ext.clone(), bar.clone()], &[ext.number, bar.number])
        .is_empty());
}

/// Reference: LinuxCNC tool table (distinct tool numbers, one per pocket) on a 12-pocket
/// generic profile: 13 distinct tools cannot all be mounted.
#[test]
fn thirteen_tools_do_not_fit_twelve_stations() {
    let l = StationLayout::for_machine(&MachineProfile::generic_fanuc());
    assert_eq!(l.len(), 12);
    let base = external();
    let tools: Vec<Tool> = (1..=13)
        .map(|n| Tool {
            number: n,
            id: format!("t{n}"),
            ..base.clone()
        })
        .collect();
    let used: Vec<u32> = (1..=13).collect();
    let d = ToolStationMap::derive_default(&l, &tools, &used);
    assert_eq!(d.map.assignments.len(), 12);
    assert_eq!(d.unplaced.len(), 1);
    assert!(d.map.validate(&l, &tools, &used[..12]).is_empty());
    // the same 12-tool map used for a program calling all 13 is invalid
    assert_eq!(
        d.map.validate(&l, &tools, &used),
        vec![StationIssue::Unmounted {
            tool: d.unplaced[0]
        }]
    );
}

/// Reference: Haas profile (3 OD + 3 ID stations): the default map puts external tools
/// in OD and internal tools in ID stations, and a fourth external tool does not fit.
#[test]
fn default_map_respects_od_and_id_stations() {
    let l = StationLayout::haas_desktop();
    let ext = external();
    let bar = boring_bar();
    let mut tools: Vec<Tool> = (1..=4)
        .map(|n| Tool {
            number: n,
            ..ext.clone()
        })
        .collect();
    tools.push(Tool {
        number: 10,
        ..bar.clone()
    });
    let d = ToolStationMap::derive_default(&l, &tools, &[1, 2, 3, 4, 10]);
    assert_eq!(d.unplaced, vec![4]);
    assert_eq!(d.map.pocket_of(10), Some(4));
    assert!(d.map.pocket_of(1).unwrap() <= 3);
}

/// Reference: LinuxCNC tool table `T` vs `P`: the built-in Paulimot library numbers 18
/// tools (more than 12 pockets), but the six in Morse-taper shanks (four drills and two
/// centre drills) sit in the tailstock
/// and take no pocket; the toolpost-block ER20 drill (T14) cannot enter a turret
/// station (ISO 10889-1 turret holders), so the other 11 are placed and T14 is reported.
#[test]
fn library_exceeds_the_turret_but_mounted_tools_fit() {
    let tools = lib();
    let l = StationLayout::for_machine(&MachineProfile::generic_fanuc());
    let all: Vec<u32> = tools.iter().map(|t| t.number).collect();
    assert_eq!(all.len(), 18);
    let d = ToolStationMap::derive_default(&l, &tools, &all);
    assert_eq!(d.map.assignments.len(), 11);
    assert_eq!(d.unplaced, vec![14]);
    assert!(d.map.pocket_of(10).is_none(), "quill drill takes no pocket");
    let without_post: Vec<u32> = all.iter().copied().filter(|&n| n != 14).collect();
    assert!(d.map.validate(&l, &tools, &without_post).is_empty());
}

/// Reference: IntuiLATHE `mechanics/params/turret.yaml` (odd stations take 12 x 12 mm
/// outside tools, even ones bars and drills) and `params/tools.yaml` (`stations`, and the
/// swap parts' place `t`).
#[test]
fn the_intui_set_goes_where_the_lathe_puts_it() {
    let lib = ToolLibrary::intui_standard();
    let l = StationLayout::for_machine(&MachineProfile::intui_lathe());
    let d = ToolStationMap::for_library(&l, &lib, &[1, 5, 6, 7, 8, 4, 3]);
    assert!(d.unplaced.is_empty() && d.hand_swaps.is_empty(), "{d:?}");
    for (tool, pocket) in [(3, 1), (7, 2), (1, 3), (5, 4), (6, 6), (4, 7), (8, 8)] {
        assert_eq!(d.map.pocket_of(tool), Some(pocket), "T{tool}");
    }
    // a swap part takes its place ...
    let d = ToolStationMap::for_library(&l, &lib, &[1, 15, 23, 3]);
    assert_eq!(d.map.pocket_of(15), Some(6));
    assert!(d.hand_swaps.is_empty());
    // ... and two parts of one place mean a change by hand
    let d = ToolStationMap::for_library(&l, &lib, &[1, 6, 15, 6, 3]);
    assert_eq!(d.map.pocket_of(6), Some(6));
    assert_eq!(d.hand_swaps.len(), 1);
    assert_eq!((d.hand_swaps[0].tool, d.hand_swaps[0].pocket), (15, 6));
    // calling T6, T15 and T6 again: one change to T15 and one back, by counting
    let calls = [1, 6, 6, 15, 3, 15, 6];
    let changes: Vec<_> = d
        .with_swaps()
        .hand_changes(calls)
        .iter()
        .map(|c| (c.before, c.pocket, c.out, c.into))
        .collect();
    assert_eq!(changes, [(3, 6, 6, 15), (6, 6, 15, 6)]);
    assert!(d.map.hand_changes([1, 6, 3, 6]).is_empty());
}

/// The Intui set is not tied to a turret: on a lathe with a gang plate or a toolpost its
/// tools take the free places in the order of use, and swap parts are tools like others.
/// Reference: none outside; regression test. The set's stations are those of
/// `the_intui_set_goes_where_the_lathe_puts_it`.
#[test]
fn the_intui_set_also_works_without_a_turret() {
    let lib = ToolLibrary::intui_standard();
    let mut m = MachineProfile::intui_lathe();
    assert_eq!(ToolStationMap::of_library(&lib, &m).pocket_of(1), Some(3));
    let used = [1, 6, 15, 3]; // T6 and T15 share a station of the turret
    for changer in [
        ToolChanger::Gang { slots: 5 },
        ToolChanger::Toolpost { positions: 4 },
    ] {
        m.tool_changer = changer;
        let l = StationLayout::for_machine(&m);
        assert_eq!(l.len(), changer.stations() as usize);
        let d = ToolStationMap::for_library(&l, &lib, &used);
        assert!(d.hand_swaps.is_empty() && d.unplaced.is_empty(), "{d:?}");
        assert!(ToolStationMap::of_library(&lib, &m).assignments.is_empty());
        assert_eq!(
            m.tool_change_s(Some(1), Some(2)).to_bits(),
            m.tool_change_time.to_bits()
        );
    }
}
