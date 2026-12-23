//! Setting tools with the profile scanner: every tool takes a light cut on a piece of bar,
//! the scanner reads the cuts, and the tool offsets follow from the difference between the
//! commanded and the measured position. No tool setter is needed.
//!
//! ```text
//! ToolSetting::new ──next_round──▶ program (cuts) ──scan──▶ profile-v1.json ──read──▶ offsets
//!        ▲                                                                              │
//!        └──────────────────────── until every tool is set ◀────────────────────────────┘
//! ```
//!
//! # How each kind of tool leaves a mark the scanner can see
//!
//! The scanner sees the outside silhouette only, and one side of the spindle axis.
//!
//! * **Outside turning tools** turn a short land that ends in a shoulder: the land gives X,
//!   the shoulder Z.
//! * **Boring bars and inside threading bars** turn an *outside* land on the far side of the
//!   axis (X negative) with the spindle reversed (`M4`). There the bar's edge points at the
//!   axis, its body stays outside the work, and its rake face meets the cut as in a bore.
//! * **Threading tools** turn a shallow land. Their tooth is symmetric, so its middle is the
//!   middle of the land whatever the depth and the tooth's angle are.
//! * **Grooving and parting blades** cut a groove: floor for X, the wall on the chuck side
//!   for Z (the blade's reference corner), the width between the walls for the blade.
//! * **Drills and centre drills** drill into a nose turned smaller than they are. The cone
//!   of the point leaves a rim, and rim and point are a known distance apart
//!   ([`SettingKind::point_to_rim`]). Only Z is found: X of a drill stays as it is.
//!
//! # Offsets
//!
//! With the offset `o` in use the controller holds `work = machine − zero − o`. A tool sent to
//! `c` that really stood at `t` needs `o' = o + c − t` (closed form; `t` from the scan).
//!
//! # What the result contains
//!
//! The offset holds what bent while the light cut was taken, so it is right for a cut of the
//! same size. The scanner reads turned marks at their mean line, a micrometer on their peaks
//! (IntuiSCAN's simulation: 8.6 µm of diameter apart at Ra 1.6); the file's
//! [`Surface`](crate::scan::Surface) term is applied when it is there, and `u_x` does not
//! contain it. Radii of flagged samples
//! are never used; the *place* of a step is taken from where the profile leaves the land.
//!
//! The scanner's z is tied to the machine through one constant (how far the beam stands ahead
//! of the tool). It is found from the first tool, whose Z offset is kept, or given.
//!
//! **Nothing here changes a machine.** The offsets are proposals: IntuiSCAN's format keeps
//! automatic corrections off until the scanner is proven, so a front end has to ask first.
//!
//! Status: checked against closed forms and on the virtual LinuxCNC lathe. No scanner, lathe
//! or cut of this kind exists yet; the reversed cut with a boring bar is **unverified** on metal.

use std::fmt::Write as _;

use intuicam_geom::Zr;
use intuicam_tooling::{Tool, ToolKind};
use serde::{Deserialize, Serialize};

use crate::scan::{MeasuredProfile, Sample};

/// Length (mm) of a land that is measured.
const LAND: f64 = 3.0;
/// Clearance (mm) of rapids, on top of a tool's own uncertainty.
const CLEAR: f64 = 2.0;
/// Least depth (mm, radial) that counts as a cut: thinner than this a tool may rub.
const LEAST_CUT: f64 = 0.05;
/// How far (mm) the radius may stray inside a land: IntuiSCAN's own shoulder threshold.
const STEP: f64 = crate::scan::STEP_MM;
/// Depth (mm, radial) of one pass when the stub is prepared.
const PASS: f64 = 0.5;
/// How much less than the stated uncertainty (mm) a reading may disagree before it is refused.
const SLACK: f64 = 0.02;
/// What a set tool may still be off (mm) while it prepares the bar: the reading's uncertainty
/// and what bends in the light cut.
const LEFT: Zr = Zr { z: 0.1, r: 0.05 };

/// What decides the mark a tool leaves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    /// Outside turning tool.
    Outside {
        /// Corner radius (mm), `RE` in ISO 13399.
        nose_radius: f64,
    },
    /// Boring bar, used outside on the far side of the axis.
    Bar {
        /// Corner radius (mm).
        nose_radius: f64,
    },
    /// Outside threading tool.
    Thread,
    /// Inside threading bar, used outside on the far side of the axis.
    ThreadBar,
    /// Grooving or parting blade; its reference corner is on the chuck side.
    Blade {
        /// Nominal width (mm).
        width: f64,
        /// Radius of its corners (mm).
        corner_radius: f64,
    },
    /// Twist drill.
    Drill {
        /// Diameter (mm).
        diameter: f64,
        /// Point angle (degrees).
        point_deg: f64,
    },
    /// Centre drill with a 60° cone.
    Centre {
        /// Pilot diameter (mm).
        pilot: f64,
        /// Cone diameter (mm) at `depth`.
        diameter: f64,
        /// Distance (mm) from the pilot's point to the cone diameter.
        depth: f64,
    },
}

