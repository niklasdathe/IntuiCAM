//! Setting tools with a touch switch in the chuck: a turned cup on a cheap wired touch probe
//! (IntuiLATHE `mechanics/docs/tool-setting.md`, issue 107 there). Outside tools and drills
//! touch the outside of the cup, bars its bore, and all of them the rim at its front.
//!
//! ```text
//!            z ◀──            ┌──────┐ ─ R    ◀ outside tools and drills, X
//!   chuck │ switch ├── stem ──┤ ┌────┘ ─ R_b  ◀ bars, X (from inside)
//!         │        │          │ │         axis
//! ```
//!
//! * **X** is touched twice with the chuck turned half round in between. A cup that sits `e`
//!   beside the axis reads `R + e` and `R − e`, so the middle is `R` whatever `e` is. Beside
//!   the X direction a shift `e` counts only `e²/2R`.
//! * **Z** is touched once, all tools on the same side of the rim, so its run-out drops out.
//!   The first outside turning tool keeps its Z offset and is the reference for the others.
//! * **Threading teeth** cannot touch with their tip in Z. They stand `t` deeper than the rim's
//!   edge, as it was touched just before with the chuck in the same place, and touch it with
//!   their flank, `t·tan 30°` before the tooth's middle gets there.
//! * **Drills** touch with their side: the lips have to lie along X, or a ground pin stands in
//!   the drill's place once. X of centre drills is not found.
//!
//! With the offset `o` in use, a tool that shows `p` where its tip stands at `t` needs
//! `o' = o + p − t` (closed form).
//!
//! The program uses LinuxCNC's `G38.2` and `G38.4` and reports each touch as an operator
//! message with `(DEBUG,…)`. It never starts the spindle.
//!
//! Status: tried on the virtual lathe with a simulated switch. **The switch and cup are not
//! built**; what bends in a cut is not seen this way ([`crate::tool_setting`] does).

use std::fmt::Write as _;

use intuicam_geom::Zr;
use serde::{Deserialize, Serialize};

use crate::tool_setting::{SettingKind, SettingTool, ToolReading};

/// Clearance (mm) in front of a surface, on top of what is not known.
const CLEAR: f64 = 2.0;
/// How far (mm) from a bore's wall a bar starts, on top of what is not known.
const NEAR: f64 = 0.5;
/// How far (mm) a touch goes on past where it was expected at the latest.
const PAST: f64 = 0.3;
/// How far (mm) behind the rim tools touch the sides, on top of what is not known.
const BEHIND: f64 = 2.0;
/// How far (mm) a threading tooth stands past the rim's edge.
const FLANK: f64 = 0.3;
/// Feeds (mm/min): to find the cup, and to measure.
const FIND: f64 = 60.0;
const MEASURE: f64 = 15.0;

/// The cup on its switch.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cup {
    /// Outside diameter (mm), as measured.
    pub outside: f64,
    /// Diameter of its bore (mm), as measured.
    pub bore: f64,
    /// Depth of the bore (mm).
    pub depth: f64,
    /// Free length (mm) beside it, from the rim back to the switch's body.
    pub free: f64,
    /// z of the rim in the work frame (mm).
    pub front: f64,
    /// How far (mm) the rim and the cup's middle may be from where they are said to be.
    pub unsure: f64,
    /// Expanded uncertainty (k = 2, mm) of the two diameters.
    pub u_diameter: f64,
    /// Expanded uncertainty (k = 2, mm) of one touch.
    pub u_touch: f64,
}

