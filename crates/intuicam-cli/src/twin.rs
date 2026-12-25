//! The machine for the 3D check of `intuicam verify`, read from a checkout of
//! `linuxcnc-lathe-sim`: the ModuLathe v2 or the Intui lathe.

use std::collections::BTreeMap;
use std::path::Path;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{DMat4, DVec3, Frame};
use intuicam_io::machine_model::exported::{ExportedGroup, ExportedMachine};
use intuicam_io::machine_model::full::{self, Group};
use intuicam_nc::closed_loop::{
    spindle_envelope, During, MachineBody, MachineScene, Moves, Stand, ENVELOPE_SEGMENTS,
    ENVELOPE_STEP_MM,
};
use intuicam_post::tailstock_orders;
use intuicam_tooling::assembly::MachinePose;
use intuicam_tooling::{MachineProfile, TailstockPlace, ToolLibrary, ToolStationMap};

/// The ModuLathe v2's designed contacts (C1 gate), by part name.
const MODULATHE_CONTACTS: &str =
    include_str!("../../../tests/reference/machines/modulathe_v2/contacts.json");

/// Largest distance of the ModuLathe's triangles from its exact surfaces, mm.
const MODULATHE_CHORD: f64 = 0.05;

/// One part of a [`Twin`].
pub struct TwinPart {
    /// `group/label`.
    pub name: String,
    /// How it moves.
    pub moves: Moves,
    /// At pose zero.
    pub mesh: TriMesh,
    /// Where the operator moves it to at the program's stops.
    pub stands: Vec<Stand>,
    /// When it is there.
    pub during: During,
}

/// A machine's parts at pose zero and what is known about their contacts.
pub struct Twin {
    /// Its parts.
    pub parts: Vec<TwinPart>,
    /// Pairs that are left out of the check.
    designed: Vec<(String, String)>,
    /// Pairs that run past each other with a small gap: only a contact counts.
    running: Vec<(String, String)>,
    /// The pairs that overlap through a fault of the model with an open issue: left out of
    /// the check like the C3 gate does, and named in every report so they stay visible.
    pub known_faults: Vec<String>,
    /// What the check does not cover on this machine, for the report.
    pub not_covered: &'static str,
    /// Up, and towards the operator, in the machine's frame.
    pub view: (DVec3, DVec3),
}

impl Twin {
    /// The `machine` from the checkout at `sim`, with the jaws on a bar of `stock_radius`
    /// the turret's disc turned to the stations of `tools`, and the tailstock moved as `program` tells the operator, where the model allows it.
    /// `place` is where the plan has the tailstock at work. `None` when the checkout has no
    /// meshes of the machine.
    pub fn load(
        sim: &Path,
        machine: &MachineProfile,
        tools: &ToolLibrary,
        stock_radius: f64,
        program: &str,
        place: Option<TailstockPlace>,
    ) -> Result<Option<Self>, String> {
        let id = machine.id.as_str();
        if id == "modulathe-v2" {
            return Self::modulathe(sim).map(Some);
        }
        if !sim.join("machines.json").is_file() {
            return Ok(None);
        }
        let Some(mut m) = ExportedMachine::from_sim(sim, id)? else {
            return Ok(None);
        };
        m.grip(stock_radius);
        let stops: Vec<TailstockStop> = machine.tailstock.as_ref().map_or_else(Vec::new, |t| {
            let at_work = place.map_or(t.quill_work, |p| p.quill_out);
            tailstock_orders(program)
                .into_iter()
                .map(|o| TailstockStop {
                    line: o.line,
                    reading: o.reading,
                    parked: t.parked,
                    quill_out: if o.centre_in { at_work } else { t.quill_out[0] },
                    quill_back: t.quill_out[0],
                })
                .collect()
        });
        Ok(Some(Self::exported(
            m,
            &stops,
            &ToolStationMap::of_library(tools, machine),
        )))
    }

