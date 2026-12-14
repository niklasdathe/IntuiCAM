//! Parametric 3D machine assembly, pose clearance checking, and turret-index swing
//! collision detection (ISO 841 frame).
//!
//! Coordinate convention (right-handed, mm):
//! - `+Z`: along spindle axis toward tailstock (`Z = 0` at chuck jaw front face).
//! - `+X`: radial cross-slide direction (`+X` away from spindle centerline).
//! - `+Y`: vertical (`X × Y = Z`).
//!
//! No I/O; builds cleanly for `wasm32-unknown-unknown`.
//!
//! References:
//! - Haas Desktop Lathe & ModuLathe v2 OCCT STEP measurements (`tests/reference/SOURCE.md`).
//! - Exact 3D triangle-mesh BVH distance (`intuicam_geom::mesh_distance_at`).

use std::f64::consts::TAU;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::{box_mesh, cylinder, extrude_polygon_y, revolve};
use intuicam_geom::{mesh_distance_at, DMat4, DVec3, Frame, TriMesh};
use serde::{Deserialize, Serialize};

use crate::{IndexAxis, MachineProfile, ToolChanger};

/// Role of a solid component in the 3D machine assembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssemblyComponentKind {
    /// Stationary headstock housing / spindle nose.
    Headstock,
    /// Rotating chuck body.
    ChuckBody,
    /// One chuck jaw.
    ChuckJaw,
    /// Z-axis carriage slide.
    Carriage,
    /// X-axis cross slide mounted on the carriage.
    CrossSlide,
    /// Rotating turret disc / toolpost block.
    TurretBody,
    /// Tool + holder mounted in turret station `T`.
    TurretStationTool(u32),
    /// Stationary tailstock body, quill, and live center.
    Tailstock,
    /// Rotating workpiece solid (stock or part).
    Workpiece,
}

impl AssemblyComponentKind {
    /// Human-readable label for diagnostics.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Headstock => "headstock".into(),
            Self::ChuckBody => "chuck body".into(),
            Self::ChuckJaw => "chuck jaw".into(),
            Self::Carriage => "carriage".into(),
            Self::CrossSlide => "cross slide".into(),
            Self::TurretBody => "turret body".into(),
            Self::TurretStationTool(n) => format!("turret station {n}"),
            Self::Tailstock => "tailstock".into(),
            Self::Workpiece => "workpiece".into(),
        }
    }
}

/// Parametric tailstock housing, quill, and live-center geometry (mm).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TailstockConfig {
    /// Axial position of the live center tip (`Z`, machine coordinates, mm).
    pub z_nose: f64,
    /// Length of the tapered live center cone (mm).
    pub center_length: f64,
    /// Live center tip radius (`> 0`, mm).
    pub center_tip_radius: f64,
    /// Exposed quill protrusion ahead of the tailstock body (mm).
    pub quill_extension: f64,
    /// Quill diameter (mm).
    pub quill_diameter: f64,
    /// Tailstock body axial length behind the quill (mm).
    pub body_length: f64,
    /// Tailstock body X width (mm).
    pub body_width: f64,
    /// Tailstock body Y height (mm).
    pub body_height: f64,
}

impl Default for TailstockConfig {
    fn default() -> Self {
        Self {
            z_nose: 150.0,
            center_length: 30.0,
            center_tip_radius: 3.0,
            quill_extension: 35.0,
            quill_diameter: 36.0,
            body_length: 120.0,
            body_width: 90.0,
            body_height: 100.0,
        }
    }
}

/// One tool/holder assembly mounted on the turret in turret-pivot local coordinates.
///
/// The mesh is authored in the station's unrotated reference orientation (tool tip
/// pointing along `-X` toward the spindle when `pose.turret_angle_rad + angle_rad == 0`)
/// and rotated by `pose.turret_angle_rad + angle_rad` around [`MachineAssembly::turret_index_axis`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurretStation3d {
    /// Turret station number (`T`).
    pub station: u32,
    /// Angular offset of this station around the turret index axis (radians).
    pub angle_rad: f64,
    /// Solid triangle mesh of tool + holder in station-local coordinates (mm).
    pub mesh: TriMesh,
}

/// Instantaneous kinematic state of the lathe slides, turret, and spindle.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct MachinePose {
    /// Cross-slide machine coordinate `X` (radial, mm).
    pub x: f64,
    /// Carriage machine coordinate `Z` (axial, mm).
    pub z: f64,
    /// Turret rotation angle around the index axis (radians; `0` selects station `0`).
    pub turret_angle_rad: f64,
    /// Spindle rotation angle around the `Z` axis (radians).
    pub spindle_angle_rad: f64,
}

/// Pairwise 3D clearance between one moving and one stationary/spindle-side solid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClearancePair {
    /// Moving slide / turret component.
    pub moving: AssemblyComponentKind,
    /// Fixed or spindle-mounted component.
    pub fixed: AssemblyComponentKind,
    /// Minimum Euclidean 3D distance in mm (`0.0` if colliding).
    pub distance_mm: f64,
    /// Closest witness point on the moving component (world mm).
    pub point_moving: DVec3,
    /// Closest witness point on the fixed component (world mm).
    pub point_fixed: DVec3,
    /// `true` when triangles touch or overlap (`distance_mm == 0.0`).
    pub colliding: bool,
}