impl SettingKind {
    /// The kind of a library tool; `None` for tools that cannot leave a mark outside
    /// (inside grooving tools: their blade would cut on its back).
    #[must_use]
    pub fn of(tool: &Tool) -> Option<Self> {
        let nose_radius = tool.geometry().ok()?.nose_radius;
        Some(match &tool.kind {
            ToolKind::Turning { internal: true, .. } => Self::Bar { nose_radius },
            ToolKind::Turning { .. } => Self::Outside { nose_radius },
            ToolKind::Threading { internal: true, .. } => Self::ThreadBar,
            ToolKind::Threading { .. } => Self::Thread,
            ToolKind::Grooving { internal: true, .. } => return None,
            ToolKind::Grooving { width, .. } | ToolKind::Parting { width, .. } => Self::Blade {
                width: *width,
                corner_radius: nose_radius,
            },
            ToolKind::Drill {
                diameter,
                point_angle_deg,
                ..
            } => Self::Drill {
                diameter: *diameter,
                point_deg: *point_angle_deg,
            },
            ToolKind::CentreDrill { hole, .. } => Self::Centre {
                pilot: hole.pilot_diameter,
                diameter: hole.diameter,
                depth: hole.depth,
            },
        })
    }

    /// `true` for drills: the tool stands on the axis and only Z is found.
    #[must_use]
    pub fn axial(self) -> bool {
        matches!(self, Self::Drill { .. } | Self::Centre { .. })
    }

    /// `true` for bars, which cut on the far side of the axis with the spindle reversed.
    #[must_use]
    pub fn far_side(self) -> bool {
        matches!(self, Self::Bar { .. } | Self::ThreadBar)
    }

    /// `true` for tools that come in from the front face and end at a shoulder.
    fn enters(self) -> bool {
        matches!(self, Self::Outside { .. } | Self::Bar { .. })
    }

    /// How far (mm) the wall this tool cuts stands back from its tip at height `h` over the
    /// floor: the corner's arc, `r − √(r² − (r − h)²)`, nothing above it.
    fn arc(self, h: f64) -> f64 {
        let r = match self {
            Self::Outside { nose_radius } | Self::Bar { nose_radius } => nose_radius,
            Self::Blade { corner_radius, .. } => corner_radius,
            _ => return 0.0,
        };
        let up = (r - h).max(0.0);
        r - (r * r - up * up).max(0.0).sqrt()
    }

    /// Diameter (mm) of the nose an axial tool is set on: small enough that the tool's cone
    /// covers all of it.
    #[must_use]
    pub fn nose(self) -> Option<f64> {
        match self {
            Self::Drill { diameter, .. } => Some(0.8 * diameter),
            Self::Centre {
                pilot, diameter, ..
            } => Some(0.5 * (pilot + diameter)),
            _ => None,
        }
    }

    /// Distance (mm) along Z from an axial tool's point to where its cone has `diameter`:
    /// `d / (2·tan(σ/2))` for a drill of point angle σ; for a centre drill back from the cone's
    /// known diameter with the 60° cone of DIN 333.
    #[must_use]
    pub fn point_to_rim(self, at: f64) -> f64 {
        match self {
            Self::Drill { point_deg, .. } => at / 2.0 / (point_deg / 2.0).to_radians().tan(),
            Self::Centre {
                diameter, depth, ..
            } => depth - (diameter - at) / 2.0 / 30f64.to_radians().tan(),
            _ => 0.0,
        }
    }
}

/// A tool to set, with what is known of its offset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingTool {
    /// Tool number.
    pub number: u32,
    /// What it is.
    pub kind: SettingKind,
    /// Offset in the controller now: `z`, and `r` for X as a radius (mm).
    pub offset: Zr,
    /// How far that offset may be off in X (mm, radius): the holder's and insert's
    /// tolerances, or how it was preset. Cuts and rapids keep clear by this much.
    pub unsure_x: f64,
    /// The same in Z (mm).
    pub unsure_z: f64,
    /// Deepest cut (mm, radial) the tool may take while its offset is unknown.
    pub max_depth: f64,
}

impl SettingTool {
    /// A tool with the depth usual for its kind: 0.5 mm for turning tools and blades, 0.3 mm
    /// for threading teeth (own choice: the smallest inside threading bar of the Intui set has
    /// a tooth of 0.42 mm).
    #[must_use]
    pub fn new(number: u32, kind: SettingKind, offset: Zr, unsure_x: f64, unsure_z: f64) -> Self {
        let max_depth = match kind {
            SettingKind::Thread | SettingKind::ThreadBar => 0.3,
            _ => 0.5,
        };
        Self {
            number,
            kind,
            offset,
            unsure_x,
            unsure_z,
            max_depth,
        }
    }
}

/// The piece of bar and the cutting data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stub {
    /// Diameter (mm).
    pub diameter: f64,
    /// z of its front face in the work frame (mm).
    pub front: f64,
    /// Length free in front of the jaws (mm).
    pub free: f64,
    /// Cutting speed of the light cuts (m/min).
    pub vc: f64,
    /// Cutting speed of drills (m/min).
    pub vc_drill: f64,
    /// Feed of the light cuts (mm/rev).
    pub feed: f64,
    /// Feed of drills (mm/rev).
    pub feed_drill: f64,
    /// Highest spindle speed (1/min).
    pub max_rpm: f64,
    /// Machine position for tool changes: `z`, and `r` for X as a radius (mm).
    pub change: Zr,
}

