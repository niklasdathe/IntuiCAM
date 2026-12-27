//! Tool libraries.

use crate::drill_holder::{
    AdapterKind, DrillHolder, DrillHolderKind, ErColletSize, ErNutType, StationMountKind,
};
use crate::holder::HolderBody;
use crate::station::StationAssignment;
use crate::tool::{Tool, ToolKind};
use serde::{Deserialize, Serialize};

/// A tool a plan asks for because the library has none for the job.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingTool {
    /// A stub drill (DIN 1897) that opens the bore.
    Drill {
        /// Its diameter (mm).
        diameter: f64,
    },
    /// A 90° spotting drill, which breaks the edge of a drilled hole.
    SpottingDrill,
    /// A face grooving tool for a ring-shaped recess.
    FaceGrooving {
        /// Insert width (mm).
        width: f64,
        /// Depth it must reach (mm).
        depth: f64,
        /// Outside diameter (mm) of the groove its support must fit.
        diameter: f64,
    },
    /// A grooving blade whose end is a half circle, for a groove with a round floor (#710).
    RoundGrooving {
        /// Radius of its end (mm), half its width.
        radius: f64,
        /// Depth it must reach (mm).
        depth: f64,
    },
}

/// End radii (mm) of full-radius grooving blades asked for: inserts 2 to 6 mm wide, as the
/// makers list them (from memory, **unverified**).
pub const ROUND_BLADE_RADII: [f64; 5] = [1.0, 1.5, 2.0, 2.5, 3.0];

/// Insert widths (mm) asked for: the usual sizes a small spindle can plunge at full width.
const FACE_WIDTHS: [f64; 5] = [1.0, 1.5, 2.0, 2.5, 3.0];

impl MissingTool {
    /// The face grooving tool for a recess `width` wide and `depth` deep whose outer wall
    /// has `diameter` (mm); `None` for one narrower than any insert.
    #[must_use]
    pub fn for_face_recess(width: f64, depth: f64, diameter: f64) -> Option<Self> {
        let width = FACE_WIDTHS.into_iter().rev().find(|w| *w <= width + 1e-3)?;
        Some(Self::FaceGrooving {
            width,
            depth,
            diameter,
        })
    }
}

impl std::fmt::Display for MissingTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Drill { diameter } => write!(f, "Ø{diameter:.1} mm drill"),
            Self::SpottingDrill => write!(f, "90° spotting drill"),
            Self::FaceGrooving {
                width,
                depth,
                diameter,
            } => write!(
                f,
                "{width:.1} mm face grooving tool, {depth:.1} mm deep at Ø{diameter:.1}"
            ),
            Self::RoundGrooving { radius, depth } => write!(
                f,
                "full-radius grooving blade R{radius:.1}, {depth:.1} mm deep"
            ),
        }
    }
}

/// What [`ToolLibrary::with_held_like`] changes of a drill.
struct DrillShape {
    diameter: f64,
    point_angle_deg: f64,
    flute_length: f64,
}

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
    /// The turret station each tool belongs in, when the set is made for one turret.
    /// Tools that share a station are swap parts: they share its holder, one is in it at
    /// a time and the operator changes them by hand. The first one listed is the one that
    /// normally stands there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stations: Vec<StationAssignment>,
}

/// Two centre drills to DIN 333 form A, numbered from `number`, for tailstock support (#332):
/// 2.5 with a shank Ø6.3, 45 mm long, and for small ends (#456) 1.6 with a shank Ø4, 35.5 mm
/// long (Hoffmann Group article 111000); 20 and 15 mm out of the chuck are estimates.
fn centre_drills(number: u32, chuck: &str, holder: &DrillHolder) -> [Tool; 2] {
    [(number, 3, 6.3, 20.0), (number + 1, 1, 4.0, 15.0)].map(
        |(number, size, shank_diameter, stickout)| {
            let hole = crate::CentreHole::sizes()[size];
            Tool {
                id: format!("centre-drill-a{}", hole.pilot_diameter),
                name: format!("Centre drill DIN 333 A{} ({chuck})", hole.pilot_diameter),
                number,
                kind: ToolKind::CentreDrill {
                    hole,
                    shank_diameter,
                    stickout,
                    holder: Some(holder.clone()),
                },
            }
        },
    )
}

impl ToolLibrary {
    /// Whether it has a left-hand outside turning tool (ISO 5608 position 5, `L`), which
    /// turns towards the tailstock behind a shoulder.
    #[must_use]
    pub fn turns_back(&self) -> bool {
        self.tools.iter().any(|t| {
            matches!(&t.kind, ToolKind::Turning { internal: false, holder, .. }
                if crate::iso::HolderSpec::parse(holder).is_ok_and(|h| h.hand == crate::iso::Hand::Left))
        })
    }

    /// Whether it has a centre drill, without which no tailstock centre can hold the part.
    #[must_use]
    pub fn drills_centres(&self) -> bool {
        let mut kinds = self.tools.iter().map(|t| &t.kind);
        kinds.any(|k| matches!(k, ToolKind::CentreDrill { .. }))
    }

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

    /// The station tool number `tool` belongs in ([`Self::stations`]).
    #[must_use]
    pub fn station_of(&self, tool: u32) -> Option<u32> {
        self.stations
            .iter()
            .find(|a| a.tool == tool)
            .map(|a| a.pocket)
    }

    /// The tools of station `pocket`: the one that normally stands there, then its swap
    /// parts.
    pub fn at_station(&self, pocket: u32) -> impl Iterator<Item = &Tool> {
        self.stations
            .iter()
            .filter(move |a| a.pocket == pocket)
            .filter_map(|a| self.tools.iter().find(|t| t.number == a.tool))
    }

    /// Drills, smallest first (no spotting drills).
    #[must_use]
    pub fn drills(&self) -> Vec<&Tool> {
        let mut d: Vec<&Tool> = self.filter(|t| t.kind.hole_diameter().is_some()).collect();
        d.sort_by(|a, b| drill_diameter(a).total_cmp(&drill_diameter(b)));
        d
    }

