//! Cutting data: speeds, feeds and depths of cut.
//!
//! The user states *quality* (surface roughness, tolerance); this module turns it, with
//! the material, tool and machine, into numbers. Reference values are typical coated
//! carbide starting points per ISO 513 group, high-speed steel for the drills made of it; every result can be overridden per
//! operation.

use crate::drilling::DrillMaterial;
use crate::machine::MachineProfile;
use crate::material::{IsoGroup, Material};
use crate::tool::{Tool, ToolKind};
use serde::{Deserialize, Serialize};

use crate::tolerance::GeneralTolerance;

/// Kind of cut, which selects the reference data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OperationClass {
    /// Facing the end of the part.
    Facing,
    /// Removing bulk material (external or internal).
    Roughing,
    /// Final contour pass.
    Finishing,
    /// Plunging grooves.
    Grooving,
    /// Single-point threading.
    Threading,
    /// Drilling on the axis.
    Drilling,
    /// Cutting the part off the bar.
    Parting,
}

/// What the finished surface must achieve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    /// Target arithmetic mean roughness Ra (µm, ISO 21920-2); 1.6 = N7 (ISO 1302).
    pub roughness_ra_um: f64,
    /// General tolerance class (ISO 2768-1) for dimensions without their own tolerance.
    pub general_tolerance: GeneralTolerance,
    /// A tighter tolerance (mm, ±) applying to every finished dimension, if any.
    pub tolerance_mm: Option<f64>,
}

impl Default for Quality {
    /// Ra 1.6 µm (N7) and ISO 2768-m: the most common drawing defaults.
    fn default() -> Self {
        Self {
            roughness_ra_um: 1.6,
            general_tolerance: GeneralTolerance::Medium,
            tolerance_mm: None,
        }
    }
}

impl Quality {
    /// The tolerance (mm, ±) a dimension of size `nominal` must hold.
    #[must_use]
    pub fn tolerance_at(&self, nominal: f64) -> f64 {
        let general = self.general_tolerance.linear(nominal).unwrap_or(0.1);
        self.tolerance_mm.map_or(general, |t| t.min(general))
    }
}

/// Reference cutting speed (m/min), feed (mm/rev) and depth of cut (mm).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reference {
    vc: f64,
    feed: f64,
    ap: f64,
}

fn reference(group: IsoGroup, class: OperationClass) -> Reference {
    use IsoGroup::{H, K, M, N, P, S};
    use OperationClass::{Drilling, Facing, Finishing, Grooving, Parting, Roughing, Threading};
    let r = |vc, feed, ap| Reference { vc, feed, ap };
    match (group, class) {
        (P, Roughing | Facing) => r(220.0, 0.30, 2.5),
        (P, Finishing) => r(280.0, 0.12, 0.4),
        (P, Grooving) => r(140.0, 0.08, 0.0),
        (P, Threading) => r(140.0, 0.0, 0.0),
        (P, Drilling) => r(90.0, 0.15, 0.0),
        (P, Parting) => r(120.0, 0.07, 0.0),
        (M, Roughing | Facing) => r(160.0, 0.25, 2.0),
        (M, Finishing) => r(200.0, 0.10, 0.3),
        (M, Grooving) => r(100.0, 0.06, 0.0),
        (M, Threading) => r(100.0, 0.0, 0.0),
        (M, Drilling) => r(60.0, 0.10, 0.0),
        (M, Parting) => r(90.0, 0.05, 0.0),
        (K, Roughing | Facing) => r(200.0, 0.30, 2.5),
        (K, Finishing) => r(250.0, 0.15, 0.4),
        (K, Grooving) => r(120.0, 0.08, 0.0),
        (K, Threading) => r(120.0, 0.0, 0.0),
        (K, Drilling) => r(80.0, 0.20, 0.0),
        (K, Parting) => r(110.0, 0.07, 0.0),
        (N, Roughing | Facing) => r(500.0, 0.30, 3.0),
        (N, Finishing) => r(700.0, 0.10, 0.5),
        (N, Grooving) => r(300.0, 0.10, 0.0),
        (N, Threading) => r(250.0, 0.0, 0.0),
        (N, Drilling) => r(150.0, 0.20, 0.0),
        (N, Parting) => r(250.0, 0.08, 0.0),
        (S, Roughing | Facing) => r(50.0, 0.20, 1.5),
        (S, Finishing) => r(70.0, 0.10, 0.25),
        (S, Grooving) => r(35.0, 0.05, 0.0),
        (S, Threading) => r(30.0, 0.0, 0.0),
        (S, Drilling) => r(25.0, 0.08, 0.0),
        (S, Parting) => r(30.0, 0.04, 0.0),
        (H, Roughing | Facing) => r(100.0, 0.15, 0.5),
        (H, Finishing) => r(140.0, 0.08, 0.15),
        (H, Grooving) => r(70.0, 0.05, 0.0),
        (H, Threading) => r(60.0, 0.0, 0.0),
        (H, Drilling) => r(30.0, 0.05, 0.0),
        (H, Parting) => r(60.0, 0.04, 0.0),
    }
}