/// Why the tools cannot be set on this cup, or its report not be used.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TouchError {
    /// No tool gives Z its reference.
    #[error("one of the tools has to be an outside turning tool: the others are set to its Z")]
    NoTurningTool,
    /// A number is used twice.
    #[error("tool T{0} is in the list twice")]
    Twice(u32),
    /// A size makes no sense.
    #[error("the sizes of the cup and what is not known of it have to be positive numbers, the bore smaller than the outside")]
    Cup,
    /// An uncertainty makes no safe approach.
    #[error("T{0}: the offset's uncertainty has to be a positive number")]
    Bounds(u32),
    /// The bar needs a wider bore.
    #[error("T{tool} needs a cup with a bore of Ø{need:.1} or more")]
    Narrow {
        /// Tool number.
        tool: u32,
        /// Smallest bore (mm).
        need: f64,
    },
    /// Not enough length beside or in the cup, or on the tool.
    #[error("T{tool} would have to go {need:.1} mm past the rim, there is room for {room:.1}")]
    Short {
        /// Tool number.
        tool: u32,
        /// Needed (mm).
        need: f64,
        /// There (mm).
        room: f64,
    },
    /// The rim is too thin to be sure to hit it.
    #[error("the rim has to be wider than {0:.1} mm for these tools")]
    ThinRim(f64),
    /// A touch is missing from the report.
    #[error("T{0}: a touch is missing: the program did not run to its end")]
    Missing(u32),
    /// The two X touches differ by more than the cup may sit beside the axis.
    #[error(
        "T{tool}: the cup sits {off:.3} mm beside the axis, more than {unsure:.3}: clamp it again"
    )]
    Crooked {
        /// Tool number.
        tool: u32,
        /// Found (mm).
        off: f64,
        /// Largest expected (mm).
        unsure: f64,
    },
}

/// Setting a list of tools on one cup.
#[derive(Debug, Clone, PartialEq)]
pub struct TouchSetting {
    cup: Cup,
    /// The Z reference first.
    tools: Vec<SettingTool>,
    change: Zr,
}

impl TouchSetting {
    /// Checks that every tool gets to the cup. `change` is the machine position for tool
    /// changes, X as a radius.
    ///
    /// # Errors
    ///
    /// [`TouchError`] when a tool or the cup does not allow it.
    pub fn new(cup: Cup, tools: Vec<SettingTool>, change: Zr) -> Result<Self, TouchError> {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        let sizes = [
            cup.outside,
            cup.bore,
            cup.depth,
            cup.free,
            cup.unsure,
            cup.u_diameter,
            cup.u_touch,
        ];
        if !(sizes.into_iter().all(ok) && cup.front.is_finite() && cup.bore < cup.outside) {
            return Err(TouchError::Cup);
        }
        for (i, t) in tools.iter().enumerate() {
            if tools[..i].iter().any(|o| o.number == t.number) {
                return Err(TouchError::Twice(t.number));
            }
            if !(ok(t.unsure_x) && ok(t.unsure_z)) {
                return Err(TouchError::Bounds(t.number));
            }
        }
        let first = tools
            .iter()
            .position(|t| matches!(t.kind, SettingKind::Outside { .. }))
            .ok_or(TouchError::NoTurningTool)?;
        let mut tools = tools;
        tools[..=first].rotate_right(1);
        let s = Self { cup, tools, change };
        for t in &s.tools {
            s.fits(t)?;
        }
        Ok(s)
    }

    fn fits(&self, t: &SettingTool) -> Result<(), TouchError> {
        let c = &self.cup;
        let tool = t.number;
        // the tip lands on the middle of the rim, wherever it really stands
        let wide = 2.0 * (t.unsure_x + c.unsure);
        if (c.outside - c.bore) / 2.0 <= wide {
            return Err(TouchError::ThinRim(wide));
        }
        let mut room = c.free;
        if t.kind.inside() {
            let least = t.min_bore.ok_or(TouchError::Narrow {
                tool,
                need: f64::INFINITY,
            })?;
            let need = least + NEAR + 2.0 * (t.unsure_x + c.unsure);
            if c.bore < need {
                return Err(TouchError::Narrow { tool, need });
            }
            room = c.depth;
        }
        if t.kind.inside() || t.kind.axial() {
            room = room.min(t.reach.unwrap_or(0.0));
        }
        let need = c.front - self.side_z(t) + t.unsure_z + c.unsure;
        if need > room {
            return Err(TouchError::Short { tool, need, room });
        }
        Ok(())
    }