/// Why tools cannot be set this way.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SettingError {
    /// No tool can prepare the stub.
    #[error("one of the tools has to be an outside turning tool: it prepares the bar")]
    NoTurningTool,
    /// A number is used twice.
    #[error("tool T{0} is in the list twice")]
    Twice(u32),
    /// An uncertainty or depth makes no safe cut.
    #[error("T{0}: the offset's uncertainty and the depth of cut have to be positive numbers, the depth above {LEAST_CUT} mm")]
    Bounds(u32),
    /// The stub is too thin.
    #[error("the bar has to be thicker than Ø{0:.1} for these tools")]
    TooThin(f64),
    /// The stub is too short.
    #[error(
        "the bar has to stand {need:.1} mm out of the chuck for these tools, it has {free:.1}"
    )]
    TooShort {
        /// Needed (mm).
        need: f64,
        /// Given (mm).
        free: f64,
    },
}

/// Why a scan could not be read as tool offsets.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ReadingError {
    /// The place of the mark has too few good samples.
    #[error("T{0}: the scanner has no reliable reading of its cut")]
    NotSeen(u32),
    /// The tool is further off than it was said to be.
    #[error("T{tool}: the cut lies {off:.3} mm from where it was expected, more than the {unsure:.3} mm the tool was said to be off")]
    TooFar {
        /// Tool number.
        tool: u32,
        /// Distance found (mm).
        off: f64,
        /// Largest expected (mm).
        unsure: f64,
    },
    /// Nothing was cut although the tool went as deep as its uncertainty allows.
    #[error("T{0}: it never touched the bar: check that it is in its place and not broken")]
    NeverCut(u32),
}

/// A cut that a scan will find.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// Tool number.
    pub tool: u32,
    /// What the tool is.
    pub kind: SettingKind,
    /// Commanded radius (mm, positive also on the far side); the nose's for axial tools.
    pub radius: f64,
    /// Commanded z of the cut's front end (mm); for axial tools of the point.
    pub front: f64,
    /// Commanded z of the cut's back end (mm); for axial tools of the point.
    pub back: f64,
    /// Radius of the bar before the cut (mm).
    pub before: f64,
}

/// One program and the marks to look for in the scan after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Round {
    /// 1 for the first.
    pub number: usize,
    /// The program (LinuxCNC, X as a diameter).
    pub program: String,
    /// The marks.
    pub marks: Vec<Mark>,
    /// Stretch to scan, front and back (mm, work frame).
    pub scan: [f64; 2],
}

/// A tool offset found from a scan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ToolReading {
    /// Tool number.
    pub tool: u32,
    /// The offset to store: `z`, and `r` for X as a radius (mm).
    pub offset: Zr,
    /// What changes against the offset in use (mm).
    pub change: Zr,
    /// Expanded uncertainty (k = 2, mm) of X as a radius, from the scan alone; `None` for
    /// axial tools, whose X is not found.
    pub u_x: Option<f64>,
    /// Largest error (mm) of Z against the first tool, from the reading alone: one sample
    /// spacing of the scan, half for the tool's edge and half for the first tool's shoulder;
    /// `None` for the first tool when its Z was taken as the reference.
    pub u_z: Option<f64>,
    /// Width of a blade as cut (mm).
    pub width: Option<f64>,
}

/// What a scan said about a tool.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Its offset was found.
    Set(ToolReading),
    /// It did not reach the bar; the next round goes deeper.
    Deeper(u32),
    /// The reading was refused.
    Refused(ReadingError),
}

/// Where a tool's mark goes.
#[derive(Debug, Clone, Copy)]
struct Place {
    front: f64,
    back: f64,
}

#[derive(Debug, Clone)]
struct Slot {
    tool: SettingTool,
    place: Place,
    /// Commanded radius of the last try, `None` before the first.
    tried: Option<f64>,
    done: Option<ToolReading>,
    failed: bool,
}

/// Setting a list of tools on one stub, round by round.
#[derive(Debug, Clone)]
pub struct ToolSetting {
    stub: Stub,
    /// The first tool prepares the stub; then front to back in the order they are used.
    slots: Vec<Slot>,
    /// Radius of the prepared bar (mm) and the z its preparation ends at.
    body: f64,
    end: f64,
    /// z where the noses end and the prepared bar begins.
    shoulder: f64,
    prepared: bool,
    /// Radius (mm) of the stretch that tools coming from the front cut in turn.
    front_radius: f64,
    /// Scanner z minus work z (mm).
    beam: Option<f64>,
    rounds: usize,
}

/// A run of samples on one level.
#[derive(Debug, Clone, Copy)]
struct Land {
    radius: f64,
    /// Expanded uncertainty (k = 2) of the radius (mm).
    u: f64,
    /// Where it ends: for walls at `height` over the land.
    front: f64,
    back: f64,
    height: f64,
    /// Largest error (mm) of a z against the first tool's shoulder.
    u_z: f64,
    /// The bar is thicker behind it: the land ends in a shoulder.
    shoulder: bool,
}