    /// The stub drill (DIN 1897, sizes in steps of 0.1 mm) to get for a hole of `diameter`
    /// that no drill of this library makes: the nearest size `makes` accepts, the smaller
    /// of two as near. `None` when the library has no drill whose holder it could use.
    #[must_use]
    pub fn drill_to_get(&self, diameter: f64, makes: impl Fn(f64) -> bool) -> Option<f64> {
        self.drills().first()?;
        (10..=130)
            .map(|tenths| f64::from(tenths) / 10.0)
            .filter(|d| makes(*d))
            .min_by(|a, b| {
                let off = |d: f64| ((d - diameter).abs() * 1e6).round();
                off(*a).total_cmp(&off(*b)).then(a.total_cmp(b))
            })
    }

    /// This library with `tool` added: [`Self::with_drill`], or the spotting drill, held in
    /// the chuck of the largest drill. Unchanged where that is not possible or it is there.
    #[must_use]
    pub fn with_missing(&self, tool: MissingTool) -> Self {
        if let MissingTool::Drill { diameter } = tool {
            return self.with_drill(diameter);
        }
        if let MissingTool::FaceGrooving {
            width,
            depth,
            diameter,
        } = tool
        {
            return self.with_face_tool(width, depth, diameter);
        }
        if let MissingTool::RoundGrooving { radius, depth } = tool {
            return self.with_round_blade(radius, depth);
        }
        let Some(like) = self.drills().pop() else {
            return self.clone();
        };
        if self.tools.iter().any(|t| t.kind.is_spotting_drill()) {
            return self.clone();
        }
        self.with_held_like(
            like,
            "spotting-drill-90",
            "Spotting drill 10 mm 90°",
            |k| {
                // Reference: Hoffmann Group article 112000-10 (HSS-E): Ø10, 90°, flutes 25,
                // 89 long
                (k.diameter, k.point_angle_deg, k.flute_length) = (10.0, 90.0, 25.0);
            },
        )
    }

    /// This library with a face grooving tool added. Unchanged when it has one of that size.
    fn with_face_tool(&self, width: f64, max_depth: f64, diameter: f64) -> Self {
        let kind = ToolKind::FaceGrooving {
            width,
            corner_radius: 0.2,
            max_depth,
            min_diameter: diameter,
            max_diameter: diameter,
        };
        let mut out = self.clone();
        if !self.tools.iter().any(|t| t.kind == kind) {
            out.tools.push(Tool {
                id: format!("face-groove-{width:.1}-{diameter:.1}"),
                name: format!("Face grooving {width:.1} mm at diameter {diameter:.1}, to get"),
                number: 1 + self.tools.iter().map(|t| t.number).max().unwrap_or(0),
                kind,
            });
        }
        out
    }

    /// This library with a full-radius grooving blade added. Unchanged when it has one of that
    /// size.
    fn with_round_blade(&self, radius: f64, max_depth: f64) -> Self {
        let kind = ToolKind::Grooving {
            width: 2.0 * radius,
            corner_radius: radius,
            max_depth,
            internal: false,
            min_bore_diameter: 0.0,
            body: None,
        };
        let mut out = self.clone();
        if !self.tools.iter().any(|t| t.kind == kind) {
            out.tools.push(Tool {
                id: format!("round-groove-{radius:.1}"),
                name: format!("Full-radius grooving R{radius:.1}, to get"),
                number: 1 + self.tools.iter().map(|t| t.number).max().unwrap_or(0),
                kind,
            });
        }
        out
    }

    /// This library with a stub drill of `diameter` mm (DIN 1897) added, held like its drill
    /// of the nearest size and in the same station. Unchanged when it has that size already,
    /// has no drill to take the holder from, or the size is not in the series.
    #[must_use]
    pub fn with_drill(&self, diameter: f64) -> Self {
        let off = |t: &&Tool| (drill_diameter(t) - diameter).abs();
        let Some(like) = self
            .drills()
            .into_iter()
            .min_by(|a, b| off(a).total_cmp(&off(b)))
        else {
            return self.clone();
        };
        let Some(flutes) = stub_drill_flutes(diameter) else {
            return self.clone();
        };
        if off(&like) < 1e-6 {
            return self.clone();
        }
        let name = format!("Drill {diameter:.1} mm DIN 1897");
        self.with_held_like(like, &format!("drill-{diameter:.1}"), &name, |k| {
            (k.diameter, k.point_angle_deg, k.flute_length) = (diameter, 118.0, flutes);
        })
    }

    /// This library with a drill added that is held like `like`, as far out of the chuck
    /// beyond its flutes and in the same station.
    fn with_held_like(
        &self,
        like: &Tool,
        id: &str,
        name: &str,
        shape: impl Fn(&mut DrillShape),
    ) -> Self {
        let mut out = self.clone();
        let mut tool = like.clone();
        tool.id = id.into();
        tool.name = format!("{name}, to get");
        tool.number = 1 + self.tools.iter().map(|t| t.number).max().unwrap_or(0);
        if let ToolKind::Drill {
            diameter,
            point_angle_deg,
            flute_length,
            holder,
            material,
        } = &mut tool.kind
        {
            let mut k = DrillShape {
                diameter: *diameter,
                point_angle_deg: *point_angle_deg,
                flute_length: *flute_length,
            };
            shape(&mut k);
            if let Some(out) = holder.as_mut().and_then(|h| h.stickout.as_mut()) {
                *out += k.flute_length - *flute_length;
            }
            (*diameter, *point_angle_deg, *flute_length) =
                (k.diameter, k.point_angle_deg, k.flute_length);
            *material = crate::DrillMaterial::Hss;
        }
        if let Some(pocket) = self.station_of(like.number) {
            out.stations.push(StationAssignment {
                tool: tool.number,
                pocket,
            });
        }
        out.tools.push(tool);
        out
    }

    /// The built-in libraries, the first offered first.
    #[must_use]
    pub fn builtin() -> Vec<Self> {
        vec![
            Self::paulimot_12mm(),
            Self::default_lathe(),
            Self::paulimot_12mm_with_drills(),
            Self::intui_standard(),
        ]
    }

