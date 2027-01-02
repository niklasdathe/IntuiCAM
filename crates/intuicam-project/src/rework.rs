//! Changing a part that exists: edits of its scanned features, planned as the difference
//! between the part as it is and as it is wanted (#411).
//!
//! The stock is the scanned part's envelope ([`ScannedPart::envelope`]), run-out and
//! uncertainty included. The wanted part is the same envelope with the edited stretches
//! turned down, so whatever the plan removes is an edit, and touching any other surface
//! shows up as a gouge in the simulation. Everywhere else the planner is given a contour
//! [`AIR`] above the old surface, and its passes are kept only where they cut
//! ([`SetupPlanOptions::rework`]).
//!
//! What the scanner cannot see a person states: how the part is held ([`Clamping`]) and
//! whether it is hollow ([`Inside`]).
//!
//! An edit that needs material the part does not have is refused: turning only removes.

use geo::Area;
use intuicam_analysis::edges::SHARP_ANGLE_DEG;
use intuicam_analysis::{
    recognize_features, surfaces_of_outline, FeatureKind, StockSpec, TurnProfile,
};
use intuicam_cam::config::polygon;
use intuicam_cam::grid::GridOps;
use intuicam_cam::multi_setup::pappus_volume_mm3;
use intuicam_cam::thread::place;
use intuicam_cam::{
    plan_setup, Finding, FitRequest, Plan, PlanRequest, SetupPlanOptions, Severity, ThreadRequest,
};
use intuicam_geom::Zr;
use intuicam_nc::CheckReport;
use intuicam_post::{PostOptions, Program};
use intuicam_tooling::thread::MetricThread;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

use crate::hollow::{self, Inside, Wall};
use crate::scan_part::{Level, ScannedFeature, ScannedPart};
use crate::{handoff, post_checked, JobError, Settings};

/// How far (mm) the planned contour keeps off surfaces that stay. Regression value.
const AIR: f64 = 0.3;
/// How far (mm) a new surface ends in front of or behind a shoulder that stays: the
/// scan gives shoulder positions without an uncertainty. Regression value.
const SHOULDER_GAP: f64 = 0.1;
/// Share of a chamfer that may still stand when it counts as cut. Regression value.
const UNCUT_SHARE: f64 = 0.1;
/// Thickness (mm) that may stand on it in any case. Regression value.
const UNCUT_SKIN: f64 = 2e-3;
/// Narrowest stretch (mm) that is planned.
const MIN_WIDTH: f64 = 1e-6;

/// One change to a scanned part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum Edit {
    /// Turn a diameter smaller, or a groove deeper.
    Diameter {
        /// Index into [`ScannedPart::features`].
        feature: usize,
        /// The new diameter (mm).
        diameter: f64,
    },
    /// Turn a diameter to the middle of a tolerance zone (ISO 286).
    Fit {
        /// Index into [`ScannedPart::features`].
        feature: usize,
        /// The class, such as `Ø19 h6`.
        fit: FitRequest,
    },
    /// Turn a diameter to the crest of an outside metric thread and cut the thread
    /// (ISO 68-1, ISO 965-1). It starts on a 45° chamfer down to the root, unless another
    /// chamfer or radius is asked for on that edge.
    Thread {
        /// Index into [`ScannedPart::features`].
        feature: usize,
        /// The thread, such as `M20x1.5-6g`.
        thread: MetricThread,
        /// Its usable length from the front end (mm); `None`: as far as the insert gets.
        length: Option<f64>,
    },
    /// Cut a new groove into a diameter.
    Groove {
        /// Front wall (mm).
        z_front: f64,
        /// Back wall (mm).
        z_back: f64,
        /// Diameter of its floor (mm).
        diameter: f64,
    },
    /// Cut a 45° chamfer (`1 × 45°`, ISO 129-1) on an edge of a diameter, the size it has
    /// after the other edits.
    Chamfer {
        /// Index into [`ScannedPart::features`].
        feature: usize,
        /// Width along z and height in radius (mm).
        width: f64,
        /// Which of its two edges.
        end: End,
    },
    /// Round an edge of a diameter with a quarter circle (`R1`, ISO 129-1), the size it has
    /// after the other edits.
    Round {
        /// Index into [`ScannedPart::features`].
        feature: usize,
        /// Its radius (mm).
        radius: f64,
        /// Which of its two edges.
        end: End,
    },
    /// Leave a fillet where a diameter turned smaller meets the shoulder behind it. Turning
    /// adds nothing, so it has to fit into what the other edits would take away there.
    Fillet {
        /// Index into [`ScannedPart::features`]: the diameter in front of the shoulder.
        feature: usize,
        /// Its radius (mm).
        radius: f64,
    },
    /// Move the shoulder at the front end of a diameter towards the chuck, square to the
    /// spindle, down to the surface in front of it. A small depth cleans the face and takes
    /// away the step a smaller diameter in front of it leaves (#495).
    Shoulder {
        /// Index into [`ScannedPart::features`]: the larger diameter, behind the shoulder.
        feature: usize,
        /// How far (mm).
        depth: f64,
    },
    /// Face the front end down to the spindle axis, which shortens the part. The program's
    /// zero moves to the new face ([`Rework::faced`]); every other edit keeps counting from
    /// the scanned one.
    Face {
        /// How much comes off (mm).
        depth: f64,
    },
}

/// An end of a surface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// The one away from the chuck.
    #[default]
    Front,
    /// The one towards the chuck.
    Back,
}

impl End {
    /// 1 at the front, −1 at the back: the direction out of the surface along z.
    fn sign(self) -> f64 {
        match self {
            Self::Front => 1.0,
            Self::Back => -1.0,
        }
    }

    /// The end of `f` this is.
    fn of(self, f: &ScannedFeature) -> f64 {
        match self {
            Self::Front => f.z_front,
            Self::Back => f.z_back,
        }
    }
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Front => "front",
            Self::Back => "back",
        })
    }
}

/// How the part is held.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Clamping {
    /// Face of the jaws (mm, negative).
    pub chuck_face_z: f64,
    /// Length of the part inside the jaws (mm).
    pub gripped_mm: f64,
}

/// Why the part cannot be changed as asked.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ReworkError {
    /// Nothing to do.
    #[error("no edits")]
    NoEdits,
    /// The part has no such feature.
    #[error("the scanned part has no feature {0}")]
    NoFeature(usize),
    /// Not something a diameter can be set on.
    #[error("{0} cannot be given another diameter: only diameters and grooves can")]
    NotADiameter(String),
    /// Estimated only.
    #[error("{0} was not measured, only estimated, so it cannot be edited")]
    NotMeasured(String),
    /// Bigger than what is there.
    #[error(
        "{what} cannot become Ø{asked:.3}: turning only removes material, and a surface true \
         to the spindle needs Ø{largest:.3} or less (it measures Ø{measured:.3} and runs out by \
         {runout_um:.0} µm)"
    )]
    TooLarge {
        /// The feature.
        what: String,
        /// The diameter asked for (mm).
        asked: f64,
        /// The largest that cleans up (mm).
        largest: f64,
        /// The measured one (mm).
        measured: f64,
        /// Run-out (µm).
        runout_um: f64,
    },
    /// A size that is no size.
    #[error("{0} is not a usable size")]
    Size(String),
    /// No edge there to break.
    #[error("{0} has no {1} edge: the part goes on or rises beyond it")]
    NoEdge(String, End),
    /// Bigger than the edge.
    #[error(
        "a chamfer or radius of {asked:.2} mm does not fit on the {end} edge of {what}: {largest:.2} mm is \
         the largest there"
    )]
    ChamferTooLarge {
        /// The feature.
        what: String,
        /// Which edge.
        end: End,
        /// Asked for (mm).
        asked: f64,
        /// What the step beside it and the length of the surface allow (mm).
        largest: f64,
    },
    /// The part already has it.
    #[error("the {1} edge of {0} already has a chamfer or radius this large")]
    ChamferThere(String, End),
    /// No tool of the set gets to it.
    #[error(
        "no turning tool of the set reaches the chamfer or radius at z {0:.2}: its insert or holder would \
         touch the part"
    )]
    ChamferNotCut(f64),
    /// The shoulder cannot be moved.
    #[error("the shoulder in front of {0} cannot be moved: {1}")]
    Shoulder(String, String),
    /// The fillet cannot be left there.
    #[error("no fillet can be left behind {0}: {1}")]
    Fillet(String, String),
    /// The thread cannot be cut there.
    #[error("the thread cannot be cut on {0}: {1}")]
    Thread(String, String),
    /// The front face cannot be cut like this.
    #[error("the front face cannot be cut: {0}")]
    Face(String),
    /// What was said about the inside is not possible.
    #[error("the inside of the part: {0}")]
    Inside(String),
    /// The cut would open the bore.
    #[error(
        "the edit at z {z_front:.2}…{z_back:.2} down to Ø{diameter:.2} cuts into the bore {bore}"
    )]
    IntoBore {
        /// Front end (mm).
        z_front: f64,
        /// Back end (mm).
        z_back: f64,
        /// Smallest diameter of the cut (mm).
        diameter: f64,
        /// The bore as stated.
        bore: String,
    },
    /// Flats, a hexagon, a keyway.
    #[error(
        "the part is not round at z {z_front:.2}…{z_back:.2} (Ø{d_min:.2} to Ø{d_max:.2} over one \
         turn): a flat, a hexagon or a keyway is not changed by turning"
    )]
    NotRound {
        /// Front end (mm).
        z_front: f64,
        /// Back end (mm).
        z_back: f64,
        /// Smallest diameter seen (mm).
        d_min: f64,
        /// Largest (mm).
        d_max: f64,
    },
    /// Not on one diameter.
    #[error("the groove at z {0:.2}…{1:.2} does not lie on one measured diameter")]
    GrooveOffPart(f64, f64),
    /// Where the jaws are.
    #[error(
        "the edit at z {z_front:.2}…{z_back:.2} reaches into the chuck: tools have to stay in \
         front of z {limit:.2}"
    )]
    InChuck {
        /// Front end (mm).
        z_front: f64,
        /// Back end (mm).
        z_back: f64,
        /// Furthest back a tool may go (mm).
        limit: f64,
    },
    /// Where the scan is blind.
    #[error("the scan says nothing about z {0:.2}…{1:.2}, so nothing is cut there")]
    Unknown(f64, f64),
    /// The jaws cannot be there.
    #[error("the clamping is not usable: {0}")]
    Clamping(String),
    /// No tool of the set can make any of it.
    #[error("no tool of the set can cut this: {0}")]
    NothingCut(String),
    /// The planner or the release gate.
    #[error(transparent)]
    Job(#[from] JobError),
}