/// A cut measured by hand, with a micrometer or caliper.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HandReading {
    /// Tool number.
    pub tool: u32,
    /// Diameter of the cut (mm); of the nose for drills.
    pub diameter: f64,
    /// Distance (mm) from the first tool's shoulder near the chuck to the cut's end towards
    /// the tailstock. For drills this is the rim. Needed for drills and threading tools.
    pub front: Option<f64>,
    /// Distance (mm) from that shoulder to the cut's end towards the chuck. Needed for every
    /// other tool but the first.
    pub back: Option<f64>,
    /// Expanded uncertainty (k = 2, mm) of the diameter.
    pub u_diameter: f64,
    /// Largest error (mm) of the distances.
    pub u_distance: f64,
}

impl ToolSetting {
    /// Plans where every tool leaves its mark. `beam` is the scanner's z minus the work z (mm)
    /// when it is known; otherwise the first outside turning tool keeps its Z offset and ties
    /// the two together.
    ///
    /// # Errors
    ///
    /// [`SettingError`] when the bar or the list of tools does not allow it.
    pub fn new(
        stub: Stub,
        tools: Vec<SettingTool>,
        beam: Option<f64>,
    ) -> Result<Self, SettingError> {
        for (i, t) in tools.iter().enumerate() {
            if tools[..i].iter().any(|o| o.number == t.number) {
                return Err(SettingError::Twice(t.number));
            }
            let ok = |v: f64| v.is_finite() && v > 0.0;
            if !(ok(t.unsure_x) && ok(t.unsure_z) && ok(t.max_depth) && t.max_depth > LEAST_CUT) {
                return Err(SettingError::Bounds(t.number));
            }
        }
        let first = tools
            .iter()
            .position(|t| matches!(t.kind, SettingKind::Outside { .. }))
            .ok_or(SettingError::NoTurningTool)?;
        let mut rest = tools;
        let master = rest.remove(first);
        let (mut axial, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|t| t.kind.axial());
        let nose = |t: &SettingTool| t.kind.nose().unwrap_or(0.0);
        axial.sort_by(|a, b| nose(a).total_cmp(&nose(b)));
        let (entering, plunging): (Vec<_>, Vec<_>) =
            others.into_iter().partition(|t| t.kind.enters());

        // the prepared bar lies below everything the first tool may cut while it is unknown
        let bar = stub.diameter / 2.0;
        let body = bar - 2.0 * master.max_depth - PASS / 2.0;
        // noses, entering tools one after the other and plunges all have to fit in it
        let depth: f64 = entering
            .iter()
            .map(|t| 2.0 * t.unsure_x + t.max_depth)
            .sum();
        let need = axial.last().map_or(0.0, |t| nose(t) / 2.0).max(1.0) + depth + PASS;
        if body < need {
            return Err(SettingError::TooThin(2.0 * (need + bar - body)));
        }

        let slot = |tool: SettingTool, front: f64, back: f64| Slot {
            tool,
            place: Place { front, back },
            tried: None,
            done: None,
            failed: false,
        };
        let mut slots = Vec::new();
        let mut z = stub.front;
        for t in axial {
            let len = PASS + 2.0 * t.unsure_z + LAND;
            slots.push(slot(t, z, z - len));
            z -= len;
        }
        let shoulder = z;
        // the first entering tool goes furthest back, the next stops short of its shoulder
        let step = |t: &SettingTool| 2.0 * t.unsure_z + 1.0;
        let total: f64 = LAND + entering.iter().map(step).sum::<f64>();
        let mut back = z - total;
        z = back;
        let has_entering = !entering.is_empty();
        for t in entering {
            let s = step(&t);
            let stop = back + t.unsure_z;
            slots.push(slot(t, shoulder, stop));
            back += s;
        }
        if !has_entering {
            z = shoulder;
        }
        for t in plunging {
            let width = match t.kind {
                SettingKind::Blade { width, .. } => width,
                _ => 0.0,
            };
            let front = z - 1.0 - t.unsure_z - width;
            let back = front - LAND.max(width);
            z = back - 1.0 - t.unsure_z;
            slots.push(slot(t, front, back));
        }
        let end = z - LAND;
        let need = stub.front - end + CLEAR + master.unsure_z;
        if need > stub.free {
            return Err(SettingError::TooShort {
                need,
                free: stub.free,
            });
        }
        slots.insert(0, slot(master, stub.front, end));
        Ok(Self {
            stub,
            slots,
            body,
            end,
            shoulder,
            prepared: false,
            front_radius: body,
            beam,
            rounds: 0,
        })
    }

    /// The offsets found so far.
    pub fn found(&self) -> impl Iterator<Item = &ToolReading> {
        self.slots.iter().filter_map(|s| s.done.as_ref())
    }

    /// The scanner's z minus the work z (mm), once known.
    #[must_use]
    pub fn beam(&self) -> Option<f64> {
        self.beam
    }

