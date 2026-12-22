//! Workholding physics, stock forms, jaw geometry, and chuck clamping safety
//! (EN 1550 / ISO 16156 / VDI 3106).
//!
//! Pure-Rust data and closed-form calculations; no I/O, builds cleanly for
//! `wasm32-unknown-unknown`.

use std::f64::consts::{PI, TAU};

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

use crate::material::{IsoGroup, Material};

/// Cross-sectional form of the raw bar stock.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StockForm {
    /// Solid round bar (EN 10060 / EN 10278).
    #[default]
    RoundBar,
    /// Seamless or welded hollow round tube / pipe (DIN EN 10305 / EN 10297).
    Tube {
        /// Bore inner diameter of the raw tube (mm).
        inner_diameter: f64,
    },
    /// Regular hexagonal bright bar (EN 10278).
    ///
    /// Circumscribed circle diameter is `2 * across_flats / √3`; cutting OD passes near
    /// the flats are interrupted.
    HexBar {
        /// Wrench width / across-flats dimension `s` (mm).
        across_flats: f64,
    },
}

impl StockForm {
    /// Inner bore diameter of the raw stock (`0.0` for solid round or hex bar).
    #[must_use]
    pub fn inner_diameter(&self) -> f64 {
        match *self {
            Self::Tube { inner_diameter } if inner_diameter.is_finite() => inner_diameter.max(0.0),
            Self::RoundBar | Self::Tube { .. } | Self::HexBar { .. } => 0.0,
        }
    }

    /// Circumscribed turning / swept OD of the raw stock (mm).
    ///
    /// For a regular hexagon with across-flats `s`, the corner diameter is `2·s / √3`.
    #[must_use]
    pub fn swept_diameter(&self, nominal_od: f64) -> f64 {
        match *self {
            Self::HexBar { across_flats } if across_flats.is_finite() && across_flats > 0.0 => {
                2.0 * across_flats / 3.0_f64.sqrt()
            }
            Self::RoundBar | Self::Tube { .. } | Self::HexBar { .. } => nominal_od.max(0.0),
        }
    }

    /// Largest full cylinder inscribed inside the raw stock cross-section (mm).
    ///
    /// For a regular hexagon with across-flats `s`, any finished round OD must fit
    /// within `s`.
    #[must_use]
    pub fn inscribed_diameter(&self, nominal_od: f64) -> f64 {
        match *self {
            Self::HexBar { across_flats } if across_flats.is_finite() && across_flats > 0.0 => {
                across_flats
            }
            Self::RoundBar | Self::Tube { .. } | Self::HexBar { .. } => nominal_od.max(0.0),
        }
    }

    /// `true` when outer turning starts in an interrupted cut (`HexBar`).
    #[must_use]
    pub fn is_interrupted(&self) -> bool {
        matches!(self, Self::HexBar { .. })
    }
}

/// Chuck jaw interface type.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JawType {
    /// Hardened serrated top jaws (the cobbled jaws of VDI 3106).
    #[default]
    HardSerrated,
    /// Hard jaws with claws that bite into the part (the clawed jaws of VDI 3106).
    HardClawed,
    /// Soft jaws bored to a finished diameter with an axial backstop face (the
    /// smooth jaws of VDI 3106).
    SoftBored {
        /// Bored clamping pocket diameter (mm).
        bore_diameter_mm: f64,
        /// Axial pocket depth behind the jaw face (mm).
        depth_mm: f64,
    },
    /// Spring collet (ER / 5C / W20) wrapping near-continuously around the bar.
    Collet,
}

/// Surface of the workpiece where the jaws grip it, as VDI 3106:2004-04 Table 1 classes
/// it. The guideline gives no `Ra` or `Rz` limits for the classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrippedSurface {
    /// Fine-finished or ground.
    FineFinished,
    /// Finished to roughed: a turned surface. Also the default for bar stock, because
    /// bright bar (EN 10278) is smoother than a raw surface.
    #[default]
    Turned,
    /// Raw: hot-rolled (EN 10060), forged or cast skin.
    Raw,
}