/// A stretch to turn down, to a cylinder or a cone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Window {
    z_front: f64,
    z_back: f64,
    r_front: f64,
    r_back: f64,
    /// Cut with a blade.
    groove: bool,
    /// Ends [`SHOULDER_GAP`] in front of a shoulder.
    ridge: bool,
    /// The feature it gives another diameter.
    of: Option<usize>,
    /// A piece of a fillet, which runs into the surfaces beside it.
    fillet: bool,
}

impl Window {
    fn cylinder(z_front: f64, z_back: f64, r: f64, groove: bool) -> Self {
        Self {
            z_front,
            z_back,
            r_front: r,
            r_back: r,
            groove,
            ridge: false,
            of: None,
            fillet: false,
        }
    }

    fn cone(z_front: f64, z_back: f64, r_front: f64, r_back: f64) -> Self {
        Self {
            z_front,
            z_back,
            r_front,
            r_back,
            groove: false,
            ridge: false,
            of: None,
            fillet: false,
        }
    }

    /// z of the edge a chamfer is on: where it is lowest.
    fn edge(&self) -> f64 {
        if self.r_front < self.r_back {
            self.z_front
        } else {
            self.z_back
        }
    }

    /// Whether most of what stood over this chamfer is gone from `left`: the triangle
    /// between it and its corner.
    fn is_cut(&self, left: &geo::MultiPolygon<f64>) -> bool {
        let (front, back) = (
            Zr::new(self.z_front, self.r_front),
            Zr::new(self.z_back, self.r_back),
        );
        let corner = if front.r < back.r {
            Zr::new(front.z, back.r)
        } else {
            Zr::new(back.z, front.r)
        };
        let over = geo::MultiPolygon(vec![polygon(&[back, front, corner])]);
        let stands = over.intersection(left).unsigned_area();
        // the first pieces of a radius lie too flat for a share to say anything
        let skin = UNCUT_SKIN * front.distance(back);
        stands < (UNCUT_SHARE * over.unsigned_area()).max(skin)
    }

    /// Whether no more than a sliver of `left` stands in this groove up to `top`.
    fn is_empty_in(&self, left: &geo::MultiPolygon<f64>, top: f64) -> bool {
        let r = self.r_front.max(self.r_back);
        let ring = [
            Zr::new(self.z_back, r),
            Zr::new(self.z_front, r),
            Zr::new(self.z_front, top),
            Zr::new(self.z_back, top),
        ];
        let stands = geo::MultiPolygon(vec![polygon(&ring)])
            .intersection(left)
            .unsigned_area();
        // the corners the blade's radii leave
        stands < UNCUT_SHARE * (self.z_front - self.z_back) * (top - r).min(1.0)
    }

    /// What of it lies behind `z`.
    fn behind(&self, z: f64) -> Option<Self> {
        let z_front = self.z_front.min(z);
        (z_front - self.z_back > MIN_WIDTH).then(|| Self {
            z_front,
            r_front: self.at(z_front),
            ..*self
        })
    }

    /// It `by` further from the chuck.
    fn moved(&self, by: f64) -> Self {
        Self {
            z_front: self.z_front + by,
            z_back: self.z_back + by,
            ..*self
        }
    }

    fn covers(&self, z: f64) -> bool {
        z < self.z_front && z > self.z_back
    }

    /// Its radius at `z`, its line going on past its ends.
    fn at(&self, z: f64) -> f64 {
        let t = (self.z_front - z) / (self.z_front - self.z_back);
        self.r_front + t * (self.r_back - self.r_front)
    }

    fn slope(&self) -> f64 {
        (self.r_back - self.r_front) / (self.z_front - self.z_back)
    }
}

/// A stretch of a contour, cylinder or cone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    z_front: f64,
    z_back: f64,
    r_front: f64,
    r_back: f64,
    /// Whether an edit makes it.
    edited: bool,
}

impl Piece {
    /// What of it lies behind `z`.
    fn behind(&self, z: f64) -> Option<Self> {
        let line = Window::cone(self.z_front, self.z_back, self.r_front, self.r_back);
        line.behind(z).map(|w| Self {
            z_front: w.z_front,
            r_front: w.r_front,
            ..*self
        })
    }

    /// It `by` further from the chuck.
    fn moved(&self, by: f64) -> Self {
        Self {
            z_front: self.z_front + by,
            z_back: self.z_back + by,
            ..*self
        }
    }
}

impl From<&Level> for Piece {
    fn from(l: &Level) -> Self {
        Self {
            z_front: l.z_front,
            z_back: l.z_back,
            r_front: l.r,
            r_back: l.r,
            edited: false,
        }
    }
}

/// A planned change.
#[derive(Debug, Clone, PartialEq)]
pub struct Rework {
    /// The plan: its stock is the scanned part, its part the wanted one. Its zero is the new
    /// front face, [`Rework::faced`] behind the scanned one.
    pub plan: Plan,
    /// What comes off the front face (mm): z in the plan is z in the scan plus this. The
    /// other fields and the findings' z count from the scanned face.
    pub faced: f64,
    /// The wanted outside contour, front to back.
    pub contour: Vec<Zr>,
    /// Material the edits ask to remove (mm³, Pappus), from the envelope.
    pub removed_mm3: f64,
    /// What the program's header says the part is.
    pub blank: String,
    /// What was stated about its inside.
    pub inside: Inside,
    /// The thinnest wall the edits leave over a bore; `None` in a solid part.
    pub wall: Option<Wall>,
}

/// Plans `edits` of `part`, held as `clamping` and hollow as `inside` says, with the job's
/// material, machine, tools and quality. New edges are broken as [`Settings::edges`] asks
/// (ISO 13715), where a tool of the set gets to them.
///
/// # Errors
///
/// [`ReworkError`] when an edit asks for something turning this part cannot give, and the
/// planner's own errors.
pub fn plan(
    settings: &Settings,
    part: &ScannedPart,
    clamping: Clamping,
    inside: &Inside,
    edits: &[Edit],
) -> Result<Rework, ReworkError> {
    plan_but(settings, part, clamping, inside, edits, &[])
}