    /// The Intui lathe's standard set: seven tools that stay in its eight-place turret,
    /// and the drills and thread tools swapped in to suit the hole or thread
    /// ([`Self::stations`]). Generated from IntuiLATHE's `mechanics/params/tools.yaml`,
    /// which names the source of every dimension (makers' data, some assumed, none
    /// measured); see `assets/tools/standard/README.md`.
    ///
    /// # Panics
    ///
    /// Never: the built-in file is read by a test.
    #[must_use]
    pub fn intui_standard() -> Self {
        serde_json::from_str(include_str!("../../../assets/tools/standard/library.json"))
            .expect("the built-in standard library")
    }

    /// The tools a machine comes with: the standard set on the Intui lathe, else the first
    /// built-in library (#673). What the planner starts with, never a limit.
    #[must_use]
    pub fn for_machine(machine: &crate::MachineProfile) -> Self {
        if machine.id == "intui-lathe" {
            Self::intui_standard()
        } else {
            Self::builtin().swap_remove(0)
        }
    }

    /// Whether it is a built-in library as it comes, without changes of the user's.
    #[must_use]
    pub fn is_builtin(&self) -> bool {
        Self::builtin_by_id(&self.id).is_some_and(|l| l == *self)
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
    // The LN12R-04 neck half-width 6.28 mm is a measurement, not 2π.
    #[allow(clippy::approx_constant)]
    pub fn paulimot_12mm() -> Self {
        // The holders as measured on the seller's photo of the set (plan view, tips up),
        // by tests/reference/tooling/paulimot_photo.py: across, 6.75 px/mm from the 12 mm
        // shanks; along, the same photo's lengths scaled so that SSSCR1215H09 is
        // l1 = 100 mm (ISO 5608:2012 Table 6, letter H); the other holders, coded with a
        // dash, measure the same length. About ±0.5 mm. `plan` is each holder's measured
        // outline (rows [s, c_lo, c_hi] about the nose centre, see HolderBody::plan): the
        // steps from head to shank, and the heads relieved behind the inserts; b, f and
        // l2 only describe it. The 12 mm offset holders measure f = 16.8–17.1, a little
        // more than the 16 of ISO 5610 holders (Hoffmann Group data sheets).
        // TODO(measure): the photo-measured dimensions below (b, f, l1, l2 and each
        // `plan` row, ±0.5 mm) await the owner's caliper measurement of the real set.
        // SCLCR1212-06, SCLCL1212-06 and QA1212R-03 are measured: their bodies are
        // replaced by `apply_paulimot_measurements` from the measurement files in
        // assets/tools/solidcraft/measurements/; the rest follow as they are measured.
        const PHOTO: &str = "measured on the seller's photo of set 2133 (±0.5 mm)";
        // the owner measured the 12 mm shanks of the set at 11.9 mm (2026-12-13) and asked
        // for 11.9 on every shank near 12 mm
        let body = |b: f64, f: f64, l2: f64, plan: &[[f64; 3]]| HolderBody {
            h: 11.9,
            b,
            f,
            l1: 100.0,
            l2,
            source: PHOTO.into(),
            plan: plan.to_vec(),
            round: false,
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
        let mut lib = Self {
            stations: Vec::new(),
            id: "paulimot-12mm".into(),
            name: "Paulimot 12 mm set (9 tools)".into(),
            tools: vec![
                turning(
                    "sclcr-1212",
                    "SCLCR1212-06 right, turning, facing, chamfering",
                    1,
                    "CCMT060204",
                    "SCLCR1212-06",
                    // the head's left side shows dark below the insert (a side face
                    // seen at a slant), kept: an envelope
                    body(
                        11.9,
                        17.1,
                        16.7,
                        &[
                            [0.0, 0.34, 6.56],
                            [1.0, 0.13, 7.16],
                            [1.0, 0.13, 12.49],
                            [1.25, 0.07, 12.49],
                            [2.5, -0.2, 13.68],
                            [2.75, -0.25, 13.81],
                            [5.75, 0.19, 15.44],
                            [6.75, 1.38, 15.98],
                            [8.25, 1.38, 16.79],
                            [14.25, 1.38, 16.79],
                            [15.0, 1.97, 16.79],
                            [16.0, 3.75, 16.79],
                            [16.75, 4.34, 16.79],
                            [16.75, 4.65, 16.65],
                            [99.07, 4.65, 16.65],
                        ],
                    ),
                ),
                turning(
                    "sdjcr-1212",
                    "SDJCR1212-07 right, turning",
                    2,
                    "DCMT070204",
                    "SDJCR1212-07",
                    body(
                        11.9,
                        16.8,
                        18.9,
                        &[
                            [0.0, -0.4, 0.93],
                            [2.25, -0.4, 4.64],
                            [5.25, -0.4, 8.35],
                            [7.5, -0.4, 12.05],
                            [8.25, -0.4, 13.83],
                            [10.0, -0.4, 16.2],
                            [10.0, -0.4, 16.36],
                            [16.75, -0.4, 16.36],
                            [17.75, 1.7, 16.36],
                            [18.5, 3.62, 16.36],
                            [18.5, 3.97, 15.97],
                            [100.05, 3.97, 15.97],
                        ],
                    ),
                ),
                turning(
                    "sdncn-1212",
                    "SDNCN1212-07 neutral, turning",
                    3,
                    "DCMT070204",
                    "SDNCN1212-07",
                    body(
                        11.9,
                        6.0,
                        13.4,
                        &[
                            [0.0, -0.42, 0.62],
                            [5.0, -3.67, 3.6],
                            [6.25, -3.54, 3.6],
                            [8.0, -3.36, 4.47],
                            [11.0, -5.43, 5.98],
                            [11.0, -5.63, 6.37],
                            [98.08, -5.63, 6.37],
                        ],
                    ),
                ),
                turning(
                    "ssscr-1215",
                    "SSSCR1215H09 right, facing and chamfering",
                    4,
                    "SCMT09T304",
                    "SSSCR1215H09",
                    body(
                        15.0,
                        10.0,
                        10.9,
                        &[
                            [0.0, -0.76, 0.88],
                            [5.25, -6.2, 5.87],
                            [5.75, -6.72, 6.02],
                            [7.75, -5.87, 6.6],
                            [10.5, -5.87, 9.39],
                            [10.5, -5.32, 9.68],
                            [100.05, -5.32, 9.68],
                        ],
                    ),
                ),
                turning(
                    "sclcl-1212",
                    "SCLCL1212-06 left, turning",
                    5,
                    "CCMT060204",
                    "SCLCL1212-06",
                    body(
                        11.9,
                        16.9,
                        16.2,
                        &[
                            [0.0, -6.27, 0.25],
                            [0.5, -6.56, 0.19],
                            [0.5, -10.11, 0.19],
                            [0.75, -10.11, 0.16],
                            [0.75, -12.18, 0.16],
                            [1.0, -12.18, 0.13],
                            [1.5, -13.21, 0.07],
                            [7.75, -16.56, -0.67],
                            [13.75, -16.56, -1.38],
                            [15.75, -16.56, -4.03],
                            [15.75, -16.14, -4.14],
                            [99.49, -16.14, -4.14],
                        ],
                    ),
                ),
                Tool {
                    id: "swucr-1012".into(),
                    name: "SWUCR1012J06 right, boring".into(),
                    number: 6,
                    kind: ToolKind::Turning {
                        insert: "WCMT06T304".into(),
                        holder: "SWUCR1012J06".into(),
                        internal: true,
                        // Paulimot article 2285, SWUCR1012J06: minimum bore Ø17 mm.
                        // https://www.paulimot.de/drehmeissel/swucr1012j06
                        // TODO(measure): the head's width, height (h = 10 is from the
                        // code) and tip height above the shank underside. On the photo
                        // the far corner stands 0.063 mm beyond the Ø17 wall, within
                        // ±0.5 mm; until measured, Paulimot's Ø17 stays the limit.
                        min_bore_diameter: 17.0,
                        // the plan along the bar: s is z, c is −r (the insert's corner
                        // stands out 3.5 mm beyond the bar's side towards the bore wall)
                        body: Some(HolderBody {
                            h: 10.0,
                            b: 12.0,
                            f: 15.7,
                            l1: 106.0,
                            l2: 13.4,
                            source: "measured on the seller's photo of set 2133 (±0.5 mm; \
                                     l1 106, where the length letter J would be 110; h from \
                                     the code, unverified)"
                                .into(),
                            plan: vec![
                                [1.5, 10.71, 14.12],
                                [1.75, 10.59, 14.71],
                                [2.75, 10.12, 15.11],
                                [3.25, 9.68, 15.3],
                                [9.5, 4.19, 15.3],
                                [13.0, 3.75, 15.3],
                                [13.0, 3.45, 15.45],
                                [105.8, 3.45, 15.45],
                            ],
                            round: false,
                        }),
                    },
                },
                Tool {
                    id: "qa-1212".into(),
                    name: "QA1212R-03 parting and grooving, CK3".into(),
                    number: 7,
                    kind: ToolKind::Parting {
                        // the "-03" of the code; the reach where the head starts to
                        // widen, measured on the photo
                        width: 3.0,
                        max_depth: 9.5,
                        // the blade under the insert held to the insert's width (its side
                        // clearance is finer than the photo shows); the head widens at a
                        // slant from 9.5 mm and steps to the shank at 33 mm
                        body: Some(body(
                            11.9,
                            12.15,
                            33.1,
                            &[
                                [4.75, -0.1, 2.86],
                                [9.5, -0.1, 2.86],
                                [9.75, -0.69, 3.09],
                                [11.25, -0.84, 4.47],
                                [19.5, -0.84, 12.05],
                                [31.75, -0.84, 12.05],
                                [33.0, 0.05, 12.05],
                                [33.0, 0.34, 12.34],
                                [99.51, 0.34, 12.34],
                            ],
                        )),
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
                        // the clamp from 4 mm behind the tip, its top slanting back to
                        // the right; a block stands out on the left at 17–21 mm
                        body: Some(body(
                            11.9,
                            13.9,
                            22.3,
                            &[
                                [4.0, -1.93, 3.11],
                                [6.75, -1.93, 6.37],
                                [9.0, -1.93, 11.41],
                                [10.5, -1.93, 13.93],
                                [16.5, -1.93, 13.93],
                                [17.75, -2.52, 13.93],
                                [21.0, -2.52, 13.93],
                                [21.25, -2.52, 13.93],
                                [21.25, -0.3, 13.93],
                                [21.5, -0.3, 13.93],
                                [21.5, 0.89, 13.93],
                                [22.25, 1.18, 13.93],
                                [22.25, 1.48, 13.48],
                                [99.0, 1.48, 13.48],
                            ],
                        )),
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
                        // Reference: the owner's own SolidCraft model of the bar
                        // (assets/tools/solidcraft/owner/ln12r-04.sc, 2026-12-14): the
                        // smallest circle through the thread tip that holds the head's
                        // section with its clamp and screw has a 22.52 mm diameter.
                        min_bore_diameter: 22.6,
                        // the plan along the bar from the owner's model, about the thread
                        // tip (2.03 mm behind the head's front face): the insert seat
                        // bulges to 1.93 mm from the tip, the 14.9 mm head, the Ø13.8 neck
                        // from 10.18 to 47.73 mm, then the 14.9 mm shank
                        body: Some(HolderBody {
                            h: 11.9,
                            b: 14.9,
                            f: 20.63,
                            l1: 107.98,
                            l2: 48.23,
                            source: "the owner's SolidCraft model of the bar, from caliper \
                                     measurements (2026-12-14)"
                                .into(),
                            plan: vec![
                                [-2.03, 4.97, 20.63],
                                [-0.23, 1.93, 20.63],
                                [0.18, 1.93, 20.63],
                                [1.98, 4.98, 20.63],
                                [2.68, 5.73, 20.63],
                                [9.68, 5.73, 20.63],
                                [10.18, 6.28, 20.08],
                                [47.73, 6.28, 20.08],
                                [48.23, 5.73, 20.63],
                                [107.98, 5.73, 20.63],
                            ],
                            round: false,
                        }),
                    },
                },
            ],
        };
        lib.apply_paulimot_measurements();
        lib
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
        // a round bar, its axis `f` from the cutting corner: rows of distance from the
        // cutting corner along the bar and diameter
        let round_bar = |f: f64, rows: &[[f64; 2]], nose: f64, source: &str| HolderBody {
            h: rows[0][1],
            b: rows[0][1],
            f,
            l1: rows[rows.len() - 1][0],
            l2: rows[1][0],
            source: source.into(),
            plan: rows
                .iter()
                .map(|&[s, d]| [s - nose, f - nose - d / 2.0, f - nose + d / 2.0])
                .collect(),
            round: true,
        };
        let drill = |number, d: f64, flute_length: f64, collet: ErColletSize| Tool {
            id: format!("drill-{d}"),
            name: format!("Drill Ø{d} ({collet})"),
            number,
            kind: ToolKind::Drill {
                material: crate::DrillMaterial::Hss,
                diameter: d,
                point_angle_deg: 118.0,
                flute_length,
                holder: Some(DrillHolder::er_collet_turret(collet)),
            },
        };
        let mut library = Self {
            stations: Vec::new(),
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
                        min_bore_diameter: 0.0,
                        body: None,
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
                        body: None,
                    },
                },
                Tool {
                    id: "parting-3".into(),
                    name: "Parting blade 3 mm".into(),
                    number: 5,
                    kind: ToolKind::Parting {
                        width: 3.0,
                        max_depth: 32.0,
                        body: None,
                    },
                },
                // smallest bores: Hoffmann Group articles 250036 16/09 and 260724 16/09
                // (A16, insert 09T3, Ø20); the Ø8 bar with insert 0602 enters Ø10 (Sandvik
                // and Garant, as in IntuiLATHE's `mechanics/params/tools.yaml`)
                turning(
                    "id-rough",
                    "Boring bar 95° CCMT",
                    6,
                    "CCMT 09T304-PM",
                    "A16R-SCLCR09",
                    true,
                    20.0,
                ),
                turning(
                    "id-finish",
                    "Boring bar 95° CCMT, small",
                    7,
                    "CCMT 060202-PF",
                    "A08H-SCLCR06",
                    true,
                    10.0,
                ),
                // Carmex SIR 0010 K11, a laydown insert of size 11: neck Ø10 and 25 long,
                // shank Ø16, 125 long, smallest bore Ø12 (as its sellers list it); where
                // the neck stands to the tip and the pitch range are assumed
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
                        body: Some(round_bar(
                            6.5,
                            &[[-1.5, 10.0], [23.5, 10.0], [23.5, 16.0], [123.5, 16.0]],
                            0.0,
                            "Carmex SIR 0010 K11: neck, reach, shank, length and smallest \
                             bore read; f and the front end 1.5 before the tip assumed",
                        )),
                    },
                },
                // Hoffmann Group article 274170 20/3, a bar for grooving: 3 mm wide and
                // deep, from Ø16 (its text says Ø14 as well), 30 out of the shank Ø20, 88
                // long; the neck's thickness and place are assumed: as deep behind the edge
                // as it grooves, and 0.4 mm clear of the far wall of a Ø16 bore
                Tool {
                    id: "id-groove-3".into(),
                    name: "ID grooving 3 mm".into(),
                    number: 14,
                    kind: ToolKind::Grooving {
                        width: 3.0,
                        corner_radius: 0.2,
                        max_depth: 3.0,
                        internal: true,
                        min_bore_diameter: 16.0,
                        body: Some(round_bar(
                            9.4,
                            &[[0.1, 12.4], [30.0, 12.4], [30.0, 20.0], [88.0, 20.0]],
                            0.2,
                            "Hoffmann 274170 20/3: groove, smallest bore, reach, shank and \
                             length read; neck diameter, f and the 0.1 the edge stands in \
                             front of the neck assumed",
                        )),
                    },
                },
                // Typical DIN 340 long-series / DIN 1869-1 extra-long flute lengths
                // for production turret work (unverified).
                drill(8, 5.0, 85.0, ErColletSize::Er16),
                drill(9, 8.5, 110.0, ErColletSize::Er16),
                drill(10, 10.0, 180.0, ErColletSize::Er16),
                drill(11, 14.0, 180.0, ErColletSize::Er25),
                drill(12, 20.0, 210.0, ErColletSize::Er32),
            ],
        };
        let holder = DrillHolder::er_collet_turret(ErColletSize::Er16);
        library.tools.extend(centre_drills(15, "ER16", &holder));
        library
    }

    /// The owner's caliper measurements of the real Paulimot holders (2026-12-12, the
    /// SolidCraft measurement files in `assets/tools/solidcraft/measurements/`) replace
    /// the photo-measured bodies of the tools measured so far: their plan is built from
    /// the measured outline by [`crate::solidcraft::measured_body`]. The parting blade
    /// also takes its measured insert width and the reach of its 2.5 mm neck, to where
    /// its inside radius starts.
    fn apply_paulimot_measurements(&mut self) {
        const MEASURED: [(&str, &str, &str); 6] = [
            (
                "sclcr-1212",
                "2026-12-12",
                include_str!("../../../assets/tools/solidcraft/measurements/sclcr-1212.json"),
            ),
            (
                "sclcl-1212",
                "2026-12-12",
                include_str!("../../../assets/tools/solidcraft/measurements/sclcl-1212.json"),
            ),
            (
                "qa-1212",
                "2026-12-12",
                include_str!("../../../assets/tools/solidcraft/measurements/qa-1212.json"),
            ),
            (
                "ssscr-1215",
                "2026-12-13",
                include_str!("../../../assets/tools/solidcraft/measurements/ssscr-1215.json"),
            ),
            (
                "sdjcr-1212",
                "2026-12-13",
                include_str!("../../../assets/tools/solidcraft/measurements/sdjcr-1212.json"),
            ),
            (
                "sdncn-1212",
                "2026-12-13",
                include_str!("../../../assets/tools/solidcraft/measurements/sdncn-1212.json"),
            ),
        ];
        for (id, date, text) in MEASURED {
            let ov = crate::solidcraft::parse_measurements(text).expect("measurement file");
            let Some(tool) = self.tools.iter_mut().find(|t| t.id == id) else {
                continue;
            };
            let source = format!(
                "caliper-measured by the owner on the real tool, {date} \
                 (assets/tools/solidcraft/measurements/{id}.json, ±0.05 mm)"
            );
            let body = crate::solidcraft::measured_body(tool, &ov, &source)
                .expect("a measured holder body");
            match &mut tool.kind {
                ToolKind::Turning { body: b, .. } => *b = Some(body),
                ToolKind::Parting {
                    width,
                    max_depth,
                    body: b,
                } => {
                    *width = ov["w"];
                    // the neck keeps its width to where its inside radius starts
                    let st =
                        ov["right_straight_to"] - ov.get("right_neck_r").copied().unwrap_or(0.0);
                    *max_depth = (st * 100.0).round() / 100.0;
                    *b = Some(body);
                }
                _ => {}
            }
        }
    }

    /// The Paulimot 12 mm turning set (tools 1–9) extended with twist drills held in a
    /// DIN 228-1 MT2 (MK2) keyless drill chuck, an ISO 15488 ER20 toolpost collet block,
    /// and Ø16/18 mm DIN 1897 stub drills in an axial ER32 holder.
    #[must_use]
    pub fn paulimot_12mm_with_drills() -> Self {
        let mut tools = Self::paulimot_12mm().tools;
        // DIN 1897 HSS type N, 118°: l2 per diameter range from DIN 1897:2006-11 Table 1
        // (checked against the owner's copy); the PTG catalogue table agrees.
        // https://www.bachgmbh.de/Spiralbohrer-HSS-DIN-1897-Typ-N-blank-1600-mm
        let mk2_drill = |number, d: f64, flute_length: f64| Tool {
            id: format!("drill-{d}-mk2"),
            name: format!("DIN 1897 stub drill Ø{d} (MK2 chuck)"),
            number,
            kind: ToolKind::Drill {
                material: crate::DrillMaterial::Hss,
                diameter: d,
                point_angle_deg: 118.0,
                flute_length,
                holder: Some(DrillHolder::mk2_chuck_13mm()),
            },
        };
        tools.push(mk2_drill(10, 5.0, 26.0));
        tools.push(mk2_drill(11, 8.5, 37.0));
        tools.push(mk2_drill(12, 10.0, 43.0));
        tools.push(mk2_drill(13, 12.0, 51.0));
        tools.push(Tool {
            id: "drill-13-er20".into(),
            name: "DIN 1897 stub drill Ø13 (ER20 toolpost)".into(),
            number: 14,
            kind: ToolKind::Drill {
                material: crate::DrillMaterial::Hss,
                diameter: 13.0,
                point_angle_deg: 118.0,
                flute_length: 51.0,
                holder: Some(DrillHolder::er_collet_toolpost(ErColletSize::Er20, 12.0)),
            },
        });
        // ATORN 11051266, DIN 1897: Ø18 x 123 overall, 62 mm flute, 118° point.
        // https://www.hahn-kolb.de/ATORN-Twist-drill-bit-HSS-type-N-DIN-1897-180-mm-x-123-mm-x-62-mm-118/11051266.sku/en/US/EUR/
        // Santool 13-7812-25-32-50: Ø25 x 50 shank, Ø50 x 50 head envelope.
        // https://www.shop.santool.de/en/collet-chuck-er-32-cyl-o-25-x-50.html
        // Paulimot 11038: ER32 collet Ø17–18 mm.
        // https://www.paulimot.de/fraesen/spannzangen/er-spannzangen/er32/656/er32-spannzange-spannbereich-17-bis-18-mm
        // The cylindrical head is a conservative envelope; the nut/body split is
        // estimated (24 + 26 mm). Stickout assumes the 61 mm unfluted shank can
        // be inserted fully; verify available insertion depth and actual gauge
        // length on the installed assembly before using the model on a machine.
        tools.push(Tool {
            id: "drill-18-er32".into(),
            name: "ATORN stub drill Ø18 (ER32 axial, Ø25 shank)".into(),
            number: 15,
            kind: ToolKind::Drill {
                material: crate::DrillMaterial::Hss,
                diameter: 18.0,
                point_angle_deg: 118.0,
                flute_length: 62.0,
                holder: Some(DrillHolder {
                    kind: DrillHolderKind::ErColletChuck {
                        collet: ErColletSize::Er32,
                        nut: ErNutType::Standard,
                        body_diameter: 50.0,
                        body_length: 26.0,
                        adapter: Some(AdapterKind::TurretSleeve {
                            outer_diameter: 25.0,
                            length: 50.0,
                            flange_diameter: None,
                            flange_length: 0.0,
                        }),
                    },
                    // TODO(measure): the ER32 nut/body split and the installed
                    // stickout of both drills, from the owner's assembly.
                    stickout: Some(62.0),
                    mount: StationMountKind::TurretAxial,
                    source: "Santool 13-7812-25-32-50 (Ø50 x 50 head, Ø25 x 50 shank); Paulimot 11038 ER32 Ø17–18; nut/body split and installed stickout unverified".into(),
                }),
            },
        });
        // PTG 218971600: DIN 1897 Ø16 x 115 overall, 58 mm flute, 118°.
        // Reuse the ER32 axial holder with a matching Ø16 collet, not the Ø18 collet.
        let mut holder = tools
            .last()
            .expect("ER32 drill")
            .drill_holder()
            .expect("ER32 holder")
            .clone();
        holder.stickout = Some(58.0);
        holder.source = "Santool 13-7812-25-32-50; ER32 Ø16 collet; nut/body split and installed stickout unverified".into();
        tools.push(Tool {
            id: "drill-16-er32".into(),
            name: "DIN 1897 stub drill Ø16 (ER32 axial, Ø25 shank)".into(),
            number: 16,
            kind: ToolKind::Drill {
                material: crate::DrillMaterial::Hss,
                diameter: 16.0,
                point_angle_deg: 118.0,
                flute_length: 58.0,
                holder: Some(holder),
            },
        });
        tools.extend(centre_drills(
            17,
            "MK2 chuck",
            &DrillHolder::mk2_chuck_13mm(),
        ));
        Self {
            stations: Vec::new(),
            id: "paulimot-12mm-drills".into(),
            name: "Paulimot 12 mm set + MK2/ER drills".into(),
            tools,
        }
    }
}

