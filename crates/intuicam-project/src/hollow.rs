//! What a scanned part is like inside, and the wall a change leaves (#492).
//!
//! The scanner sees the outside only, so a person says whether the part is hollow
//! ([`Inside`]); there is no default. The bores go into the stock, a cut that would reach
//! one is refused, and the wall left is judged under the cut and in the jaws with the
//! models of [`intuicam_tooling::wall`]. Every wall is worked out for a bore that runs true
//! with the spindle: how far it is off is not known either.

use geo::{Area, Distance, Euclidean, MultiPolygon};
use intuicam_analysis::TurnProfile;
use intuicam_cam::config::{polygon, rect, union_all};
use intuicam_cam::grid::GridOps;
use intuicam_cam::{Finding, OperationKind, Plan};
use intuicam_geom::Zr;
use intuicam_tooling::{Material, ToolKind};
use serde::{Deserialize, Serialize};

use crate::Settings;

/// Below this (mm) two surfaces touch.
const TOUCH: f64 = 1e-6;

/// What the scanner cannot see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Inside {
    /// No bore.
    Solid,
    /// Hollow: a stepped bore has one entry for each diameter.
    Bored(Vec<Bore>),
}

/// A cylindrical stretch of a bore.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bore {
    /// Its diameter (mm).
    pub diameter: f64,
    /// Front end (mm), 0 on the front face.
    pub z_front: f64,
    /// Back end (mm), a drill's point included; `None` when it runs out at the back.
    #[serde(default)]
    pub z_back: Option<f64>,
}

impl Bore {
    /// A bore through the whole part.
    #[must_use]
    pub fn through(diameter: f64) -> Self {
        Self {
            diameter,
            z_front: 0.0,
            z_back: None,
        }
    }

    fn end(&self, part_back: f64) -> f64 {
        self.z_back.unwrap_or(part_back).max(part_back)
    }
}

/// `Ø16 through`, `Ø16 from z 0 to z -20`.
impl std::fmt::Display for Bore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ø{}", self.diameter)?;
        match self.z_back {
            None if self.z_front >= 0.0 => write!(f, " through"),
            None => write!(f, " from z {} to the back", self.z_front),
            Some(b) => write!(f, " from z {} to z {b}", self.z_front),
        }
    }
}

impl Inside {
    /// The bores, none in a solid part.
    #[must_use]
    pub fn bores(&self) -> &[Bore] {
        match self {
            Self::Solid => &[],
            Self::Bored(b) => b,
        }
    }

    /// For the program's header, in ASCII.
    pub(crate) fn note(&self) -> String {
        match self {
            Self::Solid => "solid as stated".into(),
            Self::Bored(b) => {
                let b: Vec<_> = b.iter().map(|b| b.to_string().replace('Ø', "D")).collect();
                format!("bore {} as stated", b.join(" + "))
            }
        }
    }

    /// The bores as regions of the half-plane, each with its bore, in a part that ends at
    /// `back`.
    fn regions(&self, back: f64) -> Vec<(Bore, geo::Polygon<f64>)> {
        self.bores()
            .iter()
            .map(|b| (*b, rect(b.end(back), b.z_front, 0.0, b.diameter / 2.0)))
            .collect()
    }

    /// `section` with the bores open: the stock, as one ring.
    ///
    /// # Errors
    ///
    /// What is wrong with the bores.
    pub(crate) fn opened(&self, section: &[Zr], back: f64) -> Result<Vec<Zr>, String> {
        if matches!(self, Self::Bored(b) if b.is_empty()) {
            return Err("a hollow part needs its bore's diameter".into());
        }
        let solid = MultiPolygon(vec![polygon(section)]);
        let mut m = solid.clone();
        for (b, region) in self.regions(back) {
            let sound = b.diameter.is_finite()
                && b.diameter > 0.0
                && b.z_front.is_finite()
                && b.z_front <= 0.0
                && b.z_back.is_none_or(f64::is_finite)
                && b.end(back) < b.z_front - TOUCH;
            if !sound {
                return Err(format!("{b} is not a bore of this part"));
            }
            // a wall of 1 µm at least, everywhere along it
            let wider = rect(b.end(back), b.z_front, 0.0, b.diameter / 2.0 + 1e-3);
            if MultiPolygon(vec![wider]).difference(&solid).unsigned_area() > 1e-9 {
                return Err(format!("the bore {b} is wider than the part is outside"));
            }
            m = m.difference(&region);
        }
        // steps that belong together, each open at one end of the part
        let voids = union_all(self.regions(back).into_iter().map(|(_, r)| r).collect());
        let mut open = voids.0.iter().filter_map(geo::BoundingRect::bounding_rect);
        if open.any(|b| b.max().x < -TOUCH && b.min().x > back + TOUCH) || m.0.len() != 1 {
            return Err("the bore opens neither at the front nor at the back".into());
        }
        let ring = &m.0[0].exterior().0;
        Ok(ring[..ring.len() - 1]
            .iter()
            .map(|c| Zr::new(c.x, c.y))
            .collect())
    }

    /// Radius of the widest bore between two z of a part that ends at `back`.
    fn widest(&self, z_front: f64, z_back: f64, back: f64) -> f64 {
        self.bores()
            .iter()
            .filter(|b| b.end(back) < z_front && b.z_front > z_back)
            .map(|b| b.diameter / 2.0)
            .fold(0.0, f64::max)
    }

