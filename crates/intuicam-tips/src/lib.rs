//! Illustrated tips on the settings (roadmap backlog 12, `docs/plans/setting-tips.md`).
//!
//! A [`Tip`] says in plain words what a setting does; its [`Illustration`] shows the
//! effect, usually two values side by side. Illustrations are computed, never painted:
//! by the planner on a small example part ([`example`]), or by the closed form the
//! setting stands for. They are vector scenes in model coordinates, coloured by
//! [`Role`] rather than by colour, so each front end draws them in its own theme: egui
//! in `intuicam-view::tips`, SVG in [`svg`].
//!
//! The texts and drawings are IntuiCAM's own (clean room, see `CLAUDE.md`).

pub mod example;
mod illustrate;
pub mod svg;

use intuicam_geom::lathe::Zr;

pub use illustrate::{
    cusp_height, cusp_surface, illustrate, Context, ALLOWANCES, BAND_EXAGGERATION, BENDING_FORCE,
    BEND_EXAGGERATION, CUSP_EXAGGERATION, CUSP_LENGTH, GIVEN_BAR, ROUGHNESSES, TOLERANCE_CLASSES,
};

/// The settings that have a tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TipId {
    /// Radial stock roughing leaves for the finishing cut (`PlanOverrides::finish_allowance`).
    FinishingAllowance,
    /// The direction of the roughing passes (`PlanOverrides::roughing`).
    RoughingStrategy,
    /// The surface roughness the finishing feed is chosen for (`Quality::roughness_ra_um`).
    SurfaceRoughness,
    /// The ISO 2768-1 class for dimensions without their own tolerance
    /// (`Quality::general_tolerance`).
    GeneralTolerance,
    /// Which end of the part faces the tailstock (`AnalysisOptions::flip`).
    TurnEndForEnd,
    /// The bar's diameter: the next standard size, or one given
    /// (`StockOptions::diameter`).
    BarDiameter,
    /// Bar already has the finished diameter (cold drawn or ground bar).
    FinishedBar,
    /// The workpiece material.
    Material,
    /// One setup or two (turned end for end, G54 then G55).
    SetupStrategy,
    /// Tailstock centre for slender parts.
    Tailstock,
}

impl TipId {
    /// Every tip, in the order of the app's panels.
    pub const ALL: [Self; 10] = [
        Self::SurfaceRoughness,
        Self::GeneralTolerance,
        Self::TurnEndForEnd,
        Self::BarDiameter,
        Self::FinishedBar,
        Self::Material,
        Self::SetupStrategy,
        Self::Tailstock,
        Self::FinishingAllowance,
        Self::RoughingStrategy,
    ];

    /// The tip's text.
    #[must_use]
    pub fn tip(self) -> &'static Tip {
        match self {
            Self::FinishingAllowance => &FINISHING_ALLOWANCE,
            Self::RoughingStrategy => &ROUGHING_STRATEGY,
            Self::SurfaceRoughness => &SURFACE_ROUGHNESS,
            Self::GeneralTolerance => &GENERAL_TOLERANCE,
            Self::TurnEndForEnd => &TURN_END_FOR_END,
            Self::BarDiameter => &BAR_DIAMETER,
            Self::FinishedBar => &FINISHED_BAR,
            Self::Material => &MATERIAL,
            Self::SetupStrategy => &SETUP_STRATEGY,
            Self::Tailstock => &TAILSTOCK,
        }
    }

    /// A stable name (gallery file names, tests).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::FinishingAllowance => "finishing-allowance",
            Self::RoughingStrategy => "roughing-strategy",
            Self::SurfaceRoughness => "surface-roughness",
            Self::GeneralTolerance => "general-tolerance",
            Self::TurnEndForEnd => "turn-end-for-end",
            Self::BarDiameter => "bar-diameter",
            Self::FinishedBar => "finished-bar",
            Self::Material => "material",
            Self::SetupStrategy => "setup-strategy",
            Self::Tailstock => "tailstock",
        }
    }
}

/// What a tip says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tip {
    /// The setting's name as the panel shows it.
    pub title: &'static str,
    /// The standard and its term, shown small beside the title; empty for none.
    pub standard: &'static str,
    /// One or two plain sentences: what the setting changes, and when to choose more or
    /// less.
    pub summary: &'static str,
    /// The long form (`F1`): trade-offs, the formula, the planner's own choice.
    pub more: &'static str,
}

