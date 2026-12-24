//! Physical tool stations: which tool sits in which turret pocket.
//!
//! A library tool number (the `T` word of the program, LinuxCNC `T<n>`) names a tool
//! in the crib; a station (LinuxCNC's *pocket*, `P<p>`) is a physical place on the
//! machine. The two are separate numbers and a program may only call a tool that is
//! mounted in a station that exists and can hold it.
//!
//! References:
//! - LinuxCNC User Manual, "Tool Table" (`T` tool number, `P` pocket number; on a
//!   non-random-toolchanger machine the two are equal, on a random one they differ).
//!   See also [`crate::linuxcnc::LinuxCncToolEntry`].
//! - DIN ISO 10889-1:2023-09 (ISO 10889-1:2004), checked against the owner's copy:
//!   §1 covers tool holders with a cylindrical shank for machine tools with
//!   non-rotating tools, preferably lathes, and fixes the shank and location bore for
//!   interchangeability (Tables 1 and 2: d1 = 16, 20, 25, 30, 40, 50, 60, 80 mm; shank
//!   h6, bore H6). Part 1 defines no station kinds: a location bore takes any holder
//!   with its d1. Axial or radial is the holder's form, named in the titles of the other
//!   parts (national foreword): Part 3 form B with a square cross mount (radial), Part 4
//!   form C with a square lengthwise mount (axial), Part 6 form E with a cylindrical
//!   mount (boring bars, drills). Those parts were not read; their clauses are
//!   **unverified**. Treating a generic turret as an ISO 10889 turret with one d1 in
//!   every station, hence [`StationKind::Universal`], is **unverified**.
//! - Haas Desktop Lathe: six-station drum turret with three OD and three ID stations
//!   (see [`crate::MachineProfile::haas_desktop_lathe`]); which station numbers are OD
//!   and which ID is **unverified**.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::drill_holder::StationMountKind;
use crate::library::ToolLibrary;
use crate::linuxcnc::LinuxCncToolEntry;
use crate::machine::{MachineProfile, ToolChanger};
use crate::tool::Tool;

/// What a physical station can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationKind {
    /// External (OD) tools only: radial-mount holders (cutting edge towards `-X`).
    Od,
    /// Internal (ID) tools only: axial-mount holders (boring bars, drills; towards `-Z`).
    Id,
    /// A station restricted to axial holders (e.g. ISO 10889-4 form C, ISO 10889-6
    /// form E; parts not read, **unverified**).
    Axial,
    /// A station restricted to radial holders (e.g. ISO 10889-3 form B; part not read,
    /// **unverified**).
    Radial,
    /// A turret station that takes either an axial or a radial holder: an ISO 10889-1
    /// location bore (Table 2) takes any holder form with its d1. Whether the generic
    /// profile is such a turret is **unverified**.
    Universal,
    /// Toolpost block: radial tools, or an axial holder clamped in a block
    /// (acceptance of axial holders is unverified).
    ToolpostBlock,
    /// Gang-plate slot: tool blocks side by side on the cross slide, for turning tools and
    /// for bars and drills along Z alike (no outside reference read, **unverified**).
    GangSlot,
}

impl StationKind {
    /// `true` when a tool with this mount can be placed in a station of this kind.
    #[must_use]
    pub const fn accepts(self, mount: StationMountKind) -> bool {
        use StationMountKind as M;
        match self {
            Self::Od | Self::Radial => matches!(mount, M::TurretRadial),
            Self::Id | Self::Axial => matches!(mount, M::TurretAxial),
            Self::Universal => matches!(mount, M::TurretRadial | M::TurretAxial),
            Self::ToolpostBlock => {
                matches!(mount, M::Toolpost | M::TurretRadial | M::TurretAxial)
            }
            Self::GangSlot => matches!(mount, M::GangSlot | M::TurretRadial | M::TurretAxial),
        }
    }

    /// Display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Od => "OD station",
            Self::Id => "ID station",
            Self::Axial => "axial station",
            Self::Radial => "radial station",
            Self::Universal => "universal station",
            Self::ToolpostBlock => "toolpost block",
            Self::GangSlot => "gang slot",
        }
    }

    /// How many mounts the kind takes: fewer is more specific (used to keep versatile
    /// stations free in the default assignment).
    const fn breadth(self) -> u8 {
        match self {
            Self::Od | Self::Id | Self::Axial | Self::Radial => 1,
            Self::Universal | Self::ToolpostBlock | Self::GangSlot => 2,
        }
    }
}

/// The stations of a machine, numbered from 1 (pocket numbers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationLayout {
    /// Kind of each station; station `p` is `kinds[p - 1]`.
    pub kinds: Vec<StationKind>,
}