/// [`plan`] without breaking the edges at the z of `sharp`, which no tool reached.
fn plan_but(
    settings: &Settings,
    part: &ScannedPart,
    clamping: Clamping,
    inside: &Inside,
    edits: &[Edit],
    sharp: &[f64],
) -> Result<Rework, ReworkError> {
    let Clamping {
        chuck_face_z,
        gripped_mm,
    } = clamping;
    if !(chuck_face_z.is_finite() && chuck_face_z < 0.0) {
        return Err(ReworkError::Clamping(format!(
            "the jaws' face at z {chuck_face_z} is not behind the front face"
        )));
    }
    if !(gripped_mm.is_finite() && gripped_mm > 0.0) {
        return Err(ReworkError::Clamping(format!(
            "{gripped_mm} mm in the jaws hold nothing"
        )));
    }
    let limit = chuck_face_z + settings.machine.chuck.jaw_clearance.max(0.0);
    let faced = faced(part, limit, edits)?;
    let asked = windows(part, limit, edits, faced)?;
    let breaks = if settings.edges.deburr {
        edge_breaks(part, limit, &asked, faced, settings.edges.break_size, sharp)
    } else {
        Vec::new()
    };
    let windows: Vec<Window> = asked
        .iter()
        .chain(&breaks)
        .filter_map(|w| w.behind(-faced))
        .collect();

    let stock_back = chuck_face_z - gripped_mm;
    let mut stock = part.envelope.clone();
    if let Some(last) = stock.last_mut() {
        last.z_back = last.z_back.min(stock_back);
    }
    let stock: Vec<Piece> = stock.iter().map(Piece::from).collect();
    let solid_stock = section(&steps(&stock), stock_back);
    let rings = vec![inside
        .opened(&solid_stock, stock_back)
        .map_err(ReworkError::Inside)?];
    let mut walls = Vec::new();
    // a thread leaves the wall over the bore its root leaves
    let roots = windows.iter().flat_map(|w| {
        threads(edits)
            .filter(|(f, _)| w.of == Some(*f))
            .map(|(_, t)| Window {
                r_front: t.thread.cut_diameters().1 / 2.0,
                r_back: t.thread.cut_diameters().1 / 2.0,
                ..*w
            })
    });
    for w in windows.iter().copied().chain(roots) {
        let (front, back) = (Zr::new(w.z_front, w.r_front), Zr::new(w.z_back, w.r_back));
        let Some(wall) = inside.wall(front, back, stock_back) else {
            continue;
        };
        if wall.is_open() {
            return Err(ReworkError::IntoBore {
                z_front: w.z_front,
                z_back: w.z_back,
                diameter: 2.0 * w.r_front.min(w.r_back),
                bore: wall.bore.to_string(),
            });
        }
        walls.push((wall, w.groove));
    }
    let contour = behind(&wanted_contour(part, &windows), -faced);

    // from here on z counts from the new front face
    let chuck_face_z = chuck_face_z + faced;
    let stock_back = stock_back + faced;
    let moved = |z: f64| z + faced;
    let rings: Vec<Vec<Zr>> = rings
        .into_iter()
        .map(|ring| ring.iter().map(|p| Zr::new(moved(p.z), p.r)).collect())
        .collect();
    let solid_stock: Vec<Zr> = solid_stock
        .iter()
        .map(|p| Zr::new(moved(p.z), p.r))
        .collect();
    let stock: Vec<Piece> = stock.iter().map(|p| p.moved(faced)).collect();
    let windows: Vec<Window> = windows.iter().map(|w| w.moved(faced)).collect();
    let wanted: Vec<Piece> = lowered(&stock, &windows)
        .iter()
        .filter_map(|p| p.behind(0.0))
        .collect();
    let ways_in: Vec<(f64, f64)> = threads(edits)
        .filter_map(|(f, t)| {
            let own = windows.iter().find(|w| w.of == Some(f))?;
            Some((own.z_front, t.thread.cut_diameters().1 / 2.0))
        })
        .collect();
    let target = cones_in_air(&in_air(&wanted, chuck_face_z, &ways_in), &stock, &windows);
    let top = stock.iter().map(|l| l.r_front).fold(0.0, f64::max);
    let profile = turn_profile(&steps(&target), stock_back);
    // a recess between surfaces that stay is no groove: only one asked for is cut with a
    // blade
    let mut features = recognize_features(&profile);
    features.retain(|f| {
        f.kind != FeatureKind::Groove
            || windows
                .iter()
                .any(|w| w.groove && w.z_front > f.z_back && w.z_back < f.z_front)
    });
    let grip_radius = stock
        .iter()
        .filter(|l| l.z_back < chuck_face_z)
        .map(|l| l.r_front)
        .fold(0.0, f64::max);
    let mut blank = format!(
        "Blank: scanned part{}, {}, held on D{:.2} x {gripped_mm:.1}",
        if part.simulated() {
            " (SIMULATED scan)"
        } else {
            ""
        },
        inside.note(),
        2.0 * grip_radius
    );
    if faced > 0.0 {
        let _ = write!(blank, ", Z0 is {faced:.2} mm behind its scanned front face");
    }
    let bar = StockSpec {
        form: intuicam_tooling::workholding::StockForm::RoundBar,
        diameter: 2.0 * (top + AIR),
        length: -stock_back,
        front_allowance: faced,
        chuck_face_z,
        parting_z: stock_back,
        fits_chuck: true,
        reason: blank.clone(),
    };
    let mut plan = plan_setup(
        &PlanRequest {
            profile: &profile,
            features: &features,
            stock: &bar,
            material: &settings.material,
            machine: &settings.machine,
            tools: &settings.tools,
            quality: settings.quality,
            threads: &threads(edits).map(|(_, t)| t).collect::<Vec<_>>(),
            fits: &[],
        },
        &SetupPlanOptions {
            skip_parting: true,
            initial_stock: Some(rings.clone()),
            grip_radius: Some(grip_radius),
            overrides: settings.overrides.clone(),
            partial_parting: false,
            rework: true,
            ..SetupPlanOptions::default()
        },
    )
    .map_err(JobError::from)?;
    if plan.operations.is_empty() {
        let why: Vec<_> = plan
            .warnings
            .iter()
            .filter(|w| w.severity == Severity::Incomplete)
            .map(|w| w.message.clone())
            .collect();
        return Err(ReworkError::NothingCut(why.join("; ")));
    }
    for (feature, t) in threads(edits) {
        let not = |why: String| ReworkError::Thread(part.features[feature].label(), why);
        let own = windows.iter().find(|w| w.of == Some(feature));
        let on = place(&t, &features).map_err(not)?;
        if !own.is_some_and(|w| on.front > w.z_back && on.back < w.z_front) {
            return Err(not(format!("{} fits another surface better", t.thread)));
        }
        let cut = plan.operations.iter().any(|o| {
            o.thread
                .is_some_and(|c| c.z_end < on.front && c.z_end > on.back - 1.0)
        });
        if !cut {
            let name = t.thread.to_string();
            let why = plan.warnings.iter().find(|w| w.message.starts_with(&name));
            return Err(not(why.map_or_else(
                || format!("no operation of the plan cuts {name}"),
                |w| w.message.clone(),
            )));
        }
    }
    let left = plan.remaining_material();
    let uncut = |w: &&Window| {
        w.behind(-faced)
            .is_some_and(|w| !w.moved(faced).is_cut(&left))
    };
    if let Some(w) = asked.iter().filter(|w| w.slope() != 0.0).find(uncut) {
        return Err(ReworkError::ChamferNotCut((w.z_front + w.z_back) / 2.0));
    }
    if let Some(w) = asked
        .iter()
        .filter(|w| w.groove)
        .find(|w| !w.moved(faced).is_empty_in(&left, top))
    {
        let why = plan
            .warnings
            .iter()
            .find(|f| f.severity == Severity::Incomplete && f.message.contains("groove"));
        return Err(ReworkError::NothingCut(why.map_or_else(
            || format!("the groove at z {:.2}…{:.2}", w.z_front, w.z_back),
            |f| f.message.clone(),
        )));
    }
    let breaks: Vec<&Window> = breaks.iter().filter(|w| w.slope() != 0.0).collect();
    if sharp.is_empty() && breaks.iter().copied().any(|w| uncut(&w)) {
        // planned again without them, so that neither the contour nor the simulation has a
        // break nobody cuts
        let not_cut: Vec<f64> = breaks
            .iter()
            .copied()
            .filter(uncut)
            .map(Window::edge)
            .collect();
        return plan_but(settings, part, clamping, inside, edits, &not_cut);
    }
    let edges = Edges {
        broken: breaks.len(),
        size: settings.edges.break_size,
        sharp: sharp.to_vec(),
    };
    plan.warnings
        .extend(notes(part, clamping, edits.len(), &edges));
    if faced > 0.0 {
        plan.warnings.push(Finding::quality(format!(
            "{faced:.2} mm come off the front face, and the program's zero is the new one: set \
             the work offset {faced:.2} mm further towards the chuck than the scanned face; z in \
             these notes still counts from the scanned face"
        )));
    }
    if asked.iter().any(|w| w.ridge) {
        plan.warnings.push(Finding::quality(format!(
            "a step {SHOULDER_GAP} mm long stays in front of the shoulder beside a new diameter, \
             because the scan does not give a shoulder's position closely enough to cut up to \
             it: take {SHOULDER_GAP} mm off the shoulder too if another part has to seat there"
        )));
    }
    plan.warnings.extend(hollow::findings(
        inside,
        &walls,
        &plan,
        settings,
        grip_radius,
        faced,
    ));

    let solid = |ring: &[Zr]| geo::MultiPolygon(vec![polygon(ring)]);
    let before = solid(&solid_stock);
    let after = before.intersection(&solid(&section(&steps(&wanted), stock_back)));
    Ok(Rework {
        plan,
        faced,
        contour,
        removed_mm3: pappus_volume_mm3(&before) - pappus_volume_mm3(&after),
        blank,
        inside: inside.clone(),
        wall: walls
            .into_iter()
            .map(|(w, _)| w)
            .min_by(|a, b| a.thickness.total_cmp(&b.thickness)),
    })
}