/// Minimum 3D clearance summary across a pose or turret-index sweep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClearanceReport {
    /// Global minimum Euclidean distance across all checked pairs (mm).
    pub min_clearance_mm: f64,
    /// All pairwise distances at the worst pose.
    pub pairs: Vec<ClearancePair>,
    /// Turret angle (rad) where `min_clearance_mm` occurred.
    pub worst_turret_angle_rad: f64,
    /// Spindle angle (rad) where `min_clearance_mm` occurred.
    pub worst_spindle_angle_rad: f64,
}

impl ClearanceReport {
    /// `true` when any component pair collides or comes closer than `margin_mm`.
    #[must_use]
    pub fn has_collision(&self, margin_mm: f64) -> bool {
        self.min_clearance_mm < margin_mm
    }

    /// Returns the worst-clearance pair, if any pairs were evaluated.
    #[must_use]
    pub fn worst_pair(&self) -> Option<&ClearancePair> {
        self.pairs
            .iter()
            .min_by(|a, b| a.distance_mm.total_cmp(&b.distance_mm))
    }
}

/// The placements of a [`MachineAssembly`]'s moving groups at one pose
/// ([`MachineAssembly::transforms`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoseTransforms {
    /// Chuck body, jaws and the bar: turned by the spindle angle about `Z`.
    pub spindle: DMat4,
    /// Carriage: along `Z`.
    pub carriage: DMat4,
    /// Cross slide: to `(x, 0, z)`.
    pub cross_slide: DMat4,
    /// The turret pivot (the toolpost block without its index turn).
    pub pivot: DMat4,
    /// Turret or toolpost body, indexed.
    pub turret: DMat4,
}

/// 3D solid machine model built from a [`MachineProfile`] (or custom STEP-tessellated
/// meshes) for exact 3D pose clearance and turret-index swing checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineAssembly {
    /// Machine profile identifier.
    pub profile_id: String,
    /// Stationary headstock / spindle nose solid (machine coordinates, mm).
    pub headstock: TriMesh,
    /// Chuck body centered on Z (unrotated spindle-local coordinates, mm).
    pub chuck_body: TriMesh,
    /// Individual chuck jaws around Z (unrotated spindle-local coordinates, mm).
    pub chuck_jaws: Vec<TriMesh>,
    /// Optional stationary tailstock solid (machine coordinates, mm).
    pub tailstock: Option<TriMesh>,
    /// Z-carriage slide (carriage-local coordinates centered at `z = 0`, mm).
    pub carriage: TriMesh,
    /// X cross-slide (cross-slide-local coordinates at `(x = 0, z = 0)`, mm).
    pub cross_slide: TriMesh,
    /// Turret index pivot offset relative to `(pose.x, 0, pose.z)` (mm).
    pub turret_pivot_local: DVec3,
    /// Turret indexing axis ([`IndexAxis::ParallelToZ`] or [`IndexAxis::Perpendicular`]).
    pub turret_index_axis: IndexAxis,
    /// Turret disc or toolpost body in turret-pivot-local coordinates (mm).
    pub turret_body: TriMesh,
    /// Mounted turret/toolpost station solids in station-local coordinates (mm).
    pub turret_stations: Vec<TurretStation3d>,
}