impl StationLayout {
    /// `n` stations of one kind.
    #[must_use]
    pub fn uniform(n: u32, kind: StationKind) -> Self {
        Self {
            kinds: vec![kind; n as usize],
        }
    }

    /// The layout of a tool changer when nothing more is known: universal turret
    /// stations, toolpost blocks, or gang slots.
    #[must_use]
    pub fn for_changer(changer: &ToolChanger) -> Self {
        let n = changer.stations();
        match changer {
            ToolChanger::Turret { .. } => Self::uniform(n, StationKind::Universal),
            ToolChanger::Toolpost { .. } => Self::uniform(n, StationKind::ToolpostBlock),
            ToolChanger::Gang { .. } => Self::uniform(n, StationKind::GangSlot),
        }
    }

    /// The Haas Desktop Lathe drum: three OD stations (1-3), three ID stations (4-6).
    /// The count split is from the repo's machine profile; the numbering order is
    /// **unverified**.
    #[must_use]
    pub fn haas_desktop() -> Self {
        let mut kinds = vec![StationKind::Od; 3];
        kinds.extend([StationKind::Id; 3]);
        Self { kinds }
    }

    /// The Intui lathe's turret: slots for 12 x 12 mm outside tools at the odd stations,
    /// 20 mm bores for bars and drills at the even ones (IntuiLATHE
    /// `mechanics/params/turret.yaml`).
    #[must_use]
    pub fn intui_lathe() -> Self {
        Self {
            kinds: [StationKind::Radial, StationKind::Axial].repeat(4),
        }
    }

    /// The layout of a machine profile.
    #[must_use]
    pub fn for_machine(machine: &MachineProfile) -> Self {
        if !machine.tool_changer.is_turret() {
            Self::for_changer(&machine.tool_changer)
        } else if machine.id == "haas-desktop-lathe" {
            Self::haas_desktop()
        } else if machine.id == "intui-lathe" {
            Self::intui_lathe()
        } else {
            Self::for_changer(&machine.tool_changer)
        }
    }

    /// Number of stations.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kinds.len()
    }

    /// `true` for a machine with no stations.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    /// The kind of station `pocket` (1-based), if it exists.
    #[must_use]
    pub fn kind(&self, pocket: u32) -> Option<StationKind> {
        let i = (pocket as usize).checked_sub(1)?;
        self.kinds.get(i).copied()
    }
}

/// A tool mounted in a station: library number (`T`) in pocket (`P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationAssignment {
    /// Library tool number, the `T` word of the program.
    pub tool: u32,
    /// Physical station (LinuxCNC pocket `P`), from 1.
    pub pocket: u32,
}

/// A problem with a station map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StationIssue {
    /// The pocket is not a station of the machine.
    NoSuchStation {
        /// Tool.
        tool: u32,
        /// Pocket.
        pocket: u32,
        /// Stations the machine has.
        stations: usize,
    },
    /// Two tools in one pocket.
    DuplicatePocket {
        /// Pocket.
        pocket: u32,
        /// First tool.
        first: u32,
        /// Second tool.
        second: u32,
    },
    /// One tool mounted in two pockets.
    DuplicateTool {
        /// Tool.
        tool: u32,
    },
    /// The station cannot hold the tool's mount.
    Incompatible {
        /// Tool.
        tool: u32,
        /// Pocket.
        pocket: u32,
        /// Station kind.
        station: StationKind,
        /// The tool's mount.
        mount: StationMountKind,
    },
    /// The program calls a tool that is not mounted.
    Unmounted {
        /// Tool.
        tool: u32,
    },
    /// The program calls a tool that is not in the library.
    UnknownTool {
        /// Tool.
        tool: u32,
    },
}

impl StationIssue {
    /// Message for people.
    #[must_use]
    pub fn message(&self) -> String {
        match *self {
            Self::NoSuchStation {
                tool,
                pocket,
                stations,
            } => format!(
                "tool T{tool} is assigned to pocket P{pocket}, but the machine has {stations} stations"
            ),
            Self::DuplicatePocket {
                pocket,
                first,
                second,
            } => format!("tools T{first} and T{second} are both assigned to pocket P{pocket}"),
            Self::DuplicateTool { tool } => {
                format!("tool T{tool} is assigned to more than one pocket")
            }
            Self::Incompatible {
                tool,
                pocket,
                station,
                mount,
            } => format!(
                "tool T{tool} ({}) cannot be mounted in pocket P{pocket}, an {}",
                mount.label(),
                station.label()
            ),
            Self::Unmounted { tool } => {
                format!("the program calls tool T{tool}, which is not mounted in any pocket")
            }
            Self::UnknownTool { tool } => {
                format!("the program calls tool T{tool}, which is not in the tool library")
            }
        }
    }
}