/// Friction between jaw and workpiece in the two directions the part can slip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JawFriction {
    /// `µ_spt`, against slipping round under the cutting torque.
    pub tangential: f64,
    /// `µ_spa`, against slipping along the spindle axis.
    pub axial: f64,
}

impl JawType {
    /// Friction coefficients on a **steel** workpiece, VDI 3106:2004-04 clause 2, Table 1
    /// (checked against the owner's copy).
    ///
    /// - Bored soft jaws are the guideline's smooth jaws (its worked example 2).
    /// - Hard serrated jaws are taken as its cobbled jaws (our reading, the lower of the
    ///   two hard jaw classes).
    /// - Collets are not in the guideline. They are taken as smooth jaws, **unverified**.
    #[must_use]
    pub fn friction(&self, surface: GrippedSurface) -> JawFriction {
        let (tangential, axial) = match (self, surface) {
            (Self::SoftBored { .. } | Self::Collet, GrippedSurface::FineFinished) => (0.06, 0.12),
            (Self::SoftBored { .. } | Self::Collet, GrippedSurface::Turned) => (0.10, 0.20),
            (Self::SoftBored { .. } | Self::Collet, GrippedSurface::Raw) => (0.14, 0.28),
            (Self::HardSerrated, GrippedSurface::FineFinished) => (0.12, 0.22),
            (Self::HardSerrated, GrippedSurface::Turned) => (0.20, 0.36),
            (Self::HardSerrated, GrippedSurface::Raw) => (0.28, 0.50),
            (Self::HardClawed, GrippedSurface::FineFinished) => (0.22, 0.36),
            (Self::HardClawed, GrippedSurface::Turned) => (0.36, 0.60),
            (Self::HardClawed, GrippedSurface::Raw) => (0.50, 0.84),
        };
        JawFriction { tangential, axial }
    }
}

/// Correction of the steel friction coefficients for the workpiece material,
/// VDI 3106:2004-04 clause 2 (listed with Table 1): aluminium alloys 0.97, brass 0.92,
/// grey cast iron 0.80.
///
/// The guideline names no direction, so the factor is applied to both (our reading). It
/// gives nothing for other materials: the brass value is used for all copper alloys and
/// the grey iron value for all cast irons, and the rest (stainless steel, titanium,
/// plastics) keep the steel value (all **unverified**).
#[must_use]
pub fn material_friction_factor(material: &Material) -> f64 {
    match (material.group, material.vdi3323) {
        (IsoGroup::K, _) => 0.80,
        (IsoGroup::N, Some(21..=25)) => 0.97,
        (IsoGroup::N, Some(26..=28)) => 0.92,
        _ => 1.0,
    }
}

/// Direction of jaw actuation relative to the spindle centerline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClampingMode {
    /// Jaws close inward onto the outside diameter (`ExternalOd`): centrifugal force
    /// reduces effective clamping force with `n²`.
    #[default]
    ExternalOd,
    /// Jaws expand outward inside a bore (`InternalId`): centrifugal force adds to
    /// gripping force (still bounded by jaw retention strength).
    InternalId,
}

/// Mechanical & safety parameters of a chuck workholding setup.
///
/// References:
/// - DIN EN 1550 / ISO 16156 (safety of lathe chucks: residual static clamping force
///   `≥ 1/3 · F_0` at maximum permissible chuck speed `n_max`).
/// - VDI 3106:2004-04 clause 2 (clamping force needed to hold the part, safety factors).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WorkholdingSpec {
    /// Number of jaws (typically 3; 6-jaw or collet approximated by effective jaw count).
    pub jaw_count: u32,
    /// Jaw contact type.
    pub jaw_type: JawType,
    /// External clamping vs internal expansion.
    pub clamping_mode: ClampingMode,
    /// Total static radial clamping force `F_sp0` summed over all jaws (N).
    pub static_clamping_force_n: f64,
    /// Moving mass of one jaw assembly (top + master jaw effective mass, kg).
    pub jaw_mass_kg: f64,
    /// Radial offset from the gripping surface to the jaw assembly's centre of gravity (mm).
    pub jaw_cg_radial_offset_mm: f64,
    /// Surface the jaws grip.
    #[serde(default)]
    pub gripped_surface: GrippedSurface,
    /// Measured jaw-to-workpiece friction coefficient `µ`, used in both directions and
    /// without a material correction; `None` uses [`JawType::friction`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction_coeff: Option<f64>,
}

