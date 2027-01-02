//! Setting how far the bar stands out of the chuck: before the first operation the turret
//! brings a stop ([`BarStop`]) to where the bar's front has to be, the program waits, and the
//! operator pulls the bar out against it and clamps the chuck.
//!
//! The planner has the bar's front at [`crate::workpiece::Workpiece::stock_front`] and the jaws
//! at `chuck_face`. The stop puts the front there; the work zero puts the jaws there. No
//! standard governs the sequence; the program ends for it (ISO 6983-1 `M02`) and is started
//! again.

use intuicam_geom::lathe::Zr;
use intuicam_tooling::{BarStop, MachineProfile, ToolLibrary};
use serde::{Deserialize, Serialize};

use crate::finding::Finding;
use crate::neighbours::Mounted;
use crate::path::Toolpath;
use crate::plan::Plan;
use crate::stations::plan_stations;

/// Seconds the operator takes to pull the bar out and clamp it, the lid opened and shut.
/// Assumed, no outside reference.
const BY_HAND_S: f64 = 60.0;

/// The bar stop as a plan uses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BarStopUse {
    /// The stop.
    pub stop: BarStop,
    /// Where its face stands: the middle of it, in setup `(z, r)`. On the spindle axis, or on
    /// the wall of a tube.
    pub at: Zr,
    /// How far the bar then stands out of the jaws (mm).
    pub stick_out: f64,
    /// Whether it has to leave its station once the bar is clamped, because it would meet the
    /// chuck or another tool of the program goes there.
    pub take_out: bool,
    /// The tool that goes into the station instead, with its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub put_in: Option<(u32, String)>,
}

impl BarStopUse {
    /// How far (mm) the bar may stand out of the jaws at most while the stop comes in: the
    /// whole mm below the place it is to be pulled to, with the stop's own room to spare.
    #[must_use]
    pub fn loose_stick_out(&self) -> f64 {
        (self.stick_out - MachineProfile::BAR_STOP_BACK_OFF)
            .floor()
            .max(0.0)
    }

    /// The pin about the middle of its face, as a tool's outline.
    #[must_use]
    pub fn outline(&self) -> Vec<Zr> {
        let (r, back) = (self.stop.face_radius, self.shank_front());
        rectangle(0.0, back, -r, r)
    }

    /// The shank behind it, as a tool's holder.
    #[must_use]
    pub fn holder(&self) -> Vec<Vec<Zr>> {
        let s = &self.stop;
        let front = self.shank_front();
        vec![rectangle(
            front,
            front + 2.0 * s.shank_half,
            -s.pin_in,
            s.shank_length - s.pin_in,
        )]
    }

    /// From the pin's face to the shank: the shank's back lies on the slot face, as an outside
    /// tool's of the same size does.
    fn shank_front(&self) -> f64 {
        self.stop.reach + SLOT_TO_PLANE - 2.0 * self.stop.shank_half
    }

    /// Seconds it adds to a program: the turret's turn and the operator's work.
    #[must_use]
    pub fn seconds(&self, machine: &MachineProfile) -> f64 {
        let taken_out = if self.take_out {
            MachineProfile::HAND_CHANGE_S
        } else {
            0.0
        };
        machine.tool_change_time + BY_HAND_S + taken_out
    }
}

/// From the tool plane back to the slot face the shanks lie on (IntuiLATHE
/// `params/turret.yaml`; [`MachineProfile::INTUI_TURRET`]).
const SLOT_TO_PLANE: f64 = MachineProfile::INTUI_TURRET.slot_floor_z;

fn rectangle(z0: f64, z1: f64, r0: f64, r1: f64) -> Vec<Zr> {
    vec![
        Zr::new(z0, r0),
        Zr::new(z1, r0),
        Zr::new(z1, r1),
        Zr::new(z0, r1),
    ]
}

/// A tool's shape in the lathe half-plane, about its reference point.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedShape {
    /// The cutting part.
    pub outline: Vec<Zr>,
    /// The holder, in parts.
    pub holder: Vec<Vec<Zr>>,
    /// For an inside tool half the height of its bar ([`crate::simulate::Cut::bar`]).
    pub bar: Option<f64>,
}

impl Plan {
    /// The bar stop, if `number` is it.
    #[must_use]
    pub fn bar_stop_tool(&self, number: u32) -> Option<&BarStopUse> {
        self.bar_stop.as_ref().filter(|b| b.stop.tool == number)
    }

