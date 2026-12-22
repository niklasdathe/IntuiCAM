//! Edits a user makes to the planner's choices: leave an operation out, use another
//! tool, change the cutting data. The planner applies them ([`crate::plan_setup`]) and
//! reports what they cost; the simulation of the plan still runs on the edited plan, so
//! material an edit leaves behind is reported, not hidden.
//!
//! Cutting-data symbols follow ISO 3002-1 / ISO 3002-3 (`vc` cutting speed, `fn` feed per
//! revolution, `ap` depth of cut). Roughness follows the kinematic result
//! `Ra = f²/(32·rε)` (Sandvik Coromant turning formulas; see
//! [`intuicam_tooling::cutting::theoretical_ra_um`]).

use intuicam_tooling::cutting::theoretical_ra_um;
use intuicam_tooling::{CuttingData, MachineProfile};
use serde::{Deserialize, Serialize};

use crate::finding::Finding;
use crate::plan::OperationKind;

/// Largest feed per revolution as a fraction of the nose radius before the planner
/// reports it: `fn ≤ 0.8·rε`.
///
/// Reference: ISO 3685:1993 (tool-life testing with single-point turning tools),
/// clause 7.2, Table 3: "maximum feed 0,8 times corner radius" (checked on the
/// published preview of the standard). Insert makers give the same upper bound.
pub const MAX_FEED_PER_NOSE_RADIUS: f64 = 0.8;

/// All edits of one plan.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanOverrides {
    /// Per-operation edits, matched by kind (first match wins).
    pub operations: Vec<OperationOverride>,
    /// Radial allowance roughing leaves for the external finishing cut (mm); `None` =
    /// planner's choice.
    pub finish_allowance: Option<f64>,
    /// How external roughing steps through the material; `None` = planner's choice
    /// ([`RoughingStrategy::Longitudinal`]).
    pub roughing: Option<RoughingStrategy>,
}

/// The direction external roughing passes run in.
///
/// Process names per DIN 8589-1:2003 (turning): longitudinal turning (*Längsdrehen*,
/// feed parallel to the axis) and transverse turning (*Querdrehen*, feed across it). In
/// ISO 14649-12:2005 both are an `unidirectional_turning` strategy, told apart by its
/// `feed_direction` (see [`RoughingStrategy::feed_direction`]). The pass patterns are
/// those of LinuxCNC's `G71` and `G72` roughing cycles, which the tests compare against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoughingStrategy {
    /// Passes along −z at decreasing radius (`G71`): the usual choice for shafts.
    #[default]
    Longitudinal,
    /// Passes along −x (towards the axis) at decreasing z (`G72`, a facing cycle): for
    /// short parts of large diameter, discs and flanges, where the radial stock is
    /// larger than the axial.
    Transverse,
}

impl RoughingStrategy {
    /// Every strategy, in the order the app lists them.
    pub const ALL: [Self; 2] = [Self::Longitudinal, Self::Transverse];

    /// Name for the user.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Longitudinal => "Longitudinal (G71)",
            Self::Transverse => "Transverse / facing (G72)",
        }
    }

    /// The tool's feed direction as an ISO 14649-12 `direction` `(x, y, z)` in the
    /// turning coordinate system (ISO 841: `z` along the spindle, `x` radial):
    /// `(0, 0, −1)` longitudinal, `(−1, 0, 0)` transverse.
    #[must_use]
    pub fn feed_direction(self) -> [f64; 3] {
        match self {
            Self::Longitudinal => [0.0, 0.0, -1.0],
            Self::Transverse => [-1.0, 0.0, 0.0],
        }
    }
}

impl PlanOverrides {
    /// The first edit for `kind`.
    #[must_use]
    pub fn for_kind(&self, kind: OperationKind) -> Option<&OperationOverride> {
        self.operations.iter().find(|o| o.kind == kind)
    }

    /// `true` when nothing is edited.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.operations.is_empty() && self.finish_allowance.is_none() && self.roughing.is_none()
    }
}