impl Rework {
    /// The program, read back and released by the same gate as any other
    /// ([`post_checked`]).
    ///
    /// # Errors
    ///
    /// [`JobError::NotReleased`] with the critical findings.
    pub fn post(&self, settings: &Settings) -> Result<(Program, CheckReport), JobError> {
        post_checked(
            &self.plan,
            &settings.machine,
            settings.dialect(),
            &PostOptions {
                blank: Some(self.blank.clone()),
                ..settings.post.clone()
            },
            &[],
            settings.release_unverified,
        )
    }

    /// The job file for the machine screen, for the program and read-back that
    /// [`Rework::post`] returned, written to `file`.
    ///
    /// # Errors
    ///
    /// Those of [`handoff::job_file`].
    pub fn job_file(
        &self,
        settings: &Settings,
        file: &str,
        program: &Program,
        readback: &CheckReport,
    ) -> Result<intui_model::Job, JobError> {
        let outer = behind(&self.contour, self.faced);
        let found = surfaces_of_outline(&outer, &[], intui_model::Frame::default());
        let mut known = crate::unrecorded::of("scanned part", &found)?;
        let facts = &mut known.part.facts;
        facts.material = Some(crate::record::material_of(&settings.material));
        facts.making.machine = Some(settings.machine.name.clone());
        handoff::job_file(
            handoff::Common {
                part: &known.part,
                recorded: false,
                findings: &[],
                deviation: settings.post.deviation(),
                release_unverified: settings.release_unverified,
            },
            &[handoff::Clamped {
                number: 1,
                part_frame: intui_model::Frame::default(),
                work_offset: settings.post.work_offset.map(|w| w.g_code()),
                programs: vec![handoff::Posted {
                    file: file.into(),
                    does: None,
                    plan: &self.plan,
                    program,
                    readback,
                }],
            }],
        )
    }
}

/// What a person should know that the planner cannot.
fn notes(part: &ScannedPart, clamping: Clamping, edits: usize, edges: &Edges) -> Vec<Finding> {
    let mut out = Vec::new();
    if part.simulated() {
        out.push(Finding::quality(
            "the scan is SIMULATED, not a measurement: this program fits no real part",
        ));
    }
    if part.z_back > clamping.chuck_face_z + MAX_UNSEEN {
        out.push(Finding::quality(format!(
            "the scan ends at z {:.2}, the jaws' face is at z {:.2}: the part is taken to go on \
             with the last diameter seen",
            part.z_back, clamping.chuck_face_z
        )));
    }
    for n in &part.not_round {
        out.push(Finding::quality(format!(
            "the part is not round at z {:.2}…{:.2} (a flat, a hexagon or a keyway): it stays as \
             it is, and jaws must not close on it unless they fit it",
            n.z_front, n.z_back
        )));
    }
    out.push(Finding::quality(
        "sizes hold only as well as the tool offsets agree with the scanner: turn one test cut, \
         scan it and correct the offset before the last pass",
    ));
    let mut said =
        format!("{edits} change(s) to the scanned part are cut; no other surface is touched");
    if edges.broken > 0 {
        let _ = write!(
            said,
            "; {} new edge(s) broken by {} mm (ISO 13715)",
            edges.broken, edges.size
        );
    }
    out.push(Finding::info(said));
    if !edges.sharp.is_empty() {
        let at: Vec<_> = edges.sharp.iter().map(|z| format!("{z:.2}")).collect();
        out.push(Finding::quality(format!(
            "no turning tool of the set reaches the new edge at z {}: it stays sharp, break it by \
             hand",
            at.join(", ")
        )));
    }
    out
}

/// What became of the new edges.
struct Edges {
    broken: usize,
    /// Size of the break (mm).
    size: f64,
    /// z of those no tool reaches.
    sharp: Vec<f64>,
}

/// Longest stretch (mm) between the scan's end and the jaws that goes without a word.
const MAX_UNSEEN: f64 = 1.0;

/// Checks the edits and gives the stretches they turn down.
fn windows(
    part: &ScannedPart,
    limit: f64,
    edits: &[Edit],
    faced: f64,
) -> Result<Vec<Window>, ReworkError> {
    if edits.is_empty() {
        return Err(ReworkError::NoEdits);
    }
    let mut out: Vec<Window> = Vec::new();
    for e in edits {
        let (feature, diameter, groove) = match e {
            Edit::Chamfer { .. }
            | Edit::Round { .. }
            | Edit::Fillet { .. }
            | Edit::Shoulder { .. }
            | Edit::Face { .. } => continue,
            Edit::Diameter { feature, diameter } => (*feature, *diameter, None),
            Edit::Fit { feature, fit } => (
                *feature,
                fit.target()
                    .ok_or_else(|| ReworkError::Size(fit.to_string()))?,
                None,
            ),
            Edit::Thread {
                feature,
                thread,
                length,
            } => {
                threadable(part, edits, *feature, thread, *length)?;
                (*feature, thread.cut_diameters().0, None)
            }
            Edit::Groove {
                z_front,
                z_back,
                diameter,
            } => {
                let on = part.features.iter().position(|f| {
                    f.kind == FeatureKind::Diameter
                        && *z_front <= f.z_front
                        && *z_back >= f.z_back
                        && z_front > z_back
                });
                let on = on.ok_or(ReworkError::GrooveOffPart(*z_front, *z_back))?;
                (on, *diameter, Some((*z_front, *z_back)))
            }
        };
        let f = part
            .features
            .get(feature)
            .ok_or(ReworkError::NoFeature(feature))?;
        if !matches!(f.kind, FeatureKind::Diameter | FeatureKind::Groove) {
            return Err(ReworkError::NotADiameter(f.label()));
        }
        let m = f
            .measured
            .ok_or_else(|| ReworkError::NotMeasured(f.label()))?;
        if !(diameter.is_finite() && diameter > 0.0) {
            return Err(ReworkError::Size(format!("Ø{diameter}")));
        }
        if diameter > m.cleans_up_at_mm {
            return Err(ReworkError::TooLarge {
                what: f.label(),
                asked: diameter,
                largest: m.cleans_up_at_mm,
                measured: m.diameter_mm,
                runout_um: m.runout_mm * 1e3,
            });
        }
        let r = diameter / 2.0;
        let w = match groove {
            Some((z_front, z_back)) => Window::cylinder(z_front, z_back, r, true),
            None => Window {
                of: Some(feature),
                ..whole(part, f, r)
            },
        };
        if w.z_front - w.z_back < MIN_WIDTH {
            return Err(ReworkError::Size(f.label()));
        }
        allowed(part, limit, &w)?;
        // a groove cut open by the new face is no groove
        if w.z_back > -faced - MIN_WIDTH || (w.groove && w.z_front > -faced) {
            return Err(gone(&f.label(), faced));
        }
        out.push(w);
    }
    for e in edits {
        if let Edit::Shoulder { feature, depth } = e {
            let w = shoulder(part, &out, *feature, *depth, faced)?;
            allowed(part, limit, &w)?;
            // the step in front of it goes with it
            for near in out
                .iter_mut()
                .filter(|n| n.z_back <= w.z_front + 1e-9 && n.z_back > w.z_back)
            {
                near.ridge = false;
            }
            out.push(w);
        }
    }
    for e in edits {
        if let Edit::Fillet { feature, radius } = e {
            fillet(part, &mut out, edits, *feature, *radius)?;
        }
    }
    let turned = out.clone();
    let mut starts = Vec::new();
    for (feature, t) in threads(edits) {
        let own = edits.iter().any(|e| match e {
            Edit::Chamfer {
                feature: f, end, ..
            }
            | Edit::Round {
                feature: f, end, ..
            } => *f == feature && *end == End::Front,
            _ => false,
        });
        if !own {
            starts.push(Edit::Chamfer {
                feature,
                width: thread_start(part, &turned, edits, feature, &t.thread, faced)?,
                end: End::Front,
            });
        }
    }
    for e in edits.iter().chain(&starts) {
        let (feature, end, size, round) = match e {
            Edit::Chamfer {
                feature,
                width,
                end,
            } => (*feature, *end, *width, false),
            Edit::Round {
                feature,
                radius,
                end,
            } => (*feature, *end, *radius, true),
            _ => continue,
        };
        for w in broken(part, &turned, edits, (feature, end), (size, round), faced)? {
            allowed(part, limit, &w)?;
            out.push(w);
        }
    }
    Ok(out)
}