/// Flute length (mm) of a stub drill of `diameter` mm, 1 to 13 mm.
///
/// Reference: Dormer's table of HSS stub drills to DIN 1897 (Farnell data sheet 33632),
/// each length up to the largest diameter listed with it. The standard itself was not
/// checked (**unverified**).
fn stub_drill_flutes(diameter: f64) -> Option<f64> {
    const UP_TO: [(f64, f64); 22] = [
        (1.0, 6.0),
        (1.2, 8.0),
        (1.5, 9.0),
        (1.7, 10.0),
        (1.9, 11.0),
        (2.1, 12.0),
        (2.3, 13.0),
        (2.6, 14.0),
        (3.0, 16.0),
        (3.3, 18.0),
        (4.2, 22.0),
        (4.7, 24.0),
        (5.3, 26.0),
        (6.0, 28.0),
        (6.7, 31.0),
        (7.5, 34.0),
        (8.5, 37.0),
        (9.5, 40.0),
        (10.4, 43.0),
        (11.8, 47.0),
        (13.0, 51.0),
        (f64::INFINITY, 0.0),
    ];
    UP_TO
        .iter()
        .find(|(d, _)| diameter <= d + 1e-9)
        .map(|r| r.1)
        .filter(|l| *l > 0.0 && diameter >= 1.0 - 1e-9)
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

    // References: IntuiLATHE `mechanics/tools/README.md` (seven tools in the turret and
    // the spare T2, the order round the disc, which part swaps into which place); ISO 5608 holder
    // code (12 x 12 shank, κr 93°), ISO 1832 insert code; DIN 1897:2006-11 Table 1 (43 mm
    // flute for Ø10.2); and closed form for the round bar: with the tip at the wall of the
    // smallest bore, Ø10, a point of a circle of radius a about e lies at most |e| + a from
    // the axis, so the 8 mm bar and its head stay inside.
    #[test]
    fn intui_standard_set() {
        let lib = ToolLibrary::builtin_by_id("intui-standard").unwrap();
        let first: Vec<_> = (1..=8)
            .map(|p| lib.at_station(p).next().map(|t| t.number))
            .collect();
        let order = [3, 7, 1, 5, 2, 6, 4, 8].map(Some);
        assert_eq!(first, order);
        let swaps = |p| -> Vec<_> { lib.at_station(p).skip(1).map(|t| t.number).collect() };
        assert_eq!(swaps(4), [51]);
        assert_eq!(swaps(6), [11, 12, 13, 14, 15, 16, 10, 41, 42, 43, 44, 45]);
        assert_eq!(swaps(7), [31, 32]);
        assert_eq!(swaps(8), [21, 22, 23, 24, 25]);
        assert_eq!(lib.stations.len(), lib.tools.len());
        let t = lib.get("is-turn").unwrap();
        assert!((t.geometry().unwrap().entering_angle_deg - 93.0).abs() < 1e-9);
        let ToolKind::Turning { holder, .. } = &t.kind else {
            panic!("turning tool")
        };
        assert_eq!(
            crate::iso::HolderSpec::parse(holder).unwrap().shank,
            Some((12.0, 12.0))
        );
        assert!(!t.holder_parts().is_empty());
        let ToolKind::Drill {
            diameter,
            flute_length,
            ..
        } = lib.get("is-drill").unwrap().kind
        else {
            panic!("drill")
        };
        assert_eq!((diameter, flute_length), (10.2, 43.0));
        let bore = lib.get("is-bore").unwrap();
        let ToolKind::Turning {
            min_bore_diameter, ..
        } = bore.kind
        else {
            panic!("bar")
        };
        assert!(min_bore_diameter <= diameter);
        let r_tip = min_bore_diameter / 2.0 - 0.4;
        // the head and the bar; the sleeve's collar stays outside
        let parts = bore.boring_bar_parts(r_tip);
        for p in parts.iter().filter(|p| p.iter().all(|q| q.z < 31.7)) {
            let far = p.iter().map(|q| q.r).fold(f64::MIN, f64::max) + r_tip;
            assert!(far < min_bore_diameter / 2.0, "{far}");
        }
    }

    // Reference: closed form. With the tip on the wall of a bore a point (x, y) of the bar
    // lies √(x² + y²) from the axis and must stay within the bore; the smallest bores are
    // the makers' (named at each tool). The bar goes in at least 1.5 times as deep as that
    // bore is wide, which leaves the shank or sleeve behind it outside. SWUCR1012J06 is only
    // known from a photo, to ±0.5 mm (issue #714: a 16 mm square shank for a 16 mm bore).
    #[test]
    fn every_inside_tool_enters_its_smallest_bore() {
        let mut checked = 0;
        for lib in ToolLibrary::builtin() {
            for t in lib.tools.iter().filter(|t| t.is_internal()) {
                let (ToolKind::Turning {
                    min_bore_diameter, ..
                }
                | ToolKind::Grooving {
                    min_bore_diameter, ..
                }
                | ToolKind::Threading {
                    min_bore_diameter, ..
                }) = t.kind
                else {
                    panic!("{}: not an inside tool", t.id)
                };
                let body = t.bar_body().unwrap_or_else(|| panic!("{}: no bar", t.id));
                let half_height = if body.round { 0.0 } else { body.h / 2.0 };
                let wall = min_bore_diameter / 2.0;
                let tip = wall - t.nose_radius();
                let inside = body
                    .plan
                    .iter()
                    .take_while(|row| row[0] < 1.5 * min_bore_diameter);
                let far = inside
                    .flat_map(|row| [tip - row[1], tip - row[2]])
                    .map(|x| x.hypot(half_height))
                    .fold(0.0, f64::max);
                let tolerance = if t.id == "swucr-1012" { 0.5 } else { 0.0 };
                assert!(
                    far > 0.0 && far <= wall + tolerance,
                    "{} {}: {far:.3} mm from the axis in a bore of radius {wall}",
                    lib.id,
                    t.id
                );
                checked += 1;
            }
        }
        assert!(checked >= 14, "{checked}");
    }

    // Reference: ISO 724 minor diameters D1 = D − 1.0825·P of the coarse threads of ISO 261:
    // for each one the set covers, a drill no larger than D1 with a drilled wall at most
    // 6H-wide of it, and an inside thread tool of the pitch that enters D1. Outside: a tool
    // for each pitch. The gap is the one IntuiLATHE names (M18 inside).
    #[test]
    fn intui_standard_set_threads() {
        let lib = ToolLibrary::intui_standard();
        let tool = |pitch: f64, inside: bool, bore: f64| {
            lib.tools.iter().find(|t| {
                matches!(t.kind, ToolKind::Threading { min_pitch, max_pitch, internal, min_bore_diameter, .. }
                    if internal == inside && (min_pitch..=max_pitch).contains(&pitch) && (!inside || min_bore_diameter <= bore))
            })
        };
        for (d, p) in [
            (3.0, 0.5),
            (4.0, 0.7),
            (5.0, 0.8),
            (6.0, 1.0),
            (8.0, 1.25),
            (10.0, 1.5),
            (12.0, 1.75),
            (16.0, 2.0),
            (20.0, 2.5),
            (24.0, 3.0),
        ] {
            let d1 = d - 1.082_532 * p;
            assert!(tool(p, true, d1).is_some(), "M{d}");
            let drill = lib
                .drills()
                .into_iter()
                .rev()
                .map(super::drill_diameter)
                .find(|x| *x <= d1 + 0.35 * p);
            assert!(drill.is_some(), "M{d}: no drill");
        }
        assert!(tool(2.5, true, 18.0 - 1.082_532 * 2.5).is_none(), "M18");
        for (d, p) in [
            (2.0, 0.4),
            (2.5, 0.45),
            (3.0, 0.5),
            (12.0, 1.75),
            (24.0, 3.0),
        ] {
            assert!(tool(p, false, 0.0).is_some(), "M{d}");
        }
    }

    // References: Paulimot 2285 (Ø17 minimum bore), 11038 (Ø17–18 collet),
    // ATORN 11051266 (DIN 1897 Ø18, 62 mm flute, 118° point), and
    // Santool 13-7812-25-32-50 (Ø50 head, Ø25 x 50 shank).
    #[test]
    fn paulimot_boring_pilot_has_compatible_axial_holder() {
        let lib = ToolLibrary::paulimot_12mm_with_drills();
        let bar = lib.get("swucr-1012").unwrap();
        let ToolKind::Turning {
            min_bore_diameter, ..
        } = &bar.kind
        else {
            panic!("expected boring bar");
        };
        assert_eq!(*min_bore_diameter, 17.0);
        let drill = lib.get("drill-18-er32").unwrap();
        let ToolKind::Drill {
            diameter,
            point_angle_deg,
            flute_length,
            holder: Some(holder),
            ..
        } = &drill.kind
        else {
            panic!("expected drill assembly");
        };
        assert_eq!(
            (*diameter, *point_angle_deg, *flute_length),
            (18.0, 118.0, 62.0)
        );
        assert!(*diameter > *min_bore_diameter);
        assert!(holder.can_clamp(*diameter));
        assert_eq!(drill.station_mount(), StationMountKind::TurretAxial);
        let segments = holder.axial_segments(holder.effective_stickout(*flute_length));
        assert_eq!(segments.len(), 3);
        assert_eq!(segments[0].r0 * 2.0, 50.0);
        assert_eq!(segments[2].r0 * 2.0, 25.0);
        assert_eq!(segments[2].z1 - segments[2].z0, 50.0);
        assert_eq!(segments[1].z1 - segments[0].z0, 50.0);
        assert!(!drill.holder_parts().is_empty());
        assert!(drill.geometry().is_ok());
        let mut numbers: Vec<_> = lib.tools.iter().map(|t| t.number).collect();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), lib.tools.len());
    }

    // Reference: DIN 1897:2006-11 Table 1, flute length l2 per diameter range (over 4.75
    // to 5.3: 26; 7.5–8.5: 37; 9.5–10.6: 43; 11.8–13.2: 51; 15–16: 58; 17–18: 62); the
    // 118° point is DIN 1414-1:2006-11 §6.11.2: σ = 118° for application group N, tolerance ±3°
    // (verified 2026-12-11 against the owner's copy). ISO 15488 ER32
    // accepts a Ø16 straight shank.
    #[test]
    fn paulimot_stub_drill_dimensions() {
        let lib = ToolLibrary::paulimot_12mm_with_drills();
        for (id, d, l2) in [
            ("drill-5-mk2", 5.0, 26.0),
            ("drill-8.5-mk2", 8.5, 37.0),
            ("drill-10-mk2", 10.0, 43.0),
            ("drill-12-mk2", 12.0, 51.0),
            ("drill-13-er20", 13.0, 51.0),
            ("drill-16-er32", 16.0, 58.0),
            ("drill-18-er32", 18.0, 62.0),
        ] {
            let tool = lib.get(id).unwrap();
            let ToolKind::Drill {
                diameter,
                point_angle_deg,
                flute_length,
                holder: Some(holder),
                ..
            } = &tool.kind
            else {
                panic!("{id}: expected drill assembly");
            };
            assert_eq!((*diameter, *point_angle_deg, *flute_length), (d, 118.0, l2));
            assert!(holder.can_clamp(d), "{id}");
            assert_eq!(holder.effective_stickout(l2), l2, "{id}");
        }
    }

    #[test]
    fn serde_round_trip() {
        let lib = ToolLibrary::default_lathe();
        let s = serde_json::to_string(&lib).unwrap();
        let back: ToolLibrary = serde_json::from_str(&s).unwrap();
        assert_eq!(back, lib);
    }
}