    /// The thinnest wall between a stretch turned down from `front` to `back` (a cylinder
    /// or a cone) and the bores: the shortest way in any direction, so the floor of a blind
    /// bore counts too.
    pub(crate) fn wall(&self, front: Zr, back: Zr, part_back: f64) -> Option<Wall> {
        const OUTSIDE: f64 = 1e4;
        let cut = polygon(&[
            back,
            front,
            Zr::new(front.z, OUTSIDE),
            Zr::new(back.z, OUTSIDE),
        ]);
        self.regions(part_back)
            .into_iter()
            .map(|(bore, region)| {
                let low = if front.r <= back.r { front } else { back };
                Wall {
                    thickness: Euclidean.distance(&cut, &region),
                    z: low.z.clamp(bore.end(part_back), bore.z_front),
                    r_outer: low.r,
                    bore,
                }
            })
            .min_by(|a, b| a.thickness.total_cmp(&b.thickness))
    }
}

/// Material left between a cut and a bore.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wall {
    /// Its thickness (mm); 0 when the cut reaches the bore.
    pub thickness: f64,
    /// Where (mm).
    pub z: f64,
    /// Outside radius there (mm).
    pub r_outer: f64,
    /// The bore behind it.
    pub bore: Bore,
}

impl Wall {
    pub(crate) fn is_open(&self) -> bool {
        self.thickness < TOUCH
    }
}

/// The Kienzle force (N), width of cut (mm) of the heaviest cut that makes a surface: the
/// blade's for a groove, else the finishing pass, as in [`intuicam_cam::plan`].
fn heaviest_cut(plan: &Plan, s: &Settings, groove: bool) -> Option<(f64, f64, OperationKind)> {
    let force = |m: &Material, width: f64, f: f64| {
        m.specific_cutting_force((f * 0.996).max(0.02)) * width * f
    };
    plan.operations
        .iter()
        .filter_map(|o| {
            let blade = match s.tools.get(&o.tool_id).map(|t| &t.kind) {
                Some(ToolKind::Grooving { width, .. } | ToolKind::Parting { width, .. }) => {
                    Some(*width)
                }
                _ => None,
            };
            let width = match (groove, blade, o.kind) {
                (true, Some(w), OperationKind::Grooving) => w,
                (false, None, OperationKind::FinishTurning) => o.cutting.depth_of_cut,
                _ => return None,
            };
            let f = o.cutting.feed_per_rev;
            (width > 1e-6 && f > 1e-6).then(|| (force(&s.material, width, f), width, o.kind))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// What a person has to know about the inside: what was stated, the thinnest wall left
/// (`walls`, each with whether a blade cuts it), whether it stands the cut, and whether the
/// wall in the jaws stands them.
pub(crate) fn findings(
    inside: &Inside,
    walls: &[(Wall, bool)],
    plan: &Plan,
    s: &Settings,
    grip_radius: f64,
    faced: f64,
) -> Vec<Finding> {
    if inside.bores().is_empty() {
        return vec![Finding::info(
            "the part is taken as solid, as stated: the scanner cannot see a bore",
        )];
    }
    let mut out = Vec::new();
    if let Some((w, _)) = walls
        .iter()
        .min_by(|a, b| a.0.thickness.total_cmp(&b.0.thickness))
    {
        out.push(Finding::quality(format!(
            "{:.2} mm of wall are left over the bore {} at z {:.2}, if the bore runs true: the \
             scanner cannot see it, so measure it",
            w.thickness, w.bore, w.z
        )));
    }
    let material = &s.material;
    if let Some(strength) = material.yield_strength {
        let nu = material.poisson_ratio.unwrap_or(0.3);
        let weak = walls
            .iter()
            .filter_map(|(w, groove)| {
                let (f, ap, kind) = heaviest_cut(plan, s, *groove)?;
                let t = w.thickness;
                // over the floor of a blind bore the outside may lie inside the wall itself
                let r_outer = w.r_outer.max(t);
                let sigma =
                    intuicam_tooling::wall::wall_stress_under_cut(f, r_outer - 0.5 * t, t, ap, nu);
                (sigma >= strength).then_some((w, r_outer, f, ap, kind, sigma))
            })
            .max_by(|a, b| a.5.total_cmp(&b.5));
        if let Some((w, r_outer, f, ap, kind, sigma)) = weak {
            let least = intuicam_tooling::wall::min_wall_under_cut(f, r_outer, ap, nu, strength);
            out.push(Finding::critical(format!(
                "the {:.2} mm wall left over the bore {} at z {:.2} is too thin: the {} cut \
                 (F_c {f:.0} N) bends it to {sigma:.0} N/mm², above the strength of {}, \
                 {strength:.0} N/mm²; this cut needs a wall of at least {least:.2} mm (plate on \
                 shell model, unverified)",
                w.thickness,
                w.bore,
                w.z,
                kind.label().to_lowercase(),
                material.id.to_uppercase()
            )));
        }
    } else {
        out.push(Finding::quality(format!(
            "no strength is known for {}, so the wall left is not checked",
            material.name
        )));
    }
    // the jaws on the hollow part: the planner's check of a tube, at the radius they grip
    let mut held = plan.workpiece.clone();
    held.stock_radius = grip_radius;
    // the bores count from the scanned face, the plan from the new one
    let back = held.stock_back() - faced;
    held.stock_inner_radius = inside.widest(held.chuck_face - faced, back, back - 1.0);
    if held.stock_inner_radius > 0.0 {
        let spec = s.machine.chuck.workholding_or_default();
        let clamping = intuicam_cam::plan::clamping_check(
            &held,
            material,
            &s.machine,
            &s.tools,
            &spec,
            &plan.operations,
            2.0 * grip_radius,
        );
        out.extend(intuicam_cam::plan::wall_findings(
            &TurnProfile::default(),
            material,
            &held,
            &spec,
            s.machine.chuck.jaw_width,
            &clamping,
            &plan.operations,
        ));
    }
    out
}