/// Leaves a fillet of `radius` in the corner behind feature `index`, which `turned` turns
/// smaller: the cylinder there ends where the quarter circle begins.
fn fillet(
    part: &ScannedPart,
    turned: &mut Vec<Window>,
    edits: &[Edit],
    index: usize,
    radius: f64,
) -> Result<(), ReworkError> {
    let f = part
        .features
        .get(index)
        .ok_or(ReworkError::NoFeature(index))?;
    let not = |why: String| ReworkError::Fillet(f.label(), why);
    if !(radius.is_finite() && radius > 0.0) {
        return Err(ReworkError::Size(format!("R{radius}")));
    }
    if threads(edits).any(|(i, _)| i == index) {
        return Err(not("a thread runs out there".into()));
    }
    let Some(own) = turned.iter().copied().find(|w| w.of == Some(index)) else {
        return Err(not(
            "turning adds no material, so the diameter has to be turned smaller too".into(),
        ));
    };
    let r = own.r_back;
    // the corner: behind the cylinder, or where a moved shoulder ends
    let mut corner = own.z_back;
    while let Some(w) = turned
        .iter()
        .find(|w| (w.r_front - r).abs() < 1e-9 && w.z_front >= corner - 1e-9 && w.z_back < corner)
    {
        corner = w.z_back;
    }
    let (start, high) = (corner + radius, part.radius_at(corner - 1e-3));
    if start > own.z_front - MIN_WIDTH || r + radius > high + 1e-3 {
        return Err(not(format!(
            "R{radius} is larger than the step or the surface beside it"
        )));
    }
    // the material under the quarter circle has to be there
    let arc = |z: f64| {
        let along = start - z;
        r + radius - (radius * radius - along * along).max(0.0).sqrt()
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (std::f64::consts::FRAC_PI_4 / (1.0 - ARC_SAG / radius).clamp(0.0, 1.0).acos())
        .ceil()
        .max(2.0) as u32;
    let z_at = |i: u32| {
        let turn = std::f64::consts::FRAC_PI_2 * f64::from(i) / f64::from(n);
        start - radius * turn.sin()
    };
    let missing = (0..n)
        .map(|i| f64::midpoint(z_at(i), z_at(i + 1)))
        .any(|z| part.radius_at(z) < arc(z) - 1e-3);
    if missing {
        return Err(not(format!(
            "the part has no material left for R{radius} there: move the shoulder behind it back \
             by about as much, or turn the diameter further down"
        )));
    }
    turned.retain_mut(|w| {
        let in_corner =
            (w.r_front - r).abs() < 1e-9 && w.slope() == 0.0 && w.z_back < start && !w.groove;
        if in_corner && w.z_back >= corner - 1e-9 {
            w.z_back = start;
            w.ridge = false;
        }
        w.z_front - w.z_back > MIN_WIDTH
    });
    turned.extend((0..n).map(|i| {
        let (a, b) = (z_at(i), z_at(i + 1));
        Window {
            fillet: true,
            ..Window::cone(a, b, arc(a), arc(b))
        }
    }));
    Ok(())
}

/// The threads asked for, each with its feature.
fn threads(edits: &[Edit]) -> impl Iterator<Item = (usize, ThreadRequest)> + '_ {
    edits.iter().filter_map(|e| match e {
        Edit::Thread {
            feature,
            thread,
            length,
        } => Some((
            *feature,
            ThreadRequest {
                thread: *thread,
                length: *length,
            },
        )),
        _ => None,
    })
}

/// The diameter an edit gives feature `index`; a thread's is its crest, `d + es`.
fn new_diameter(edits: &[Edit], index: usize) -> Option<f64> {
    edits.iter().find_map(|e| match e {
        Edit::Diameter { feature, diameter } if *feature == index => Some(*diameter),
        Edit::Fit { feature, fit } if *feature == index => fit.target(),
        Edit::Thread {
            feature, thread, ..
        } if *feature == index => Some(thread.cut_diameters().0),
        _ => None,
    })
}

/// Whether `thread` can be asked for on feature `index` at all.
fn threadable(
    part: &ScannedPart,
    edits: &[Edit],
    index: usize,
    thread: &MetricThread,
    length: Option<f64>,
) -> Result<(), ReworkError> {
    let f = part
        .features
        .get(index)
        .ok_or(ReworkError::NoFeature(index))?;
    let not = |why: &str| Err(ReworkError::Thread(f.label(), why.into()));
    if f.kind != FeatureKind::Diameter {
        return not("only a diameter carries a thread");
    }
    if thread.internal {
        return not("the scanner sees the outside only, so only outside threads can be added");
    }
    if length.is_some_and(|l| !(l.is_finite() && l > 0.0)) {
        return not("its length is not a usable size");
    }
    let sizes = edits.iter().filter(|e| match e {
        Edit::Diameter { feature, .. } | Edit::Fit { feature, .. } => *feature == index,
        Edit::Thread { feature, .. } => *feature == index,
        _ => false,
    });
    if sizes.count() > 1 {
        return not("the thread sets the diameter, so nothing else can be asked of it");
    }
    Ok(())
}

/// Width of the chamfer `thread` starts on: down to its root, and over a chamfer the part
/// has there, whose shape the scan only estimates.
fn thread_start(
    part: &ScannedPart,
    turned: &[Window],
    edits: &[Edit],
    index: usize,
    thread: &MetricThread,
    faced: f64,
) -> Result<f64, ReworkError> {
    /// Steps (mm) the width is given in.
    const STEP: f64 = 0.1;
    let f = &part.features[index];
    let crest = thread.cut_diameters().0 / 2.0;
    let edge = moved_edge(part, edits, index, End::Front, faced);
    let beside = beside(part, turned, edge, End::Front, faced);
    // the insert runs in over everything in front of the thread
    let widest = part
        .contour
        .iter()
        .flat_map(|p| [p.z + 1e-6, p.z - 1e-6])
        .filter(|z| *z > edge + 1e-3 && *z < -faced)
        .map(|z| left_at(part, turned, z))
        .fold(beside, f64::max);
    if crest - widest < thread.depth() - 1e-3 {
        return Err(ReworkError::Thread(
            f.label(),
            format!(
                "the part in front of it (Ø{:.2}) is wider than the root of {thread} (Ø{:.2}), so \
                 the insert cannot run in",
                2.0 * widest,
                thread.cut_diameters().1
            ),
        ));
    }
    let old = part
        .contour
        .iter()
        .map(|p| p.z - 1e-6)
        .chain([edge - 1e-6])
        .filter(|z| *z < edge && *z > f.z_front - 1e-3)
        .map(|z| crest + (edge - z) - left_at(part, turned, z))
        .fold(0.0, f64::max);
    let width = ((thread.depth().max(old) + 0.02) / STEP).ceil() * STEP;
    Ok(width.min(crest - beside))
}

/// What the edits take off the front face (mm).
fn faced(part: &ScannedPart, limit: f64, edits: &[Edit]) -> Result<f64, ReworkError> {
    let mut depths = edits.iter().filter_map(|e| match e {
        Edit::Face { depth } => Some(*depth),
        _ => None,
    });
    let Some(depth) = depths.next() else {
        return Ok(0.0);
    };
    if depths.next().is_some() {
        return Err(ReworkError::Face("it is asked for twice".into()));
    }
    if !(depth.is_finite() && depth >= SHOULDER_GAP - 1e-9) {
        return Err(ReworkError::Face(format!(
            "at least {SHOULDER_GAP} mm have to come off, because the scan does not say how \
             square it is"
        )));
    }
    allowed(part, limit, &Window::cylinder(0.0, -depth, 0.0, false))?;
    Ok(depth)
}