    fn modulathe(sim: &Path) -> Result<Self, String> {
        // the bar the machine is drawn with, 30 mm across; the tools on the toolpost are
        // checked with the program's own
        let parts = full::from_sim(sim, 15.0)?
            .at_pose_zero()
            .meshes(MODULATHE_CHORD)
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|(label, _, _)| !full::is_a_tool(label))
            .map(|(label, group, mesh)| {
                let moves = match group {
                    Group::Static | Group::Tailstock => Moves::Fixed,
                    Group::Spindle => Moves::Spindle,
                    Group::CarriageZ => Moves::CarriageZ,
                    Group::CrossSlideX => Moves::CrossSlideX,
                };
                TwinPart {
                    name: format!("{}/{label}", group.name()),
                    moves,
                    mesh,
                    stands: Vec::new(),
                    during: During::Always,
                }
            })
            .collect();
        let decl: serde_json::Value =
            serde_json::from_str(MODULATHE_CONTACTS).map_err(|e| e.to_string())?;
        let list = |k: &str| decl[k].as_array().cloned().unwrap_or_default();
        Ok(Self {
            parts,
            designed: ["contacts", "flush", "known_faults"]
                .iter()
                .flat_map(|k| list(k))
                .filter_map(|c| Some((c["a"].as_str()?.to_string(), c["b"].as_str()?.to_string())))
                .collect(),
            running: Vec::new(),
            known_faults: list("known_faults")
                .iter()
                .map(|c| {
                    format!(
                        "{} / {} (issue #{}): {}",
                        c["a"].as_str().unwrap_or("?"),
                        c["b"].as_str().unwrap_or("?"),
                        c["issue"],
                        c["why"].as_str().unwrap_or("")
                    )
                })
                .collect(),
            not_covered: "",
            view: (DVec3::NEG_Y, DVec3::X),
        })
    }

    /// The lid counts as a standing part: a program runs only with it shut. The turret's disc
    /// stands with the tool's station at the work; while it changes the tool, and with a tool
    /// that no station is known for, it is taken as the solid it sweeps about its index axis.
    fn exported(m: ExportedMachine, stops: &[TailstockStop], map: &ToolStationMap) -> Self {
        use ExportedGroup as G;
        let axis = DVec3::new(m.index_axis_x, 0.0, 0.0);
        let mut stations: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
        for a in &map.assignments {
            stations
                .entry(a.pocket)
                .or_default()
                .extend(i32::try_from(a.tool));
        }
        let turned = |mesh: &TriMesh, station: u32| {
            let pose = MachinePose {
                turret_angle_rad: m.station_angle(station),
                ..MachinePose::default()
            };
            let mut mesh = mesh.clone();
            mesh.transform(&m.motion(G::TurretDisc, &pose, 0.0));
            mesh
        };
        let mut parts: Vec<TwinPart> = m
            .parts
            .iter()
            .filter_map(|p| {
                let (moves, mesh) = match p.group {
                    G::Static | G::Lid | G::Tailstock => (Moves::Fixed, p.mesh.clone()),
                    G::Spindle => (Moves::Spindle, p.mesh.clone()),
                    G::CarriageZ => (Moves::CarriageZ, p.mesh.clone()),
                    G::CrossSlideX => (Moves::CrossSlideX, p.mesh.clone()),
                    G::TurretDisc => (Moves::CrossSlideX, swept(&p.mesh, axis)),
                    // checked in 2D with the plan's own outlines
                    G::TurretTools => return None,
                };
                let stands = stops.iter().filter(|_| p.group == G::Tailstock).map(|s| {
                    let at =
                        ExportedMachine::slid(p, s.reading, s.parked, s.quill_out, s.quill_back);
                    Stand {
                        line: s.line,
                        shift: at.w_axis.truncate(),
                    }
                });
                Some(TwinPart {
                    name: p.label(),
                    moves,
                    mesh,
                    stands: stands.collect(),
                    during: if p.group == G::TurretDisc {
                        During::Changes(stations.values().flatten().copied().collect())
                    } else {
                        During::Always
                    },
                })
            })
            .collect();
        for disc in m.parts.iter().filter(|p| p.group == G::TurretDisc) {
            parts.extend(stations.iter().map(|(&station, tools)| TwinPart {
                name: disc.label(),
                moves: Moves::CrossSlideX,
                mesh: turned(&disc.mesh, station),
                stands: Vec::new(),
                during: During::Tools(tools.clone()),
            }));
        }
        Self {
            parts,
            designed: m.contacts.into_iter().map(|c| (c.a, c.b)).collect(),
            running: m.running_gaps.into_iter().map(|g| (g.a, g.b)).collect(),
            known_faults: Vec::new(),
            not_covered: "The turret and its tools meet the bar and the chuck in the 2D check \
                          only (with a tool set that names their stations). The tailstock \
                          stands where the program's stops tell the operator to put it, parked \
                          otherwise; no sensor confirms its place.",
            view: (DVec3::new(1.0, 1.0, 0.0), DVec3::new(-1.0, 1.0, 0.0)),
        }
    }

    /// Whether the part called `name` stands between the operator and the machine room: left
    /// out of a picture of a contact unless it takes part in it.
    pub fn hides_the_room(name: &str) -> bool {
        name.starts_with("lid/")
            || matches!(
                name,
                "static/side_walls"
                    | "static/covers"
                    | "static/drive_cover"
                    | "static/seals_and_feet"
                    | "static/hand_wheel"
                    | "static/stop_button"
            )
            || name.starts_with("static/display")
    }

    /// The 3D scene: the pairs that are meant to touch left out.
    pub fn scene(&self) -> MachineScene {
        let bodies = self
            .parts
            .iter()
            .map(|p| {
                MachineBody::new(p.name.clone(), p.moves, &p.mesh)
                    .with_stands(p.stands.clone())
                    .only(p.during.clone())
            })
            .collect();
        MachineScene::new(bodies, &self.designed).with_running_gaps(&self.running)
    }
}

/// The tailstock at one stop of the program.
struct TailstockStop {
    /// The stop's program line.
    line: i32,
    /// Where it is put, and where the model has it, on its scale (mm).
    reading: f64,
    parked: f64,
    /// How far the quill stands out of the head there, and in the model (mm).
    quill_out: f64,
    quill_back: f64,
}

/// The solid that `mesh` sweeps turning about the line through `axis` parallel to `Z`
/// (the spindle's envelope, about another axis).
fn swept(mesh: &TriMesh, axis: DVec3) -> TriMesh {
    let mut m = mesh.clone();
    m.transform(&DMat4::from_translation(-axis));
    #[allow(clippy::cast_precision_loss)]
    let k = 1.0 / (std::f64::consts::PI / ENVELOPE_SEGMENTS as f64).cos();
    let section: Vec<Zr> = spindle_envelope(&m, ENVELOPE_STEP_MM)
        .into_iter()
        .map(|p| Zr::new(p.z, p.r * k))
        .collect();
    let mut out = revolve(&section, ENVELOPE_SEGMENTS, &Frame::WORLD);
    out.transform(&DMat4::from_translation(axis));
    out
}