const FINISHING_ALLOWANCE: Tip = Tip {
    title: "Finishing allowance",
    standard: "",
    summary: "The material roughing leaves on every face for the finishing cut. More \
              allowance gives the finishing tool a steadier chip; less leaves less to cut \
              at the slow finishing feed.",
    more: "Roughing stops this far (radially) from the finished contour, and the \
           finishing pass removes the rest in one cut along the whole contour. Too little \
           and the finishing insert rubs instead of cutting, which spoils the surface; too \
           much and it cuts deeper than its chip breaker suits. Without an override the \
           planner leaves 0.2 mm.",
};

const ROUGHING_STRATEGY: Tip = Tip {
    title: "Roughing strategy",
    standard: "G71 / G72 pattern",
    summary: "The direction the roughing passes run. Longitudinal passes go along the \
              axis and suit shafts; transverse passes go towards the axis and suit discs \
              and flanges.",
    more: "Longitudinal roughing (the pattern of the G71 cycle) takes the material in \
           passes parallel to the spindle, stepping down by the depth of cut. Transverse \
           roughing (the G72 pattern) takes it in passes across the face, stepping \
           towards the chuck. Choose the one whose passes are long: along a long shaft, \
           across a large short flange.",
};

const SURFACE_ROUGHNESS: Tip = Tip {
    title: "Surface roughness Ra",
    standard: "ISO 21920-2",
    summary: "How smooth the turned surfaces must be. The finishing feed is chosen so the \
              tool's nose leaves grooves no rougher than this.",
    more: "A round nose of radius rε moving f per revolution leaves a row of arcs whose \
           peak-to-valley height is Rt = f² / (8·rε) and whose arithmetic mean roughness \
           is Ra ≈ f² / (32·rε). A smaller Ra therefore means a slower finishing feed and \
           a longer cycle. The drawing exaggerates the height.",
};

const GENERAL_TOLERANCE: Tip = Tip {
    title: "General tolerance",
    standard: "ISO 2768-1",
    summary: "How far a size without its own tolerance may lie from the drawing: fine, \
              medium, coarse or very coarse. The planner aims every such size at the \
              middle of its band and checks it against the band.",
    more: "ISO 2768-1 gives each class a band that grows with the size: in the medium \
           class a 30 mm diameter may be 0.2 mm off either way, a 50 mm length 0.3 mm. A \
           size with its own tolerance (an ISO 286 fit such as h6, or limits from the \
           drawing) keeps that instead. Choose the class the drawing names in its title \
           block; medium (ISO 2768-m) is the most common.",
};

const TURN_END_FOR_END: Tip = Tip {
    title: "Turn the part end for end",
    standard: "ISO 841",
    summary: "Which end of the part is machined at the front, towards the tailstock. The \
              other end is held in the chuck and parted off last.",
    more: "The front face lies at Z0 and the part reaches back towards the chuck (ISO 841: \
           Z along the spindle, positive towards the tailstock). Only what the tool can \
           reach from the front, and the outside back to the parting cut, is turned in one \
           setup; put the end with the bore, the thread or the finer surfaces at the front. \
           Chamfers and threads you picked stay on their edges.",
};

const BAR_DIAMETER: Tip = Tip {
    title: "Bar Ø",
    standard: "EN 10060",
    summary: "The diameter of the bar the part is turned from. Without one the planner \
              takes the next standard size that leaves enough to turn away.",
    more: "Round bar comes in the sizes of EN 10060 (…, 30, 32, 35, 36, 40 mm, …). The \
           planner takes the smallest that leaves at least its radial allowance outside the \
           part's largest diameter. Give a size when you have a bar at hand: a larger bar \
           means more roughing passes and a longer cycle, but no other change.",
};

const FINISHED_BAR: Tip = Tip {
    title: "Bar already has the finished diameter",
    standard: "EN 10278",
    summary: "The bar is as large as the part's largest diameter, as cold drawn or ground \
              bar is sold. That surface is left as bought; only what lies inside it is \
              turned.",
    more: "Bright bar (EN 10278) is drawn or ground to a tolerance class h of ISO 286, with \
           a clean, fine surface. When the part's largest diameter may keep that surface \
           and tolerance, buy the bar at that size: there is less to rough away and that \
           diameter needs no finishing pass. Otherwise leave it off, and the planner takes \
           the next standard size of EN 10060 and turns the outside.",
};