/// The tools mounted on a machine and the station of each.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolStationMap {
    /// One entry per mounted tool.
    pub assignments: Vec<StationAssignment>,
}

/// Tools of a plan that the default assignment could not place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DerivedStations {
    /// The assignment found.
    pub map: ToolStationMap,
    /// Tool numbers that fit in no free compatible station.
    pub unplaced: Vec<u32>,
    /// Tools whose station already holds another tool of the program: swap parts that the
    /// operator has to change by hand while the program runs.
    pub hand_swaps: Vec<StationAssignment>,
}

impl DerivedStations {
    /// Every placed tool with its station, the swap parts in the station they share: two
    /// tools may name one pocket.
    #[must_use]
    pub fn with_swaps(&self) -> ToolStationMap {
        let mut all = self.map.clone();
        all.assignments.extend(&self.hand_swaps);
        all
    }
}

/// A tool changed for another by hand in the station they share, while the program stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandChange {
    /// Which of the tools called the change comes before (index in the order of use).
    pub before: usize,
    /// The station.
    pub pocket: u32,
    /// The tool to take out.
    pub out: u32,
    /// The tool to put in.
    pub into: u32,
}

impl ToolStationMap {
    /// The changes by hand that calling the tools `used` in this order needs, where
    /// tools share a pocket ([`DerivedStations::with_swaps`]). The first tool called of a
    /// pocket stands in it from the start; from then on the pocket holds the last one
    /// called. Tools without a pocket need none.
    #[must_use]
    pub fn hand_changes(&self, used: impl IntoIterator<Item = u32>) -> Vec<HandChange> {
        let mut held: BTreeMap<u32, u32> = BTreeMap::new();
        let mut out = Vec::new();
        for (before, into) in used.into_iter().enumerate() {
            let Some(pocket) = self.pocket_of(into) else {
                continue;
            };
            if let Some(last) = held.insert(pocket, into).filter(|&l| l != into) {
                out.push(HandChange {
                    before,
                    pocket,
                    out: last,
                    into,
                });
            }
        }
        out
    }

    /// The pocket of library tool `tool`.
    #[must_use]
    pub fn pocket_of(&self, tool: u32) -> Option<u32> {
        self.assignments
            .iter()
            .find(|a| a.tool == tool)
            .map(|a| a.pocket)
    }

    /// The (first) tool in `pocket`.
    #[must_use]
    pub fn tool_at(&self, pocket: u32) -> Option<u32> {
        self.assignments
            .iter()
            .find(|a| a.pocket == pocket)
            .map(|a| a.tool)
    }

    /// The stations a library gives its tools ([`ToolLibrary::stations`]) on `machine`.
    /// They are stations of a turret: none on a toolpost or a gang plate, where the tools
    /// of the same set stand as the operator puts them.
    #[must_use]
    pub fn of_library(library: &ToolLibrary, machine: &MachineProfile) -> Self {
        if !machine.tool_changer.is_turret() {
            return Self::default();
        }
        Self {
            assignments: library.stations.clone(),
        }
    }

    /// The map of a LinuxCNC tool table: `T` is the tool, `P` its pocket.
    #[must_use]
    pub fn from_tool_table(entries: &[LinuxCncToolEntry]) -> Self {
        Self {
            assignments: entries
                .iter()
                .map(|e| StationAssignment {
                    tool: e.tool,
                    pocket: e.pocket,
                })
                .collect(),
        }
    }

    /// Checks the map against the machine and the tools the program calls.
    ///
    /// `library` finds tools by their library number. `used` are the tool numbers the
    /// program references; a tool whose mount is the tailstock quill needs no station.
    #[must_use]
    pub fn validate(
        &self,
        layout: &StationLayout,
        library: &[Tool],
        used: &[u32],
    ) -> Vec<StationIssue> {
        let mut out = Vec::new();
        let mut seen_pockets: Vec<StationAssignment> = Vec::new();
        let mut seen_tools = BTreeSet::new();
        for a in &self.assignments {
            if !seen_tools.insert(a.tool) {
                out.push(StationIssue::DuplicateTool { tool: a.tool });
            }
            if let Some(prev) = seen_pockets.iter().find(|p| p.pocket == a.pocket) {
                out.push(StationIssue::DuplicatePocket {
                    pocket: a.pocket,
                    first: prev.tool,
                    second: a.tool,
                });
            } else {
                seen_pockets.push(*a);
            }
            let Some(kind) = layout.kind(a.pocket) else {
                out.push(StationIssue::NoSuchStation {
                    tool: a.tool,
                    pocket: a.pocket,
                    stations: layout.len(),
                });
                continue;
            };
            if let Some(t) = library.iter().find(|t| t.number == a.tool) {
                let mount = t.station_mount();
                if !kind.accepts(mount) {
                    out.push(StationIssue::Incompatible {
                        tool: a.tool,
                        pocket: a.pocket,
                        station: kind,
                        mount,
                    });
                }
            }
        }
        for &u in used.iter().collect::<BTreeSet<_>>() {
            match library.iter().find(|t| t.number == u) {
                None => out.push(StationIssue::UnknownTool { tool: u }),
                Some(t) if t.station_mount() == StationMountKind::TailstockQuill => {}
                Some(_) if self.pocket_of(u).is_none() => {
                    out.push(StationIssue::Unmounted { tool: u });
                }
                Some(_) => {}
            }
        }
        out
    }