impl MachineAssembly {
    /// Builds a parametric 3D assembly from `profile`, clamping `bar_radius` (mm) with 3
    /// jaws and optionally placing a tailstock at `tailstock`.
    ///
    /// Uses the OCCT-measured Haas chuck/jaw envelopes and ModuLathe 60 mm toolpost / Ø82 mm
    /// spindle front nose when present on `profile`.
    #[must_use]
    pub fn from_profile(
        profile: &MachineProfile,
        bar_radius: f64,
        tailstock: Option<TailstockConfig>,
    ) -> Self {
        let grip_r = bar_radius.max(0.5);

        // 1. Chuck body (unrotated Z-revolved solid).
        let (chuck_body, chuck_z_back, chuck_r_outer) = if !profile.chuck.body.is_empty() {
            let mut m = revolve(&profile.chuck.body, 36, &Frame::WORLD).welded(1e-9);
            if m.volume() < 0.0 {
                m.flip();
            }
            let z_back = profile
                .chuck
                .body
                .iter()
                .map(|p| p.z)
                .fold(f64::INFINITY, f64::min);
            let r_max = profile
                .chuck
                .body
                .iter()
                .map(|p| p.r)
                .fold(0.0_f64, f64::max);
            (m, z_back, r_max)
        } else {
            let r_outer = (profile.chuck.max_grip_diameter * 0.5 + 12.0).max(grip_r + 25.0);
            let z_back = -60.0;
            (cylinder(z_back, -14.0, r_outer, 36), z_back, r_outer)
        };

        // 2. Three chuck jaws spaced 120° around spindle Z, sitting radially from `grip_r`.
        let jaw_template = if !profile.chuck.jaw.is_empty() {
            let shifted: Vec<(f64, f64)> = profile
                .chuck
                .jaw
                .iter()
                .map(|p| (p.z, p.r + grip_r))
                .collect();
            // ModuLathe's jaws are 16 mm wide (measured on the owner's VEVOR model)
            let half_w = if profile.id == "modulathe-v2" {
                0.5 * MachineProfile::MODULATHE_CHUCK_JAW_WIDTH
            } else {
                (chuck_r_outer * 0.18).clamp(4.5, 10.0)
            };
            extrude_polygon_y(&shifted, -half_w, half_w)
        } else {
            let r_step1 = grip_r + (chuck_r_outer - grip_r).max(12.0) * 0.55;
            let r_base = (chuck_r_outer * 0.92).max(r_step1 + 6.0);
            let poly = [
                (-24.0, grip_r),
                (0.0, grip_r),
                (0.0, r_step1),
                (-8.0, r_step1),
                (-8.0, r_base),
                (-24.0, r_base),
            ];
            let half_w = (chuck_r_outer * 0.18).clamp(5.0, 12.0);
            extrude_polygon_y(&poly, -half_w, half_w)
        };
        let chuck_jaws = (0..3)
            .map(|k| {
                #[allow(clippy::cast_precision_loss)]
                let ang = TAU * (k as f64) / 3.0;
                let mut jaw = jaw_template.clone();
                jaw.transform(&DMat4::from_rotation_z(ang));
                jaw
            })
            .collect();

        // 3. Headstock behind chuck.
        let mut headstock = if profile.id == "modulathe-v2" {
            // OCCT `Head-SpindleFront`: Ø82 × 82.5 mm nose behind the Sanou 125 chuck.
            let mut h = cylinder(chuck_z_back - 82.5, chuck_z_back - 1.0, 41.0, 28);
            h.append(&box_mesh(
                DVec3::new(-90.0, -90.0, chuck_z_back - 220.0),
                DVec3::new(90.0, 90.0, chuck_z_back - 82.5),
            ));
            h
        } else {
            let hr = (profile.max_turning_diameter * 0.45).max(chuck_r_outer + 20.0);
            box_mesh(
                DVec3::new(-hr, -hr, chuck_z_back - 120.0),
                DVec3::new(hr, hr, chuck_z_back - 2.0),
            )
        };
        if headstock.volume() < 0.0 {
            headstock.flip();
        }

        // 4. Tailstock (when present).
        let tailstock_mesh = tailstock.map(build_tailstock_mesh);

        // 5. Turret / toolpost body & pivot offset from `(pose.x, 0, pose.z)`.
        let turret_index_axis = match profile.tool_changer {
            ToolChanger::Turret { index_axis, .. } => index_axis,
            ToolChanger::Toolpost { .. } | ToolChanger::Gang { .. } => IndexAxis::Perpendicular,
        };

        let (turret_pivot_local, turret_body) = if profile.id == "modulathe-v2" {
            // OCCT `Toolpost60Simple`: 60 × 60 × 60 mm tool block, tool extends 20 mm to -X;
            // the tip lies in the block's chuck-side face (-Z), as the upstream assembly
            // holds its `ToolParting20` blade flush with that face (Niklas, issue #234).
            let pivot = DVec3::new(50.0, 0.0, 30.0);
            let body = box_mesh(
                DVec3::new(-30.0, -30.0, -30.0),
                DVec3::new(30.0, 30.0, 30.0),
            );
            (pivot, body)
        } else {
            match turret_index_axis {
                IndexAxis::ParallelToZ => {
                    // Haas Desktop Lathe model: Ø99.6 mm drum (R = 49.8 mm), tools mounted on
                    // the -Z face sticking out ~15.2 mm radially beyond the rim (pivot = 65 mm).
                    let (drum_r, overhang) = if profile.id == "haas-desktop-lathe" {
                        (49.8, 15.2)
                    } else {
                        (55.0, 15.0)
                    };
                    let pivot_dx = profile
                        .turret_envelope
                        .as_ref()
                        .map(|e| e.index_clearance_radius)
                        .filter(|&r| r > drum_r)
                        .unwrap_or(drum_r + overhang);
                    let pivot = DVec3::new(pivot_dx, 0.0, 0.0);
                    // Drum sits behind (+Z side of) the active tool cutting plane Z = 0.
                    let body = cylinder(4.0, 48.0, drum_r, 32);
                    (pivot, body)
                }
                IndexAxis::Perpendicular => {
                    let pivot_dx = profile
                        .turret_envelope
                        .as_ref()
                        .map(|e| e.index_clearance_radius)
                        .filter(|&r| r > 35.0)
                        .unwrap_or(55.0);
                    let pivot = DVec3::new(pivot_dx, 0.0, 0.0);
                    let body = box_mesh(
                        DVec3::new(-30.0, -25.0, -30.0),
                        DVec3::new(30.0, 25.0, 30.0),
                    );
                    (pivot, body)
                }
            }
        };

        // 6. Carriage & cross-slide ride on the bed ways well below the headstock/chuck
        // envelope. Below is +Y: the frame is right-handed with Y = Z × X (ISO 841:2001
        // §5, DIN 66217), so with Z towards the tailstock and X towards the tool, +Y points
        // down to the bed (as the upstream ModuLathe v2 assembly has its bed at +Y).
        let way_top = (chuck_r_outer + 20.0).max(56.0);
        let cross_slide = box_mesh(
            DVec3::new(
                turret_pivot_local.x - 32.0,
                way_top,
                turret_pivot_local.z - 25.0,
            ),
            DVec3::new(
                turret_pivot_local.x + 80.0,
                way_top + 22.0,
                turret_pivot_local.z + 35.0,
            ),
        );
        let carriage = box_mesh(
            DVec3::new(
                turret_pivot_local.x - 10.0,
                way_top + 25.0,
                turret_pivot_local.z - 25.0,
            ),
            DVec3::new(
                turret_pivot_local.x + 120.0,
                way_top + 65.0,
                turret_pivot_local.z + 45.0,
            ),
        );

        Self {
            profile_id: profile.id.clone(),
            headstock,
            chuck_body,
            chuck_jaws,
            tailstock: tailstock_mesh,
            carriage,
            cross_slide,
            turret_pivot_local,
            turret_index_axis,
            turret_body,
            turret_stations: Vec::new(),
        }
    }

