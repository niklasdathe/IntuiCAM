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
//! * **Boring bars and inside threading bars** bore into the front of an *outside* cone. The
//!   wall disappears where the bore meets the cone, so the radius of the cone at the new front
//!   end is the radius of the bore: X. Then the bar faces that front from the inside out: Z. A
//!   threading tooth faces with its flank, whose slope is known.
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
//! or cut of this kind exists yet; the thin edge that a bore leaves on the cone is **unverified**
//! on metal.

use std::fmt::Write as _;

use intuicam_geom::Zr;
use intuicam_tooling::iso::{Hand, HolderSpec};
use intuicam_tooling::{Tool, ToolKind};
use serde::{Deserialize, Serialize};

use crate::scan::{MeasuredProfile, Sample};

/// Length (mm) of a land that is measured.
const LAND: f64 = 3.0;
/// Clearance (mm) of rapids, on top of a tool's own uncertainty.
const CLEAR: f64 = 2.0;
/// Least depth (mm, radial) that counts as a cut: thinner than this a tool may rub.
const LEAST_CUT: f64 = 0.05;
/// Slope of the cone that bars are set on: tan 15°. A sample spacing of 0.05 mm moves its radius
/// by 0.013 mm, below the step at which IntuiSCAN flags samples.
const CONE: f64 = 0.267_949_192_431_122_7;
/// Thickness (mm) of the wall between the hole and the cone's front end.
const WALL: f64 = 0.3;
/// Length (mm) of cone left behind the last bore, for reading it.
const REST: f64 = 2.0;
/// Clearance (mm) of a bar's tip from the bore on its way out.
const LIFT: f64 = 0.2;
/// Depth (mm, along z) of one pass when a bar faces the front.
const FACE: f64 = 0.2;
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
    /// Boring bar.
    Bar {
        /// Corner radius (mm).
        nose_radius: f64,
    },
    /// Outside threading tool.
    Thread,
    /// Inside threading bar with a 60° tooth.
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
    /// The kind of a library tool; `None` for tools that have no test cut yet: inside
    /// grooving tools, and turning tools that cannot cut towards the chuck and leave a square
    /// shoulder there (left-hand or neutral holders, cutting edge angle under 90°).
    #[must_use]
    pub fn of(tool: &Tool) -> Option<Self> {
        let g = tool.geometry().ok()?;
        let nose_radius = g.nose_radius;
        if let ToolKind::Turning { holder, .. } = &tool.kind {
            let right = HolderSpec::parse(holder).ok()?.hand == Hand::Right;
            if !right || g.entering_angle_deg < 90.0 {
                return None;
            }
        }
        Some(match &tool.kind {
            ToolKind::Turning { internal: true, .. } => Self::Bar { nose_radius },
            ToolKind::Turning { .. } => Self::Outside { nose_radius },
            ToolKind::Threading { internal: true, .. } => Self::ThreadBar,
            ToolKind::Threading { .. } => Self::Thread,
            // no routine for a blade that faces the end of the work
            ToolKind::Grooving { internal: true, .. } | ToolKind::FaceGrooving { .. } => {
                return None
            }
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

    /// `true` for tools that work inside: boring and inside threading bars.
    #[must_use]
    pub fn inside(self) -> bool {
        matches!(self, Self::Bar { .. } | Self::ThreadBar)
    }

    /// `true` for tools that come from the front and turn along the bar to a shoulder.
    fn enters(self) -> bool {
        matches!(self, Self::Outside { .. })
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
    /// How far (mm) a bar or drill stands out of its holder. Needed for them, not used for the
    /// others.
    pub reach: Option<f64>,
    /// Smallest bore (mm, diameter) a bar enters. Needed for bars.
    pub min_bore: Option<f64>,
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
            reach: None,
            min_bore: None,
        }
    }

    /// A library tool as it is after presetting by eye: off by up to 0.5 mm, a bar's X by
    /// 0.2 mm because it stands in a bore, and Z of drills by 1 mm (own choices; set
    /// `unsure_x` and `unsure_z` where more is known). Of a bar only the length of its head
    /// counts as standing out. `None` for tools without a test cut ([`SettingKind::of`]).
    #[must_use]
    pub fn of(tool: &Tool, offset: Zr) -> Option<Self> {
        let kind = SettingKind::of(tool)?;
        let (unsure_x, unsure_z) = (
            if kind.inside() { 0.2 } else { 0.5 },
            if kind.axial() { 1.0 } else { 0.5 },
        );
        let mut s = Self::new(tool.number, kind, offset, unsure_x, unsure_z);
        match &tool.kind {
            ToolKind::Turning {
                internal: true,
                min_bore_diameter,
                body,
                ..
            }
            | ToolKind::Threading {
                internal: true,
                min_bore_diameter,
                body,
                ..
            } => {
                s.reach = body.as_ref().map(|b| b.l2);
                s.min_bore = (*min_bore_diameter > 0.0).then_some(*min_bore_diameter);
            }
            ToolKind::Drill {
                flute_length,
                holder,
                ..
            } => {
                s.reach = Some(
                    holder
                        .as_ref()
                        .map_or(*flute_length, |h| h.effective_stickout(*flute_length)),
                );
            }
            ToolKind::CentreDrill { stickout, .. } => s.reach = Some(*stickout),
            _ => {}
        }
        Some(s)
    }

    /// The same tool, standing `mm` out of its holder.
    #[must_use]
    pub fn standing_out(mut self, mm: f64) -> Self {
        self.reach = Some(mm);
        self
    }

    /// The same bar, entering bores from diameter `mm`.
    #[must_use]
    pub fn entering(mut self, mm: f64) -> Self {
        self.min_bore = Some(mm);
        self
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
    /// Diameter (mm) of a hole the bar already has along its axis; bars are set in it when no
    /// drill in the list makes one that they enter.
    pub hole: Option<f64>,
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
    /// A bar or drill without its length.
    #[error("T{0}: how far it stands out of its holder, and the smallest bore a bar enters, have to be known")]
    NoReach(u32),
    /// Bars need a hole.
    #[error("T{tool} needs a hole of at least Ø{need:.1}: add a drill that wide, or use a bar with such a hole")]
    NoHole {
        /// Tool number.
        tool: u32,
        /// Smallest diameter (mm).
        need: f64,
    },
    /// The holder would meet the bar.
    #[error("T{tool} has to stand {need:.1} mm out of its holder here, it has {reach:.1}")]
    TooShortTool {
        /// Tool number.
        tool: u32,
        /// Needed (mm).
        need: f64,
        /// Given (mm).
        reach: f64,
    },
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
    /// Nothing was cut although even the shortest tool would have.
    #[error("T{0}: it never touched the bar: check that it is in its place and not broken")]
    NeverCut(u32),
}

/// How a mark is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// A land or groove on the outside.
    Outside,
    /// The rim a drill left on its nose.
    Rim,
    /// The front end of the cone after a bore: X of a bar.
    Bore,
    /// The front end of the cone after facing it from the inside: Z of a bar.
    Face,
}

/// A cut that a scan will find.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// Tool number.
    pub tool: u32,
    /// What the tool is.
    pub kind: SettingKind,
    /// How it is read.
    pub read: MarkKind,
    /// Commanded radius (mm) of the last pass; the nose's for axial tools.
    pub radius: f64,
    /// Commanded z of the cut's front end (mm); for axial tools of the point.
    pub front: f64,
    /// Commanded z of the cut's back end (mm); for axial tools of the point; for the face of a
    /// bar the last pass.
    pub back: f64,
    /// Radius of the bar before the cut (mm); for bars the cone's at its front end.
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
    /// axial tools, whose X is not found. For bars one sample spacing on the cone is in it.
    pub u_x: Option<f64>,
    /// Largest error (mm) of Z against the first tool, from the reading alone: one sample
    /// spacing of the scan, half for the tool's edge and half for the first tool's shoulder,
    /// one and a half for bars; `None` for the first tool when its Z was taken as the reference.
    pub u_z: Option<f64>,
    /// Width of a blade as cut (mm).
    pub width: Option<f64>,
}

