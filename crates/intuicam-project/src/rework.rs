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
//! An edit that needs material the part does not have is refused: turning only removes.

use intuicam_analysis::{recognize_features, FeatureKind, StockSpec, TurnProfile};
use intuicam_cam::config::polygon;
use intuicam_cam::grid::GridOps;
use intuicam_cam::multi_setup::pappus_volume_mm3;
use intuicam_cam::{
    plan_setup, Finding, FitRequest, Plan, PlanRequest, SetupPlanOptions, Severity,
};
use intuicam_geom::Zr;
use intuicam_job::Manifest;
use intuicam_nc::CheckReport;
use intuicam_post::{PostOptions, Program};
use serde::{Deserialize, Serialize};

use crate::scan_part::{Level, ScannedFeature, ScannedPart};
use crate::{handoff, post_checked, JobError, Settings};

/// How far (mm) the planned contour keeps off surfaces that stay. Regression value.
const AIR: f64 = 0.3;
/// How far (mm) a new surface ends in front of or behind a shoulder that stays: the
/// scan gives shoulder positions without an uncertainty. Regression value.
const SHOULDER_GAP: f64 = 0.1;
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
    /// Cut a new groove into a diameter.
    Groove {
        /// Front wall (mm).
        z_front: f64,
        /// Back wall (mm).
        z_back: f64,
        /// Diameter of its floor (mm).
        diameter: f64,
    },
    /// Cut a 45° chamfer (`1 × 45°`, ISO 129-1) on the front edge of a diameter, the size
    /// it has after the other edits.
    Chamfer {
        /// Index into [`ScannedPart::features`].
        feature: usize,
        /// Width along z and height in radius (mm).
        width: f64,
    },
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
    #[error("{0} has no front edge to chamfer: the part goes on or rises in front of it")]
    NoEdge(String),
    /// Bigger than the edge.
    #[error(
        "a chamfer of {asked:.2} mm does not fit on the front edge of {what}: {largest:.2} mm is \
         the largest there"
    )]
    ChamferTooLarge {
        /// The feature.
        what: String,
        /// Asked for (mm).
        asked: f64,
        /// What the step in front and the length of the surface allow (mm).
        largest: f64,
    },
    /// The part already has it.
    #[error("the front edge of {0} already has a chamfer this large")]
    ChamferThere(String),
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
}