impl Default for WorkholdingSpec {
    fn default() -> Self {
        Self {
            jaw_count: 3,
            jaw_type: JawType::HardSerrated,
            clamping_mode: ClampingMode::ExternalOd,
            static_clamping_force_n: 14_000.0,
            jaw_mass_kg: 0.18,
            jaw_cg_radial_offset_mm: 18.0,
            gripped_surface: GrippedSurface::default(),
            friction_coeff: None,
        }
    }
}

impl WorkholdingSpec {
    /// The friction coefficients of this chuck on a workpiece with the given
    /// [`material_friction_factor`].
    #[must_use]
    pub fn friction(&self, material_factor: f64) -> JawFriction {
        if let Some(mu) = self.friction_coeff {
            let mu = mu.max(1e-6);
            return JawFriction {
                tangential: mu,
                axial: mu,
            };
        }
        let steel = self.jaw_type.friction(self.gripped_surface);
        let k = material_factor.max(1e-6);
        JawFriction {
            tangential: steel.tangential * k,
            axial: steel.axial * k,
        }
    }
}

/// Cutting & geometric load applied to the clamped workpiece during a setup.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClampingLoad {
    /// Clamped surface diameter (mm).
    pub grip_diameter_mm: f64,
    /// Axial engagement length inside the jaws (mm).
    pub grip_length_mm: f64,
    /// Unsupported axial stickout from the jaw front face to the cutting point (mm).
    pub overhang_length_mm: f64,
    /// Maximum spindle speed occurring in the setup (rpm).
    pub spindle_rpm: f64,
    /// Peak tangential cutting force `F_c` (N).
    pub cutting_force_tangential_n: f64,
    /// Peak axial feed thrust `F_f` pushing towards the chuck (N).
    pub cutting_force_axial_n: f64,
    /// Peak passive (radial) force `F_p` (N).
    pub cutting_force_passive_n: f64,
    /// Workpiece cutting diameter at peak tangential force (mm).
    pub cutting_diameter_mm: f64,
    /// [`material_friction_factor`] of the workpiece.
    pub material_friction_factor: f64,
    /// Torque `M_da` of a tool drilling on the spindle axis (N·m); its thrust is part of
    /// `cutting_force_axial_n`.
    #[serde(default)]
    pub drilling_torque_nm: f64,
    /// `true` when a tailstock centre or a steady rest supports the work during the cut:
    /// the jaws then hold it against slip only (VDI 3106:2004-04 clause 2, eq. 7).
    #[serde(default)]
    pub supported: bool,
}

/// Minimum safety factor `S_sp` on the clamping force (VDI 3106:2004-04 eq. 1).
pub const SAFETY_CLAMPING_FORCE: f64 = 1.5;
/// Minimum safety factor `S_z` on the cutting force (VDI 3106:2004-04 eq. 1).
pub const SAFETY_CUTTING_FORCE: f64 = 1.5;
/// Minimum safety factor `S_µ` on friction (VDI 3106:2004-04 clause 2, eqs. 5 and 6).
pub const SAFETY_FRICTION: f64 = 1.3;
/// Factor of the Steinberger method (VDI 3106:2004-04 eqs. 11 and 12), which stands in
/// place of [`SAFETY_FRICTION`].
const STEINBERGER: f64 = 1.6;

/// The clamping force a cut needs, VDI 3106:2004-04 clause 2.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RequiredClamping {
    /// `F_spz`, against slipping round and along the axis together, with `S_µ` (N).
    pub slip_force_n: f64,
    /// `F_spk`, against tipping out of the jaws (N).
    pub tipping_force_n: f64,
    /// `F_sp0`, what the chuck must be set to at standstill, with every safety factor and
    /// the centrifugal loss at speed (N).
    pub static_force_n: f64,
    /// Force at which the part starts to move: slip and tipping with no safety factor (N).
    pub limit_force_n: f64,
}

