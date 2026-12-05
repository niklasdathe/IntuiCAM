//! Tool libraries.

use crate::tool::{Tool, ToolKind};
use serde::{Deserialize, Serialize};

/// A named set of tools, usually what is on (or near) one machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolLibrary {
    /// Display name.
    pub name: String,
    /// Tools.
    pub tools: Vec<Tool>,
}

impl ToolLibrary {
    /// The tool with `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.id == id)
    }

    /// Tools matching a predicate.
    pub fn filter<'a>(
        &'a self,
        f: impl Fn(&Tool) -> bool + 'a,
    ) -> impl Iterator<Item = &'a Tool> + 'a {
        self.tools.iter().filter(move |t| f(t))
    }

    /// Drills, smallest first.
    #[must_use]
    pub fn drills(&self) -> Vec<&Tool> {
        let mut d: Vec<&Tool> = self
            .filter(|t| matches!(t.kind, ToolKind::Drill { .. }))
            .collect();
        d.sort_by(|a, b| drill_diameter(a).total_cmp(&drill_diameter(b)));
        d
    }

    /// A practical default library for a two-axis lathe with a 12-station turret.
    #[must_use]
    pub fn default_lathe() -> Self {
        let turning =
            |id: &str, name: &str, number, insert: &str, holder: &str, internal, min_bore| Tool {
                id: id.into(),
                name: name.into(),
                number,
                kind: ToolKind::Turning {
                    insert: insert.into(),
                    holder: holder.into(),
                    internal,
                    min_bore_diameter: min_bore,
                },
            };
        let drill = |number, d: f64| Tool {
            id: format!("drill-{d}"),
            name: format!("Drill Ø{d}"),
            number,
            kind: ToolKind::Drill {
                diameter: d,
                point_angle_deg: 118.0,
                flute_length: (d * 5.0).max(30.0),
            },
        };
        Self {
            name: "Default lathe tools".into(),
            tools: vec![
                turning(
                    "od-rough",
                    "OD roughing 95° CNMG",
                    1,
                    "CNMG 120408-PM",
                    "PCLNR 2525M12",
                    false,
                    0.0,
                ),
                turning(
                    "od-finish",
                    "OD profiling 93° VBMT",
                    2,
                    "VBMT 160404-PF",
                    "SVJBR 2525M16",
                    false,
                    0.0,
                ),
                Tool {
                    id: "od-groove-3".into(),
                    name: "OD grooving 3 mm".into(),
                    number: 3,
                    kind: ToolKind::Grooving {
                        width: 3.0,
                        corner_radius: 0.2,
                        max_depth: 6.0,
                        internal: false,
                    },
                },
                Tool {
                    id: "od-thread-60".into(),
                    name: "OD threading 60°".into(),
                    number: 4,
                    kind: ToolKind::Threading {
                        profile_angle_deg: 60.0,
                        min_pitch: 0.5,
                        max_pitch: 3.0,
                        internal: false,
                        min_bore_diameter: 0.0,
                    },
                },
                Tool {
                    id: "parting-3".into(),
                    name: "Parting blade 3 mm".into(),
                    number: 5,
                    kind: ToolKind::Parting {
                        width: 3.0,
                        max_depth: 32.0,
                    },
                },
                turning(
                    "id-rough",
                    "Boring bar 95° CCMT",
                    6,
                    "CCMT 09T304-PM",
                    "SCLCR 1616H09",
                    true,
                    16.0,
                ),
                turning(
                    "id-finish",
                    "Boring bar 93° DCMT",
                    7,
                    "DCMT 070202-PF",
                    "SDUCR 1212F07",
                    true,
                    10.0,
                ),
                // a laydown insert of size 11 on a Ø10 bar; the smallest bore and the
                // pitch range are typical catalogue values, unverified
                Tool {
                    id: "id-thread-60".into(),
                    name: "ID threading 60°".into(),
                    number: 13,
                    kind: ToolKind::Threading {
                        profile_angle_deg: 60.0,
                        min_pitch: 0.5,
                        max_pitch: 2.0,
                        internal: true,
                        min_bore_diameter: 12.0,
                    },
                },
                // an internal grooving bar; width and reach are typical catalogue values,
                // unverified
                Tool {
                    id: "id-groove-3".into(),
                    name: "ID grooving 3 mm".into(),
                    number: 14,
                    kind: ToolKind::Grooving {
                        width: 3.0,
                        corner_radius: 0.2,
                        max_depth: 3.0,
                        internal: true,
                    },
                },
                drill(8, 5.0),
                drill(9, 8.5),
                drill(10, 10.0),
                drill(11, 14.0),
                drill(12, 20.0),
            ],
        }
    }
}

fn drill_diameter(t: &Tool) -> f64 {
    match t.kind {
        ToolKind::Drill { diameter, .. } => diameter,
        _ => f64::INFINITY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_library_decodes() {
        let lib = ToolLibrary::default_lathe();
        for t in &lib.tools {
            t.geometry().unwrap_or_else(|e| panic!("{}: {e}", t.id));
        }
        let mut numbers: Vec<u32> = lib.tools.iter().map(|t| t.number).collect();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(
            numbers.len(),
            lib.tools.len(),
            "turret stations must be unique"
        );
        assert_eq!(lib.drills().first().map(|t| t.id.as_str()), Some("drill-5"));
    }

    #[test]
    fn serde_round_trip() {
        let lib = ToolLibrary::default_lathe();
        let s = serde_json::to_string(&lib).unwrap();
        let back: ToolLibrary = serde_json::from_str(&s).unwrap();
        assert_eq!(back, lib);
    }
}