/// The edit of one kind of operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OperationOverride {
    /// Which operations it edits.
    pub kind: OperationKind,
    /// `false` leaves the operation out (its material stays and is reported by the
    /// simulation).
    pub enabled: bool,
    /// Library tool id to use instead of the planner's pick.
    pub tool_id: Option<String>,
    /// `vc`, m/min.
    pub cutting_speed: Option<f64>,
    /// `fn`, mm/rev.
    pub feed_per_rev: Option<f64>,
    /// `ap`, mm (radial depth per pass; facing, roughing and rough boring only).
    pub depth_of_cut: Option<f64>,
}

impl Default for OperationOverride {
    fn default() -> Self {
        Self {
            kind: OperationKind::Facing,
            enabled: true,
            tool_id: None,
            cutting_speed: None,
            feed_per_rev: None,
            depth_of_cut: None,
        }
    }
}

/// `true` for a usable number: finite and above zero.
fn valid(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite() && *x > 0.0)
}

/// Usable ranges of the edited cutting data (#306). Below the smallest depth of cut an
/// insert rubs instead of cutting (about 0.05 mm with a honed edge, insert makers'
/// data, **unverified**), and a smaller `ap` multiplies the passes: `1e-7` ran the
/// planner out of memory. A feed below the smallest posts as `F0` at the written
/// resolution. Upper bounds keep a typo from reaching the planner: far beyond any
/// turning insert's data. Regression values, no outside reference beyond the above.
pub const AP_RANGE: (f64, f64) = (0.05, 25.0);
/// Usable feed `fn`, mm/rev (see [`AP_RANGE`]).
pub const FEED_RANGE: (f64, f64) = (0.005, 5.0);
/// Usable cutting speed `vc`, m/min (see [`AP_RANGE`]).
pub const VC_RANGE: (f64, f64) = (1.0, 2000.0);

fn within(v: Option<f64>, (lo, hi): (f64, f64)) -> Option<f64> {
    valid(v).filter(|x| (lo..=hi).contains(x))
}

impl OperationOverride {
    /// Valid cutting speed.
    #[must_use]
    pub fn vc(&self) -> Option<f64> {
        within(self.cutting_speed, VC_RANGE)
    }

    /// Valid feed.
    #[must_use]
    pub fn feed(&self) -> Option<f64> {
        within(self.feed_per_rev, FEED_RANGE)
    }

    /// Valid depth of cut, for the kinds that have one (roughing, facing).
    #[must_use]
    pub fn ap(&self) -> Option<f64> {
        matches!(
            self.kind,
            OperationKind::Facing | OperationKind::RoughTurning | OperationKind::RoughBoring
        )
        .then(|| within(self.depth_of_cut, AP_RANGE))
        .flatten()
    }

    /// `true` when this edit changes cutting data the planner uses for its kind.
    #[must_use]
    pub fn changes_data(&self) -> bool {
        if !self.enabled {
            return false;
        }
        let threading = self.kind == OperationKind::Threading;
        self.vc().is_some() || (!threading && (self.feed().is_some() || self.ap().is_some()))
    }

    /// Findings about the numbers themselves: a value that is not a positive number is
    /// rejected (the planner's value stays), one that does not apply to the kind is
    /// ignored.
    #[must_use]
    pub fn input_findings(&self) -> Vec<Finding> {
        let label = self.kind.label();
        let mut out = Vec::new();
        for (name, v, (lo, hi), unit) in [
            ("cutting speed", self.cutting_speed, VC_RANGE, "m/min"),
            ("feed", self.feed_per_rev, FEED_RANGE, "mm/rev"),
            ("depth of cut", self.depth_of_cut, AP_RANGE, "mm"),
        ] {
            if v.is_some() && valid(v).is_none() {
                out.push(Finding::incomplete(format!(
                    "{label}: {name} override {} is not a positive number; the planner's \
                     value is kept",
                    v.unwrap_or(f64::NAN)
                )));
            } else if v.is_some() && within(v, (lo, hi)).is_none() {
                out.push(Finding::incomplete(format!(
                    "{label}: {name} override {} {unit} is outside the usable {lo}…{hi} \
                     {unit}; the planner's value is kept",
                    v.unwrap_or(f64::NAN)
                )));
            }
        }
        if valid(self.depth_of_cut).is_some()
            && !matches!(
                self.kind,
                OperationKind::Facing | OperationKind::RoughTurning | OperationKind::RoughBoring
            )
        {
            out.push(Finding::info(format!(
                "{label}: depth-of-cut override ignored (facing, roughing and rough boring \
                 only)"
            )));
        }
        if self.kind == OperationKind::Threading
            && (valid(self.feed_per_rev).is_some() || valid(self.depth_of_cut).is_some())
        {
            out.push(Finding::info(format!(
                "{label}: feed and depth overrides ignored (the feed is the pitch, the \
                 passes follow the thread depth)"
            )));
        }
        out
    }