/// Total centrifugal force `m · r_s · ω²` of the jaws at the load's speed (N).
fn centrifugal_force(spec: &WorkholdingSpec, load: &ClampingLoad) -> f64 {
    let omega = TAU * load.spindle_rpm.max(0.0) / 60.0;
    f64::from(spec.jaw_count.max(1))
        * spec.jaw_mass_kg.max(0.0)
        * jaw_cg_m(spec, load)
        * omega
        * omega
}

/// Radius of the jaws' centre of gravity (m).
fn jaw_cg_m(spec: &WorkholdingSpec, load: &ClampingLoad) -> f64 {
    (load.grip_diameter_mm.max(0.0) * 0.5 + spec.jaw_cg_radial_offset_mm).max(1.0) / 1000.0
}

/// The clamping force that holds `load`, by VDI 3106:2004-04 clause 2.
///
/// - Slip (eqs. 5 to 7): `F_sptan = S_µ·(F_c·d_z + 2·M_da)/(d_sp·µ_spt)`, `F_spa = S_µ·F_f/µ_spa`,
///   `F_spz = √(F_sptan² + F_spa²)`. The guideline lets the axial part drop when the part
///   rests on an axial stop; it is always kept here.
/// - Tipping (Thormählen, eq. 9): `F_spk = M_k/(0.67·l_sp + 0.5·µ_spa·d_sp)`. `M_k` is
///   eq. 8 without the part's weight; a drill on the axis adds nothing to it:
///   `√((F_c·l_z)² + (F_p·l_z − F_f·d_z/2)²)`.
/// - Steinberger (eqs. 11 and 12) as well where it applies (three jaws,
///   `d_sp ≥ 0.8·d_z`, `l_w ≥ d_sp`). The larger result governs.
/// - Work supported by a tailstock or a steady does not tip: `F_spk = 0`.
/// - Chuck setting (eq. 16): `F_sp0 = S_sp·(S_z·(F_spz + F_spk) + m·r_s·ω²)`. Clamping
///   in a bore leaves the centrifugal force out, since it only helps there.
///
/// The guideline covers `l_sp/d_sp ≤ 1.5` and `l_w/d_sp ≤ 2`; beyond that this is an
/// extrapolation, and longer parts get a tailstock finding of their own.
#[must_use]
pub fn required_clamping(spec: &WorkholdingSpec, load: &ClampingLoad) -> RequiredClamping {
    let mu = spec.friction(load.material_friction_factor);
    let d_sp = load.grip_diameter_mm.max(1e-3);
    let d_z = load.cutting_diameter_mm.max(0.0);
    let l_sp = load.grip_length_mm.max(0.0);
    let l_z = load.overhang_length_mm.max(0.0);
    let f_c = load.cutting_force_tangential_n.max(0.0);
    let f_f = load.cutting_force_axial_n.max(0.0);
    let f_p = load.cutting_force_passive_n.max(0.0);

    let m_da = 1000.0 * load.drilling_torque_nm.max(0.0); // N·mm
    let round = (f_c * d_z + 2.0 * m_da) / (d_sp * mu.tangential);
    let slip = round.hypot(f_f / mu.axial);
    let m_k = (f_c * l_z).hypot(f_p * l_z - f_f * d_z / 2.0);
    let tips = if load.supported { 0.0 } else { 1.0 };
    let tipping = tips * m_k / (0.67 * l_sp + 0.5 * mu.axial * d_sp);

    let mut slip_force_n = SAFETY_FRICTION * slip;
    let mut tipping_force_n = tipping;
    if spec.jaw_count == 3 && d_sp >= 0.8 * d_z && l_z >= d_sp {
        let s_slip = STEINBERGER * round;
        let s_tipping = tips * STEINBERGER * f_c * l_z / (0.75 * d_sp * mu.tangential);
        if s_slip + s_tipping > slip_force_n + tipping_force_n {
            (slip_force_n, tipping_force_n) = (s_slip, s_tipping);
        }
    }
    let centrifugal = match spec.clamping_mode {
        ClampingMode::ExternalOd => centrifugal_force(spec, load),
        ClampingMode::InternalId => 0.0,
    };
    RequiredClamping {
        slip_force_n,
        tipping_force_n,
        static_force_n: SAFETY_CLAMPING_FORCE
            * (SAFETY_CUTTING_FORCE * (slip_force_n + tipping_force_n) + centrifugal),
        limit_force_n: slip + tipping,
    }
}