    /// Mounts a box-shaped tool/holder solid at `station` (angular offset `angle_rad` around
    /// the turret index axis) defined in unrotated station-local coordinates around the
    /// turret pivot.
    pub fn add_station_tool_box(
        &mut self,
        station: u32,
        angle_rad: f64,
        min_local: DVec3,
        max_local: DVec3,
    ) {
        self.turret_stations.push(TurretStation3d {
            station,
            angle_rad,
            mesh: box_mesh(min_local, max_local),
        });
    }

    fn turret_rotation(&self, angle_rad: f64) -> DMat4 {
        match self.turret_index_axis {
            IndexAxis::ParallelToZ => DMat4::from_rotation_z(angle_rad),
            IndexAxis::Perpendicular => DMat4::from_rotation_y(angle_rad),
        }
    }

    /// Where each moving group stands at `pose`: local coordinates → machine coordinates,
    /// as the clearance checks place them (and the playback view draws them).
    #[must_use]
    pub fn transforms(&self, pose: MachinePose) -> PoseTransforms {
        let cross_slide = DMat4::from_translation(DVec3::new(pose.x, 0.0, pose.z));
        let pivot = cross_slide * DMat4::from_translation(self.turret_pivot_local);
        PoseTransforms {
            spindle: DMat4::from_rotation_z(pose.spindle_angle_rad),
            carriage: DMat4::from_translation(DVec3::new(0.0, 0.0, pose.z)),
            cross_slide,
            pivot,
            turret: pivot * self.turret_rotation(pose.turret_angle_rad),
        }
    }

    /// Evaluates exact 3D clearances between all moving and fixed/spindle-side components at
    /// `pose`, optionally against a `workpiece` mesh in unrotated spindle coordinates.
    #[must_use]
    pub fn check_pose(&self, pose: MachinePose, workpiece: Option<&TriMesh>) -> ClearanceReport {
        self.check_pose_filtered(pose, workpiece, None)
    }

    /// Evaluates exact 3D clearances at `pose`, optionally skipping collision between the
    /// currently cutting station `active_station` and `workpiece` so normal cutting engagement
    /// does not raise false alarms.
    #[must_use]
    pub fn check_pose_filtered(
        &self,
        pose: MachinePose,
        workpiece: Option<&TriMesh>,
        active_station: Option<u32>,
    ) -> ClearanceReport {
        let PoseTransforms {
            spindle: tf_spindle,
            carriage: tf_carriage,
            cross_slide: tf_cross,
            pivot: tf_pivot,
            turret: tf_turret,
        } = self.transforms(pose);
        let tf_ident = DMat4::IDENTITY;

        let mut fixed_list: Vec<(AssemblyComponentKind, &TriMesh, DMat4)> = Vec::new();
        if !self.headstock.is_empty() {
            fixed_list.push((AssemblyComponentKind::Headstock, &self.headstock, tf_ident));
        }
        if !self.chuck_body.is_empty() {
            fixed_list.push((
                AssemblyComponentKind::ChuckBody,
                &self.chuck_body,
                tf_spindle,
            ));
        }
        for jaw in &self.chuck_jaws {
            if !jaw.is_empty() {
                fixed_list.push((AssemblyComponentKind::ChuckJaw, jaw, tf_spindle));
            }
        }
        if let Some(ref ts) = self.tailstock {
            if !ts.is_empty() {
                fixed_list.push((AssemblyComponentKind::Tailstock, ts, tf_ident));
            }
        }
        if let Some(wp) = workpiece {
            if !wp.is_empty() {
                fixed_list.push((AssemblyComponentKind::Workpiece, wp, tf_spindle));
            }
        }

        let mut moving_list: Vec<(AssemblyComponentKind, &TriMesh, DMat4)> = Vec::new();
        if !self.carriage.is_empty() {
            moving_list.push((AssemblyComponentKind::Carriage, &self.carriage, tf_carriage));
        }
        if !self.cross_slide.is_empty() {
            moving_list.push((
                AssemblyComponentKind::CrossSlide,
                &self.cross_slide,
                tf_cross,
            ));
        }
        if !self.turret_body.is_empty() {
            moving_list.push((
                AssemblyComponentKind::TurretBody,
                &self.turret_body,
                tf_turret,
            ));
        }
        for st in &self.turret_stations {
            if !st.mesh.is_empty() {
                let tf_st = tf_pivot * self.turret_rotation(pose.turret_angle_rad + st.angle_rad);
                moving_list.push((
                    AssemblyComponentKind::TurretStationTool(st.station),
                    &st.mesh,
                    tf_st,
                ));
            }
        }

        let mut pairs = Vec::with_capacity(moving_list.len() * fixed_list.len());
        let mut min_clearance_mm = f64::INFINITY;

        for &(m_kind, m_mesh, m_tf) in &moving_list {
            for &(f_kind, f_mesh, f_tf) in &fixed_list {
                if let Some(active) = active_station {
                    if m_kind == AssemblyComponentKind::TurretStationTool(active)
                        && f_kind == AssemblyComponentKind::Workpiece
                    {
                        continue;
                    }
                }
                if let Some(res) = mesh_distance_at(m_mesh, &m_tf, f_mesh, &f_tf) {
                    min_clearance_mm = min_clearance_mm.min(res.distance);
                    pairs.push(ClearancePair {
                        moving: m_kind,
                        fixed: f_kind,
                        distance_mm: res.distance,
                        point_moving: res.point_a,
                        point_fixed: res.point_b,
                        colliding: res.intersecting,
                    });
                }
            }
        }

        ClearanceReport {
            min_clearance_mm,
            pairs,
            worst_turret_angle_rad: pose.turret_angle_rad,
            worst_spindle_angle_rad: pose.spindle_angle_rad,
        }
    }