    /// Applies the valid fields to `base`: replaces `vc`, `fn` and `ap` and recomputes
    /// the roughness with the nose radius (`Ra = f²/(32·rε)`) and the power. The power
    /// follows `Pc = vc·ap·fn·kc/60 000` (Sandvik Coromant net power formula) with the
    /// specific cutting force held at the planner's value, so it scales with the product
    /// `vc·ap·fn`. A kind without a depth of cut (`ap` 0, plunging tools) scales with
    /// `vc·fn`.
    #[must_use]
    pub fn apply(&self, base: CuttingData, nose_radius: Option<f64>) -> CuttingData {
        if !self.enabled {
            return base;
        }
        let mut c = base;
        if let Some(v) = self.vc() {
            c.cutting_speed = v;
        }
        if self.kind != OperationKind::Threading {
            if let Some(f) = self.feed() {
                c.feed_per_rev = f;
            }
            if let Some(a) = self.ap() {
                c.depth_of_cut = a;
            }
        }
        let width = |d: f64| if d > 0.0 { d } else { 1.0 };
        let ratio = (c.cutting_speed * width(c.depth_of_cut) * c.feed_per_rev)
            / (base.cutting_speed * width(base.depth_of_cut) * base.feed_per_rev);
        if ratio.is_finite() {
            c.power_kw = base.power_kw * ratio;
        }
        if base.expected_ra_um.is_some() && self.kind != OperationKind::Threading {
            if let (Some(r), Some(_)) = (nose_radius, self.feed()) {
                c.expected_ra_um = Some(theoretical_ra_um(c.feed_per_rev, r));
            }
        }
        c
    }
}