/// The error for an edit of something the new front face takes away.
fn gone(what: &str, faced: f64) -> ReworkError {
    ReworkError::Face(format!(
        "{faced:.2} mm off it would take away {what}, which is to be changed too"
    ))
}

/// The front-to-back contour `line` from `z` on.
fn behind(line: &[Zr], z: f64) -> Vec<Zr> {
    // of a wall at z only the end where the surface behind it begins
    let first = line.partition_point(|p| p.z > z - 1e-9);
    let at = |p: &&Zr| (p.z - z).abs() <= 1e-9;
    let first = first - usize::from(first.checked_sub(1).map(|i| &line[i]).filter(at).is_some());
    let mut out = Vec::new();
    if let (Some(a), Some(b)) = (first.checked_sub(1).map(|i| line[i]), line.get(first)) {
        if z - b.z > 1e-9 {
            out.push(a.lerp(*b, (a.z - z) / (a.z - b.z)));
        }
    }
    out.extend_from_slice(&line[first..]);
    out
}

/// Whether the tools may go where `w` is: not into the chuck, nor where the scan is blind or
/// the part not round.
fn allowed(part: &ScannedPart, limit: f64, w: &Window) -> Result<(), ReworkError> {
    if w.z_back < limit {
        return Err(ReworkError::InChuck {
            z_front: w.z_front,
            z_back: w.z_back,
            limit,
        });
    }
    if let Some(u) = part
        .unknown
        .iter()
        .find(|u| u[0] > w.z_back && u[1] < w.z_front)
    {
        return Err(ReworkError::Unknown(u[0], u[1]));
    }
    if let Some(n) = part
        .not_round
        .iter()
        .find(|n| n.z_front > w.z_back && n.z_back < w.z_front)
    {
        return Err(ReworkError::NotRound {
            z_front: n.z_front,
            z_back: n.z_back,
            d_min: n.d_min,
            d_max: n.d_max,
        });
    }
    Ok(())
}

/// Radius of the part at `z` as the edits `turned` leave it.
fn left_at(part: &ScannedPart, turned: &[Window], z: f64) -> f64 {
    turned
        .iter()
        .filter(|w| w.covers(z))
        .map(|w| w.at(z))
        .fold(part.radius_at(z), f64::min)
}

/// Whether `f` is a chamfer or a radius that falls away towards the side `s`: an edge that
/// is broken, not a fillet.
fn breaks_edge(f: &ScannedFeature, s: f64) -> bool {
    matches!(f.kind, FeatureKind::Chamfer | FeatureKind::Round) && s * (f.d_back - f.d_front) > 0.0
}

/// Where the edge of `f` at `end` stands: on the shoulder, beyond an older chamfer.
fn edge_of(part: &ScannedPart, f: &ScannedFeature, end: End) -> f64 {
    let near = end.of(f);
    part.features
        .iter()
        .filter(|c| breaks_edge(c, end.sign()))
        .map(|c| match end {
            End::Front => (c.z_back, c.z_front),
            End::Back => (c.z_front, c.z_back),
        })
        .find(|(z, _)| (z - near).abs() < 1e-3)
        .map_or(near, |(_, far)| far)
}

/// [`edge_of`] feature `index` as the edits leave it.
fn moved_edge(part: &ScannedPart, edits: &[Edit], index: usize, end: End, faced: f64) -> f64 {
    let moved = edits.iter().find_map(|e| match e {
        Edit::Shoulder { feature, depth } if *feature == index && end == End::Front => Some(*depth),
        _ => None,
    });
    (edge_of(part, &part.features[index], end) - moved.unwrap_or(0.0)).min(-faced)
}

/// Radius of the part beyond the edge at `edge`; 0 on the front face.
fn beside(part: &ScannedPart, turned: &[Window], edge: f64, end: End, faced: f64) -> f64 {
    if edge > -faced - 1e-6 {
        0.0
    } else {
        left_at(part, turned, edge + end.sign() * 1e-3)
    }
}

/// The shoulder in front of feature `index` moved back by `depth`, down to the surface in
/// front of it as `turned` leaves it; [`SHOULDER_GAP`] over one that stays as it is.
fn shoulder(
    part: &ScannedPart,
    turned: &[Window],
    index: usize,
    depth: f64,
    faced: f64,
) -> Result<Window, ReworkError> {
    let f = part
        .features
        .get(index)
        .ok_or(ReworkError::NoFeature(index))?;
    if f.kind != FeatureKind::Diameter {
        return Err(ReworkError::NotADiameter(f.label()));
    }
    let not = |why: String| ReworkError::Shoulder(f.label(), why);
    if !(depth.is_finite() && depth >= SHOULDER_GAP - 1e-9) {
        return Err(not(format!(
            "at least {SHOULDER_GAP} mm have to come off, because the scan does not say closer \
             where it stands"
        )));
    }
    let edge = edge_of(part, f, End::Front);
    if edge > -1e-6 {
        return Err(not("it is the front face, which is faced instead".into()));
    }
    if edge > -faced - 1e-6 {
        return Err(gone(&f.label(), faced));
    }
    if edge - depth <= f.z_back {
        return Err(not(format!(
            "the surface behind it is only {:.2} mm long",
            f.z_front - f.z_back
        )));
    }
    let z = edge + SHOULDER_GAP + 1e-3;
    let beside = turned.iter().find(|w| w.covers(z) && w.slope() == 0.0);
    let floor = beside.map_or(part.radius_at(z) + SHOULDER_GAP, |w| w.at(z));
    if floor > part.radius_at(edge - 1e-3) - 1e-3 {
        return Err(ReworkError::NoEdge(f.label(), End::Front));
    }
    Ok(Window::cylinder(
        beyond(part, turned, edge, floor, 1.0).max(edge + SHOULDER_GAP),
        edge - depth,
        floor,
        false,
    ))
}

/// How far on the side `s` of the shoulder at `edge` the envelope still stands over `r`: it
/// is up to a sample wider than the shoulder.
fn beyond(part: &ScannedPart, turned: &[Window], edge: f64, r: f64, s: f64) -> f64 {
    let mut end = edge;
    let mut on = |l: &Level| {
        let (near, far) = if s > 0.0 {
            (l.z_back, l.z_front)
        } else {
            (l.z_front, l.z_back)
        };
        let ahead = s * (far - end) > 1e-9 && s * (near - end) <= 1e-9;
        let z = (end + far) / 2.0;
        let stands = l.r > r && turned.iter().all(|w| !w.covers(z) || w.at(z) > r);
        if ahead && stands && s * (end - edge) < MAX_OVERHANG {
            end = far;
        }
    };
    if s > 0.0 {
        part.envelope.iter().rev().for_each(&mut on);
    } else {
        part.envelope.iter().for_each(&mut on);
    }
    if s * (end - edge) > MAX_OVERHANG {
        // that is a surface, not an overhang
        edge
    } else {
        end
    }
}

/// Furthest (mm) the envelope reaches past a shoulder. Regression value: two of the
/// scanner's default bins of 0.2 mm.
const MAX_OVERHANG: f64 = 0.4;

/// The chamfer of `width` at the edge `edge` of a surface of radius `r`, the part falling
/// away on the side `s` (1 in front, −1 behind), and what the envelope has beyond the edge.
fn chamfer_at(
    part: &ScannedPart,
    turned: &[Window],
    (edge, r): (f64, f64),
    width: f64,
    s: f64,
) -> Vec<Window> {
    let low = r - width;
    let far = beyond(part, turned, edge, low, s);
    let (w, ahead) = if s > 0.0 {
        (
            Window::cone(edge, edge - width, low, r),
            Window::cylinder(far, edge, low, false),
        )
    } else {
        (
            Window::cone(edge + width, edge, r, low),
            Window::cylinder(edge, far, low, false),
        )
    };
    (ahead.z_front - ahead.z_back > 1e-9)
        .then_some(ahead)
        .into_iter()
        .chain([w])
        .collect()
}

/// Farthest (mm) the straight pieces a radius is planned in lie inside its arc. Regression
/// value, under the scanner's own uncertainty.
const ARC_SAG: f64 = 1e-3;