    /// The shape of tool `number`: of its first operation, or the bar stop's.
    #[must_use]
    pub fn tool_shape(&self, number: u32) -> Option<PlannedShape> {
        if let Some(b) = self.bar_stop_tool(number) {
            return Some(PlannedShape {
                outline: b.outline(),
                holder: b.holder(),
                bar: None,
            });
        }
        let op = self.operations.iter().find(|o| o.tool_number == number)?;
        Some(PlannedShape {
            outline: op.outline.clone(),
            holder: op.holder.clone(),
            bar: op.bar,
        })
    }

    /// Lets the program begin with pulling the bar out against `machine`'s stop
    /// ([`Self::bar_stop`]). Where that is not possible, a finding says why and the plan stays
    /// as it was: the bar is then set by measuring.
    pub fn pull_bar_to_stop(&mut self, machine: &MachineProfile, library: &ToolLibrary) {
        match place(self, machine, library) {
            Ok(b) => {
                let what = match (&b.put_in, b.take_out) {
                    (Some((n, _)), _) => {
                        format!("; station {} then changes to T{n} by hand", b.stop.station)
                    }
                    (None, true) => "; the stop is then taken out, it would come too near to the \
                                     chuck"
                        .into(),
                    (None, false) => String::new(),
                };
                self.warnings.push(Finding::info(format!(
                    "bar stop: the program begins with pulling the bar out to the stop (T{} in \
                     station {}), {:.1} mm out of the jaws{what}",
                    b.stop.tool, b.stop.station, b.stick_out
                )));
                self.cycle_time_s += b.seconds(machine);
                self.bar_stop = Some(b);
            }
            Err(why) => self.warnings.push(Finding::quality(format!(
                "bar stop: not used, {why}; set the bar by measuring"
            ))),
        }
    }
}

fn place(
    plan: &Plan,
    machine: &MachineProfile,
    library: &ToolLibrary,
) -> Result<BarStopUse, String> {
    let stop = machine
        .bar_stop
        .clone()
        .ok_or_else(|| format!("{} has none", machine.name))?;
    let wp = &plan.workpiece;
    if machine.tool_change_x(plan.tool_change.r).is_none() {
        return Err("no place is known where the turret turns clear of the bar".into());
    }
    if library.tools.iter().any(|t| t.number == stop.tool) {
        return Err(format!("the tool set has another T{}", stop.tool));
    }
    let stick_out = wp.stock_front - wp.chuck_face;
    if stick_out > stop.max_stick_out {
        return Err(format!(
            "the slide does not go far enough back for a bar {stick_out:.1} mm out of the jaws \
             (at most {:.1})",
            stop.max_stick_out
        ));
    }
    // the middle of a tube is open: the face goes to its wall
    let r = if wp.stock_inner_radius > 0.0 {
        f64::midpoint(wp.stock_inner_radius, wp.stock_radius)
    } else {
        0.0
    };
    let at = Zr::new(wp.stock_front, r);

    let stations = plan_stations(&plan.operations, library, machine);
    let turret = Mounted::new(&plan.operations, library, machine, &stations);
    if let (Some(turret), Some(t)) = (&turret, &machine.tailstock) {
        // the tailstock's centre is not in yet: it stands parked, or where the plan has it
        let reading = plan
            .tailstock
            .filter(|p| !p.supports)
            .map_or(t.parked, |p| p.reading);
        let mut path = Toolpath::new(Zr::new(at.z + MachineProfile::BAR_STOP_BACK_OFF, 60.0));
        path.rapid(Zr::new(at.z + MachineProfile::BAR_STOP_BACK_OFF, at.r));
        path.rapid(at);
        if let Some(what) =
            turret.stop_meets_tailstock(&stop, &path, t, &t.standing(reading, wp.chuck_face))
        {
            return Err(format!(
                "{what} would run into the tailstock, which stands at {reading:.0} on its scale"
            ));
        }
    }
    // a tool of the program that has the same station
    let map = stations.with_swaps();
    let put_in = plan
        .operations
        .iter()
        .find(|o| map.pocket_of(o.tool_number) == Some(stop.station))
        .map(|o| (o.tool_number, o.tool_name.clone()));
    let take_out = put_in.is_some()
        || turret.is_some_and(|t| t.stop_in_the_way(&stop, &plan.operations, machine, wp));
    Ok(BarStopUse {
        stop,
        at,
        stick_out,
        take_out,
        put_in,
    })
}
