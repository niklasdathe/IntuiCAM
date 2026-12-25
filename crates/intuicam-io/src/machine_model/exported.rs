//! A machine as its own CAD exports it: one STEP file per part, sorted by what moves
//! together, and a `manifest.json`. The Intui lathe is described this way (IntuiLATHE,
//! `mechanics/design/sim_model.py`; the files are in `niklasdathe/linuxcnc-lathe-sim`,
//! `vismach/models/intui_lathe`, named by `machines.json` → `exported`).
//!
//! Frame: ISO 841 axes, `+Z` along the spindle towards the tailstock, `+X` away from the
//! spindle axis to the turret, `+Y = Z × X` out of the bed, `z = 0` on the front of the chuck
//! jaws, every slide at pose zero (tool tip at `x = 0`, `z = 0`) and turret station 1 at
//! the work.

use std::sync::Arc;

use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3, SurfaceMesh};
use intuicam_tooling::assembly::MachinePose;
use serde::Deserialize;
use solidcore_record::brep::Brep;

use crate::step::{mesh_brep, surface_of};

/// Largest distance of [`ExportedPart::mesh`] from the exact surfaces, mm.
pub const CHECK_CHORD: f64 = 0.1;

/// What a part moves with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportedGroup {
    /// Stands still.
    Static,
    /// The lid, shut while a program runs.
    Lid,
    /// The tailstock where it is parked.
    Tailstock,
    /// Turns with the spindle.
    Spindle,
    /// The `Z` slide.
    CarriageZ,
    /// The `X` slide on it.
    CrossSlideX,
    /// The turret's disc: on the `X` slide, turning about its index axis.
    TurretDisc,
    /// The tools and holders on the disc.
    TurretTools,
}

impl ExportedGroup {
    /// Its folder.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Lid => "lid",
            Self::Tailstock => "tailstock",
            Self::Spindle => "spindle",
            Self::CarriageZ => "carriage_z",
            Self::CrossSlideX => "cross_slide_x",
            Self::TurretDisc => "turret_disc",
            Self::TurretTools => "turret_tools",
        }
    }
}

/// One part.
#[derive(Debug, Clone)]
pub struct ExportedPart {
    /// What it moves with.
    pub group: ExportedGroup,
    /// Its name, the file stem.
    pub name: String,
    /// The CAD's colour, sRGB.
    pub color: [u8; 3],
    /// The exact solids as the file has them, at pose zero.
    pub breps: Arc<Vec<Brep>>,
    /// What moves them from there: the jaws on a bar ([`ExportedMachine::grip`]).
    pub shift: DVec3,
    /// Triangles for distances, at pose zero with the shift, at most [`CHECK_CHORD`] off.
    pub mesh: TriMesh,
}

impl ExportedPart {
    /// What a view shows of it at pose zero with the shift, at most `chord` mm off the
    /// exact surfaces.
    ///
    /// # Errors
    ///
    /// When the kernel cannot make the surface drawable.
    pub fn surface(&self, chord: f64) -> Result<SurfaceMesh, String> {
        Ok(surface_of(&self.breps, chord)?.moved(&DMat4::from_translation(self.shift)))
    }

    /// `group/name`, as in the list of designed contacts.
    #[must_use]
    pub fn label(&self) -> String {
        format!("{}/{}", self.group.name(), self.name)
    }
}

/// A bellows between two groups, drawn from `-length` (near end) to 0 (far end) on its axis.
#[derive(Debug, Clone)]
pub struct Bellows {
    /// The CAD's colour, sRGB.
    pub color: [u8; 3],
    /// The exact solid, as long as drawn.
    pub breps: Arc<Vec<Brep>>,
    /// Its triangles, at most [`CHECK_CHORD`] off.
    pub mesh: TriMesh,
    /// How long it is drawn, mm.
    length: f64,
    /// The axis is `X`; `Z` otherwise.
    along_x: bool,
    /// Group and place on the axis (pose zero) of the near end and of the far end.
    ends: [(ExportedGroup, f64); 2],
}

impl Bellows {
    /// As [`ExportedPart::surface`], as long as drawn.
    ///
    /// # Errors
    ///
    /// When the kernel cannot make the surface drawable.
    pub fn surface(&self, chord: f64) -> Result<SurfaceMesh, String> {
        surface_of(&self.breps, chord)
    }
}

/// Two parts that touch by design.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DesignedContact {
    /// `group/name`.
    pub a: String,
    /// `group/name`.
    pub b: String,
    /// The reason.
    pub why: String,
}

/// Two parts that run past each other with a small gap by design.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RunningGap {
    /// `group/name`.
    pub a: String,
    /// `group/name`.
    pub b: String,
    /// The gap, mm.
    pub gap: f64,
    /// The reason.
    pub why: String,
}