/// Clamping safety assessment for a workholding configuration and cutting load.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClampingEvaluation {
    /// Centrifugal force across all jaws at `spindle_rpm` (N).
    pub centrifugal_force_n: f64,
    /// Net effective radial clamping force `F_sp(n)` at `spindle_rpm` (N).
    pub effective_clamping_force_n: f64,
    /// DIN EN 1550 ceiling speed where residual external clamping force falls to `1/3 · F_0` (rpm).
    /// `f64::INFINITY` for [`ClampingMode::InternalId`] or zero jaw mass.
    pub max_safe_rpm_en1550: f64,
    /// The clamping force the cut needs.
    pub required: RequiredClamping,
    /// `effective_clamping_force_n` over [`RequiredClamping::limit_force_n`]: below 1 the
    /// part moves in the jaws (`INFINITY` without a cutting load).
    pub holding_ratio: f64,
    /// Static clamping force over [`RequiredClamping::static_force_n`]: at least 1 when
    /// the chuck meets VDI 3106 (`INFINITY` when no force is needed).
    pub guideline_ratio: f64,
    /// Minimum recommended axial jaw grip length `(0.35 · D_grip).clamp(6.0, 15.0)` (mm).
    pub min_recommended_grip_length_mm: f64,
    /// `true` when `grip_length_mm >= min_recommended_grip_length_mm`.
    pub grip_length_ok: bool,
    /// `true` when the EN 1550 residual force, the grip length and the VDI 3106 clamping
    /// force are all met.
    pub clamping_ok: bool,
}

/// Evaluates chuck clamping safety against DIN EN 1550 / VDI 3106 centrifugal loss and
/// peak cutting forces.
///
/// References:
/// - DIN EN 1550 / ISO 16156: at `n_max`, `F_c <= 2/3 · F_sp0` so `F_sp >= 1/3 · F_sp0`.
/// - VDI 3106:2004-04 clauses 2 and 3: [`required_clamping`].
#[must_use]
pub fn evaluate_clamping(spec: &WorkholdingSpec, load: &ClampingLoad) -> ClampingEvaluation {
    let r_cg_m = jaw_cg_m(spec, load);
    let total_mass = f64::from(spec.jaw_count.max(1)) * spec.jaw_mass_kg.max(0.0);
    let centrifugal_force_n = centrifugal_force(spec, load);

    let effective_clamping_force_n = match spec.clamping_mode {
        ClampingMode::ExternalOd => (spec.static_clamping_force_n - centrifugal_force_n).max(0.0),
        ClampingMode::InternalId => (spec.static_clamping_force_n + centrifugal_force_n).max(0.0),
    };

    let max_safe_rpm_en1550 = match spec.clamping_mode {
        ClampingMode::ExternalOd if total_mass > 1e-12 && spec.static_clamping_force_n > 0.0 => {
            let max_fc = (2.0 / 3.0) * spec.static_clamping_force_n;
            (30.0 / PI) * (max_fc / (total_mass * r_cg_m)).sqrt()
        }
        ClampingMode::ExternalOd | ClampingMode::InternalId => f64::INFINITY,
    };

    let required = required_clamping(spec, load);
    let over = |force: f64, need: f64| {
        if need > 1e-9 {
            force / need
        } else {
            f64::INFINITY
        }
    };
    let holding_ratio = over(effective_clamping_force_n, required.limit_force_n);
    let guideline_ratio = over(spec.static_clamping_force_n, required.static_force_n);

    let min_recommended_grip_length_mm = (0.35 * load.grip_diameter_mm.max(0.0)).clamp(6.0, 15.0);
    let grip_length_ok = load.grip_length_mm + 1e-9 >= min_recommended_grip_length_mm;
    let en1550_residual_ok = match spec.clamping_mode {
        ClampingMode::ExternalOd => {
            effective_clamping_force_n >= spec.static_clamping_force_n / 3.0 - 1e-6
        }
        ClampingMode::InternalId => true,
    };

    let clamping_ok = grip_length_ok && en1550_residual_ok && guideline_ratio >= 1.0;

    ClampingEvaluation {
        centrifugal_force_n,
        effective_clamping_force_n,
        max_safe_rpm_en1550,
        required,
        holding_ratio,
        guideline_ratio,
        min_recommended_grip_length_mm,
        grip_length_ok,
        clamping_ok,
    }
}