    /// Sweeps a turret index from `from_angle_rad` to `to_angle_rad` in `steps` increments at
    /// stationary carriage/cross-slide `(x, z)` across `spindle_samples` chuck phases and
    /// returns the worst-case [`ClearanceReport`].
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn check_turret_index(
        &self,
        x: f64,
        z: f64,
        from_angle_rad: f64,
        to_angle_rad: f64,
        steps: usize,
        workpiece: Option<&TriMesh>,
        spindle_samples: usize,
    ) -> ClearanceReport {
        let n_steps = steps.max(1);
        let n_spindle = spindle_samples.max(1);
        #[allow(clippy::cast_precision_loss)]
        let sp_period = if self.chuck_jaws.is_empty() {
            TAU
        } else {
            TAU / self.chuck_jaws.len() as f64
        };

        let mut worst: Option<ClearanceReport> = None;

        for k in 0..=n_steps {
            #[allow(clippy::cast_precision_loss)]
            let t = k as f64 / n_steps as f64;
            let turret_angle_rad = from_angle_rad + (to_angle_rad - from_angle_rad) * t;
            for s in 0..n_spindle {
                #[allow(clippy::cast_precision_loss)]
                let spindle_angle_rad = sp_period * (s as f64 / n_spindle as f64);
                let rep = self.check_pose(
                    MachinePose {
                        x,
                        z,
                        turret_angle_rad,
                        spindle_angle_rad,
                    },
                    workpiece,
                );
                let is_worse = worst
                    .as_ref()
                    .is_none_or(|w| rep.min_clearance_mm < w.min_clearance_mm);
                if is_worse {
                    let hit_zero = rep.min_clearance_mm == 0.0;
                    worst = Some(rep);
                    if hit_zero {
                        return worst.unwrap();
                    }
                }
            }
        }

        worst.unwrap_or(ClearanceReport {
            min_clearance_mm: f64::INFINITY,
            pairs: Vec::new(),
            worst_turret_angle_rad: from_angle_rad,
            worst_spindle_angle_rad: 0.0,
        })
    }

