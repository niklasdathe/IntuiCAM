//! The machine for the 3D check of `intuicam verify`, read from a checkout of
//! `linuxcnc-lathe-sim`: the ModuLathe v2 or the Intui lathe.

use std::path::Path;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{revolve, TriMesh};
use intuicam_geom::{DMat4, DVec3, Frame};
use intuicam_io::machine_model::exported::{ExportedGroup, ExportedMachine};
use intuicam_nc::closed_loop::{
    spindle_envelope, MachineBody, MachineScene, Moves, ENVELOPE_SEGMENTS, ENVELOPE_STEP_MM,
};

/// The ModuLathe v2's designed contacts (C1 gate), by part name.
const MODULATHE_CONTACTS: &str =
    include_str!("../../../tests/reference/machines/modulathe_v2/contacts.json");

/// A machine's meshes at pose zero and what is known about their contacts.
pub struct Twin {
    /// `group/label`, how it moves, the mesh.
    pub meshes: Vec<(String, Moves, TriMesh)>,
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
    /// The machine `id` from the checkout at `sim`, with the jaws on a bar of
    /// `stock_radius` where the model allows it. `None` when the checkout has no meshes of
    /// the machine.
    pub fn load(sim: &Path, id: &str, stock_radius: f64) -> Result<Option<Self>, String> {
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
        Ok(Some(Self::exported(m)))
    }

    fn modulathe(sim: &Path) -> Result<Self, String> {
        let mut meshes = Vec::new();
        for (group, moves) in [
            ("static", Moves::Fixed),
            ("tailstock", Moves::Fixed),
            ("spindle", Moves::Spindle),
            ("carriage_z", Moves::CarriageZ),
            ("cross_slide_x", Moves::CrossSlideX),
        ] {
            let dir = sim.join("vismach/models/modulathe_v2").join(group);
            let mut files: Vec<_> = std::fs::read_dir(&dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "stl"))
                .collect();
            files.sort();
            for f in files {
                let bytes = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                let mesh = intuicam_geom::stl::read(&bytes)
                    .map_err(|e| format!("{}: {e}", f.display()))?;
                let label = f
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                meshes.push((format!("{group}/{label}"), moves, mesh));
            }
        }
        let decl: serde_json::Value =
            serde_json::from_str(MODULATHE_CONTACTS).map_err(|e| e.to_string())?;
        let list = |k: &str| decl[k].as_array().cloned().unwrap_or_default();
        Ok(Self {
            meshes,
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
    /// is taken as the solid it sweeps about its index axis, so every station is covered.
    fn exported(m: ExportedMachine) -> Self {
        use ExportedGroup as G;
        let axis = DVec3::new(m.index_axis_x, 0.0, 0.0);
        let meshes = m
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
                Some((p.label(), moves, mesh))
            })
            .collect();
        Self {
            meshes,
            designed: m.contacts.into_iter().map(|c| (c.a, c.b)).collect(),
            running: m.running_gaps.into_iter().map(|g| (g.a, g.b)).collect(),
            known_faults: Vec::new(),
            not_covered: "The turret and its tools meet the bar and the chuck in the 2D check \
                          only (with a tool set that names their stations), the tailstock \
                          stands where it is parked.",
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
            .meshes
            .iter()
            .map(|(n, m, mesh)| MachineBody::new(n.clone(), *m, mesh))
            .collect();
        MachineScene::new(bodies, &self.designed).with_running_gaps(&self.running)
    }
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