/// Builds a closed CCW polygon in jaw-local `(z, r)` coordinates for a bored soft jaw.
///
/// The front face lies at `z = 0`, the gripping bore sits at `r = 0` back to
/// `z = -bore_depth_mm`, and an optional axial backstop ledge drops inward by
/// `backstop_step_mm` behind `-bore_depth_mm` down to `z = -jaw_length_mm`.
/// Designed to be placed by [`Workpiece::place_chuck`] at `(chuck_face, grip_radius)`.
#[must_use]
pub fn soft_jaw_profile(
    bore_depth_mm: f64,
    jaw_height_mm: f64,
    jaw_length_mm: f64,
    backstop_step_mm: f64,
) -> Vec<Zr> {
    let depth = bore_depth_mm.max(1.0);
    let len = jaw_length_mm.max(depth + 4.0);
    let h = jaw_height_mm.max(2.0);
    let step = backstop_step_mm.max(0.0);

    if step > 1e-6 {
        vec![
            Zr::new(-len, -step),
            Zr::new(-depth, -step),
            Zr::new(-depth, 0.0),
            Zr::new(0.0, 0.0),
            Zr::new(0.0, h),
            Zr::new(-len, h),
        ]
    } else {
        vec![
            Zr::new(-len, 0.0),
            Zr::new(0.0, 0.0),
            Zr::new(0.0, h),
            Zr::new(-len, h),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: EN 10278 hexagon bar across flats `s = 30 mm` has circumscribed corner
    // diameter `2 * 30 / sqrt(3) = 34.641016 mm` and inscribed diameter `30.0 mm`.
    #[test]
    fn hex_and_tube_stock_form_geometry() {
        let hex = StockForm::HexBar { across_flats: 30.0 };
        assert!((hex.swept_diameter(30.0) - 20.0 * 3.0_f64.sqrt()).abs() < 1e-9);
        assert_eq!(hex.inscribed_diameter(34.641), 30.0);
        assert_eq!(hex.inner_diameter(), 0.0);
        assert!(hex.is_interrupted());

        let tube = StockForm::Tube {
            inner_diameter: 16.0,
        };
        assert_eq!(tube.inner_diameter(), 16.0);
        assert_eq!(tube.swept_diameter(40.0), 40.0);
        assert!(!tube.is_interrupted());
    }

    // Reference: DIN EN 1550 / ISO 16156 / VDI 3106 centrifugal force equation
    // `F_c = N * m * r_cg * ω²`:
    // N = 3 jaws, m = 0.5 kg/jaw (total 1.5 kg), D_grip = 40 mm + offset 20 mm => r_cg = 0.040 m.
    // At n = 3000 rpm: ω = 100π rad/s => ω² = 10000π² = 98696.044 rad²/s².
    // F_c = 1.5 * 0.040 * 10000π² = 600π² = 5921.76264 N.
    // With F_0 = 15000 N, n_max (where F_c = 2/3·F_0 = 10000 N) equals
    // (30/π) * sqrt(10000 / (1.5 * 0.04)) = 3898.4839 rpm.
    #[test]
    fn en_1550_centrifugal_clamping_loss_matches_closed_form() {
        let spec = WorkholdingSpec {
            jaw_count: 3,
            jaw_type: JawType::HardSerrated,
            clamping_mode: ClampingMode::ExternalOd,
            static_clamping_force_n: 15_000.0,
            jaw_mass_kg: 0.5,
            jaw_cg_radial_offset_mm: 20.0,
            gripped_surface: GrippedSurface::Turned,
            friction_coeff: Some(0.25),
        };
        let load = ClampingLoad {
            grip_diameter_mm: 40.0,
            grip_length_mm: 20.0,
            overhang_length_mm: 45.0,
            spindle_rpm: 3000.0,
            cutting_force_tangential_n: 100.0,
            cutting_force_axial_n: 0.0,
            cutting_force_passive_n: 0.0,
            cutting_diameter_mm: 36.0,
            material_friction_factor: 1.0,
            drilling_torque_nm: 0.0,
            supported: false,
        };
        let eval = evaluate_clamping(&spec, &load);
        let expected_fc = 600.0 * PI * PI;
        assert!((eval.centrifugal_force_n - expected_fc).abs() < 1e-6);
        assert!((eval.effective_clamping_force_n - (15_000.0 - expected_fc)).abs() < 1e-6);
        let expected_nmax = (30.0 / PI) * (10_000.0 / 0.06_f64).sqrt();
        assert!((eval.max_safe_rpm_en1550 - expected_nmax).abs() < 1e-6);
        assert!(eval.grip_length_ok);
        assert!(eval.clamping_ok);

        // Above EN 1550 speed limit, effective clamping drops below 1/3·F_0 and fails check.
        let overspeed = ClampingLoad {
            spindle_rpm: expected_nmax + 50.0,
            ..load
        };
        let bad = evaluate_clamping(&spec, &overspeed);
        assert!(bad.effective_clamping_force_n < 5000.0);
        assert!(!bad.clamping_ok);

        // Internal expansion increases clamping force slightly with speed.
        let id_spec = WorkholdingSpec {
            clamping_mode: ClampingMode::InternalId,
            ..spec
        };
        let id_eval = evaluate_clamping(&id_spec, &load);
        assert!((id_eval.effective_clamping_force_n - (15_000.0 + expected_fc)).abs() < 1e-6);
    }

    /// Whether `got` is within `rel` of `want`.
    fn close(got: f64, want: f64, rel: f64) {
        assert!((got - want).abs() <= rel * want, "got {got}, want {want}");
    }

    // Reference: VDI 3106:2004-04 worked example 1: clawed jaws on a raw part (µ 0.50 and
    // 0.84), all diameters 60 mm, l_z = 120, l_sp = 3 mm, F_c 3000, F_p 1200, F_f 600 N,
    // jaw set 2.8 kg at r_s 65 mm, 2000 rpm. The guideline gives F_spz 7855 N and M_k
    // 380 Nm, F_spk 13 963 N, F_sp0 61.1 kN (Thormählen); 9.6 and 25.6 kN, F_sp0 91.2 kN
    // (Steinberger, which governs). Our M_k leaves the 26 N weight out: 0.4 % more.
    #[test]
    fn vdi_3106_example_1_clawed_jaws() {
        let spec = WorkholdingSpec {
            jaw_count: 3,
            jaw_type: JawType::HardClawed,
            jaw_mass_kg: 2.8 / 3.0,
            jaw_cg_radial_offset_mm: 35.0,
            gripped_surface: GrippedSurface::Raw,
            ..WorkholdingSpec::default()
        };
        let load = ClampingLoad {
            grip_diameter_mm: 60.0,
            grip_length_mm: 3.0,
            overhang_length_mm: 120.0,
            spindle_rpm: 2000.0,
            cutting_force_tangential_n: 3000.0,
            cutting_force_axial_n: 600.0,
            cutting_force_passive_n: 1200.0,
            cutting_diameter_mm: 60.0,
            material_friction_factor: 1.0,
            drilling_torque_nm: 0.0,
            supported: false,
        };
        // the same jaw set as six jaws: Steinberger is for three jaws only
        let six = WorkholdingSpec {
            jaw_count: 6,
            jaw_mass_kg: 2.8 / 6.0,
            ..spec
        };
        let thormaehlen = required_clamping(&six, &load);
        close(thormaehlen.slip_force_n, 7_855.0, 1e-3);
        close(thormaehlen.tipping_force_n, 13_963.0, 5e-3);
        close(thormaehlen.static_force_n, 61_100.0, 5e-3);
        let steinberger = required_clamping(&spec, &load);
        close(steinberger.slip_force_n, 9_600.0, 1e-9);
        close(steinberger.tipping_force_n, 25_600.0, 1e-9);
        close(steinberger.static_force_n, 91_200.0, 1e-3);
    }

    // Reference: VDI 3106:2004-04 worked example 2: bored soft jaws (µ 0.10 and 0.20) on
    // d_sp 400 mm, d_z 500 mm, F_c 400, F_f 80 N: F_spz = 6521 N.
    #[test]
    fn vdi_3106_example_2_bored_soft_jaws() {
        let spec = WorkholdingSpec {
            jaw_type: JawType::SoftBored {
                bore_diameter_mm: 400.0,
                depth_mm: 100.0,
            },
            ..WorkholdingSpec::default()
        };
        let load = ClampingLoad {
            grip_diameter_mm: 400.0,
            grip_length_mm: 100.0,
            overhang_length_mm: 300.0,
            spindle_rpm: 0.0,
            cutting_force_tangential_n: 400.0,
            cutting_force_axial_n: 80.0,
            cutting_force_passive_n: 160.0,
            cutting_diameter_mm: 500.0,
            material_friction_factor: 1.0,
            drilling_torque_nm: 0.0,
            supported: false,
        };
        close(required_clamping(&spec, &load).slip_force_n, 6521.0, 1e-3);
        // supported by a tailstock: F_spz alone, times S_sp and S_z (eqs. 1 and 7)
        let held = required_clamping(
            &spec,
            &ClampingLoad {
                supported: true,
                ..load
            },
        );
        assert_eq!(held.tipping_force_n, 0.0);
        close(held.static_force_n, 1.5 * 1.5 * 6521.0, 1e-3);
        // eq. 5: a drilling torque M_da = F_c·d_z/2 = 100 N·m loads the jaws like the cut
        let drilled = required_clamping(
            &spec,
            &ClampingLoad {
                cutting_force_tangential_n: 0.0,
                cutting_force_passive_n: 0.0,
                cutting_diameter_mm: 0.0,
                drilling_torque_nm: 100.0,
                ..load
            },
        );
        close(drilled.slip_force_n, 6521.0, 1e-3);
        assert_eq!(drilled.tipping_force_n, 0.0);
    }

    // Reference: VDI 3106:2004-04 clause 2, corrections listed with Table 1.
    #[test]
    fn friction_is_corrected_for_the_material() {
        let factor = |id| material_friction_factor(&crate::material::builtin_material(id).unwrap());
        assert_eq!(factor("c45"), 1.0);
        assert_eq!(factor("en-aw-6082"), 0.97);
        assert_eq!(factor("cuzn39pb3"), 0.92);
        assert_eq!(factor("en-gjl-250"), 0.80);
    }

    // Reference: closed polygon area by shoelace formula for soft_jaw_profile.
    #[test]
    fn soft_jaw_profile_area_and_backstop() {
        let p = soft_jaw_profile(15.0, 20.0, 30.0, 3.0);
        // Main jaw body: 30 * 20 = 600 mm², plus backstop block behind z=-15: 15 * 3 = 45 mm².
        let n = p.len();
        let signed_area: f64 = (0..n)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % n]);
                0.5 * (a.z * b.r - b.z * a.r)
            })
            .sum();
        assert!((signed_area - 645.0).abs() < 1e-12, "area={signed_area}");
    }
}