    /// Binary-searches `[x_lo, x_hi]` for the smallest cross-slide retract `X` (mm) at axial
    /// position `z` where a full 360° turret index clears all fixed/spindle components by at
    /// least `margin_mm`. Returns `None` if even `x_hi` collides.
    #[must_use]
    pub fn min_safe_index_x(
        &self,
        z: f64,
        x_lo: f64,
        x_hi: f64,
        margin_mm: f64,
        steps: usize,
        workpiece: Option<&TriMesh>,
    ) -> Option<f64> {
        let mut lo = x_lo.min(x_hi);
        let mut hi = x_lo.max(x_hi);

        let hi_rep = self.check_turret_index(hi, z, 0.0, TAU, steps, workpiece, 3);
        if hi_rep.has_collision(margin_mm) {
            return None;
        }
        let lo_rep = self.check_turret_index(lo, z, 0.0, TAU, steps, workpiece, 3);
        if !lo_rep.has_collision(margin_mm) {
            return Some(lo);
        }

        for _ in 0..22 {
            let mid = 0.5 * (lo + hi);
            let rep = self.check_turret_index(mid, z, 0.0, TAU, steps, workpiece, 3);
            if rep.has_collision(margin_mm) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(hi)
    }
}

/// Builds a closed, outward-oriented 3D stock mesh for `form` spanning `z_back..z_front`
/// in chuck-face coordinates (`z = 0` at the chuck jaw front face, so `z_back = -grip_length`
/// captures the material clamped inside the jaws).
///
/// Supports [`StockForm::RoundBar`], [`StockForm::Tube`] (hollow annulus), and
/// [`StockForm::HexBar`] (6-sided regular prism of across-flats `s`).
#[must_use]
pub fn workpiece_stock_mesh(
    form: crate::workholding::StockForm,
    outer_radius: f64,
    z_back: f64,
    z_front: f64,
    segments: usize,
) -> TriMesh {
    use crate::workholding::StockForm;

    let (z0, z1) = if z_back <= z_front {
        (z_back, z_front)
    } else {
        (z_front, z_back)
    };
    if (z1 - z0) <= 1e-9 || outer_radius <= 1e-6 {
        return TriMesh::new();
    }
    let segs = segments.max(12);
    match form {
        StockForm::RoundBar => cylinder(z0, z1, outer_radius, segs),
        StockForm::Tube { inner_diameter } => {
            let r_in = (inner_diameter * 0.5).clamp(0.0, outer_radius - 1e-4);
            if r_in <= 1e-4 {
                return cylinder(z0, z1, outer_radius, segs);
            }
            let mut m = revolve(
                &[
                    Zr::new(z0, r_in),
                    Zr::new(z1, r_in),
                    Zr::new(z1, outer_radius),
                    Zr::new(z0, outer_radius),
                ],
                segs,
                &Frame::WORLD,
            )
            .welded(1e-9);
            if m.volume() < 0.0 {
                m.flip();
            }
            m
        }
        StockForm::HexBar { across_flats } => {
            let r_corner = if across_flats.is_finite() && across_flats > 0.0 {
                across_flats / 3.0_f64.sqrt()
            } else {
                outer_radius
            };
            cylinder(z0, z1, r_corner, 6)
        }
    }
}

fn build_tailstock_mesh(ts: TailstockConfig) -> TriMesh {
    let z0 = ts.z_nose;
    let z1 = z0 + ts.center_length.max(5.0);
    let z2 = z1 + ts.quill_extension.max(0.0);
    let z3 = z2 + ts.body_length.max(10.0);
    let quill_r = (ts.quill_diameter * 0.5).max(ts.center_tip_radius + 2.0);
    let tip_r = ts.center_tip_radius.max(0.5).min(quill_r * 0.5);
    let cone_base_r = (quill_r * 0.7).max(tip_r + 1.0);

    let mut mesh = revolve(
        &[
            Zr::new(z0, 0.0),
            Zr::new(z1, 0.0),
            Zr::new(z1, cone_base_r),
            Zr::new(z0, tip_r),
        ],
        24,
        &Frame::WORLD,
    )
    .welded(1e-9);
    if mesh.volume() < 0.0 {
        mesh.flip();
    }
    if ts.quill_extension > 1e-6 {
        mesh.append(&cylinder(z1, z2, quill_r, 24));
    }
    let hw = ts.body_width.max(ts.quill_diameter) * 0.5;
    let hh = ts.body_height.max(ts.quill_diameter) * 0.5;
    mesh.append(&box_mesh(DVec3::new(-hw, -hh, z2), DVec3::new(hw, hh, z3)));
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_geom::mesh_mesh_distance;

    // Reference: ISO 841:2001 / DIN 66217 slide kinematics (closed form). The tool's
    // reference point rides on the cross slide's origin, so it stands at (x, 0, z); the
    // carriage moves along Z only; the spindle turns a point (r, 0, z) counter-clockwise
    // about +Z to (r·cos φ, r·sin φ, z); the turret pivot is the cross slide's origin plus
    // `turret_pivot_local`.
    #[test]
    fn pose_transforms_follow_the_slides() {
        let a = MachineAssembly::from_profile(&MachineProfile::modulathe_v2(), 10.0, None);
        let pose = MachinePose {
            x: 12.5,
            z: -30.0,
            turret_angle_rad: 0.0,
            spindle_angle_rad: 0.4,
        };
        let t = a.transforms(pose);
        let o = DVec3::ZERO;
        assert!(
            (t.cross_slide.transform_point3(o) - DVec3::new(12.5, 0.0, -30.0)).length() < 1e-12
        );
        assert!(
            (t.carriage.transform_point3(DVec3::new(3.0, 4.0, 5.0)) - DVec3::new(3.0, 4.0, -25.0))
                .length()
                < 1e-12
        );
        let p = t.spindle.transform_point3(DVec3::new(20.0, 0.0, -7.0));
        assert!(
            (p - DVec3::new(20.0 * 0.4_f64.cos(), 20.0 * 0.4_f64.sin(), -7.0)).length() < 1e-12
        );
        let pivot = DVec3::new(12.5, 0.0, -30.0) + a.turret_pivot_local;
        assert!((t.pivot.transform_point3(o) - pivot).length() < 1e-12);
        assert!((t.turret.transform_point3(o) - pivot).length() < 1e-12);
    }

    fn barycentric_surface_samples(mesh: &TriMesh, n: usize) -> Vec<DVec3> {
        let mut out = Vec::new();
        for [a, b, c] in mesh.triangle_points() {
            for i in 0..=n {
                for j in 0..=(n - i) {
                    let k = n - i - j;
                    #[allow(clippy::cast_precision_loss)]
                    let inv = 1.0 / n as f64;
                    #[allow(clippy::cast_precision_loss)]
                    let p = a * (i as f64 * inv) + b * (j as f64 * inv) + c * (k as f64 * inv);
                    out.push(p);
                }
            }
        }
        out
    }

    // Reference: closed-form radial turret-swing clearance (`X_pivot - R_work - L_bar`) for
    // a drum turret (`IndexAxis::ParallelToZ`) and axial swing clearance
    // (`Z_tailstock - Z_pivot - L_bar`) for a toolpost (`IndexAxis::Perpendicular`).
    #[test]
    fn closed_form_turret_swing_clearance_and_min_safe_x() {
        // 1. ParallelToZ drum turret with a long boring bar on station 2 (mounted at 180°).
        let mut drum =
            MachineAssembly::from_profile(&MachineProfile::haas_desktop_lathe(), 6.0, None);
        // Workpiece Ø20 × 40 mm cylinder centered at Z ∈ [0, 40].
        let wp = cylinder(0.0, 40.0, 10.0, 32);
        // Station 2 bar extends in [-95, -50] in -X when aligned at angle 0 (L_bar = 95 mm).
        drum.add_station_tool_box(
            2,
            std::f64::consts::PI,
            DVec3::new(-95.0, -3.0, -3.0),
            DVec3::new(-49.8, 3.0, 3.0),
        );
        // Turret pivot is at X_world = pose.x + 65.0. When rotating by π, station 2 points
        // straight toward -X (at Z = 0, hitting cylinder R = 10.0 whenever pose.x + 65 - 95 <= 10,
        // i.e. critical pose.x = 40.0 mm!).
        let collide = drum.check_turret_index(30.0, 10.0, 0.0, TAU, 36, Some(&wp), 1);
        assert!(collide.has_collision(0.5), "{collide:?}");
        assert_eq!(
            collide.worst_pair().unwrap().moving,
            AssemblyComponentKind::TurretStationTool(2)
        );
        assert_eq!(
            collide.worst_pair().unwrap().fixed,
            AssemblyComponentKind::Workpiece
        );

        let safe_x = drum
            .min_safe_index_x(10.0, 10.0, 120.0, 5.0, 36, Some(&wp))
            .expect("safe index X exists");
        // Closed form with 5.0 mm margin: X_safe = 40.0 + 5.0 = 45.0 mm.
        assert!(
            (safe_x - 45.0).abs() < 0.15,
            "safe_x={safe_x:.3} vs expected 45.000"
        );

        // 2. Perpendicular toolpost (`R_y`) swinging a boring bar into the tailstock body face.
        let ts = TailstockConfig {
            z_nose: 95.0,
            center_length: 10.0,
            quill_extension: 0.0, // body front face sits at z = 95 + 10 = 105.0 mm
            quill_diameter: 14.0,
            body_width: 160.0,
            ..TailstockConfig::default()
        };
        let mut post =
            MachineAssembly::from_profile(&MachineProfile::modulathe_v2(), 12.0, Some(ts));
        // The pivot sits 50 mm from the tip in X and 30 mm in Z (the tip in the toolpost's
        // chuck-side face, issue #234), so pose.z = pivot Z - 30.
        let dz = post.turret_pivot_local.z;
        assert_eq!(dz, 30.0);
        // Bar along -X out to X_local = -55.0 (L_bar = 55 mm) around pivot X = 50.0 (at pose.x = 0).
        // Minimum distance from (50, pose.z) to live-center (r <= 7, Z >= 95) is hypot(43, 40) = 58.7 > 55,
        // so the swept arc meets ONLY the flat tailstock body face at Z = 105.0 mm.
        post.add_station_tool_box(
            2,
            0.0,
            DVec3::new(-55.0, -4.0, -4.0),
            DVec3::new(-30.0, 4.0, 4.0),
        );
        // At pivot Z = 55.0 (toolpost Z ∈ [25, 85], clear of chuck), swinging forward reaches
        // Z = 110.0 > body front 105.0 -> hits Tailstock!
        let ts_crash =
            post.check_turret_index(0.0, 55.0 - dz, 0.0, std::f64::consts::PI, 36, None, 1);
        assert!(ts_crash.has_collision(0.1), "{ts_crash:?}");
        assert_eq!(
            ts_crash.worst_pair().unwrap().fixed,
            AssemblyComponentKind::Tailstock
        );
        // At pivot Z = 47.5, toolpost corner-to-chuck clearance is 47.5 - 30*sqrt(2) = 5.074 mm,
        // while bar corner-radius hypot(55, 4) = 55.145 mm gives exact continuous gap to
        // tailstock = 105.0 - (47.5 + hypot(55, 4)) = 2.355 mm (discrete 5° step: 2.361 mm).
        let ts_clear =
            post.check_turret_index(0.0, 47.5 - dz, 0.0, std::f64::consts::PI, 36, None, 1);
        let pair = ts_clear.worst_pair().unwrap();
        assert_eq!(pair.moving, AssemblyComponentKind::TurretStationTool(2));
        assert_eq!(pair.fixed, AssemblyComponentKind::Tailstock);
        let expected_gap = 105.0 - (47.5 + 55.0_f64.hypot(4.0));
        assert!(
            (pair.distance_mm - expected_gap).abs() < 0.02,
            "gap={:.4} vs expected {expected_gap:.4}",
            pair.distance_mm
        );
    }

    // Reference: 3D rotation symmetry of a 3-jaw chuck (jaws at 0°, 120°, 240°): a tool
    // parked at Y = 0, Z = -2.0 near X = 12.0 clears between two jaws at spindle angle 60°
    // (~1.67 mm exact gap) yet collides with Jaw 0 at spindle angle 0°.
    // (This distinction is impossible in 2D!)
    #[test]
    fn three_jaw_chuck_phase_distinguishes_clearance_from_collision() {
        let mut haas =
            MachineAssembly::from_profile(&MachineProfile::haas_desktop_lathe(), 5.0, None);
        // Small probe/tool finger parked inside the jaw swept radius (`R = 12 < 15.06`),
        // at Z = -2.0 (right in front of the jaw step!).
        haas.turret_stations.clear();
        haas.add_station_tool_box(
            1,
            0.0,
            DVec3::new(-haas.turret_pivot_local.x, -2.0, -2.0),
            DVec3::new(-haas.turret_pivot_local.x + 12.0, 2.0, 0.0),
        );

        // Pose x = 10.0 puts the tool tip at X ∈ [10, 22], Z ∈ [-2, 0], Y ∈ [-2, 2].
        // Jaw at θ = 0 sits at X ∈ [5, 15.06], Y ∈ [-5, 5], Z ∈ [-4.8, 0] -> COLLIDES at θ = 0!
        let hit = haas.check_pose(
            MachinePose {
                x: 10.0,
                z: 0.0,
                turret_angle_rad: 0.0,
                spindle_angle_rad: 0.0,
            },
            None,
        );
        assert!(hit.min_clearance_mm == 0.0, "{hit:?}");
        assert_eq!(
            hit.worst_pair().unwrap().fixed,
            AssemblyComponentKind::ChuckJaw
        );

        // Rotate spindle 60°: jaws sit at 60°, 180°, 300°, clearing Y ∈ [-2, 2] by ~1.67 mm!
        let clear = haas.check_pose(
            MachinePose {
                x: 10.0,
                z: 0.0,
                turret_angle_rad: 0.0,
                spindle_angle_rad: std::f64::consts::FRAC_PI_3,
            },
            None,
        );
        assert!(clear.min_clearance_mm > 1.5, "{clear:?}");
    }

    // Reference: docs/roadmap.md Phase 2 — verify MachineAssembly 3D distances against an
    // independent dense 3D barycentric surface-point sampling oracle on Haas Desktop Lathe
    // and ModuLathe v2 using their OCCT reference geometry.
    #[test]
    fn haas_and_modulathe_pose_distances_match_dense_3d_sampled_oracle() {
        let mut haas =
            MachineAssembly::from_profile(&MachineProfile::haas_desktop_lathe(), 5.0, None);
        haas.add_station_tool_box(
            1,
            0.0,
            DVec3::new(-haas.turret_pivot_local.x, -4.0, -4.0),
            DVec3::new(-49.8, 4.0, 4.0),
        );
        let wp = cylinder(0.0, 25.0, 5.0, 24);
        let pose = MachinePose {
            x: 24.0,
            z: 8.0,
            turret_angle_rad: 0.4,
            spindle_angle_rad: 0.25,
        };
        let rep = haas.check_pose_filtered(pose, Some(&wp), None);

        // Independently build transformed Tool 1 and Chuck Jaw 0 and sample dense points.
        let mut tool_world = haas.turret_stations[0].mesh.clone();
        let tf_tool = DMat4::from_translation(DVec3::new(pose.x, 0.0, pose.z))
            * DMat4::from_translation(haas.turret_pivot_local)
            * DMat4::from_rotation_z(pose.turret_angle_rad);
        tool_world.transform(&tf_tool);

        let mut jaw_world = haas.chuck_jaws[0].clone();
        jaw_world.transform(&DMat4::from_rotation_z(pose.spindle_angle_rad));

        let exact_pair = mesh_mesh_distance(&tool_world, &jaw_world).unwrap();
        let sampled = {
            let p1 = barycentric_surface_samples(&tool_world, 5);
            let p2 = barycentric_surface_samples(&jaw_world, 5);
            p1.iter()
                .flat_map(|p| p2.iter().map(move |q| p.distance(*q)))
                .fold(f64::INFINITY, f64::min)
        };
        assert!(exact_pair.distance <= sampled + 1e-12);
        assert!(sampled - exact_pair.distance < 1.5);
        assert!(rep.min_clearance_mm <= exact_pair.distance + 1e-12);

        // Also check ModuLathe v2 60 mm toolpost & Ø82 headstock build watertight non-empty meshes.
        let modu = MachineAssembly::from_profile(
            &MachineProfile::modulathe_v2(),
            12.0,
            Some(TailstockConfig::default()),
        );
        assert_eq!(modu.turret_body.open_edges(1e-9), 0);
        assert!((modu.turret_body.volume() - 216_000.0).abs() < 1e-6);
        assert_eq!(modu.headstock.open_edges(1e-9), 0);
        assert!(modu.tailstock.is_some());
    }

    // Reference: Pappus closed-form volumes for annular tube `π·(R² - r²)·L` and regular
    // hexagonal prism `(√3 / 2)·s²·L`, plus clamped stock extending behind `z = 0` inside
    // the three chuck jaws.
    #[test]
    fn tube_hex_and_clamped_stock_3d_meshes() {
        use crate::workholding::StockForm;

        let tube = workpiece_stock_mesh(
            StockForm::Tube {
                inner_diameter: 16.0,
            },
            20.0,
            -12.0,
            40.0,
            48,
        );
        assert_eq!(tube.open_edges(1e-9), 0);
        let len = 52.0;
        let pappus_tube = std::f64::consts::PI * (20.0_f64.powi(2) - 8.0_f64.powi(2)) * len;
        assert!((tube.volume() - pappus_tube).abs() / pappus_tube < 0.01);

        let s = 30.0_f64;
        let hex =
            workpiece_stock_mesh(StockForm::HexBar { across_flats: s }, 20.0, -10.0, 30.0, 24);
        assert_eq!(hex.open_edges(1e-9), 0);
        let exact_hex = 0.5 * 3.0_f64.sqrt() * s * s * 40.0;
        assert!((hex.volume() - exact_hex).abs() < 1e-4);

        // Clamped stock mesh extends back into the chuck jaws by `grip_length = 8 mm`.
        let haas_prof = MachineProfile::haas_desktop_lathe();
        let haas = MachineAssembly::from_profile(&haas_prof, 10.0, None);
        let stock = workpiece_stock_mesh(
            StockForm::RoundBar,
            10.0,
            -haas_prof.chuck.grip_length,
            25.0,
            32,
        );
        // Stock cylinder touches jaw gripping faces at R = 10.0 inside [-8, 0].
        assert!(stock.bounds().min.z <= -8.0 + 1e-6);
        let jaw_dist = mesh_mesh_distance(&haas.chuck_jaws[0], &stock)
            .unwrap()
            .distance;
        assert!(
            jaw_dist < 1e-3,
            "clamped stock should contact jaw: {jaw_dist}"
        );
    }
}