/// The machine.
#[derive(Debug, Clone)]
pub struct ExportedMachine {
    /// The parts.
    pub parts: Vec<ExportedPart>,
    /// The bellows.
    pub bellows: Vec<Bellows>,
    /// The contacts that are meant to be.
    pub contacts: Vec<DesignedContact>,
    /// The small gaps that are meant to be.
    pub running_gaps: Vec<RunningGap>,
    /// Distance from the tool tip to the turret's index axis along `X`, mm.
    pub index_axis_x: f64,
    /// Travel of the tool tip in the machine's frame, mm: `X` (radius) and `Z`.
    pub travel: ([f64; 2], [f64; 2]),
    /// Turn of the disc about `+Z` from one station to the next, degrees.
    station_deg: f64,
    /// Radius the jaws grip at in the files, mm.
    jaw_grip_radius: f64,
}

#[derive(Deserialize)]
struct Manifest {
    travel: Travel,
    turret: Turret,
    jaw_grip_radius: f64,
    parts: Vec<PartEntry>,
    bellows: Vec<BellowsEntry>,
    contacts: Vec<DesignedContact>,
    #[serde(default)]
    running_gaps: Vec<RunningGap>,
}

#[derive(Deserialize)]
struct Travel {
    x: [f64; 2],
    z: [f64; 2],
}

#[derive(Deserialize)]
struct Turret {
    index_axis_x: f64,
    station_deg: f64,
}

#[derive(Deserialize)]
struct PartEntry {
    group: ExportedGroup,
    part: String,
    color: String,
    solids: usize,
}

#[derive(Deserialize)]
struct BellowsEntry {
    part: String,
    axis: String,
    color: String,
    length: f64,
    far_in: ExportedGroup,
    far_at: f64,
    near_in: ExportedGroup,
    near_at: f64,
}

fn rgb(s: &str) -> Result<[u8; 3], String> {
    let v = s
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .ok_or_else(|| format!("{s:?} is not a colour #rrggbb"))?;
    let [_, r, g, b] = v.to_be_bytes();
    Ok([r, g, b])
}

/// The solids of one part and their triangles for distances.
fn solids(
    path: &str,
    count: usize,
    breps: Result<Vec<Brep>, String>,
) -> Result<(Arc<Vec<Brep>>, TriMesh), String> {
    let at = |e: String| format!("{path}: {e}");
    let breps = breps?;
    if breps.len() != count {
        return Err(at(format!("{} solids read of {count}", breps.len())));
    }
    let mut mesh = TriMesh::new();
    for b in &breps {
        mesh.append(&mesh_brep(b, CHECK_CHORD).map_err(at)?);
    }
    Ok((Arc::new(breps), mesh))
}