/// Findings about edited cutting data `c` of a `kind` operation on `diameter` (mm) with
/// the nose radius `nose` (mm): the roughness against `ra_target_um` for finishing, the
/// feed against the nose radius ([`MAX_FEED_PER_NOSE_RADIUS`]), and the spindle speed
/// and the power (`P = 2π·n·M`, ISO 80000-4) against what `machine` gives.
#[must_use]
pub fn data_findings(
    o: &OperationOverride,
    c: &CuttingData,
    nose: Option<f64>,
    diameter: f64,
    ra_target_um: f64,
    machine: &MachineProfile,
) -> Vec<Finding> {
    let max_rpm = machine.effective_max_rpm();
    let label = o.kind.label();
    let mut out = Vec::new();
    let turning = matches!(
        o.kind,
        OperationKind::Facing
            | OperationKind::FinishFacing
            | OperationKind::RoughTurning
            | OperationKind::FinishTurning
            | OperationKind::RoughBoring
            | OperationKind::FinishBoring
    );
    if matches!(
        o.kind,
        OperationKind::FinishFacing | OperationKind::FinishTurning | OperationKind::FinishBoring
    ) && o.feed().is_some()
    {
        if let Some(ra) = c.expected_ra_um.filter(|ra| *ra > ra_target_um + 1e-9) {
            out.push(Finding::quality(format!(
                "{label}: feed {:.3} mm/rev gives Ra {ra:.2} µm, above the {ra_target_um:.2} µm \
                 asked for (Ra = f²/(32 rε))",
                c.feed_per_rev
            )));
        }
    }
    if turning && o.feed().is_some() {
        if let Some(rn) = nose.filter(|r| *r > 0.0) {
            if c.feed_per_rev > MAX_FEED_PER_NOSE_RADIUS * rn + 1e-12 {
                out.push(Finding::quality(format!(
                    "{label}: feed {:.3} mm/rev is above {MAX_FEED_PER_NOSE_RADIUS} × the nose \
                     radius {rn:.2} mm (ISO 3685:1993, 7.2)",
                    c.feed_per_rev
                )));
            }
        }
    }
    if o.vc().is_some() && diameter > 0.0 {
        let rpm = 1000.0 * c.cutting_speed / (std::f64::consts::PI * diameter);
        if rpm > max_rpm + 1e-9 {
            out.push(Finding::quality(format!(
                "{label}: vc {:.0} m/min on Ø{diameter:.1} needs {rpm:.0} rpm, above the \
                 {max_rpm:.0} rpm the spindle and chuck allow; the speed is limited to that",
                c.cutting_speed
            )));
        }
    }
    if diameter > 0.0 {
        let rpm = machine.rpm_for(c.cutting_speed, diameter);
        let available = machine.available_power_kw(rpm);
        if c.power_kw > available * (1.0 + 1e-6) {
            out.push(Finding::quality(format!(
                "{label}: this cut on Ø{diameter:.1} needs {:.2} kW at {rpm:.0} rpm, the spindle \
                 gives {available:.2} kW there without overloading its motor",
                c.power_kw
            )));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> CuttingData {
        CuttingData {
            cutting_speed: 200.0,
            feed_per_rev: 0.2,
            depth_of_cut: 2.0,
            max_rpm: 4000.0,
            power_kw: 1.0,
            expected_ra_um: Some(1.0),
        }
    }

    // Reference: P = 2π·n·M (ISO 80000-4) with the Intui lathe's motor (datasheet
    // A6M100-1500H2A1-M17, 10 % less for its oil seal): 200 m/min on Ø80 is 796 rpm, where 6.13 N·m give 0.51 kW, so
    // an edited cut of 1 kW is reported; on Ø30 (2122 rpm, 1.28 kW) it is not.
    #[test]
    fn an_edited_cut_above_the_motors_power_is_reported() {
        let o = OperationOverride {
            kind: OperationKind::RoughTurning,
            depth_of_cut: Some(2.0),
            ..OperationOverride::default()
        };
        let m = MachineProfile::intui_lathe();
        let overload = |d: f64| {
            data_findings(&o, &base(), None, d, 1.6, &m)
                .iter()
                .any(|f| f.message.contains("0.51 kW") && f.message.contains("796 rpm"))
        };
        assert!(overload(80.0));
        assert!(!overload(30.0));
        assert!(data_findings(&o, &base(), None, 30.0, 1.6, &m).is_empty());
    }

    // Reference: Sandvik Coromant net power Pc = vc·ap·fn·kc/60000: doubling fn at fixed
    // kc doubles Pc; Ra = f²/(32 rε): f 0.2, rε 0.8 gives 1.5625 µm.
    #[test]
    fn apply_scales_power_and_recomputes_roughness() {
        let o = OperationOverride {
            kind: OperationKind::RoughTurning,
            feed_per_rev: Some(0.4),
            ..Default::default()
        };
        let c = o.apply(base(), Some(0.8));
        assert!((c.power_kw - 2.0).abs() < 1e-12);
        assert!((c.expected_ra_um.unwrap() - 0.4 * 0.4 / (32.0 * 0.8) * 1000.0).abs() < 1e-9);
    }

    #[test]
    fn invalid_numbers_are_rejected_and_reported() {
        let o = OperationOverride {
            kind: OperationKind::FinishTurning,
            feed_per_rev: Some(f64::NAN),
            cutting_speed: Some(-3.0),
            ..Default::default()
        };
        assert_eq!(o.apply(base(), Some(0.8)), base());
        assert_eq!(o.input_findings().len(), 2);
        assert!(!o.changes_data());
    }
}