    /// Radius (mm) a tool's tip has when it touches the side, the cup standing true: for
    /// drills their middle. `None` where X is not found.
    fn side(&self, kind: SettingKind) -> Option<f64> {
        match kind {
            SettingKind::Bar { .. } | SettingKind::ThreadBar => Some(self.cup.bore / 2.0),
            SettingKind::Drill { diameter, .. } => Some((self.cup.outside + diameter) / 2.0),
            SettingKind::Centre { .. } => None,
            _ => Some(self.cup.outside / 2.0),
        }
    }

    /// z (mm) a tool is sent to for touching the side.
    fn side_z(&self, t: &SettingTool) -> f64 {
        let cone = match t.kind {
            SettingKind::Drill { diameter, .. } => t.kind.point_to_rim(diameter),
            _ => 0.0,
        };
        self.cup.front - cone - BEHIND - t.unsure_z - self.cup.unsure
    }

    /// How far (mm) the tip stands in front of the rim when the tool touches it.
    fn lead(kind: SettingKind) -> f64 {
        match kind {
            SettingKind::Thread | SettingKind::ThreadBar => FLANK * 30f64.to_radians().tan(),
            _ => 0.0,
        }
    }

    /// The program (LinuxCNC, X as a radius): X of all tools, a stop for turning the chuck
    /// half round, then X again and Z.
    #[must_use]
    pub fn program(&self) -> String {
        let mut p = String::from(
            "(Tool setting on a touch switch in the chuck)\n\
             (The spindle stays off. Turn the chuck by hand where the program stops.)\n\
             G21 G18 G90 G8 G94 G40 G54 G49 G64 P0.001\nM5\n",
        );
        self.go_change(&mut p);
        for t in &self.tools {
            if self.side(t.kind).is_some() {
                self.start(&mut p, t);
                self.touch_side(&mut p, t, 1);
                self.go_change(&mut p);
            }
        }
        p.push_str("(MSG,Turn the chuck half round by hand, then go on)\nM0\n");
        for t in &self.tools {
            self.start(&mut p, t);
            if self.side(t.kind).is_some() {
                self.touch_side(&mut p, t, 2);
            }
            self.touch_rim(&mut p, t);
            self.go_change(&mut p);
        }
        p.push_str("G7\nM2\n");
        p
    }

    fn go_change(&self, p: &mut String) {
        let c = self.change;
        let _ = writeln!(p, "G49\nG53 G0 X{:.4}\nG53 G0 Z{:.4}", c.r, c.z);
    }

    /// Puts the tool in and stands it in front of the rim, at the radius it touches the side
    /// from.
    fn start(&self, p: &mut String, t: &SettingTool) {
        let c = &self.cup;
        let gap = t.unsure_x + c.unsure;
        let x = match self.side(t.kind) {
            Some(r) if t.kind.inside() => r - NEAR - gap,
            Some(r) => r + CLEAR + gap,
            None => (c.outside + c.bore) / 4.0,
        };
        let _ = writeln!(
            p,
            "T{} M6\nG43\nG0 X{x:.4} Z{:.4}",
            t.number,
            self.front_of(t)
        );
    }

    /// z (mm) that is clear of the rim.
    fn front_of(&self, t: &SettingTool) -> f64 {
        self.cup.front + CLEAR + t.unsure_z + self.cup.unsure
    }