/// What a scan said about a tool.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Its offset was found.
    Set(ToolReading),
    /// X of a bar was found; Z follows with the next round. The offset is to be stored too.
    Half(ToolReading),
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
    /// X of a bar, once found.
    half: Option<ToolReading>,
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
    cone: Option<Cone>,
    /// Scanner z minus work z (mm).
    beam: Option<f64>,
    rounds: usize,
}

/// The drilled front of the bar with its cone, where bars are set.
#[derive(Debug, Clone, Copy)]
struct Cone {
    /// Radius (mm) of the hole at the front, widened by every bore.
    hole: f64,
    /// z (mm) of the front end and the cone's radius there.
    front: f64,
    radius: f64,
    /// z (mm) where the cone ends.
    end: f64,
    /// The drill that makes the hole, unless the bar came with one.
    drill: Option<u32>,
    cut: bool,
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
        let (mut bars, others): (Vec<_>, Vec<_>) =
            others.into_iter().partition(|t| t.kind.inside());
        let (entering, plunging): (Vec<_>, Vec<_>) =
            others.into_iter().partition(|t| t.kind.enters());
        bars.sort_by(|a, b| {
            b.min_bore
                .unwrap_or(0.0)
                .total_cmp(&a.min_bore.unwrap_or(0.0))
        });