    /// `true` when every tool has its offset.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.slots.iter().all(|s| s.done.is_some())
    }

    /// The program of the next round, or `None` when no tool is left to try. The offsets
    /// found so far have to be in the controller before it runs.
    pub fn next_round(&mut self) -> Option<Round> {
        let mut out = Gcode::new(&self.stub);
        let mut marks = Vec::new();
        if self.slots[0].failed {
            return None;
        }
        if self.slots[0].done.is_none() {
            let before = self.stub.diameter / 2.0;
            let m = Self::mark(&mut self.slots[0], before);
            out.select(&self.slots[0].tool, 2.0 * m.radius);
            out.enter(&self.slots[0].tool, &m);
            marks.push(m);
        } else {
            let noses: Vec<(f64, Place)> = self
                .slots
                .iter()
                .filter_map(|s| Some((s.tool.kind.nose()? / 2.0, s.place)))
                .collect();
            if !self.prepared {
                self.prepare(&mut out, &noses);
                self.prepared = true;
            }
            let (mut axial, mut entering) = (false, false);
            for s in &mut self.slots[1..] {
                if s.done.is_some() || s.failed {
                    continue;
                }
                let kind = s.tool.kind;
                // a drill drills away the noses in front of its own, and a tool coming from
                // the front recuts the last one's land: one of each per scan
                let taken = if kind.axial() {
                    std::mem::replace(&mut axial, true)
                } else if kind.enters() {
                    std::mem::replace(&mut entering, true)
                } else {
                    false
                };
                if taken {
                    continue;
                }
                let m = if kind.axial() {
                    Self::drill_mark(s)
                } else {
                    let before = if kind.enters() {
                        self.front_radius
                    } else {
                        self.body
                    };
                    Self::mark(s, before)
                };
                out.select(&s.tool, 2.0 * m.before.max(m.radius));
                if kind.axial() {
                    out.drill(&s.tool, &m);
                } else if kind.enters() {
                    out.enter(&s.tool, &m);
                } else {
                    out.plunge(&s.tool, &m);
                }
                marks.push(m);
            }
        }
        if marks.is_empty() {
            return None;
        }
        self.rounds += 1;
        Some(Round {
            number: self.rounds,
            program: out.end(self.rounds),
            marks,
            scan: [self.stub.front + CLEAR, self.end - CLEAR],
        })
    }

    /// The next try of a tool that turns: as deep as its largest depth if it stands out as far
    /// as it may, and deeper by what a try without a cut has ruled out.
    fn mark(s: &mut Slot, before: f64) -> Mark {
        let t = &s.tool;
        let radius = match s.tried {
            None => before + t.unsure_x - t.max_depth,
            Some(r) => r - (t.max_depth - LEAST_CUT),
        };
        s.tried = Some(radius);
        Mark {
            tool: t.number,
            kind: t.kind,
            radius,
            front: s.place.front,
            back: s.place.back,
            before,
        }
    }

    fn drill_mark(s: &mut Slot) -> Mark {
        let nose = s.tool.kind.nose().unwrap_or(0.0);
        s.tried = Some(nose / 2.0);
        let point = s.place.front - PASS - s.tool.unsure_z - s.tool.kind.point_to_rim(nose);
        Mark {
            tool: s.tool.number,
            kind: s.tool.kind,
            radius: nose / 2.0,
            front: point,
            back: point,
            before: nose / 2.0,
        }
    }

    /// The first tool turns the bar and the noses of the axial tools.
    fn prepare(&self, out: &mut Gcode, noses: &[(f64, Place)]) {
        let t = &self.slots[0].tool;
        let bar = self.stub.diameter / 2.0;
        out.select(t, 2.0 * bar);
        let front = self.stub.front + CLEAR;
        let mut from = bar;
        let mut levels = vec![(self.body, self.end)];
        levels.extend(noses.iter().rev().map(|(r, p)| (*r, p.back)));
        for (r, back) in levels {
            // passes of equal depth down to the level
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = ((from - r) / PASS).ceil().max(1.0) as usize;
            for i in 1..=n {
                #[allow(clippy::cast_precision_loss)]
                let x = from - (from - r) * i as f64 / n as f64;
                out.rapid(None, Some(front));
                out.rapid(Some(x), None);
                out.feed(None, Some(back));
                out.feed(Some(from.max(x) + PASS / 2.0), None);
            }
            from = r;
        }
        out.away();
    }

    /// Reads the scan taken after `round`. A tool that was set has its new offset in the
    /// answer; put those into the controller before the next round.
    pub fn read(&mut self, round: &Round, scan: &MeasuredProfile) -> Vec<Outcome> {
        let dz = scan.spacing();
        let lift = scan
            .surface
            .map_or(0.0, |s| s.contact_minus_optical_um / 2000.0);
        let mut samples: Vec<&Sample> = scan.samples.iter().filter(|s| s.z.is_some()).collect();
        samples.sort_by(|a, b| b.z.unwrap_or(0.0).total_cmp(&a.z.unwrap_or(0.0)));
        let mut out = Vec::new();
        for m in &round.marks {
            let Some(i) = self.slots.iter().position(|s| s.tool.number == m.tool) else {
                continue;
            };
            let unsure_z = self.slots[i].tool.unsure_z;
            // until the first tool has tied the scanner to the machine its land is the front
            // of the bar, as are the noses
            let land = match self.beam {
                Some(shift) if !m.kind.axial() => {
                    // a place that every possible position of the cut covers
                    let at = match m.kind {
                        SettingKind::Outside { .. } | SettingKind::Bar { .. } => {
                            m.back + unsure_z + LAND / 2.0
                        }
                        SettingKind::Blade { width, .. } => (m.front + m.back + width) / 2.0,
                        _ => (m.front + m.back) / 2.0,
                    };
                    land_at(&samples, at + shift, dz, lift, m.before)
                }
                _ => land_from_front(&samples, dz, lift, m.before),
            };
            out.push(self.settle(i, m, land));
        }
        out
    }

    /// Reads cuts measured by hand instead of a scan. Distances count from the shoulder the
    /// first tool leaves near the chuck, so no scanner has to be tied to the machine.
    pub fn read_by_hand(&mut self, round: &Round, readings: &[HandReading]) -> Vec<Outcome> {
        let mut out = Vec::new();
        for m in &round.marks {
            let Some(i) = self.slots.iter().position(|s| s.tool.number == m.tool) else {
                continue;
            };
            let first = i == 0;
            let land = readings.iter().find(|h| h.tool == m.tool).and_then(|h| {
                let (front, back) = match m.kind {
                    _ if first => (m.front, m.back),
                    k if k.axial() => {
                        let f = self.end + h.front?;
                        (f, f)
                    }
                    SettingKind::Thread | SettingKind::ThreadBar => {
                        (self.end + h.front?, self.end + h.back?)
                    }
                    _ => {
                        let b = self.end + h.back?;
                        (h.front.map_or(f64::NAN, |f| self.end + f), b)
                    }
                };
                Some(Land {
                    radius: h.diameter / 2.0,
                    u: h.u_diameter / 2.0,
                    front,
                    back,
                    // a caliper's jaw rests on the upper end of the wall
                    height: if first {
                        f64::INFINITY
                    } else {
                        m.before - h.diameter / 2.0
                    },
                    u_z: h.u_distance,
                    shoulder: true,
                })
            });
            if first && self.beam.is_none() {
                self.beam = Some(0.0);
                let o = self.settle(i, m, land);
                if let Outcome::Set(ToolReading { .. }) = o {
                    // its own shoulder is what the distances count from
                    if let Some(d) = &mut self.slots[0].done {
                        d.u_z = None;
                    }
                }
                out.push(match o {
                    Outcome::Set(r) => Outcome::Set(ToolReading { u_z: None, ..r }),
                    o => o,
                });
            } else {
                out.push(self.settle(i, m, land));
            }
        }
        out
    }

    /// Judges a reading and keeps what follows from it.
    fn settle(&mut self, i: usize, m: &Mark, land: Option<Land>) -> Outcome {
        let o = self.judge(i, m, land);
        let s = &mut self.slots[i];
        match &o {
            Outcome::Set(r) => {
                if m.kind.enters() && i > 0 {
                    self.front_radius = if m.kind.far_side() {
                        m.radius + r.change.r
                    } else {
                        m.radius - r.change.r
                    };
                }
                s.done = Some(*r);
                s.tool.offset = r.offset;
                // what is left is the uncertainty of the reading and what bends
                s.tool.unsure_x = LEFT.r.min(s.tool.unsure_x);
                s.tool.unsure_z = LEFT.z.min(s.tool.unsure_z);
            }
            Outcome::Refused(_) => s.failed = true,
            Outcome::Deeper(_) => {}
        }
        o
    }

    fn judge(&mut self, i: usize, m: &Mark, land: Option<Land>) -> Outcome {
        let t = self.slots[i].tool.clone();
        let refuse = Outcome::Refused;
        let Some(land) = land else {
            return refuse(ReadingError::NotSeen(t.number));
        };
        let shift = self.beam.unwrap_or(0.0);
        // the tip lies where the wall would be without the corner's arc
        let arc = m.kind.arc(land.height);
        let too_far = |off: f64, unsure: f64| {
            refuse(ReadingError::TooFar {
                tool: t.number,
                off: off.abs(),
                unsure,
            })
        };
        let slack_z = SLACK + land.u_z;
        if m.kind.axial() {
            if (land.radius - m.radius).abs() > LEFT.r + SLACK {
                return refuse(ReadingError::NotSeen(t.number));
            }
            let point = land.front - shift - m.kind.point_to_rim(2.0 * land.radius);
            let off = m.front - point;
            if off.abs() > t.unsure_z + slack_z {
                return too_far(off, t.unsure_z);
            }
            return Outcome::Set(ToolReading {
                tool: t.number,
                offset: Zr::new(t.offset.z + off, t.offset.r),
                change: Zr::new(off, 0.0),
                u_x: None,
                u_z: Some(land.u_z),
                width: None,
            });
        }
        let cut = m.before - land.radius >= LEAST_CUT / 2.0 && (i > 0 || land.shoulder);
        if !cut {
            // nothing more to rule out once even the shortest tool would have cut
            if m.radius + t.unsure_x < m.before - LEAST_CUT {
                return refuse(ReadingError::NeverCut(t.number));
            }
            return Outcome::Deeper(t.number);
        }
        let dx = if m.kind.far_side() {
            land.radius - m.radius
        } else {
            m.radius - land.radius
        };
        if dx.abs() > t.unsure_x + SLACK {
            return too_far(dx, t.unsure_x);
        }
        let set = |dz: f64, u_z: Option<f64>, width: Option<f64>| {
            Outcome::Set(ToolReading {
                tool: t.number,
                offset: t.offset + Zr::new(dz, dx),
                change: Zr::new(dz, dx),
                u_x: Some(land.u),
                u_z,
                width,
            })
        };
        if self.beam.is_none() {
            // the first tool's Z offset is the reference
            self.beam = Some(land.back - arc - m.back);
            return set(0.0, None, None);
        }
        let (off, width) = match m.kind {
            SettingKind::Thread | SettingKind::ThreadBar => {
                let middle = (land.front + land.back) / 2.0 - shift;
                ((m.front + m.back) / 2.0 - middle, None)
            }
            SettingKind::Blade { .. } => {
                let w = land.front - land.back + 2.0 * arc - (m.front - m.back);
                (
                    m.back - (land.back - arc - shift),
                    w.is_finite().then_some(w),
                )
            }
            _ => (m.back - (land.back - arc - shift), None),
        };
        if off.abs() > t.unsure_z + slack_z {
            return too_far(off, t.unsure_z);
        }
        set(off, Some(land.u_z), width)
    }

    /// z where the noses end and the bar for the other tools begins (mm).
    #[must_use]
    pub fn shoulder(&self) -> f64 {
        self.shoulder
    }
}