/// Cutting speed (m/min) and feed (mm/rev, at Ø10) of an uncoated high-speed steel drill.
///
/// Reference: Hoffmann Group article 113150 size 13 (HSS-E stub drill, DIN 1897), read
/// 2026-12-22. Speeds: steel under 750 N/mm² 30, stainless under 900 N/mm² 12, cast iron 25,
/// wrought aluminium 80, titanium 5; hardened steel takes its row for steel under
/// 1400 N/mm² (8). The page's columns are not labelled m/min, so the unit is
/// **unverified**. Feed: 0.16 mm/rev at Ø13, given once for all materials; where the
/// carbide table feeds less, that is kept.
fn hss_drill(group: IsoGroup) -> (f64, f64) {
    let vc = match group {
        IsoGroup::P => 30.0,
        IsoGroup::M => 12.0,
        IsoGroup::K => 25.0,
        IsoGroup::N => 80.0,
        IsoGroup::S => 5.0,
        IsoGroup::H => 8.0,
    };
    let feed = reference(group, OperationClass::Drilling).feed;
    (vc, feed.min(0.16 / 1.3))
}

/// Input of a cutting-data request.
#[derive(Debug, Clone, Copy)]
pub struct CuttingRequest<'a> {
    /// Kind of cut.
    pub class: OperationClass,
    /// Workpiece material.
    pub material: &'a Material,
    /// Tool.
    pub tool: &'a Tool,
    /// Machine (speed and power limits).
    pub machine: &'a MachineProfile,
    /// Quality targets (finishing feed).
    pub quality: Quality,
    /// Largest diameter cut (mm): power is checked there.
    pub diameter: f64,
}

/// Recommended cutting data.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CuttingData {
    /// Cutting speed (m/min), run as constant surface speed where the control allows.
    pub cutting_speed: f64,
    /// Feed per revolution (mm/rev).
    pub feed_per_rev: f64,
    /// Radial depth of cut per pass (mm); 0 where not applicable.
    pub depth_of_cut: f64,
    /// Spindle speed limit for constant surface speed (rpm).
    pub max_rpm: f64,
    /// Estimated cutting power at `diameter` (kW).
    pub power_kw: f64,
    /// Theoretical roughness at this feed (µm Ra), for turning tools with a nose radius.
    pub expected_ra_um: Option<f64>,
}

/// Average chip thickness `hm = fn · sin κr` (mm) for feed `fn` (mm/rev) and entering
/// angle `κr`.
///
/// Reference: Sandvik Coromant turning formulas ("average chip thickness").
#[must_use]
pub fn chip_thickness(feed: f64, entering_angle_deg: f64) -> f64 {
    feed * entering_angle_deg.to_radians().sin().abs()
}

/// Net cutting power `Pc = vc · ap · fn · kc / 60 000` (kW) with `vc` in m/min, `ap` and
/// `fn` in mm(/rev) and `kc` in N/mm².
///
/// Reference: Sandvik Coromant turning formulas ("net power").
#[must_use]
pub fn cutting_power_kw(vc: f64, ap: f64, feed: f64, kc: f64) -> f64 {
    vc * ap * feed * kc / 60_000.0
}

/// Net power of a two-lipped drill `Pc = fn · vc · D · kc / 240 000` (kW) with `vc` in m/min
/// at the drill's edge, `D` in mm and `kc` at the chip thickness of one lip,
/// `fn/2 · sin κr`. A quarter of a turning cut of width `D`: the lips span the radius and
/// their force acts halfway out.
///
/// Reference: Sandvik Coromant drilling formulas ("net power", solid drills), equal to
/// `Mc = fn · D² · kc / 8000` (N·m) with `P = 2π·n·M`.
#[must_use]
pub fn drilling_power_kw(vc: f64, diameter: f64, feed: f64, kc: f64) -> f64 {
    feed * vc * diameter * kc / 240_000.0
}

