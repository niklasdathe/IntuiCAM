//! Workholding physics, stock forms, jaw geometry, and chuck clamping safety
//! (EN 1550 / ISO 16156 / VDI 3106).
//!
//! Pure-Rust data and closed-form calculations; no I/O, builds cleanly for
//! `wasm32-unknown-unknown`.

use std::f64::consts::{PI, TAU};

use intuicam_geom::lathe::Zr;
use serde::{Deserialize, Serialize};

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
    /// Hardened serrated top jaws (typical clamping friction µ ≈ 0.25, VDI 3106).
    #[default]
    HardSerrated,
    /// Soft jaws bored to a finished diameter with an axial backstop face (µ ≈ 0.15,
    /// VDI 3106 smooth contact).
    SoftBored {
        /// Bored clamping pocket diameter (mm).
        bore_diameter_mm: f64,
        /// Axial pocket depth behind the jaw face (mm).
        depth_mm: f64,
    },
    /// Spring collet (ER / 5C / W20) wrapping near-continuously around the bar.
    Collet,
}

impl JawType {
    /// Conservative static friction coefficient `µ` per VDI 3106 / clamping handbooks
    /// (**shop practice values**, unverified against specific manufacturer test coupons).
    #[must_use]
    pub fn default_friction_coeff(&self) -> f64 {
        match *self {
            Self::HardSerrated => 0.25,
            Self::SoftBored { .. } | Self::Collet => 0.15,
        }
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
/// - VDI 3106 (determining maximum permissible chuck speed and torque safety factors).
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
    /// Override for jaw-to-workpiece friction coefficient `µ`; `None` uses
    /// [`JawType::default_friction_coeff`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friction_coeff: Option<f64>,
    /// Minimum required clamping safety factor `S_z` (typically `2.5` per VDI 3106 / EN 1550).
    pub min_safety_factor: f64,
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
            friction_coeff: None,
            min_safety_factor: 2.5,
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
    /// Workpiece cutting diameter at peak tangential force (mm).
    pub cutting_diameter_mm: f64,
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
    /// Slip-torque capacity `M_cap = µ · F_sp · (D_grip / 2)` (N·m).
    pub torque_capacity_nm: f64,
    /// Peak cutting torque demand `M_cut = F_c · (D_cut / 2)` (N·m).
    pub required_torque_nm: f64,
    /// `torque_capacity_nm / required_torque_nm` (`INFINITY` when no cutting torque).
    pub torque_safety_factor: f64,
    /// `µ · F_sp / F_f` (`INFINITY` when `F_f == 0`).
    pub axial_safety_factor: f64,
    /// Cantilever bending / tipping ratio over `grip_length_mm` vs `overhang_length_mm`.
    pub tipping_safety_factor: f64,
    /// Minimum recommended axial jaw grip length `(0.35 · D_grip).clamp(6.0, 15.0)` (mm).
    pub min_recommended_grip_length_mm: f64,
    /// `true` when `grip_length_mm >= min_recommended_grip_length_mm`.
    pub grip_length_ok: bool,
    /// `true` when EN 1550 residual force, grip length, and all safety factors meet `min_safety_factor`.
    pub clamping_ok: bool,
}

/// Evaluates chuck clamping safety against DIN EN 1550 / VDI 3106 centrifugal loss and
/// peak cutting forces.
///
/// References:
/// - DIN EN 1550 / ISO 16156: at `n_max`, `F_c <= 2/3 · F_sp0` so `F_sp >= 1/3 · F_sp0`.
/// - VDI 3106: `F_c = Σ (m_j · r_cg · ω²)`, `M_cap = µ · F_sp · r_grip`.
#[must_use]
pub fn evaluate_clamping(spec: &WorkholdingSpec, load: &ClampingLoad) -> ClampingEvaluation {
    let omega = TAU * load.spindle_rpm.max(0.0) / 60.0;
    let r_cg_m =
        (load.grip_diameter_mm.max(0.0) * 0.5 + spec.jaw_cg_radial_offset_mm).max(1.0) / 1000.0;
    let n_jaws = f64::from(spec.jaw_count.max(1));
    let total_mass = n_jaws * spec.jaw_mass_kg.max(0.0);
    let centrifugal_force_n = total_mass * r_cg_m * omega * omega;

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

    let mu = spec
        .friction_coeff
        .unwrap_or_else(|| spec.jaw_type.default_friction_coeff())
        .max(0.0);
    let r_grip_m = load.grip_diameter_mm.max(0.0) * 0.5 / 1000.0;
    let r_cut_m = load.cutting_diameter_mm.max(0.0) * 0.5 / 1000.0;

    let torque_capacity_nm = mu * effective_clamping_force_n * r_grip_m;
    let required_torque_nm = load.cutting_force_tangential_n.max(0.0) * r_cut_m;
    let torque_safety_factor = if required_torque_nm > 1e-9 {
        torque_capacity_nm / required_torque_nm
    } else {
        f64::INFINITY
    };

    let axial_capacity_n = mu * effective_clamping_force_n;
    let axial_safety_factor = if load.cutting_force_axial_n > 1e-9 {
        axial_capacity_n / load.cutting_force_axial_n
    } else {
        f64::INFINITY
    };

    let overhang_m = load.overhang_length_mm.max(1e-3) / 1000.0;
    let grip_m = load.grip_length_mm.max(0.0) / 1000.0;
    let restoring_couple_nm = 0.5 * effective_clamping_force_n * grip_m;
    let tipping_moment_nm = load.cutting_force_tangential_n.max(0.0) * overhang_m;
    let tipping_safety_factor = if tipping_moment_nm > 1e-9 {
        restoring_couple_nm / tipping_moment_nm
    } else {
        f64::INFINITY
    };

    let min_recommended_grip_length_mm = (0.35 * load.grip_diameter_mm.max(0.0)).clamp(6.0, 15.0);
    let grip_length_ok = load.grip_length_mm + 1e-9 >= min_recommended_grip_length_mm;
    let en1550_residual_ok = match spec.clamping_mode {
        ClampingMode::ExternalOd => {
            effective_clamping_force_n >= spec.static_clamping_force_n / 3.0 - 1e-6
        }
        ClampingMode::InternalId => true,
    };

    let sf_req = spec.min_safety_factor;
    let clamping_ok = grip_length_ok
        && en1550_residual_ok
        && torque_safety_factor >= sf_req
        && axial_safety_factor >= sf_req
        && tipping_safety_factor >= sf_req;

    ClampingEvaluation {
        centrifugal_force_n,
        effective_clamping_force_n,
        max_safe_rpm_en1550,
        torque_capacity_nm,
        required_torque_nm,
        torque_safety_factor,
        axial_safety_factor,
        tipping_safety_factor,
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
            friction_coeff: Some(0.25),
            min_safety_factor: 2.5,
        };
        let load = ClampingLoad {
            grip_diameter_mm: 40.0,
            grip_length_mm: 20.0,
            overhang_length_mm: 45.0,
            spindle_rpm: 3000.0,
            cutting_force_tangential_n: 500.0,
            cutting_force_axial_n: 150.0,
            cutting_diameter_mm: 36.0,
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