        // the prepared bar lies below everything the first tool may cut while it is unknown
        let bar = stub.diameter / 2.0;
        let body = bar - 2.0 * master.unsure_x - LEAST_CUT - PASS / 2.0;
        // noses, entering tools one after the other and plunges all have to fit in it
        let depth: f64 = entering.iter().map(Self::depth).sum();
        let need = axial.last().map_or(0.0, |t| nose(t) / 2.0).max(1.0) + depth + PASS;
        if body < need {
            return Err(SettingError::TooThin(2.0 * (need + bar - body)));
        }

        let slot = |tool: SettingTool, front: f64, back: f64| Slot {
            tool,
            place: Place { front, back },
            half: None,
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
        let cone = Self::plan_cone(&stub, &slots, &bars, shoulder, body)?;
        if let Some(c) = cone {
            z = c.end;
        }
        let start = z;
        // the first entering tool goes furthest back, the next stops short of its shoulder
        let step = |t: &SettingTool| 2.0 * t.unsure_z + 1.0;
        let total: f64 = LAND + entering.iter().map(step).sum::<f64>();
        let mut back = z - total;
        z = back;
        let has_entering = !entering.is_empty();
        for t in entering {
            let s = step(&t);
            let stop = back + t.unsure_z;
            slots.push(slot(t, start, stop));
            back += s;
        }
        if !has_entering {
            z = start;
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
        for t in bars {
            slots.push(slot(t, shoulder, shoulder));
        }
        for s in slots.iter().filter(|s| s.tool.kind.axial()) {
            let t = &s.tool;
            let reach = t.reach.ok_or(SettingError::NoReach(t.number))?;
            let nose = t.kind.nose().unwrap_or(0.0);
            // one drill goes on to make the hole
            let point = match cone {
                Some(c) if c.drill == Some(t.number) => {
                    c.end - 1.0 - t.unsure_z - t.kind.point_to_rim(2.0 * c.hole)
                }
                _ => s.place.front - PASS - 2.0 * t.unsure_z - t.kind.point_to_rim(nose),
            };
            let need = stub.front - point + CLEAR;
            if reach < need {
                return Err(SettingError::TooShortTool {
                    tool: t.number,
                    need,
                    reach,
                });
            }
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
            cone,
            beam,
            rounds: 0,
        })
    }

    /// Radial depth (mm) a tool cuts if it stands out as far as it may: enough for a cut if it
    /// stands back as far as it may.
    fn depth(t: &SettingTool) -> f64 {
        2.0 * t.unsure_x + LEAST_CUT
    }