    /// The default map when the user gives none: the `used` tools, most constrained
    /// first, each in the most specific free compatible station. Greedy, so a plan that
    /// only a cleverer matching could fit may be reported as not fitting. Tools in the
    /// tailstock quill and tools missing from the library are left out (the latter are
    /// reported as unplaced).
    #[must_use]
    pub fn derive_default(
        layout: &StationLayout,
        library: &[Tool],
        used: &[u32],
    ) -> DerivedStations {
        Self::fill(Self::default(), Vec::new(), layout, library, used)
    }

    /// The map of a library whose tools have their own stations
    /// ([`ToolLibrary::stations`]): each of the `used` tools (in the order of use) where
    /// the library puts it, if the machine has such a station there; the others as
    /// [`Self::derive_default`] places them, and so are all on a toolpost or gang plate. When two used tools share a station, the
    /// first is mounted and the other is a [`DerivedStations::hand_swaps`].
    #[must_use]
    pub fn for_library(
        layout: &StationLayout,
        library: &ToolLibrary,
        used: &[u32],
    ) -> DerivedStations {
        let mut map = Self::default();
        let mut hand_swaps: Vec<StationAssignment> = Vec::new();
        let mut rest = Vec::new();
        for &tool in used {
            if map.pocket_of(tool).is_some() || hand_swaps.iter().any(|a| a.tool == tool) {
                continue;
            }
            let mount = library
                .tools
                .iter()
                .find(|t| t.number == tool)
                .map(Tool::station_mount);
            let home = library.station_of(tool).filter(|&p| {
                layout.kind(p).is_some_and(|kind| {
                    let turret =
                        !matches!(kind, StationKind::GangSlot | StationKind::ToolpostBlock);
                    turret && mount.is_some_and(|m| kind.accepts(m))
                })
            });
            match home {
                Some(pocket) if map.assignments.iter().any(|a| a.pocket == pocket) => {
                    hand_swaps.push(StationAssignment { tool, pocket });
                }
                Some(pocket) => map.assignments.push(StationAssignment { tool, pocket }),
                None => rest.push(tool),
            }
        }
        Self::fill(map, hand_swaps, layout, &library.tools, &rest)
    }

    /// Places `used` in the stations `map` leaves free.
    fn fill(
        mut map: Self,
        hand_swaps: Vec<StationAssignment>,
        layout: &StationLayout,
        library: &[Tool],
        used: &[u32],
    ) -> DerivedStations {
        let mut wanted: Vec<(u32, StationMountKind)> = Vec::new();
        let mut unplaced = Vec::new();
        for &u in used.iter().collect::<BTreeSet<_>>() {
            match library.iter().find(|t| t.number == u) {
                None => unplaced.push(u),
                Some(t) => {
                    let m = t.station_mount();
                    if m != StationMountKind::TailstockQuill {
                        wanted.push((u, m));
                    }
                }
            }
        }
        let options = |m: StationMountKind| layout.kinds.iter().filter(|k| k.accepts(m)).count();
        wanted.sort_by_key(|&(u, m)| (options(m), u));
        let mut taken: Vec<bool> = (1..=layout.len())
            .map(|p| map.assignments.iter().any(|a| a.pocket as usize == p))
            .collect();
        for (tool, mount) in wanted {
            let best = layout
                .kinds
                .iter()
                .enumerate()
                .filter(|&(i, k)| !taken[i] && k.accepts(mount))
                .min_by_key(|&(i, k)| (k.breadth(), i));
            if let Some((i, _)) = best {
                taken[i] = true;
                map.assignments.push(StationAssignment {
                    tool,
                    pocket: u32::try_from(i + 1).unwrap_or(u32::MAX),
                });
            } else {
                unplaced.push(tool);
            }
        }
        map.assignments.sort_by_key(|a| a.pocket);
        unplaced.sort_unstable();
        DerivedStations {
            map,
            unplaced,
            hand_swaps,
        }
    }
}