impl Window {
    fn cylinder(z_front: f64, z_back: f64, r: f64, groove: bool) -> Self {
        Self {
            z_front,
            z_back,
            r_front: r,
            r_back: r,
            groove,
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
    /// The plan: its stock is the scanned part, its part the wanted one.
    pub plan: Plan,
    /// The wanted outside contour, front to back.
    pub contour: Vec<Zr>,
    /// Material the edits ask to remove (mm³, Pappus), from the envelope.
    pub removed_mm3: f64,
    /// What the program's header says the part is.
    pub blank: String,
}

/// Plans `edits` of `part`, held as `clamping` says, with the job's material, machine,
/// tools and quality.
///
/// # Errors
///
/// [`ReworkError`] when an edit asks for something turning this part cannot give, and the
/// planner's own errors.
pub fn plan(
    settings: &Settings,
    part: &ScannedPart,
    clamping: Clamping,
    edits: &[Edit],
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
    let windows = windows(part, limit, edits)?;

    let stock_back = chuck_face_z - gripped_mm;
    let mut stock = part.envelope.clone();
    if let Some(last) = stock.last_mut() {
        last.z_back = last.z_back.min(stock_back);
    }
    let stock: Vec<Piece> = stock.iter().map(Piece::from).collect();
    let wanted = lowered(&stock, &windows);
    let target = cones_in_air(&in_air(&wanted, chuck_face_z), &windows);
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
    let blank = format!(
        "Blank: scanned part{}, held on D{:.2} x {gripped_mm:.1}",
        if part.simulated() {
            " (SIMULATED scan)"
        } else {
            ""
        },
        2.0 * grip_radius
    );
    let bar = StockSpec {
        form: intuicam_tooling::workholding::StockForm::RoundBar,
        diameter: 2.0 * (top + AIR),
        length: -stock_back,
        front_allowance: 0.0,
        chuck_face_z,
        parting_z: stock_back,
        fits_chuck: true,
        reason: blank.clone(),
    };
    let rings = vec![section(&steps(&stock), stock_back)];
    let mut plan = plan_setup(
        &PlanRequest {
            profile: &profile,
            features: &features,
            stock: &bar,
            material: &settings.material,
            machine: &settings.machine,
            tools: &settings.tools,
            quality: settings.quality,
            threads: &[],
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
    plan.warnings.extend(notes(part, clamping, edits.len()));

    let solid = |ring: &[Zr]| geo::MultiPolygon(vec![polygon(ring)]);
    let before = solid(&rings[0]);
    let after = before.intersection(&solid(&section(&steps(&wanted), stock_back)));
    Ok(Rework {
        plan,
        contour: wanted_contour(part, &windows),
        removed_mm3: pappus_volume_mm3(&before) - pappus_volume_mm3(&after),
        blank,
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

    /// The manifest for the machine screen, for the program and read-back that
    /// [`Rework::post`] returned, written to `file`.
    #[must_use]
    pub fn manifest(
        &self,
        settings: &Settings,
        file: &str,
        program: &Program,
        readback: &CheckReport,
    ) -> Manifest {
        let mut m = Manifest::new(
            handoff::GENERATOR,
            "scanned part",
            settings.machine.name.clone(),
            settings.material.name.clone(),
        );
        m.setups.push(handoff::setup(
            1,
            settings.post.work_offset.map(|w| w.g_code()),
            file,
            &self.plan,
            program,
            readback,
            self.blank.clone(),
            settings.release_unverified,
        ));
        m
    }
}

/// What a person should know that the planner cannot.
fn notes(part: &ScannedPart, clamping: Clamping, edits: usize) -> Vec<Finding> {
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
    out.push(Finding::quality(
        "sizes hold only as well as the tool offsets agree with the scanner: turn one test cut, \
         scan it and correct the offset before the last pass",
    ));
    out.push(Finding::info(format!(
        "{} change(s) to the scanned part are cut; no other surface is touched, and new edges \
         are left sharp where no chamfer was asked for",
        edits
    )));
    out
}

/// Longest stretch (mm) between the scan's end and the jaws that goes without a word.
const MAX_UNSEEN: f64 = 1.0;

/// Checks the edits and gives the stretches they turn down.
fn windows(part: &ScannedPart, limit: f64, edits: &[Edit]) -> Result<Vec<Window>, ReworkError> {
    if edits.is_empty() {
        return Err(ReworkError::NoEdits);
    }
    let mut out: Vec<Window> = Vec::new();
    for e in edits {
        let (feature, diameter, groove) = match e {
            Edit::Chamfer { .. } => continue,
            Edit::Diameter { feature, diameter } => (*feature, *diameter, None),
            Edit::Fit { feature, fit } => (
                *feature,
                fit.target()
                    .ok_or_else(|| ReworkError::Size(fit.to_string()))?,
                None,
            ),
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
            None => whole(part, f, r),
        };
        if w.z_front - w.z_back < MIN_WIDTH {
            return Err(ReworkError::Size(f.label()));
        }
        allowed(part, limit, &w)?;
        out.push(w);
    }
    let turned = out.clone();
    for e in edits {
        if let Edit::Chamfer { feature, width } = e {
            for w in chamfer(part, &turned, edits, *feature, *width)? {
                allowed(part, limit, &w)?;
                out.push(w);
            }
        }
    }
    Ok(out)
}

/// Whether the tools may go where `w` is: not into the chuck, nor where the scan is blind.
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
    Ok(())
}

/// The chamfer of `width` on the front edge of feature `index`, on the part as the edits
/// `turned` leave it.
fn chamfer(
    part: &ScannedPart,
    turned: &[Window],
    edits: &[Edit],
    index: usize,
    width: f64,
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
        return Err(ReworkError::Size(format!("{width} × 45°")));
    }
    let new = edits.iter().find_map(|e| match e {
        Edit::Diameter { feature, diameter } if *feature == index => Some(*diameter),
        Edit::Fit { feature, fit } if *feature == index => fit.target(),
        _ => None,
    });
    let r = new.unwrap_or(m.diameter_mm) / 2.0;
    // the shoulder the edge stands on, in front of an older chamfer
    let edge = part
        .features
        .iter()
        .find(|c| c.kind == FeatureKind::Chamfer && (c.z_back - f.z_front).abs() < 1e-3)
        .map_or(f.z_front, |c| c.z_front);
    let in_front = if edge > -1e-6 {
        0.0
    } else {
        let z = edge + 1e-3;
        turned
            .iter()
            .filter(|w| w.covers(z))
            .map(|w| w.at(z))
            .fold(part.radius_at(z), f64::min)
    };
    let step = r - in_front;
    if step < 1e-3 {
        return Err(ReworkError::NoEdge(f.label()));
    }
    // the surface goes on to the next groove or its own end
    let end = turned
        .iter()
        .filter(|w| w.z_front < edge && w.z_front > f.z_back && w.r_front < r)
        .map(|w| w.z_front)
        .fold(f.z_back, f64::max);
    let largest = step.min(edge - end);
    if width > largest {
        return Err(ReworkError::ChamferTooLarge {
            what: f.label(),
            asked: width,
            largest: (largest * 100.0).floor() / 100.0,
        });
    }
    let w = Window {
        z_front: edge,
        z_back: edge - width,
        r_front: r - width,
        r_back: r,
        groove: false,
    };
    let cuts = part.contour.iter().any(|p| {
        p.z <= edge && p.z >= edge - width && {
            let left = turned
                .iter()
                .filter(|t| t.covers(p.z))
                .map(|t| t.at(p.z))
                .fold(p.r, f64::min);
            left > w.at(p.z) + 1e-2
        }
    });
    if !cuts {
        return Err(ReworkError::ChamferThere(f.label()));
    }
    // the envelope is up to a sample wider than the shoulder
    let front = end_of_cut(part, f.z_front, f.d_front / 2.0, w.r_front, 1.0);
    let ahead = (front > edge).then(|| Window::cylinder(front, edge, w.r_front, false));
    Ok(ahead.into_iter().chain([w]).collect())
}

/// The stretch of feature `f` turned down to `r`.
fn whole(part: &ScannedPart, f: &ScannedFeature, r: f64) -> Window {
    Window::cylinder(
        end_of_cut(part, f.z_front, f.d_front / 2.0, r, 1.0),
        end_of_cut(part, f.z_back, f.d_back / 2.0, r, -1.0),
        r,
        f.kind == FeatureKind::Groove,
    )
}

/// Where a cut at radius `r` along a surface of radius `old` ends, on the side `s` (1 in
/// front, −1 behind) where the surface ends at `edge`: [`SHOULDER_GAP`] before a shoulder
/// that rises there; where the part falls away (over a chamfer, a groove's wall) on until
/// nothing of the envelope stands in the way.
fn end_of_cut(part: &ScannedPart, edge: f64, old: f64, r: f64, s: f64) -> f64 {
    const NEAR: f64 = 1e-6;
    if s > 0.0 && edge > -NEAR {
        return 0.0;
    }
    if part.radius_at(edge + s * NEAR) > old + 1e-3 {
        return edge - s * SHOULDER_GAP;
    }
    let far = part
        .features
        .iter()
        .filter(|f| f.kind == FeatureKind::Chamfer)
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
    let own = Window {
        z_front: p.z_front,
        z_back: p.z_back,
        r_front: p.r_front,
        r_back: p.r_back,
        groove: false,
    };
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
                at.push(p.z_front + (a.at(p.z_front) - b.at(p.z_front)) / d);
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
        let own = Window {
            z_front: p.z_front,
            z_back: p.z_back,
            r_front: p.r_front,
            r_back: p.r_back,
            groove: false,
        };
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
/// in and out along it: over the surface behind, and clear of the shoulder in front.
fn cones_in_air(target: &[Piece], windows: &[Window]) -> Vec<Piece> {
    let mut out = target.to_vec();
    for w in windows.iter().filter(|w| w.slope() > 0.0) {
        let behind = Window {
            z_front: w.z_back,
            z_back: w.z_back - AIR,
            r_front: w.r_back,
            r_back: w.at(w.z_back - AIR),
            groove: false,
        };
        out = lowered(&out, &[behind]);
        // in front of a shoulder: raised, so the mirror image is lowered
        let front = Window {
            z_front: w.z_front + AIR,
            z_back: w.z_front,
            r_front: -w.at(w.z_front + AIR),
            r_back: -w.r_front,
            groove: false,
        };
        let mirrored = |v: &[Piece]| -> Vec<Piece> {
            v.iter()
                .map(|p| Piece {
                    r_front: -p.r_front,
                    r_back: -p.r_back,
                    ..*p
                })
                .collect()
        };
        out = mirrored(&lowered(&mirrored(&out), &[front]));
    }
    out
}

/// The contour the planner follows: the edited stretches as wanted, and between them
/// [`AIR`] above the old surface, over its valleys and never above the edited stretch
/// beside it where the old surface lies below that.
fn in_air(wanted: &[Piece], chuck_face_z: f64) -> Vec<Piece> {
    let n = wanted.len();
    let mut cap = vec![f64::INFINITY; n];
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