/// The land through the sample nearest to `z`.
fn land_at(samples: &[&Sample], z: f64, dz: f64, lift: f64, before: f64) -> Option<Land> {
    let i = samples
        .iter()
        .enumerate()
        .filter(|(_, s)| s.r_mean.is_some() && s.flags == 0)
        .min_by(|a, b| {
            let d = |s: &Sample| (s.z.unwrap_or(f64::MAX) - z).abs();
            d(a.1).total_cmp(&d(b.1))
        })?
        .0;
    ((samples[i].z? - z).abs() <= 2.0 * dz).then_some(())?;
    land(samples, i, dz, lift, before)
}

/// The land at the front end of the bar.
fn land_from_front(samples: &[&Sample], dz: f64, lift: f64, before: f64) -> Option<Land> {
    let i = samples
        .iter()
        .position(|s| s.r_mean.is_some_and(|r| r > STEP) && s.flags == 0)?;
    land(samples, i, dz, lift, before)
}

/// The land around sample `i`. Its radius comes from samples without a flag; its ends are where
/// the profile crosses half the height to `before`, the radius around the cut, half a spacing
/// past the last sample below that; without a wall, where the profile leaves the land.
fn land(samples: &[&Sample], i: usize, dz: f64, lift: f64, before: f64) -> Option<Land> {
    let level = samples[i].r_mean?;
    let on = |s: &Sample| s.r_mean.is_some_and(|r| (r - level).abs() <= STEP);
    let near = |a: &Sample, b: &Sample| (a.z.unwrap_or(0.0) - b.z.unwrap_or(0.0)).abs() < 1.5 * dz;
    let mut a = i;
    while a > 0 && on(samples[a - 1]) && near(samples[a - 1], samples[a]) {
        a -= 1;
    }
    let mut b = i;
    while b + 1 < samples.len() && on(samples[b + 1]) && near(samples[b], samples[b + 1]) {
        b += 1;
    }
    let (first, last) = (a, b);
    let height = ((before - level) / 2.0).max(STEP);
    let below = |s: &Sample| {
        s.r_mean
            .is_some_and(|r| r >= level - STEP && r < level + height)
    };
    while a > 0 && below(samples[a - 1]) && near(samples[a - 1], samples[a]) {
        a -= 1;
    }
    while b + 1 < samples.len() && below(samples[b + 1]) && near(samples[b], samples[b + 1]) {
        b += 1;
    }
    let good: Vec<(f64, f64)> = samples[first..=last]
        .iter()
        .filter(|s| s.flags == 0)
        .filter_map(|s| Some((s.r_mean?, s.u95_um?)))
        .collect();
    if good.len() < 5 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = good.len() as f64;
    // neighbouring samples share the calibration's error, so the mean is no better than one
    let u95 = good.iter().map(|g| g.1).fold(0.0, f64::max);
    Some(Land {
        radius: good.iter().map(|g| g.0).sum::<f64>() / n + lift,
        u: u95 / 2000.0,
        front: samples[a].z? + dz / 2.0,
        back: samples[b].z? - dz / 2.0,
        height,
        // a step is known to half a spacing, and so is the first tool's shoulder; both can be
        // off the same way, so the halves are added, not combined as independent
        u_z: dz,
        shoulder: samples
            .get(b + 1)
            .is_some_and(|s| s.r_mean.is_some_and(|r| r > level + STEP)),
    })
}