/// The quarter circle of `radius` in place of the chamfer `w` as wide: tangent to the surface
/// at its high end and to the shoulder at its low one, in straight pieces.
fn quarter_circle(w: &Window, radius: f64) -> Vec<Window> {
    let to_front = w.r_front < w.r_back;
    let centre = if to_front {
        Zr::new(w.z_back, w.r_front)
    } else {
        Zr::new(w.z_front, w.r_back)
    };
    let quarter = std::f64::consts::FRAC_PI_2;
    let step = 2.0 * (1.0 - ARC_SAG / radius).clamp(0.0, 1.0).acos();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = (quarter / step).ceil().max(2.0) as u32;
    // from the shoulder up to the surface
    let on = |i: u32| {
        let (sin, cos) = (quarter * f64::from(i) / f64::from(n)).sin_cos();
        let out = if to_front { cos } else { -cos };
        Zr::new(centre.z + radius * out, centre.r + radius * sin)
    };
    (0..n)
        .map(|i| {
            let (low, high) = (on(i), on(i + 1));
            let (front, back) = if to_front { (low, high) } else { (high, low) };
            Window::cone(front.z, back.z, front.r, back.r)
        })
        .collect()
}

/// The chamfer or, if `round`, the radius of size `width` on the edge `end` of feature
/// `index`, on the part as the edits `turned` leave it.
fn broken(
    part: &ScannedPart,
    turned: &[Window],
    edits: &[Edit],
    (index, end): (usize, End),
    (width, round): (f64, bool),
    faced: f64,
) -> Result<Vec<Window>, ReworkError> {
    let f = part
        .features
        .get(index)
        .ok_or(ReworkError::NoFeature(index))?;
    if f.kind != FeatureKind::Diameter {
        return Err(ReworkError::NotADiameter(f.label()));
    }
    let m = f
        .measured
        .ok_or_else(|| ReworkError::NotMeasured(f.label()))?;
    if !(width.is_finite() && width > 0.0) {
        return Err(ReworkError::Size(if round {
            format!("R{width}")
        } else {
            format!("{width} × 45°")
        }));
    }
    let s = end.sign();
    let r = new_diameter(edits, index).unwrap_or(m.diameter_mm) / 2.0;
    if f.z_back > -faced - MIN_WIDTH {
        return Err(gone(&f.label(), faced));
    }
    let edge = moved_edge(part, edits, index, end, faced);
    let step = r - beside(part, turned, edge, end, faced);
    if step < 1e-3 {
        return Err(ReworkError::NoEdge(f.label(), end));
    }
    // the surface goes on to the next groove or its own other end
    let length = turned
        .iter()
        .filter(|w| w.r_front < r && w.r_back < r)
        .filter(|w| w.z_front < f.z_front - 1e-9 && w.z_back > f.z_back + 1e-9)
        .map(|w| {
            if s > 0.0 {
                edge - w.z_front
            } else {
                w.z_back - edge
            }
        })
        .filter(|l| *l > 0.0)
        .fold(
            match end {
                End::Front => edge - f.z_back,
                End::Back => f.z_front.min(-faced) - edge,
            },
            f64::min,
        );
    let largest = step.min(length);
    if width > largest {
        return Err(ReworkError::ChamferTooLarge {
            what: f.label(),
            end,
            asked: width,
            largest: (largest * 100.0).floor() / 100.0,
        });
    }
    let mut windows = chamfer_at(part, turned, (edge, r), width, s);
    let shape = match windows.pop() {
        Some(w) if round => quarter_circle(&w, width),
        w => w.into_iter().collect(),
    };
    // the farthest a corner of the part stands over it
    let cuts = shape.iter().any(|w| {
        let inside = [w.z_front - 1e-6, w.z_back + 1e-6];
        let corners = part.contour.iter().map(|p| p.z).filter(|z| w.covers(*z));
        inside
            .into_iter()
            .chain(corners)
            .any(|z| left_at(part, turned, z) > w.at(z) + 1e-2)
    });
    windows.extend(shape);
    if !cuts {
        return Err(ReworkError::ChamferThere(f.label(), end));
    }
    Ok(windows)
}

/// Breaks of `size` on every sharp edge the edits `asked` make (ISO 13715), where the
/// surfaces beside it leave room for them. Edges the part had before stay as they are.
/// Those at the z of `but` are left out.
fn edge_breaks(
    part: &ScannedPart,
    limit: f64,
    asked: &[Window],
    faced: f64,
    size: f64,
    but: &[f64],
) -> Vec<Window> {
    if !(size.is_finite() && size > 0.0) {
        return Vec::new();
    }
    let mut contour = vec![Zr::new(-faced, 0.0)];
    contour.extend(behind(&wanted_contour(part, asked), -faced));
    let mut out = Vec::new();
    for w in contour.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        let (u, v) = ((b - a).normalized(), (c - b).normalized());
        let turn = u.cross(v).abs().atan2(u.dot(v)).to_degrees();
        let sharp = 180.0 - turn < SHARP_ANGLE_DEG - 1e-6;
        let old = part.contour.iter().any(|p| p.distance(b) < 1e-4);
        // which of the two faces is the shoulder; an edge between two cones is left alone
        let (wall, surface, s) = if (a.z - b.z).abs() < 1e-6 && a.r < b.r {
            ((a, b), (b, c), 1.0)
        } else if (c.z - b.z).abs() < 1e-6 && c.r < b.r {
            ((b, c), (a, b), -1.0)
        } else {
            continue;
        };
        let room = wall.0.distance(wall.1).min(surface.0.distance(surface.1)) >= 2.0 * size;
        if !sharp || old || !room || but.iter().any(|z| (z - b.z).abs() < 1e-6) {
            continue;
        }
        let new = chamfer_at(part, asked, (b.z, b.r), size, s);
        if new.iter().all(|w| allowed(part, limit, w).is_ok()) {
            out.extend(new);
        }
    }
    out
}

/// The stretch of feature `f` turned down to `r`.
fn whole(part: &ScannedPart, f: &ScannedFeature, r: f64) -> Window {
    let (z_front, z_back) = (
        end_of_cut(part, f.z_front, f.d_front / 2.0, r, 1.0),
        end_of_cut(part, f.z_back, f.d_back / 2.0, r, -1.0),
    );
    Window {
        ridge: f.kind == FeatureKind::Diameter
            && part
                .not_round
                .iter()
                .all(|n| (n.z_front - f.z_back).abs() > 1e-3)
            && (z_back - f.z_back - SHOULDER_GAP).abs() < 1e-9,
        ..Window::cylinder(z_front, z_back, r, f.kind == FeatureKind::Groove)
    }
}

/// Where a cut at radius `r` along a surface of radius `old` ends, on the side `s` (1 in
/// front, −1 behind) where the surface ends at `edge`: [`SHOULDER_GAP`] before a shoulder
/// that rises there or a stretch that is not round; where the part falls away (over a chamfer, a groove's wall) on until
/// nothing of the envelope stands in the way.
fn end_of_cut(part: &ScannedPart, edge: f64, old: f64, r: f64, s: f64) -> f64 {
    const NEAR: f64 = 1e-6;
    if s > 0.0 && edge > -NEAR {
        return 0.0;
    }
    let odd = part
        .not_round
        .iter()
        .any(|n| (if s > 0.0 { n.z_back } else { n.z_front } - edge).abs() < 1e-3);
    if odd || part.radius_at(edge + s * NEAR) > old + 1e-3 {
        return edge - s * SHOULDER_GAP;
    }
    let far = part
        .features
        .iter()
        .filter(|f| breaks_edge(f, s))
        .map(|f| {
            if s > 0.0 {
                (f.z_back, f.z_front)
            } else {
                (f.z_front, f.z_back)
            }
        })
        .find(|(near, _)| (near - edge).abs() < 1e-3)
        .map_or(edge, |(_, far)| far);
    if part.radius_at(far + s * NEAR) > r {
        // the chamfer goes whole; what is beyond it stands higher than the cut, and nobody
        // asked to change it
        return far;
    }
    let far = far + s * NEAR;
    // the chamfer only falls: halve the way to where it passes r
    let (mut above, mut below) = (edge, far);
    while (below - above).abs() > NEAR {
        let mid = (above + below) / 2.0;
        if part.radius_at(mid) > r {
            above = mid;
        } else {
            below = mid;
        }
    }
    let mut end = below;
    let mut on = |l: &Level| {
        let (near, far) = if s > 0.0 {
            (l.z_back, l.z_front)
        } else {
            (l.z_front, l.z_back)
        };
        if s * (far - end) > 0.0 && s * (near - end) <= NEAR && l.r > r && part.radius_at(far) <= r
        {
            end = far;
        }
    };
    if s > 0.0 {
        part.envelope.iter().rev().for_each(&mut on);
    } else {
        part.envelope.iter().for_each(&mut on);
    }
    end
}