    /// The hole and cone for the bars, if there are any.
    fn plan_cone(
        stub: &Stub,
        axial: &[Slot],
        bars: &[SettingTool],
        shoulder: f64,
        body: f64,
    ) -> Result<Option<Cone>, SettingError> {
        let Some(widest) = bars.first() else {
            return Ok(None);
        };
        // the tip may stand back by all its uncertainty on the first pass, and lifts off the
        // bore: the bar's other side needs that much more room
        let mut need: f64 = 0.0;
        for t in bars {
            let bore = t.min_bore.ok_or(SettingError::NoReach(t.number))?;
            need = need.max(bore + (2.0 * t.unsure_x + LIFT - t.max_depth).max(0.0));
        }
        let drill = axial
            .iter()
            .filter_map(|s| match s.tool.kind {
                SettingKind::Drill { diameter, .. } if diameter >= need => {
                    Some((diameter, Some(s.tool.number)))
                }
                _ => None,
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((diameter, drill)) = drill.or(stub.hole.filter(|h| *h >= need).map(|h| (h, None)))
        else {
            return Err(SettingError::NoHole {
                tool: widest.number,
                need,
            });
        };
        let hole = diameter / 2.0;
        let radius = hole + WALL;
        // every bar bores and faces its way along the cone
        let mut grow = REST * CONE;
        for t in bars {
            let one = Self::depth(t) + (2.0 * t.unsure_z + 2.0 * FACE) * CONE;
            // the bore goes on past where it meets the cone
            let need = Self::depth(t) / CONE + 1.0 + 2.0 * t.unsure_z + CLEAR;
            let reach = t.reach.ok_or(SettingError::NoReach(t.number))?;
            if reach < need {
                return Err(SettingError::TooShortTool {
                    tool: t.number,
                    need,
                    reach,
                });
            }
            grow += one;
        }
        if radius + grow > body {
            return Err(SettingError::TooThin(
                stub.diameter + 2.0 * (radius + grow - body),
            ));
        }
        Ok(Some(Cone {
            hole,
            front: shoulder,
            radius,
            end: shoulder - grow / CONE,
            drill,
            cut: false,
        }))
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
            let m = Self::mark(&self.slots[0], before);
            out.select(&self.slots[0].tool, 2.0 * m.before);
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
            for s in &self.slots[1..] {
                if s.done.is_some() || s.failed || s.tool.kind.inside() {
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
                out.select(&s.tool, 2.0 * m.before);
                if kind.axial() {
                    out.drill(m.front);
                } else if kind.enters() {
                    out.enter(&s.tool, &m);
                } else {
                    out.plunge(&s.tool, &m);
                }
                marks.push(m);
            }
        }
        if marks.is_empty() {
            // the bars come last: their hole goes through the drills' noses
            marks.push(self.inside(&mut out)?);
        }
        self.rounds += 1;
        Some(Round {
            number: self.rounds,
            program: out.end(self.rounds),
            marks,
            scan: [self.stub.front + CLEAR, self.end - CLEAR],
        })
    }

    /// The mark of a tool that cuts outside. Its last pass cuts even if it stands back as far
    /// as it may; the passes before it keep each cut below its largest depth.
    fn mark(s: &Slot, before: f64) -> Mark {
        let t = &s.tool;
        Mark {
            tool: t.number,
            kind: t.kind,
            read: MarkKind::Outside,
            radius: before - t.unsure_x - LEAST_CUT,
            front: s.place.front,
            back: s.place.back,
            before,
        }
    }

    /// The next cut of the next bar that is not set.
    fn inside(&mut self, out: &mut Gcode) -> Option<Mark> {
        let i = self
            .slots
            .iter()
            .position(|s| s.tool.kind.inside() && s.done.is_none() && !s.failed)?;
        let mut c = self.cone?;
        if !c.cut {
            if let Some(d) = c.drill {
                let d = &self.slots.iter().find(|s| s.tool.number == d)?.tool;
                out.select(d, 2.0 * c.hole);
                out.drill(c.end - 1.0 - d.kind.point_to_rim(2.0 * c.hole));
            }
            let t = &self.slots[0].tool;
            out.select(t, 2.0 * self.body);
            out.cone(t, &c, self.body);
            c.cut = true;
            self.cone = Some(c);
        }
        let s = &self.slots[i];
        let t = &s.tool;
        out.select(t, 2.0 * c.radius);
        let m = if s.half.is_none() {
            let radius = c.radius + t.unsure_x + LEAST_CUT;
            let back = c.front - (radius + t.unsure_x - c.radius) / CONE - 1.0 - t.unsure_z;
            let m = Mark {
                tool: t.number,
                kind: t.kind,
                read: MarkKind::Bore,
                radius,
                front: c.front,
                back,
                before: c.radius,
            };
            out.bore(t, &m, c.hole);
            m
        } else {
            let back = c.front - t.unsure_z - FACE;
            // past the cone's outside at the deepest place this can reach
            // with all of the corner's arc
            let corner = match t.kind {
                SettingKind::Bar { nose_radius } => nose_radius,
                _ => 0.0,
            };
            let over =
                c.radius + (c.front - back + t.unsure_z) * CONE + t.unsure_x + LEAST_CUT + corner;
            let m = Mark {
                tool: t.number,
                kind: t.kind,
                read: MarkKind::Face,
                radius: over,
                front: c.front,
                back,
                before: c.radius,
            };
            out.face(t, &m, c.hole);
            m
        };
        Some(m)
    }

    fn drill_mark(s: &Slot) -> Mark {
        let nose = s.tool.kind.nose().unwrap_or(0.0);
        let point = s.place.front - PASS - s.tool.unsure_z - s.tool.kind.point_to_rim(nose);
        Mark {
            tool: s.tool.number,
            kind: s.tool.kind,
            read: MarkKind::Rim,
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
            if matches!(m.read, MarkKind::Bore | MarkKind::Face) {
                let end = cone_from_front(&samples, dz, lift);
                out.push(self.settle_inside(i, m, end));
                continue;
            }
            let land = match self.beam {
                Some(shift) if m.read == MarkKind::Outside => {
                    // a place that every possible position of the cut covers
                    let at = match m.kind {
                        SettingKind::Outside { .. } => m.back + unsure_z + LAND / 2.0,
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
            if matches!(m.read, MarkKind::Bore | MarkKind::Face) {
                let end = readings.iter().find(|h| h.tool == m.tool).and_then(|h| {
                    let z = match m.read {
                        // the bore itself is measured; it meets the cone there
                        MarkKind::Bore => {
                            let c = self.cone?;
                            c.front - (h.diameter / 2.0 - c.radius) / CONE
                        }
                        _ => self.end + h.front?,
                    };
                    let c = self.cone?;
                    Some(ConeEnd {
                        z,
                        radius: if m.read == MarkKind::Bore {
                            h.diameter / 2.0
                        } else {
                            c.radius + (c.front - z) * CONE
                        },
                        u: h.u_diameter / 2.0,
                        u_z: h.u_distance,
                    })
                });
                out.push(self.settle_inside(i, m, end));
                continue;
            }
            let first = i == 0;
            let land = readings.iter().find(|h| h.tool == m.tool).and_then(|h| {
                let (front, back) = match m.kind {
                    _ if first => (m.front, m.back),
                    k if k.axial() => {
                        let f = self.end + h.front?;
                        (f, f)
                    }
                    SettingKind::Thread => (self.end + h.front?, self.end + h.back?),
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
                    self.front_radius = m.radius - r.change.r;
                }
                s.done = Some(*r);
                s.tool.offset = r.offset;
                // what is left is the uncertainty of the reading and what bends
                s.tool.unsure_x = LEFT.r.min(s.tool.unsure_x);
                s.tool.unsure_z = LEFT.z.min(s.tool.unsure_z);
            }
            Outcome::Refused(_) => s.failed = true,
            Outcome::Half(_) => {}
        }
        o
    }

    /// Judges the cone's front end after a bar's cut and keeps what follows from it.
    fn settle_inside(&mut self, i: usize, m: &Mark, end: Option<ConeEnd>) -> Outcome {
        let o = self.judge_inside(i, m, end);
        let s = &mut self.slots[i];
        match &o {
            Outcome::Half(r) => {
                s.half = Some(*r);
                s.tool.offset = r.offset;
                s.tool.unsure_x = LEFT.r.min(s.tool.unsure_x);
            }
            Outcome::Set(r) => {
                s.done = Some(*r);
                s.tool.offset = r.offset;
            }
            Outcome::Refused(_) => s.failed = true,
        }
        o
    }

    fn judge_inside(&mut self, i: usize, m: &Mark, end: Option<ConeEnd>) -> Outcome {
        let t = self.slots[i].tool.clone();
        let refuse = Outcome::Refused;
        let (Some(end), Some(c)) = (end, self.cone) else {
            return refuse(ReadingError::NotSeen(t.number));
        };
        let front = end.z - self.beam.unwrap_or(0.0);
        let too_far = |off: f64, unsure: f64| {
            refuse(ReadingError::TooFar {
                tool: t.number,
                off: off.abs(),
                unsure,
            })
        };
        if front > c.front - FACE / 2.0 {
            return refuse(ReadingError::NeverCut(t.number));
        }
        // the cut is there whether the reading is believed or not
        let old = c;
        if let Some(c) = &mut self.cone {
            c.front = front;
            c.radius = end.radius;
        }
        if m.read == MarkKind::Bore {
            let dx = m.radius - end.radius;
            if let Some(c) = &mut self.cone {
                c.hole = end.radius;
            }
            if dx.abs() > t.unsure_x + SLACK {
                return too_far(dx, t.unsure_x);
            }
            return Outcome::Half(ToolReading {
                tool: t.number,
                offset: Zr::new(t.offset.z, t.offset.r + dx),
                change: Zr::new(0.0, dx),
                u_x: Some(end.u),
                u_z: None,
                width: None,
            });
        }
        // a tooth faces with its flank: at the cone's outside it stands back from the tooth's
        // middle by tan 30° of what the tip is past it
        let back = if m.kind == SettingKind::ThreadBar {
            (m.radius - end.radius) * 30f64.to_radians().tan()
        } else {
            0.0
        };
        let off = m.back - (front + back);
        if off.abs() > t.unsure_z + SLACK + end.u_z {
            self.cone = Some(old);
            return too_far(off, t.unsure_z);
        }
        let x = self.slots[i].half;
        Outcome::Set(ToolReading {
            tool: t.number,
            offset: t.offset + Zr::new(off, 0.0),
            change: Zr::new(off, x.map_or(0.0, |x| x.change.r)),
            u_x: x.and_then(|x| x.u_x),
            u_z: Some(end.u_z),
            width: None,
        })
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
            return refuse(ReadingError::NeverCut(t.number));
        }
        let dx = m.radius - land.radius;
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
            SettingKind::Thread => {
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

/// The front end of the cone.
#[derive(Debug, Clone, Copy)]
struct ConeEnd {
    z: f64,
    /// The cone's radius there.
    radius: f64,
    /// Expanded uncertainty (k = 2) of the radius (mm).
    u: f64,
    /// Largest error (mm) of z against the first tool's shoulder.
    u_z: f64,
}

/// Reads the cone's front end: a straight line through the good samples behind it, taken to where
/// the profile begins.
fn cone_from_front(samples: &[&Sample], dz: f64, lift: f64) -> Option<ConeEnd> {
    let any = samples
        .iter()
        .position(|s| s.r_mean.is_some_and(|r| r > STEP))?;
    // the first sample may see the end in part of its spot only: like every wall the end counts
    // at half its height
    let half = samples.get(any + 2)?.r_mean? / 2.0;
    let first = samples
        .iter()
        .position(|s| s.r_mean.is_some_and(|r| r > half))?;
    let z0 = samples[first].z? + dz / 2.0;
    let good: Vec<(f64, f64, f64)> = samples[first..]
        .iter()
        .take_while(|s| s.z.is_some_and(|z| z0 - z < REST * 0.75))
        .filter(|s| s.flags == 0)
        .filter_map(|s| Some((s.z? - z0, s.r_mean?, s.u95_um?)))
        .collect();
    if good.len() < 5 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = good.len() as f64;
    let (mz, mr) = (
        good.iter().map(|g| g.0).sum::<f64>() / n,
        good.iter().map(|g| g.1).sum::<f64>() / n,
    );
    let szz: f64 = good.iter().map(|g| (g.0 - mz).powi(2)).sum();
    let slope = good.iter().map(|g| (g.0 - mz) * (g.1 - mr)).sum::<f64>() / szz;
    // it has to be the cone, and straight
    if (slope + CONE).abs() > 0.1 * CONE
        || good
            .iter()
            .any(|g| (mr + slope * (g.0 - mz) - g.1).abs() > STEP)
    {
        return None;
    }
    let u95 = good.iter().map(|g| g.2).fold(0.0, f64::max);
    Some(ConeEnd {
        z: z0,
        radius: mr - slope * mz + lift,
        // a sample at the free end may already count when little of it is on the bar, so the end
        // is known to one spacing, which the slope turns into radius; in z half of one for the
        // first tool's shoulder comes on top
        u: u95 / 2000.0 + dz * CONE,
        u_z: 1.5 * dz,
    })
}

/// Writes the rounds' programs.
struct Gcode {
    stub: Stub,
    text: String,
    unsure: Zr,
}

impl Gcode {
    fn new(stub: &Stub) -> Self {
        Self {
            stub: stub.clone(),
            text: String::new(),
            unsure: Zr::new(0.0, 0.0),
        }
    }

    fn line(&mut self, s: &str) {
        self.text.push_str(s);
        self.text.push('\n');
    }

    fn retract(&mut self) {
        // in front of the bar first, then to the change position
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
        let _ = writeln!(self.text, "G97 S{rpm:.0} M3");
        let _ = writeln!(self.text, "G95 F{feed:.3}");
        // in front of the bar
        let x = if axial {
            0.0
        } else if t.kind.inside() {
            diameter / 2.0
        } else {
            self.stub.diameter / 2.0 + CLEAR + t.unsure_x
        };
        self.rapid(Some(x), Some(self.stub.front + CLEAR + t.unsure_z));
    }

    fn word(&mut self, code: &str, r: Option<f64>, z: Option<f64>) {
        self.text.push_str(code);
        if let Some(r) = r {
            let _ = write!(self.text, " X{:.4}", 2.0 * r);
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

    /// Radii of the passes from `before` to `last`, none deeper than the tool may cut if it
    /// stands `unsure_x` further than its offset says.
    fn passes(t: &SettingTool, before: f64, last: f64) -> Vec<f64> {
        // towards the axis outside, away from it in a bore
        let way = (last - before).signum();
        let first = before - way * (t.unsure_x - t.max_depth);
        let mut out = Vec::new();
        let mut r = first;
        while (last - r) * way > 1e-9 {
            out.push(r);
            r += way * t.max_depth;
        }
        out.push(last);
        out
    }

    /// From the front along the bar to a shoulder, and square out of it.
    fn enter(&mut self, t: &SettingTool, m: &Mark) {
        let front = m.front + CLEAR + t.unsure_z;
        for r in Self::passes(t, m.before, m.radius) {
            self.rapid(None, Some(front));
            self.rapid(Some(r), None);
            self.feed(None, Some(m.back));
            self.feed(Some(m.before + t.unsure_x + PASS), None);
        }
        self.away();
    }

    /// Into the bar, a short way along it, and out.
    fn plunge(&mut self, t: &SettingTool, m: &Mark) {
        let out = m.before + t.unsure_x + PASS;
        for r in Self::passes(t, m.before, m.radius) {
            self.rapid(None, Some(m.front));
            self.rapid(Some(out), None);
            self.feed(Some(r), None);
            self.feed(None, Some(m.back));
            self.feed(Some(out), None);
        }
        self.away();
    }

    fn drill(&mut self, point: f64) {
        self.feed(None, Some(point));
    }

    /// The outside cone at the front of the drilled bar.
    fn cone(&mut self, t: &SettingTool, c: &Cone, body: f64) {
        let front = c.front + CLEAR;
        // the corner touches the cone beside the programmed tip and would leave it thicker by
        // r·(sin 15° + cos 15° − 1) / cos 15°
        let corner = match t.kind {
            SettingKind::Outside { nose_radius } => {
                let a = CONE.atan();
                nose_radius * (a.sin() + a.cos() - 1.0) / a.cos()
            }
            _ => 0.0,
        };
        let at = |z: f64| c.radius - corner + (c.front - z) * CONE;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = ((body - c.radius) / PASS).ceil().max(1.0) as usize;
        for i in (0..n).rev() {
            #[allow(clippy::cast_precision_loss)]
            let off = i as f64 * PASS;
            self.rapid(None, Some(front));
            self.rapid(Some(at(front) + off), None);
            self.feed(Some(at(c.end) + off), Some(c.end));
            self.feed(Some(body.max(at(c.end) + off) + PASS), None);
        }
        self.away();
    }

    /// Passes along the hole, wider each time.
    fn bore(&mut self, t: &SettingTool, m: &Mark, hole: f64) {
        let front = m.front + CLEAR + t.unsure_z;
        for r in Self::passes(t, hole, m.radius) {
            self.rapid(Some(r), None);
            self.feed(None, Some(m.back));
            self.feed(Some(r - LIFT), None);
            self.rapid(None, Some(front));
        }
    }

    /// Passes across the front end from the hole outwards, further back each time.
    fn face(&mut self, t: &SettingTool, m: &Mark, hole: f64) {
        let front = m.front + CLEAR + t.unsure_z;
        let inside = hole - LIFT - t.unsure_x;
        let mut z = m.front + t.unsure_z - FACE;
        loop {
            z = z.max(m.back);
            self.rapid(Some(inside), None);
            self.feed(None, Some(z));
            self.feed(Some(m.radius), None);
            self.rapid(None, Some(front));
            if z <= m.back {
                break;
            }
            z -= FACE;
        }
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