/// Theoretical roughness (µm Ra) of a turned surface: `f² / (32 r)`.
///
/// Reference: the kinematic roughness of a round nose, `Rt ≈ f²/(8 r)` (Sandvik
/// Coromant turning formulas), with `Ra ≈ Rt / 4` for the parabolic profile
/// (Shaw, *Metal Cutting Principles*, 2nd ed., ch. 23).
#[must_use]
pub fn theoretical_ra_um(feed: f64, nose_radius: f64) -> f64 {
    if nose_radius <= 0.0 {
        return f64::INFINITY;
    }
    1000.0 * feed * feed / (32.0 * nose_radius)
}

/// Feed (mm/rev) that achieves `ra_um` with `nose_radius`.
#[must_use]
pub fn feed_for_ra(ra_um: f64, nose_radius: f64) -> f64 {
    (ra_um * 32.0 * nose_radius / 1000.0).max(0.0).sqrt()
}

/// Recommends cutting data for one operation.
#[must_use]
pub fn recommend(req: &CuttingRequest<'_>) -> CuttingData {
    let base = reference(req.material.group, req.class);
    let mut vc = base.vc * req.material.speed_factor;
    let geom = req.tool.geometry().ok();
    let nose = geom.as_ref().map_or(0.0, |g| g.nose_radius);
    let mut feed = base.feed;
    let mut ap = base.ap;
    match (&req.tool.kind, req.class) {
        (
            ToolKind::Drill {
                diameter, material, ..
            },
            _,
        ) => {
            if *material == DrillMaterial::Hss {
                (vc, feed) = hss_drill(req.material.group);
                vc *= req.material.speed_factor;
            }
            // feed grows roughly with drill diameter
            feed = (feed * diameter / 10.0).clamp(0.03, 0.4);
        }
        (ToolKind::CentreDrill { hole, .. }, _) => {
            // high-speed steel, as a drill of the pilot's size, the part that breaks: Hoffmann
            // Group article 111000 gives f 0.03 mm/rev at size 2.5 and 0.02 at 1.6 in steel
            (vc, feed) = hss_drill(req.material.group);
            vc *= req.material.speed_factor;
            feed = (feed * hole.pilot_diameter / 10.0).clamp(0.02, 0.4);
        }
        (ToolKind::Turning { .. }, OperationClass::Finishing) => {
            let f_ra = feed_for_ra(req.quality.roughness_ra_um, nose);
            feed = f_ra.clamp(0.03, base.feed.max(0.05));
            // a tight tolerance wants a light, predictable finishing cut
            if req.quality.tolerance_at(req.diameter) < 0.01 {
                ap = ap.min(0.2);
            }
        }
        (ToolKind::Turning { .. }, OperationClass::Roughing | OperationClass::Facing) => {
            // the chip must not exceed about 2/3 of the active edge
            if let Some(g) = &geom {
                ap = ap.min(
                    g.edge_length * 0.6 * g.entering_angle_deg.to_radians().sin().abs().max(0.3),
                );
            }
            // and the feed should stay below about 2/3 of the nose radius... or more for roughing
            feed = feed.min((nose * 0.5).max(0.1)).max(0.08);
        }
        _ => {}
    }
    let max_rpm = req.machine.effective_max_rpm();
    let rpm_at_d = req.machine.rpm_for(vc, req.diameter);
    let effective_vc = std::f64::consts::PI * req.diameter * rpm_at_d / 1000.0;
    // entering angle κr (plunging tools cut with their full width: 90°)
    let kappa = geom
        .as_ref()
        .map_or(90.0, |g| g.entering_angle_deg.clamp(1.0, 179.0));
    let power = |ap: f64, feed: f64| -> f64 {
        if let ToolKind::Drill { diameter, .. } = req.tool.kind {
            // `req.diameter` is the drill's own: the speed at its edge
            let h = chip_thickness(feed / 2.0, kappa);
            let kc = req.material.specific_cutting_force(h);
            return drilling_power_kw(effective_vc, diameter, feed, kc);
        }
        let kc = req
            .material
            .specific_cutting_force(chip_thickness(feed, kappa));
        if ap <= 0.0 {
            // plunging tools: the width of cut plays the part of ap
            let w = geom.as_ref().map_or(1.0, |g| g.width.max(0.5));
            return cutting_power_kw(effective_vc, w, feed, kc);
        }
        cutting_power_kw(effective_vc, ap, feed, kc)
    };
    // stay within the spindle torque-speed envelope
    let limit = req.machine.available_power_kw(rpm_at_d);
    let mut p = power(ap, feed);
    let mut guard = 0;
    while p > limit && guard < 60 {
        if ap > 0.3 {
            ap *= 0.9;
        } else {
            feed *= 0.9;
        }
        p = power(ap, feed);
        guard += 1;
    }
    let expected_ra_um =
        matches!(req.tool.kind, ToolKind::Turning { .. }).then(|| theoretical_ra_um(feed, nose));
    CuttingData {
        cutting_speed: vc,
        feed_per_rev: feed,
        depth_of_cut: ap,
        max_rpm,
        power_kw: p,
        expected_ra_um,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::ToolLibrary;
    use crate::material::builtin_material;

    fn req<'a>(
        class: OperationClass,
        m: &'a Material,
        t: &'a Tool,
        mc: &'a MachineProfile,
        q: Quality,
    ) -> CuttingRequest<'a> {
        CuttingRequest {
            class,
            material: m,
            tool: t,
            machine: mc,
            quality: q,
            diameter: 50.0,
        }
    }

    // Reference: Sandvik formula sheet; f = 0.2 mm/rev, rε = 0.8 mm gives
    // Rt = 0.04/6.4·1000 = 6.25 µm and Ra = Rt/4 = 1.5625 µm.
    #[test]
    fn roughness_formula() {
        assert!((theoretical_ra_um(0.2, 0.8) - 1.5625).abs() < 1e-12);
        assert!((feed_for_ra(1.5625, 0.8) - 0.2).abs() < 1e-12);
    }

    // Reference: Sandvik net-power formula, vc 200 m/min, ap 3 mm, fn 0.3 mm/rev,
    // kc 2000 N/mm² → 200·3·0.3·2000/60000 = 6 kW; hm = fn·sin κr.
    #[test]
    fn power_and_chip_thickness_formulas() {
        assert!((cutting_power_kw(200.0, 3.0, 0.3, 2000.0) - 6.0).abs() < 1e-12);
        assert!((chip_thickness(0.3, 90.0) - 0.3).abs() < 1e-12);
        assert!((chip_thickness(0.3, 45.0) - 0.3 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    }

    // Reference: Sandvik Coromant drilling formulas, Pc = fn·vc·D·kc/240 000 and
    // Mc = Pc·30 000/(π·n), which give Mc = fn·D²·kc/8000: D 10 mm, fn 0.15 mm/rev,
    // kc 2700 N/mm² need 5.0625 N·m.
    #[test]
    fn drilling_power_is_torque_times_speed() {
        let (vc, d, f, kc) = (90.0, 10.0, 0.15, 2700.0);
        let n = 1000.0 * vc / (std::f64::consts::PI * d);
        let torque = drilling_power_kw(vc, d, f, kc) * 30_000.0 / (std::f64::consts::PI * n);
        assert!((torque - 5.0625).abs() < 1e-9, "{torque}");
    }

    // Reference: the same formula with the torque of the Intui lathe's motor (datasheet,
    // see `MachineProfile::intui_lathe`): every drill of the set stays within the
    // continuous torque at its speed, and one that needs less keeps its table feed.
    #[test]
    fn drills_stay_within_the_intui_lathes_torque() {
        let m = builtin_material("c45").unwrap();
        let mc = MachineProfile::intui_lathe();
        let mut strong = mc.clone();
        strong.spindle_power_kw = 1000.0;
        strong.spindle_envelope = crate::machine::SpindleEnvelope {
            base_rpm: 1.0,
            max_torque_nm: 1e9,
            efficiency: 0.8,
        };
        let lib = ToolLibrary::builtin()
            .into_iter()
            .find(|l| {
                l.tools
                    .iter()
                    .any(|t| matches!(t.kind, ToolKind::Drill { .. }))
            })
            .unwrap();
        for t in &lib.tools {
            let ToolKind::Drill {
                diameter: d,
                point_angle_deg,
                ..
            } = t.kind
            else {
                continue;
            };
            let on = |mc: &MachineProfile| {
                recommend(&CuttingRequest {
                    diameter: d,
                    ..req(OperationClass::Drilling, &m, t, mc, Quality::default())
                })
            };
            let c = on(&mc);
            let f = c.feed_per_rev;
            let kc = m.specific_cutting_force(f / 2.0 * (point_angle_deg / 2.0).to_radians().sin());
            let torque = f * d * d * kc / 8000.0;
            let available = mc.available_torque_nm(mc.rpm_for(c.cutting_speed, d));
            assert!(torque <= available * (1.0 + 1e-9), "Ø{d}: {torque} N·m");
            assert!(
                torque > 0.85 * available || (f - on(&strong).feed_per_rev).abs() < 1e-9,
                "Ø{d}: f {f}"
            );
        }
    }

    // Behavioural (no outside reference): the recommendation honours the roughness bound
    // computed by the referenced formula above.
    #[test]
    fn finishing_feed_meets_roughness() {
        let lib = ToolLibrary::default_lathe();
        let m = builtin_material("c45").unwrap();
        let mc = MachineProfile::generic_fanuc();
        let t = lib.get("od-finish").unwrap();
        for ra in [0.8, 1.6, 3.2] {
            let d = recommend(&req(
                OperationClass::Finishing,
                &m,
                t,
                &mc,
                Quality {
                    roughness_ra_um: ra,
                    ..Quality::default()
                },
            ));
            assert!(d.expected_ra_um.unwrap() <= ra + 1e-9, "Ra {ra}: {d:?}");
        }
    }

    // Behavioural (no outside reference): the 80 % power limit is respected.
    #[test]
    fn weak_machine_takes_lighter_cuts() {
        let lib = ToolLibrary::default_lathe();
        let m = builtin_material("42crmo4").unwrap();
        let t = lib.get("od-rough").unwrap();
        let big = recommend(&req(
            OperationClass::Roughing,
            &m,
            t,
            &MachineProfile::generic_fanuc(),
            Quality::default(),
        ));
        let small = recommend(&req(
            OperationClass::Roughing,
            &m,
            t,
            &MachineProfile::bench_linuxcnc(),
            Quality::default(),
        ));
        assert!(small.depth_of_cut < big.depth_of_cut);
        assert!(small.power_kw <= MachineProfile::bench_linuxcnc().spindle_power_kw * 0.8 + 1e-9);
    }

    // Reference: ISO 513 group N is cut at higher speeds than group P in every
    // manufacturer's starting-value table (e.g. Sandvik, ISCAR, Kennametal catalogues).
    #[test]
    fn aluminium_runs_faster_than_steel() {
        let lib = ToolLibrary::default_lathe();
        let t = lib.get("od-rough").unwrap();
        let mc = MachineProfile::generic_fanuc();
        let al = builtin_material("en-aw-6082").unwrap();
        let st = builtin_material("c45").unwrap();
        let a = recommend(&req(
            OperationClass::Roughing,
            &al,
            t,
            &mc,
            Quality::default(),
        ));
        let s = recommend(&req(
            OperationClass::Roughing,
            &st,
            t,
            &mc,
            Quality::default(),
        ));
        assert!(a.cutting_speed > s.cutting_speed);
    }

    // Reference: ISO 80000-4 (`P = 2π·n·M`): on a 1.5 kW spindle with base speed 1440 rpm
    // (9.95 N·m), roughing C45 at Ø150 mm drops RPM below base speed so available power
    // falls below rated power, forcing a lighter cut than at Ø30 mm.
    #[test]
    fn low_rpm_torque_limit_throttles_large_diameter_cut() {
        let lib = ToolLibrary::default_lathe();
        let m = builtin_material("42crmo4").unwrap();
        let t = lib.get("od-rough").unwrap();
        let mut mc = MachineProfile::bench_linuxcnc();
        mc.spindle_power_kw = 1.5;
        mc.spindle_envelope = crate::machine::SpindleEnvelope::from_base_rpm(1.5, 1440.0, 0.8);

        let small_d = recommend(&CuttingRequest {
            class: OperationClass::Roughing,
            material: &m,
            tool: t,
            machine: &mc,
            quality: Quality::default(),
            diameter: 30.0,
        });
        let large_d = recommend(&CuttingRequest {
            class: OperationClass::Roughing,
            material: &m,
            tool: t,
            machine: &mc,
            quality: Quality::default(),
            diameter: 150.0,
        });
        let rpm_large = mc.rpm_for(large_d.cutting_speed, 150.0);
        assert!(rpm_large < 1440.0);
        assert!(large_d.power_kw <= mc.available_power_kw(rpm_large) + 1e-9);
        assert!(large_d.depth_of_cut < small_d.depth_of_cut);
    }
}