impl ExportedMachine {
    /// Reads the machine from its manifest; `part` gives the solids of a STEP file by
    /// its path below the manifest's folder ([`crate::load_step_breps`]).
    ///
    /// # Errors
    ///
    /// When the manifest or a part cannot be read.
    pub fn read(
        manifest: &str,
        part: impl Fn(&str) -> Result<Vec<Brep>, String> + Sync,
    ) -> Result<Self, String> {
        let m: Manifest =
            serde_json::from_str(manifest).map_err(|e| format!("manifest.json: {e}"))?;
        let paths: Vec<(String, usize)> = (m.parts.iter())
            .map(|p| (format!("{}/{}.step", p.group.name(), p.part), p.solids))
            .chain((m.bellows.iter()).map(|b| (format!("bellows/{}.step", b.part), 1)))
            .collect();
        let mut read = super::in_parallel(&paths, |(p, n)| solids(p, *n, part(p))).into_iter();
        let mut next = || {
            read.next()
                .unwrap_or_else(|| Err("a part is missing".into()))
        };
        let parts = m
            .parts
            .into_iter()
            .map(|p| {
                let (breps, mesh) = next()?;
                Ok(ExportedPart {
                    color: rgb(&p.color)?,
                    breps,
                    shift: DVec3::ZERO,
                    mesh,
                    group: p.group,
                    name: p.part,
                })
            })
            .collect::<Result<_, String>>()?;
        let bellows = m
            .bellows
            .into_iter()
            .map(|b| {
                let (breps, mesh) = next()?;
                Ok(Bellows {
                    color: rgb(&b.color)?,
                    breps,
                    mesh,
                    length: b.length,
                    along_x: match b.axis.as_str() {
                        "x" => true,
                        "z" => false,
                        a => return Err(format!("{}: axis {a:?}", b.part)),
                    },
                    ends: [(b.near_in, b.near_at), (b.far_in, b.far_at)],
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            parts,
            bellows,
            contacts: m.contacts,
            running_gaps: m.running_gaps,
            index_axis_x: m.turret.index_axis_x,
            travel: (m.travel.x, m.travel.z),
            station_deg: m.turret.station_deg,
            jaw_grip_radius: m.jaw_grip_radius,
        })
    }

    /// Reads the machine `id` from a checkout of `linuxcnc-lathe-sim` at `sim`
    /// (`machines.json` → `exported`); `None` when the checkout has no exported model of it.
    ///
    /// # Errors
    ///
    /// When a file is missing or cannot be read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_sim(sim: &std::path::Path, id: &str) -> Result<Option<Self>, String> {
        let text = |p: &std::path::Path| {
            std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
        };
        let index: serde_json::Value = serde_json::from_str(&text(&sim.join("machines.json"))?)
            .map_err(|e| format!("machines.json: {e}"))?;
        let Some(dir) = index["machines"][id]["exported"].as_str() else {
            return Ok(None);
        };
        let dir = sim.join(dir);
        Self::read(&text(&dir.join("manifest.json"))?, |f| {
            let solids = crate::load_step_breps(&dir.join(f))?;
            Ok(solids.into_iter().map(|(_, b)| b).collect())
        })
        .map(Some)
    }

    /// Moves the chuck's jaws radially so that they grip a bar of `radius`, mm. How far the
    /// real jaws reach is not checked.
    pub fn grip(&mut self, radius: f64) {
        let by = radius - self.jaw_grip_radius;
        for p in &mut self.parts {
            if p.group != ExportedGroup::Spindle || !p.name.starts_with("chuck_jaw") {
                continue;
            }
            let c = p.mesh.positions.iter().fold(DVec3::ZERO, |a, q| a + *q);
            let out = DVec3::new(c.x, c.y, 0.0).normalize_or_zero();
            p.shift += out * by;
            p.mesh.transform(&DMat4::from_translation(out * by));
        }
        self.jaw_grip_radius = radius;
    }

    /// Turn of the disc about `+Z` that brings `station` (from 1) to the work, radians.
    #[must_use]
    pub fn station_angle(&self, station: u32) -> f64 {
        (self.station_deg * (f64::from(station) - 1.0)).to_radians()
    }

    /// Where `group` stands at `pose`, the disc lifted by `lift` mm towards the chuck.
    #[must_use]
    pub fn motion(&self, group: ExportedGroup, pose: &MachinePose, lift: f64) -> DMat4 {
        use ExportedGroup as G;
        let slide = |x: f64| DMat4::from_translation(DVec3::new(x, 0.0, pose.z));
        match group {
            G::Static | G::Lid | G::Tailstock => DMat4::IDENTITY,
            G::Spindle => DMat4::from_rotation_z(pose.spindle_angle_rad),
            G::CarriageZ => slide(0.0),
            G::CrossSlideX => slide(pose.x),
            G::TurretDisc | G::TurretTools => {
                let axis = DVec3::new(self.index_axis_x, 0.0, 0.0);
                slide(pose.x)
                    * DMat4::from_translation(axis - DVec3::new(0.0, 0.0, lift))
                    * DMat4::from_rotation_z(pose.turret_angle_rad)
                    * DMat4::from_translation(-axis)
            }
        }
    }

    /// Where a part of [`ExportedGroup::Tailstock`] stands when the tailstock is slid to
    /// `reading` on its scale from `parked`, where the files have it, with its quill
    /// `quill_out` mm out instead of the `quill_back` mm there.
    #[must_use]
    pub fn slid(
        part: &ExportedPart,
        reading: f64,
        parked: f64,
        quill_out: f64,
        quill_back: f64,
    ) -> DMat4 {
        let rides_out = ["tailstock_quill", "live_centre"].contains(&part.name.as_str());
        let out = if rides_out {
            quill_out - quill_back
        } else {
            0.0
        };
        DMat4::from_translation(DVec3::new(0.0, 0.0, reading - parked - out))
    }

    /// The bellows `b` stretched between its two ends at `pose`.
    #[must_use]
    pub fn stretched(&self, b: &Bellows, pose: &MachinePose) -> DMat4 {
        let end = |(g, at): (ExportedGroup, f64)| {
            let t = self.motion(g, pose, 0.0).w_axis;
            at + if b.along_x { t.x } else { t.z }
        };
        let (near, far) = (end(b.ends[0]), end(b.ends[1]));
        let long = (far - near).max(1.0) / b.length;
        let (t, s) = if b.along_x {
            // what its other end does not share, the Z slide's place, comes on top
            (DVec3::new(far, 0.0, pose.z), DVec3::new(long, 1.0, 1.0))
        } else {
            (DVec3::new(0.0, 0.0, far), DVec3::new(1.0, 1.0, long))
        };
        DMat4::from_translation(t) * DMat4::from_scale(s)
    }
}