/// The windows' ends inside `z_front` … `z_back`, and where one crosses another or the
/// line from `r_front` to `r_back`; then `z_back`. Front to back.
fn breaks(p: &Piece, windows: &[Window]) -> Vec<f64> {
    let own = Window::cone(p.z_front, p.z_back, p.r_front, p.r_back);
    let near: Vec<Window> = windows
        .iter()
        .copied()
        .filter(|w| w.z_front > p.z_back && w.z_back < p.z_front)
        .chain([own])
        .collect();
    let mut at: Vec<f64> = near.iter().flat_map(|w| [w.z_front, w.z_back]).collect();
    for (i, a) in near.iter().enumerate() {
        for b in &near[i + 1..] {
            let d = a.slope() - b.slope();
            if d.abs() > 1e-9 {
                // r grows by the slope per mm towards the back
                let z = p.z_front + (a.at(p.z_front) - b.at(p.z_front)) / d;
                if [a, b].iter().all(|w| w.covers(z)) {
                    at.push(z);
                }
            }
        }
    }
    at.retain(|z| *z < p.z_front - 1e-9 && *z > p.z_back + 1e-9);
    at.push(p.z_back);
    at.sort_by(|a, b| b.total_cmp(a));
    at
}

/// `pieces` with the windows cut into them.
fn lowered(pieces: &[Piece], windows: &[Window]) -> Vec<Piece> {
    let mut out = Vec::new();
    for p in pieces {
        let own = Window::cone(p.z_front, p.z_back, p.r_front, p.r_back);
        let mut z_front = p.z_front;
        for z_back in breaks(p, windows) {
            if z_front - z_back < 1e-9 {
                continue;
            }
            let z = (z_front + z_back) / 2.0;
            let lowest = windows
                .iter()
                .filter(|w| w.covers(z))
                .min_by(|a, b| a.at(z).total_cmp(&b.at(z)));
            let line = lowest.filter(|w| w.at(z) < own.at(z)).unwrap_or(&own);
            out.push(Piece {
                z_front,
                z_back,
                r_front: line.at(z_front),
                r_back: line.at(z_back),
                edited: p.edited || lowest.is_some(),
            });
            z_front = z_back;
        }
    }
    out
}

/// `target` with every new cone going on [`AIR`] past both its ends, so that the tool runs
/// in and out along it: over the surface at its high end, and clear of the shoulder at its
/// low end, unless material of `stock` to be cut stands there.
fn cones_in_air(target: &[Piece], stock: &[Piece], windows: &[Window]) -> Vec<Piece> {
    let mirrored = |v: &[Piece]| -> Vec<Piece> {
        v.iter()
            .map(|p| Piece {
                r_front: -p.r_front,
                r_back: -p.r_back,
                ..*p
            })
            .collect()
    };
    let mut out = target.to_vec();
    for w in windows.iter().filter(|w| w.slope() != 0.0 && !w.fillet) {
        let (front, back) = (w.z_front + AIR, w.z_back - AIR);
        let before = Window::cone(front, w.z_front, w.at(front), w.r_front);
        let behind = Window::cone(w.z_back, back, w.r_back, w.at(back));
        let (high, low) = if w.slope() > 0.0 {
            (behind, before)
        } else {
            (before, behind)
        };
        out = lowered(&out, &[high]);
        let clear = low.r_front.min(low.r_back);
        let stands = stock
            .iter()
            .any(|p| p.z_front > low.z_back && p.z_back < low.z_front && p.r_front > clear);
        if !stands {
            // raised, so the mirror image is lowered
            let up = Window::cone(low.z_front, low.z_back, -low.r_front, -low.r_back);
            out = mirrored(&lowered(&mirrored(&out), &[up]));
        }
    }
    out
}

/// The contour the planner follows: the edited stretches as wanted, and between them
/// [`AIR`] above the old surface, over its valleys and never above the edited stretch
/// beside it where the old surface lies below that. In front of the z of each of `ways_in`
/// it stays within that radius, a thread's root, where the old surface does.
fn in_air(wanted: &[Piece], chuck_face_z: f64, ways_in: &[(f64, f64)]) -> Vec<Piece> {
    let n = wanted.len();
    let mut cap: Vec<f64> = wanted
        .iter()
        .map(|p| {
            ways_in
                .iter()
                .filter(|(z, root)| p.z_back >= z - MIN_WIDTH && p.r_front <= *root)
                .map(|(_, root)| *root)
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    let mut below_neighbour = |order: &mut dyn Iterator<Item = usize>, back: bool| {
        let mut level = f64::NEG_INFINITY;
        for i in order {
            let p = wanted[i];
            if p.edited {
                level = if back { p.r_back } else { p.r_front };
            } else if p.r_front <= level {
                cap[i] = cap[i].min(level);
            } else {
                level = f64::NEG_INFINITY;
            }
        }
    };
    below_neighbour(&mut (0..n), true);
    below_neighbour(&mut (0..n).rev(), false);
    let raised: Vec<f64> = wanted
        .iter()
        .zip(&cap)
        .map(|(p, cap)| {
            if p.edited || p.z_front <= chuck_face_z {
                p.r_front
            } else {
                (p.r_front + AIR).min(*cap)
            }
        })
        .collect();
    // a valley is as deep as the lower of the heights on both sides, up to the next edit
    let mut out = wanted.to_vec();
    let mut i = 0;
    while i < n {
        if wanted[i].edited {
            i += 1;
            continue;
        }
        let first = i;
        while i < n && !wanted[i].edited {
            i += 1;
        }
        let front = first.checked_sub(1).map_or(0.0, |j| wanted[j].r_back);
        let behind = wanted.get(i).map_or(0.0, |p| p.r_front);
        let mut from_front = vec![front; i - first];
        let mut high = from_front[0];
        for (k, h) in from_front.iter_mut().enumerate() {
            high = high.max(raised[first + k]);
            *h = high;
        }
        let mut high = behind;
        for k in (0..i - first).rev() {
            high = high.max(raised[first + k]);
            let r = high.min(from_front[k]);
            (out[first + k].r_front, out[first + k].r_back) = (r, r);
        }
    }
    out
}

/// A front-to-back polyline along the tops of `pieces`.
fn steps(pieces: &[Piece]) -> Vec<Zr> {
    let mut out: Vec<Zr> = Vec::new();
    for p in pieces {
        for q in [Zr::new(p.z_front, p.r_front), Zr::new(p.z_back, p.r_back)] {
            let n = out.len();
            if n > 0 && out[n - 1].distance(q) < 1e-9 {
                continue;
            }
            if n > 1 {
                let (a, b) = (out[n - 2], out[n - 1]);
                let turn = (b.z - a.z) * (q.r - b.r) - (b.r - a.r) * (q.z - b.z);
                if turn.abs() < 1e-9 && (q.z - b.z).abs() > 1e-9 && (b.z - a.z).abs() > 1e-9 {
                    out[n - 1] = q;
                    continue;
                }
            }
            out.push(q);
        }
    }
    out
}

/// The solid of revolution under `top` as the planner's profile.
fn turn_profile(top: &[Zr], back: f64) -> TurnProfile {
    let mut outer = vec![Zr::new(0.0, 0.0)];
    outer.extend_from_slice(top);
    outer.push(Zr::new(back, 0.0));
    TurnProfile {
        max_radius: top.iter().map(|p| p.r).fold(0.0, f64::max),
        outer,
        length: -back,
        ..TurnProfile::default()
    }
}

/// Its closed section.
fn section(top: &[Zr], back: f64) -> Vec<Zr> {
    turn_profile(top, back).section()
}

/// The fitted contour with the edited stretches turned down.
fn wanted_contour(part: &ScannedPart, windows: &[Window]) -> Vec<Zr> {
    let mut out: Vec<Zr> = Vec::new();
    let mut push = |p: Zr| {
        if out.last().is_none_or(|q| q.distance(p) > 1e-9) {
            out.push(p);
        }
    };
    for w in part.contour.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a.z - b.z < 1e-9 {
            // a wall: as high as the windows beside it leave it
            for (p, side) in [(a, 1e-7), (b, -1e-7)] {
                let r = windows
                    .iter()
                    .filter(|v| v.covers(p.z + side))
                    .map(|v| v.at(p.z))
                    .fold(p.r, f64::min);
                push(Zr::new(p.z, r));
            }
            continue;
        }
        let line = Piece {
            z_front: a.z,
            z_back: b.z,
            r_front: a.r,
            r_back: b.r,
            edited: false,
        };
        for p in lowered(&[line], windows) {
            push(Zr::new(p.z_front, p.r_front));
            push(Zr::new(p.z_back, p.r_back));
        }
    }
    out
}