/// Writes the rounds' programs.
struct Gcode {
    stub: Stub,
    text: String,
    /// The tool in use cuts on the far side.
    far: bool,
    unsure: Zr,
}

impl Gcode {
    fn new(stub: &Stub) -> Self {
        Self {
            stub: stub.clone(),
            text: String::new(),
            far: false,
            unsure: Zr::new(0.0, 0.0),
        }
    }

    fn line(&mut self, s: &str) {
        self.text.push_str(s);
        self.text.push('\n');
    }

    fn retract(&mut self) {
        // out of the work first, then in front of the bar, then to the change position:
        // a tool on the far side must not cross the bar
        self.line("M5");
        let front = self.stub.front;
        let u = self.unsure.z;
        let _ = writeln!(self.text, "G0 Z{:.4}", front + CLEAR + u);
        self.line("G49");
        let c = self.stub.change;
        let _ = writeln!(self.text, "G53 G0 X{:.4}", 2.0 * c.r);
        let _ = writeln!(self.text, "G53 G0 Z{:.4}", c.z);
    }

    fn select(&mut self, t: &SettingTool, diameter: f64) {
        if !self.text.is_empty() {
            self.retract();
        }
        self.far = t.kind.far_side();
        self.unsure = Zr::new(t.unsure_z, t.unsure_x);
        let axial = t.kind.axial();
        let (vc, feed) = if axial {
            (self.stub.vc_drill, self.stub.feed_drill)
        } else {
            (self.stub.vc, self.stub.feed)
        };
        let d = match t.kind {
            SettingKind::Drill { diameter, .. } => diameter,
            _ => diameter,
        };
        let rpm = (1000.0 * vc / (std::f64::consts::PI * d))
            .min(self.stub.max_rpm)
            .floor();
        let _ = writeln!(self.text, "T{} M6", t.number);
        self.line("G43");
        let _ = writeln!(
            self.text,
            "G97 S{rpm:.0} {}",
            if self.far { "M4" } else { "M3" }
        );
        let _ = writeln!(self.text, "G95 F{feed:.3}");
        // in front of the bar, where a tool may cross the axis
        let x = if axial {
            0.0
        } else {
            self.stub.diameter / 2.0 + CLEAR + t.unsure_x
        };
        self.rapid(Some(x), Some(self.stub.front + CLEAR + t.unsure_z));
    }