const MATERIAL: Tip = Tip {
    title: "Material",
    standard: "ISO 513",
    summary: "What the part is made of. It sets the cutting speed, the feed and how deep \
              each roughing pass may cut, and so the passes and the cycle time.",
    more: "Each material belongs to a group of ISO 513 (P steel, M stainless, K cast iron, \
           N non-ferrous, S heat-resistant, H hardened), shown by its colour. Soft, free \
           cutting materials such as aluminium take a higher speed and deeper cuts than \
           steel; stainless and titanium need slower, lighter ones. The cutting force, and \
           with it the spindle power, comes from the material's specific cutting force \
           (Kienzle kc1.1, mc).",
};

const SETUP_STRATEGY: Tip = Tip {
    title: "Setup strategy",
    standard: "ISO 6983",
    summary: "Whether the part is turned in one setup or in two: parted off, turned end \
              for end and clamped again, with its own work offset (G54, then G55).",
    more: "A shoulder that faces the chuck, such as the back of a collar, cannot be reached \
           well from the front. Auto plans a second setup only for such shoulders. One \
           setup keeps the part in the chuck and turns what the tools can reach from the \
           front, which is quicker and keeps every diameter on one axis. Two setups turn \
           the back from its own front: the part is gripped on a finished diameter, so its \
           two ends can be off-centre by the run-out of the jaws.",
};

const TAILSTOCK: Tip = Tip {
    title: "Tailstock centre for slender parts",
    standard: "ISO 6411",
    summary: "Holds a long, thin part at its front end in a centre, so that it does not \
              bend away from the tool. A centre hole is drilled into the front face first \
              and stays in the part.",
    more: "Work that stands out of the chuck more than about three times its diameter (US \
           Army TC 9-524, p. 7-30) bends under the cutting force and turns thicker at its \
           free end. Held at both ends it bends many times less. The planner drills a \
           centre hole of ISO 6411 form A with a DIN 333 centre drill, and the program \
           stops for you to run the centre in and to back it off. Leave it off when the \
           front face must not keep the hole.",
};

/// What a part of a drawing stands for; each front end gives it its theme colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The raw bar.
    Stock,
    /// The finished part.
    Part,
    /// Material left for a later cut (the finishing allowance).
    Leftover,
    /// Cutting moves.
    Feed,
    /// Rapid moves.
    Rapid,
    /// The finishing pass, set off from the roughing moves.
    Finish,
    /// Dimension lines and labels.
    Ink,
    /// The chuck's jaws.
    Chuck,
}

/// One element of a panel, in model coordinates (`z` along the spindle, `r` radial; ISO
/// 841).
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A filled area: outer rings followed by their holes are not distinguished, every
    /// ring is drawn filled (regions here have none).
    Region {
        /// Closed rings.
        rings: Vec<Vec<Zr>>,
        /// Fill.
        role: Role,
        /// Draw the outline too.
        outline: bool,
    },
    /// A polyline.
    Line {
        /// Points.
        pts: Vec<Zr>,
        /// Stroke.
        role: Role,
        /// Width in points.
        width: f32,
    },
    /// A dimension: an arrow at both ends and a label beside it.
    Dim {
        /// One end.
        a: Zr,
        /// The other end.
        b: Zr,
        /// The value.
        label: String,
    },
}

/// One drawing of an illustration.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    /// Under the drawing: the value it shows.
    pub caption: String,
    /// Model window shown, `z` range.
    pub z: (f64, f64),
    /// Model window shown, `r` range.
    pub r: (f64, f64),
    /// Radial exaggeration (1 for true scale): `r` is drawn this many times larger.
    pub exaggerate: f64,
    /// The elements, back to front.
    pub items: Vec<Item>,
}

/// The drawing of a tip.
#[derive(Debug, Clone, PartialEq)]
pub struct Illustration {
    /// Side by side.
    pub panels: Vec<Panel>,
    /// Legend entries.
    pub legend: Vec<(Role, &'static str)>,
    /// Small print under the drawing: what it is made from.
    pub note: String,
}