    fn touch_side(&self, p: &mut String, t: &SettingTool, half: u32) {
        let Some(r) = self.side(t.kind) else { return };
        let n = t.number;
        // away from the axis in the bore, towards it outside
        let way = if t.kind.inside() { 1.0 } else { -1.0 };
        let past = t.unsure_x + self.cup.unsure + PAST;
        let _ = writeln!(p, "G1 Z{:.4} F300", self.side_z(t));
        Self::touch(p, 'X', &format!("{:.4}", r + way * past), way);
        let _ = writeln!(
            p,
            "#<x{half}_{n}> = #5061\n(DEBUG,TOUCH T{n} X{half} #<x{half}_{n}>)"
        );
        // back to where it came from
        let back = r - way * (if t.kind.inside() { NEAR } else { CLEAR }) - way * (past - PAST);
        let _ = writeln!(p, "G1 X{back:.4} F300\nG0 Z{:.4}", self.front_of(t));
    }

    fn touch_rim(&self, p: &mut String, t: &SettingTool) {
        let n = t.number;
        let middle = (self.cup.outside + self.cup.bore) / 4.0;
        let _ = match t.kind {
            // the flank goes over the rim's edge: that needs X of the wall as it stands now
            SettingKind::Thread => writeln!(p, "G0 X[#<x2_{n}>-{FLANK}]"),
            SettingKind::ThreadBar => writeln!(p, "G0 X[#<x2_{n}>+{FLANK}]"),
            _ => writeln!(p, "G0 X{middle:.4}"),
        };
        let to = self.cup.front - t.unsure_z - self.cup.unsure - PAST;
        Self::touch(p, 'Z', &format!("{to:.4}"), -1.0);
        let _ = writeln!(
            p,
            "#<z_{n}> = #5063\n(DEBUG,TOUCH T{n} Z #<z_{n}>)\nG0 Z{:.4}",
            self.front_of(t)
        );
    }

    /// Finds a surface, backs off and measures it slowly.
    fn touch(p: &mut String, axis: char, to: &str, way: f64) {
        let back = -0.2 * way;
        let _ = writeln!(
            p,
            "G38.2 {axis}{to} F{FIND}\nG91\nG38.4 {axis}{:.4} F{FIND}\nG1 {axis}{back:.4}\nG90\n\
             G38.2 {axis}{to} F{MEASURE}\nG91\nG38.4 {axis}{:.4} F{FIND}\nG90",
            5.0 * back,
            5.0 * back,
        );
    }

    /// The offsets from the operator messages the program left, one per line.
    ///
    /// # Errors
    ///
    /// [`TouchError`] when a touch is missing or the cup sat too far beside the axis.
    pub fn read(&self, messages: &str) -> Result<Vec<ToolReading>, TouchError> {
        let find = |n: u32, what: &str| {
            let key = format!("TOUCH T{n} {what} ");
            messages
                .lines()
                .rev()
                .find_map(|l| {
                    l.split_once(&key)?
                        .1
                        .split_whitespace()
                        .next()?
                        .parse()
                        .ok()
                })
                .filter(|v: &f64| v.is_finite())
                .ok_or(TouchError::Missing(n))
        };
        let c = &self.cup;
        let reference = find(self.tools[0].number, "Z")?;
        let mut out = Vec::new();
        for (i, t) in self.tools.iter().enumerate() {
            let n = t.number;
            let mut change = Zr::new(find(n, "Z")? - reference - Self::lead(t.kind), 0.0);
            let mut u_x = None;
            if let Some(r) = self.side(t.kind) {
                let (a, b) = (find(n, "X1")?, find(n, "X2")?);
                let off = (a - b).abs() / 2.0;
                if off > c.unsure {
                    return Err(TouchError::Crooked {
                        tool: n,
                        off,
                        unsure: c.unsure,
                    });
                }
                change.r = f64::midpoint(a, b) - r;
                // half the diameter's, and the mean of two touches
                u_x = Some((c.u_diameter / 2.0).hypot(c.u_touch / 2f64.sqrt()));
            }
            out.push(ToolReading {
                tool: n,
                offset: Zr::new(t.offset.z + change.z, t.offset.r + change.r),
                change,
                u_x,
                u_z: (i > 0).then_some(c.u_touch * 2f64.sqrt()),
                width: None,
            });
        }
        Ok(out)
    }
}