    fn word(&mut self, code: &str, r: Option<f64>, z: Option<f64>) {
        self.text.push_str(code);
        if let Some(r) = r {
            let d = if self.far { -2.0 * r } else { 2.0 * r };
            let _ = write!(self.text, " X{d:.4}");
        }
        if let Some(z) = z {
            let _ = write!(self.text, " Z{z:.4}");
        }
        self.text.push('\n');
    }

    fn rapid(&mut self, r: Option<f64>, z: Option<f64>) {
        self.word("G0", r, z);
    }

    fn feed(&mut self, r: Option<f64>, z: Option<f64>) {
        self.word("G1", r, z);
    }

    /// Out of the bar, sideways.
    fn away(&mut self) {
        let x = self.stub.diameter / 2.0 + CLEAR + self.unsure.r;
        self.rapid(Some(x), None);
    }

    /// From the front along the bar to a shoulder, and square out of it.
    fn enter(&mut self, t: &SettingTool, m: &Mark) {
        self.rapid(None, Some(m.front + CLEAR + t.unsure_z));
        self.rapid(Some(m.radius), None);
        self.feed(None, Some(m.back));
        self.feed(Some(m.before + t.unsure_x + PASS), None);
        self.away();
    }

    /// Into the bar, a short way along it, and out.
    fn plunge(&mut self, t: &SettingTool, m: &Mark) {
        self.rapid(None, Some(m.front));
        self.rapid(Some(m.before + t.unsure_x + PASS), None);
        self.feed(Some(m.radius), None);
        self.feed(None, Some(m.back));
        self.feed(Some(m.before + t.unsure_x + PASS), None);
        self.away();
    }

    fn drill(&mut self, _t: &SettingTool, m: &Mark) {
        self.feed(None, Some(m.front));
    }

    fn end(mut self, number: usize) -> String {
        self.retract();
        format!(
            "(Tool setting, round {number})\n(Light cuts on a piece of bar; scan it afterwards)\n\
             G21 G18 G90 G7 G40 G54 G49 G64 P0.001\nG53 G0 X{:.4}\nG53 G0 Z{:.4}\n{}M2\n",
            2.0 * self.stub.change.r,
            self.stub.change.z,
            self.text
        )
    }
}

/// The LinuxCNC commands that store offsets (`G10 L1`), with X as a radius.
#[must_use]
pub fn store_commands<'a>(found: impl IntoIterator<Item = &'a ToolReading>) -> String {
    let mut s = String::from("G21 G8\n");
    for r in found {
        let _ = writeln!(
            s,
            "G10 L1 P{} X{:.4} Z{:.4}",
            r.tool, r.offset.r, r.offset.z
        );
    }
    s.push_str("G7\n");
    s
}
