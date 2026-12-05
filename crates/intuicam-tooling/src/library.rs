//! Tool libraries.

use crate::holder::HolderBody;
use crate::tool::{Tool, ToolKind};
use serde::{Deserialize, Serialize};

/// A named set of tools, usually what is on (or near) one machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolLibrary {
    /// Stable identifier (empty for libraries saved before it existed).
    #[serde(default)]
    pub id: String,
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

    /// The built-in libraries, the first offered first.
    #[must_use]
    pub fn builtin() -> Vec<Self> {
        vec![Self::paulimot_12mm(), Self::default_lathe()]
    }

    /// The built-in library with this id.
    #[must_use]
    pub fn builtin_by_id(id: &str) -> Option<Self> {
        Self::builtin().into_iter().find(|l| l.id == id)
    }

    /// Paulimot's nine-piece set of 12 mm toolholders with indexable carbide inserts
    /// (article 2133, "Drehmeißel-Set mit Wendeplatten, 12 mm, 9-teilig"): the holders,
    /// shanks, lengths, uses and inserts as the seller's table of technical data lists
    /// them; inserts TiN-coated carbide. The ISO 5608 holder and ISO 1832 insert codes give
    /// the cutting geometry; the parting and threading tools carry the seller's own codes,
    /// so their width, reach and pitch range are typical values for tools of this size,
    /// **unverified**.
    #[must_use]
    pub fn paulimot_12mm() -> Self {
        // The holders' bodies as measured on the seller's photo of the set (plan view,
        // tips up): across, 6.75 px/mm from the 12 mm shanks; along, the same photo's
        // lengths scaled so that SSSCR1215H09 is l1 = 100 mm (ISO 5608:2012 Table 6,
        // letter H); the other holders, coded with a dash, measure the same length.
        // About ±0.5 mm. The 12 mm offset holders measure f = 16.8–17.1, a little more
        // than the 16 of ISO 5610 holders (Hoffmann Group data sheets).
        let body = |b: f64, f: f64, l2: f64| HolderBody {
            h: 12.0,
            b,
            f,
            l1: 100.0,
            l2,
            source: "measured on the seller's photo of set 2133 (±0.5 mm)".into(),
        };
        let turning =
            |id: &str, name: &str, number, insert: &str, holder: &str, body: HolderBody| Tool {
                id: id.into(),
                name: name.into(),
                number,
                kind: ToolKind::Turning {
                    insert: insert.into(),
                    holder: holder.into(),
                    internal: false,
                    min_bore_diameter: 0.0,
                    body: Some(body),
                },
            };
        Self {
            id: "paulimot-12mm".into(),
            name: "Paulimot 12 mm set (9 tools)".into(),
            tools: vec![
                turning(
                    "sclcr-1212",
                    "SCLCR1212-06 right, turning, facing, chamfering",
                    1,
                    "CCMT060204",
                    "SCLCR1212-06",
                    body(12.0, 17.1, 15.0),
                ),
                turning(
                    "sdjcr-1212",
                    "SDJCR1212-07 right, turning",
                    2,
                    "DCMT070204",
                    "SDJCR1212-07",
                    body(12.0, 16.8, 17.0),
                ),
                turning(
                    "sdncn-1212",
                    "SDNCN1212-07 neutral, turning",
                    3,
                    "DCMT070204",
                    "SDNCN1212-07",
                    body(12.0, 6.0, 11.0),
                ),
                turning(
                    "ssscr-1215",
                    "SSSCR1215H09 right, facing and chamfering",
                    4,
                    "SCMT09T304",
                    "SSSCR1215H09",
                    body(15.0, 10.0, 11.0),
                ),
                turning(
                    "sclcl-1212",
                    "SCLCL1212-06 left, turning",
                    5,
                    "CCMT060204",
                    "SCLCL1212-06",
                    body(12.0, 16.9, 14.0),
                ),
                Tool {
                    id: "swucr-1012".into(),
                    name: "SWUCR1012J06 right, boring".into(),
                    number: 6,
                    kind: ToolKind::Turning {
                        insert: "WCMT06T304".into(),
                        holder: "SWUCR1012J06".into(),
                        internal: true,
                        // the 13 × 12 mm shank and a size 06 trigon: unverified
                        min_bore_diameter: 14.0,
                        body: None,
                    },
                },
                Tool {
                    id: "qa-1212".into(),
                    name: "QA1212R-03 parting and grooving, CK3".into(),
                    number: 7,
                    kind: ToolKind::Parting {
                        // the "-03" of the code; reach unverified
                        width: 3.0,
                        max_depth: 10.0,
                    },
                },
                Tool {
                    id: "lw-1212".into(),
                    name: "LW1212R-04 external metric threads, JCL15-120E".into(),
                    number: 8,
                    kind: ToolKind::Threading {
                        profile_angle_deg: 60.0,
                        min_pitch: 0.5,
                        max_pitch: 1.5,
                        internal: false,
                        min_bore_diameter: 0.0,
                    },
                },
                Tool {
                    id: "ln-12".into(),
                    name: "LN12R-04 internal metric threads, JCL15-120E".into(),
                    number: 9,
                    kind: ToolKind::Threading {
                        profile_angle_deg: 60.0,
                        min_pitch: 0.5,
                        max_pitch: 1.5,
                        internal: true,
                        min_bore_diameter: 14.0,
                    },
                },
            ],
        }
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
                    body: None,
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
            id: "generic-25mm".into(),
            name: "Generic 25 mm turret tools".into(),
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

    // Reference: the seller's table of technical data for set 2133 (holder, shank, length,
    // use, insert); geometry from ISO 5608 (style L 95°, J 93°, N 63°, S 45°, U 93°) and
    // ISO 1832:2017 (C 80°, D 55°, S 90°, W 80°; Table A.1 C06, D07 = 6.35 mm, S09, W06 =
    // 9.525 mm; Table B.1 02 = 2.38 mm, T3 = 3.97 mm; corner 04 = 0.4 mm).
    #[test]
    fn paulimot_set_decodes() {
        use crate::iso::{Hand, HolderSpec, InsertSpec};
        let lib = ToolLibrary::paulimot_12mm();
        assert_eq!(lib.tools.len(), 9);
        let mut numbers: Vec<u32> = lib.tools.iter().map(|t| t.number).collect();
        numbers.sort_unstable();
        assert_eq!(numbers, (1..=9).collect::<Vec<_>>());
        for (holder, insert, kapr, epsr, ic, s, hand) in [
            (
                "SCLCR1212-06",
                "CCMT060204",
                95.0,
                80.0,
                6.35,
                2.38,
                Hand::Right,
            ),
            (
                "SCLCL1212-06",
                "CCMT060204",
                95.0,
                80.0,
                6.35,
                2.38,
                Hand::Left,
            ),
            (
                "SDJCR1212-07",
                "DCMT070204",
                93.0,
                55.0,
                6.35,
                2.38,
                Hand::Right,
            ),
            (
                "SDNCN1212-07",
                "DCMT070204",
                63.0,
                55.0,
                6.35,
                2.38,
                Hand::Neutral,
            ),
            (
                "SSSCR1215H09",
                "SCMT09T304",
                45.0,
                90.0,
                9.525,
                3.97,
                Hand::Right,
            ),
            (
                "SWUCR1012J06",
                "WCMT06T304",
                93.0,
                80.0,
                9.525,
                3.97,
                Hand::Right,
            ),
        ] {
            let t = lib
                .tools
                .iter()
                .find(|t| matches!(&t.kind, ToolKind::Turning { holder: h, .. } if h == holder))
                .unwrap_or_else(|| panic!("{holder}"));
            let g = t.geometry().unwrap();
            assert!((g.entering_angle_deg - kapr).abs() < 1e-9, "{holder}");
            assert!((g.included_angle_deg - epsr).abs() < 1e-9, "{holder}");
            assert!((g.nose_radius - 0.4).abs() < 1e-9, "{holder}");
            let i = InsertSpec::parse(insert).unwrap();
            assert!(
                (i.ic - ic).abs() < 1e-9 && (i.thickness - s).abs() < 1e-9,
                "{insert}"
            );
            assert_eq!(HolderSpec::parse(holder).unwrap().hand, hand, "{holder}");
        }
        assert_eq!(ToolLibrary::builtin()[0].id, "paulimot-12mm");
        assert!(ToolLibrary::builtin_by_id("generic-25mm").is_some());
    }

    #[test]
    fn serde_round_trip() {
        let lib = ToolLibrary::default_lathe();
        let s = serde_json::to_string(&lib).unwrap();
        let back: ToolLibrary = serde_json::from_str(&s).unwrap();
        assert_eq!(back, lib);
    }
}
