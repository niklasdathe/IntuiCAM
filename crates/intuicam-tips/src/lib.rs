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
    cusp_height, cusp_surface, illustrate, Context, ALLOWANCES, CUSP_EXAGGERATION, CUSP_LENGTH,
    ROUGHNESSES,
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
}

impl TipId {
    /// Every tip, in the order of the app's panels.
    pub const ALL: [Self; 3] = [
        Self::SurfaceRoughness,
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
        }
    }

    /// A stable name (gallery file names, tests).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Self::FinishingAllowance => "finishing-allowance",
            Self::RoughingStrategy => "roughing-strategy",
            Self::SurfaceRoughness => "surface-roughness",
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
