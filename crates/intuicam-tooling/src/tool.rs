//! Cutting tools and their cutting outline in the lathe half-plane.
//!
//! Conventions (see [`intuicam_geom::lathe`]): `z` runs from the chuck towards the
//! tailstock, `r` is the radius. An external turning tool sits outside the part
//! (`+r` side) and its main edge faces `-z`, the usual direction of feed. Internal tools
//! (boring bars) are the same picture mirrored in `r`: their body is towards the axis.

use crate::centre::{CentreHole, PILOT_POINT_ANGLE_DEG};
use crate::drill_holder::{DrillHolder, StationMountKind};
use crate::holder::{mirror_if_left, HolderBody};
use crate::iso::{BarSpec, Hand, HolderSpec, InsertSpec, IsoError};
use intuicam_geom::Zr;
use serde::{Deserialize, Serialize};

/// What a tool is and the numbers that define its cutting geometry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolKind {
    /// Turning or boring tool with an indexable insert.
    Turning {
        /// ISO 1832 insert designation.
        insert: String,
        /// ISO 5608 holder designation (approach angle and hand).
        holder: String,
        /// `true` for a boring bar.
        internal: bool,
        /// Smallest bore a boring bar enters (mm, diameter); ignored for external tools.
        min_bore_diameter: f64,
        /// The holder's body as measured, when known; otherwise it is derived from the
        /// ISO 5608 code ([`HolderBody::from_code`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<HolderBody>,
    },
    /// Grooving tool with a flat-bottomed insert.
    Grooving {
        /// Insert width (mm).
        width: f64,
        /// Corner radius (mm).
        corner_radius: f64,
        /// Deepest groove (mm, radial).
        max_depth: f64,
        /// `true` for internal grooving.
        internal: bool,
        /// Smallest bore the bar enters (mm, diameter); ignored for external tools.
        #[serde(default)]
        min_bore_diameter: f64,
        /// The holder's body as measured, when known (no ISO code describes it).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<HolderBody>,
    },
    /// Grooving tool with a flat-bottomed insert that plunges into the end face, along
    /// the axis. Its support is curved to run in the groove it cuts.
    FaceGrooving {
        /// Insert width (mm).
        width: f64,
        /// Corner radius (mm).
        corner_radius: f64,
        /// Deepest groove (mm, along the axis).
        max_depth: f64,
        /// Smallest outside diameter (mm) of a groove it starts (`DAXN`, ISO 13399): in a
        /// smaller one the support rubs on the outer wall.
        min_diameter: f64,
        /// Largest outside diameter (mm) of a groove it starts (`DAXX`, ISO 13399): in a
        /// larger one the support rubs on the inner wall.
        max_diameter: f64,
    },
    /// Parting-off blade.
    Parting {
        /// Blade width (mm).
        width: f64,
        /// Largest radius the blade reaches through (mm).
        max_depth: f64,
        /// The holder's body as measured, when known (no ISO code describes it).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<HolderBody>,
    },
    /// Single-point threading tool.
    Threading {
        /// Included thread profile angle (degrees, 60 for metric and UN).
        profile_angle_deg: f64,
        /// Smallest pitch (mm).
        min_pitch: f64,
        /// Largest pitch (mm).
        max_pitch: f64,
        /// `true` for internal threads.
        internal: bool,
        /// Smallest bore the bar enters (mm, diameter); ignored for external tools.
        #[serde(default)]
        min_bore_diameter: f64,
        /// The holder's body as measured, when known (no ISO code describes it).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<HolderBody>,
    },
    /// Twist drill on the spindle axis.
    Drill {
        /// Diameter (mm).
        diameter: f64,
        /// Point angle (degrees).
        point_angle_deg: f64,
        /// Usable flute length (mm).
        flute_length: f64,
        /// Chuck, collet holder, or Morse taper mounting the drill.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder: Option<DrillHolder>,
        /// What the drill is made of, which decides the hole tolerance it holds
        /// ([`crate::DrillMaterial::achievable_it_grade`]); HSS when a library leaves it out.
        #[serde(default)]
        material: crate::DrillMaterial,
    },
    /// Centre drill (ISO 866, DIN 333 form A): pilot and 60° cone in one tool.
    CentreDrill {
        /// The centre hole it makes.
        hole: CentreHole,
        /// Shank diameter (mm).
        shank_diameter: f64,
        /// Length out of its holder (mm).
        stickout: f64,
        /// Chuck or collet holder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        holder: Option<DrillHolder>,
    },
}

/// Point angle (degrees) up to which a drill is a spotting drill (NC spotting drill, 90°):
/// it breaks the edge of a hole and does not drill one. Twist drills have 118° and more
/// (DIN 1414-1:2006-11 §6.11.2).
pub const SPOTTING_POINT_DEG: f64 = 100.0;

impl ToolKind {
    /// Whether this is a spotting drill ([`SPOTTING_POINT_DEG`]).
    #[must_use]
    pub fn is_spotting_drill(&self) -> bool {
        matches!(self, Self::Drill { point_angle_deg, .. } if *point_angle_deg <= SPOTTING_POINT_DEG)
    }

    /// The diameter (mm) of the hole this drill makes; `None` for every other tool, a
    /// spotting drill included.
    #[must_use]
    pub fn hole_diameter(&self) -> Option<f64> {
        match self {
            Self::Drill { diameter, .. } if !self.is_spotting_drill() => Some(*diameter),
            _ => None,
        }
    }
}

/// A tool in a library or on a turret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    /// Stable identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Turret station / tool number written to G-code (`T0101`).
    pub number: u32,
    /// Geometry.
    pub kind: ToolKind,
}

/// A tool's holder as the collision check sees it.
enum Holder {
    /// An external turning holder, cut back behind its insert's cutting edges.
    Turning(HolderBody, CuttingGeometry, Hand),
    /// A measured holder kept whole (parting blade, threading tool).
    Measured(HolderBody),
    /// The bar of an inside tool.
    Bar(HolderBody, Hand),
    /// An axial drill chuck, ER collet holder, or Morse taper at `stickout`.
    Drill(DrillHolder, f64),
}

/// The planning-relevant geometry of a tool, decoded from its [`ToolKind`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuttingGeometry {
    /// Corner (nose) radius rε (ISO 3002-1; `RE` in ISO 13399), mm.
    pub nose_radius: f64,
    /// Tool cutting edge angle κr (ISO 3002-1; `KAPR` in ISO 13399), degrees: the angle
    /// between the major cutting edge and the feed direction (`-z` for longitudinal
    /// turning towards the chuck).
    pub entering_angle_deg: f64,
    /// Tool included angle εr (ISO 3002-1; `EPSR` in ISO 13399), degrees: the angle
    /// between the major and minor cutting edges.
    pub included_angle_deg: f64,
    /// Cutting edge length (`L` in ISO 13399), mm.
    pub edge_length: f64,
    /// Cutting width (`CW` in ISO 13399) of grooving and parting tools, mm; 0 otherwise.
    pub width: f64,
    /// `true` for internal tools.
    pub internal: bool,
}

/// Clearance kept between a trailing edge and the surface just cut (degrees).
pub const TRAIL_CLEARANCE_DEG: f64 = 2.0;

impl Tool {
    /// Decodes the tool's cutting geometry.
    ///
    /// # Errors
    ///
    /// [`IsoError`] when an ISO code of a turning tool is invalid.
    pub fn geometry(&self) -> Result<CuttingGeometry, IsoError> {
        Ok(match &self.kind {
            ToolKind::Turning {
                insert,
                holder,
                internal,
                ..
            } => {
                let i = InsertSpec::parse(insert)?;
                let h = HolderSpec::parse(holder)?;
                // An end-cutting style takes its cutting edge angle from a feed along
                // the shank (ISO 5608:2012 Table 3): along z for a boring bar, but a
                // facing feed for an external holder across the axis, which the
                // turning passes here do not model.
                if h.end_cutting && !internal {
                    return Err(IsoError::Invalid {
                        code: holder.clone(),
                        reason: "an end-cutting style (C, F, K, U, W, Y) on an external \
                                 holder faces; it is not a turning tool here"
                            .into(),
                    });
                }
                CuttingGeometry {
                    nose_radius: i.nose_radius,
                    entering_angle_deg: h.entering_angle_deg,
                    included_angle_deg: i.shape.included_angle_deg().min(180.0),
                    edge_length: i.edge_length,
                    width: 0.0,
                    internal: *internal,
                }
            }
            ToolKind::Grooving {
                width,
                corner_radius,
                max_depth,
                internal,
                ..
            } => CuttingGeometry {
                nose_radius: *corner_radius,
                entering_angle_deg: 90.0,
                included_angle_deg: 0.0,
                edge_length: *max_depth,
                width: *width,
                internal: *internal,
            },
            ToolKind::FaceGrooving {
                width,
                corner_radius,
                max_depth,
                ..
            } => CuttingGeometry {
                nose_radius: *corner_radius,
                entering_angle_deg: 90.0,
                included_angle_deg: 0.0,
                edge_length: *max_depth,
                width: *width,
                internal: false,
            },
            ToolKind::Parting {
                width, max_depth, ..
            } => CuttingGeometry {
                nose_radius: 0.1,
                entering_angle_deg: 90.0,
                included_angle_deg: 0.0,
                edge_length: *max_depth,
                width: *width,
                internal: false,
            },
            ToolKind::Threading {
                profile_angle_deg,
                internal,
                body,
                ..
            } => {
                let half = profile_angle_deg / 2.0;
                // a small thread bar's tooth ends at its neck, which the plan starts at
                let tooth = body
                    .as_ref()
                    .filter(|_| *internal)
                    .and_then(|b| b.plan.first())
                    .map(|r| (r[1] + 0.05) / half.to_radians().cos())
                    .filter(|l| *l > 0.05);
                CuttingGeometry {
                    nose_radius: 0.05,
                    entering_angle_deg: 90.0 - half,
                    included_angle_deg: *profile_angle_deg,
                    edge_length: tooth.map_or(3.0, |l| l.min(3.0)),
                    width: 0.0,
                    internal: *internal,
                }
            }
            ToolKind::Drill {
                diameter,
                point_angle_deg,
                ..
            } => CuttingGeometry {
                nose_radius: 0.0,
                entering_angle_deg: point_angle_deg / 2.0,
                included_angle_deg: 180.0 - point_angle_deg / 2.0,
                edge_length: diameter / 2.0,
                width: *diameter,
                internal: false,
            },
            ToolKind::CentreDrill { hole, .. } => CuttingGeometry {
                nose_radius: 0.0,
                entering_angle_deg: PILOT_POINT_ANGLE_DEG / 2.0,
                included_angle_deg: 180.0 - PILOT_POINT_ANGLE_DEG / 2.0,
                edge_length: hole.diameter / 2.0,
                width: hole.pilot_diameter,
                internal: false,
            },
        })
    }

    /// Radial projection of a tool's holder about its reference point: for an external
    /// turning tool from its measured body or else its ISO 5608 code (see
    /// [`HolderBody::outline`]); for a parting or threading tool from its measured plan
    /// ([`HolderBody::plan_outline`], kept whole: the photographed holder there excludes
    /// the insert); for a drill from its [`DrillHolder`] (chuck, ER collet holder, or
    /// Morse taper). For an inside tool the plan view of its bar ([`Tool::bar_body`]) in
    /// the same frame, as if it cut outside: mirrored in `r` it lies on the axis side of
    /// the tip, and may reach past the axis; [`Tool::bar_half_height`] says how high the
    /// bar is there. `None` for tools without a known body.
    #[must_use]
    pub fn holder_outline(&self) -> Option<Vec<Zr>> {
        let p = match self.holder()? {
            Holder::Turning(body, g, hand) => body.outline(&g, hand),
            Holder::Measured(body) => body.plan_outline(None),
            Holder::Bar(body, hand) => mirror_if_left(body.bar_outline(), hand),
            Holder::Drill(dh, stickout) => dh.outline(stickout),
        };
        (p.len() >= 3).then_some(p)
    }

    /// [`Tool::holder_outline`] in convex parts (see [`HolderBody::parts`],
    /// [`HolderBody::plan_parts`], and [`DrillHolder::parts`]), for sweeping along a
    /// toolpath; empty where there is no holder outline.
    #[must_use]
    pub fn holder_parts(&self) -> Vec<Vec<Zr>> {
        match self.holder() {
            Some(Holder::Turning(body, g, hand)) => body.parts(&g, hand),
            Some(Holder::Measured(body)) => body.plan_parts(None),
            Some(Holder::Bar(body, hand)) => body
                .bar_parts()
                .into_iter()
                .map(|p| mirror_if_left(p, hand))
                .collect(),
            Some(Holder::Drill(dh, stickout)) => dh.parts(stickout),
            None => Vec::new(),
        }
    }

    /// Conservative radial projection of a boring bar's body, in convex parts about the
    /// insert's nose centre as `(z, r − r_tip)` (the internal frame the planner mirrors
    /// external outlines into: the bar lies on the axis side of the tip), for a tip at
    /// radius `r_tip` from the spindle axis; the counterpart of [`Tool::holder_parts`] for
    /// internal tools, which are not given a radius-free holder. A bar's projection
    /// depends on `r_tip`: its axis lies `e = r_tip − f` from the spindle axis and it
    /// spans `r ∈ [max(0, e − a), e + a]` for a round bar of radius `a`
    /// ([`crate::holder::circle_radial_interval`]), nearest to farthest corner for a
    /// rectangular one ([`crate::holder::rect_radial_interval`]).
    ///
    /// The body is [`Tool::bar_body`]. Empty for external tools, tools without a known
    /// body, or `r_tip ≤ 0`. The insert is not included ([`Tool::insert_outline`]); the
    /// minimum bore is [`ToolKind::Turning::min_bore_diameter`].
    #[must_use]
    pub fn boring_bar_parts(&self, r_tip: f64) -> Vec<Vec<Zr>> {
        self.bar_body()
            .map_or_else(Vec::new, |b| b.internal_parts(r_tip, self.bar_hand()))
    }

    /// The body of an inside tool's bar: as measured or listed by its maker, else for a
    /// boring bar the round bar of its code (`A16R-SCLCR09`, [`HolderBody::from_bar`]) or
    /// the shank of a toolholder-style code (`SWUCR1012J06`, [`HolderBody::from_code`]).
    /// `None` for external tools and where neither is known.
    #[must_use]
    pub fn bar_body(&self) -> Option<HolderBody> {
        if !self.is_internal() {
            return None;
        }
        if let Some(b) = self.body() {
            return Some(b.clone());
        }
        let ToolKind::Turning { holder, .. } = &self.kind else {
            return None;
        };
        match BarSpec::parse(holder) {
            Ok(bar) => HolderBody::from_bar(&bar, self.nose_radius()),
            Err(_) => HolderBody::from_code(&HolderSpec::parse(holder).ok()?),
        }
    }

    /// Half the height (mm) of an inside tool's bar at right angles to the plan view of
    /// [`Tool::holder_parts`], over which that plan is as wide: 0 for a round bar, whose
    /// points farthest from and nearest to the spindle axis lie in the plan. `None` for
    /// external tools and bars without a known body.
    #[must_use]
    pub fn bar_half_height(&self) -> Option<f64> {
        let b = self.bar_body()?;
        Some(if b.round { 0.0 } else { b.h / 2.0 })
    }

    fn bar_hand(&self) -> Hand {
        match &self.kind {
            ToolKind::Turning { holder, .. } => {
                HolderSpec::parse(holder).map_or(Hand::Right, |s| s.hand)
            }
            _ => Hand::Right,
        }
    }

    /// The insert's plan outline about its nose centre, in the frame of
    /// [`CuttingGeometry::outline`] (an external right-hand tool; mirrored in `z` for a
    /// left hand): for a turning tool the whole ISO 1832 shape
    /// ([`InsertSpec::outline`]), its major edge at κr of the holder's ISO 5608 style;
    /// otherwise the cutting outline.
    #[must_use]
    pub fn insert_outline(&self) -> Option<Vec<Zr>> {
        let g = self.geometry().ok()?;
        let ToolKind::Turning { insert, holder, .. } = &self.kind else {
            return Some(g.outline());
        };
        let o = InsertSpec::parse(insert)
            .ok()?
            .outline(g.trail_direction_deg())
            .unwrap_or_else(|| g.outline());
        Some(match HolderSpec::parse(holder).ok()?.hand {
            Hand::Left => o.iter().rev().map(|p| Zr::new(-p.z, p.r)).collect(),
            _ => o,
        })
    }

    /// The holder's body, when known, whether external or not.
    #[must_use]
    pub fn body(&self) -> Option<&HolderBody> {
        match &self.kind {
            ToolKind::Turning { body, .. }
            | ToolKind::Grooving { body, .. }
            | ToolKind::Parting { body, .. }
            | ToolKind::Threading { body, .. } => body.as_ref(),
            ToolKind::FaceGrooving { .. }
            | ToolKind::Drill { .. }
            | ToolKind::CentreDrill { .. } => None,
        }
    }

    /// The drill holder, when configured on a [`ToolKind::Drill`] or a
    /// [`ToolKind::CentreDrill`].
    #[must_use]
    pub fn drill_holder(&self) -> Option<&DrillHolder> {
        match &self.kind {
            ToolKind::Drill { holder, .. } | ToolKind::CentreDrill { holder, .. } => {
                holder.as_ref()
            }
            _ => None,
        }
    }

    /// Station mounting type for this tool (axial or radial turret, toolpost, etc.).
    #[must_use]
    pub fn station_mount(&self) -> StationMountKind {
        match &self.kind {
            ToolKind::Drill {
                holder: Some(h), ..
            }
            | ToolKind::CentreDrill {
                holder: Some(h), ..
            } => h.mount,
            ToolKind::Drill { holder: None, .. } | ToolKind::CentreDrill { holder: None, .. } => {
                StationMountKind::TurretAxial
            }
            ToolKind::Turning { internal: true, .. }
            | ToolKind::Grooving { internal: true, .. }
            | ToolKind::Threading { internal: true, .. } => StationMountKind::TurretAxial,
            _ => StationMountKind::TurretRadial,
        }
    }

    fn holder(&self) -> Option<Holder> {
        if self.is_internal() {
            return Some(Holder::Bar(self.bar_body()?, self.bar_hand()));
        }
        match &self.kind {
            ToolKind::Turning {
                holder,
                internal: false,
                body,
                ..
            } => {
                let spec = HolderSpec::parse(holder).ok()?;
                let g = self.geometry().ok()?;
                let body = match body {
                    Some(b) => b.clone(),
                    None => HolderBody::from_code(&spec)?,
                };
                Some(Holder::Turning(body, g, spec.hand))
            }
            ToolKind::Parting { body: Some(b), .. }
            | ToolKind::Threading {
                internal: false,
                body: Some(b),
                ..
            } if !b.plan.is_empty() => Some(Holder::Measured(b.clone())),
            ToolKind::Drill {
                flute_length,
                holder: Some(dh),
                ..
            } => Some(Holder::Drill(
                dh.clone(),
                dh.effective_stickout(*flute_length),
            )),
            ToolKind::CentreDrill {
                stickout,
                holder: Some(dh),
                ..
            } => Some(Holder::Drill(dh.clone(), dh.effective_stickout(*stickout))),
            _ => None,
        }
    }

    /// `true` for tools working inside a bore.
    #[must_use]
    pub fn is_internal(&self) -> bool {
        match &self.kind {
            ToolKind::Turning { internal, .. }
            | ToolKind::Grooving { internal, .. }
            | ToolKind::Threading { internal, .. } => *internal,
            ToolKind::FaceGrooving { .. }
            | ToolKind::Parting { .. }
            | ToolKind::Drill { .. }
            | ToolKind::CentreDrill { .. } => false,
        }
    }

    /// Nose radius, or 0 when unknown.
    #[must_use]
    pub fn nose_radius(&self) -> f64 {
        self.geometry().map_or(0.0, |g| g.nose_radius)
    }

    /// Short category label.
    #[must_use]
    pub fn category(&self) -> &'static str {
        match &self.kind {
            ToolKind::Turning {
                internal: false, ..
            } => "turning",
            ToolKind::Turning { internal: true, .. } => "boring",
            ToolKind::Grooving { .. } => "grooving",
            ToolKind::FaceGrooving { .. } => "face grooving",
            ToolKind::Parting { .. } => "parting",
            ToolKind::Threading { .. } => "threading",
            ToolKind::Drill { .. } => "drill",
            ToolKind::CentreDrill { .. } => "centre drill",
        }
    }
}

impl CuttingGeometry {
    /// Minor (trailing) cutting edge angle κr' = 180° − κr − εr (ISO 3002-1), degrees.
    #[must_use]
    pub fn minor_entering_angle_deg(&self) -> f64 {
        180.0 - self.entering_angle_deg - self.included_angle_deg
    }

    /// Direction of the major cutting edge from the tip, as an angle from `+z` in the
    /// (z, r) half-plane: `180° − κr`.
    #[must_use]
    pub fn lead_direction_deg(&self) -> f64 {
        180.0 - self.entering_angle_deg
    }

    /// Direction of the minor cutting edge from the tip, from `+z`: equal to κr'.
    #[must_use]
    pub fn trail_direction_deg(&self) -> f64 {
        self.minor_entering_angle_deg()
    }

    /// Steepest descent (degrees below `-z`) the tool can follow without its trailing
    /// edge rubbing: profiles falling faster need another tool or direction.
    #[must_use]
    pub fn max_descent_deg(&self) -> f64 {
        (self.minor_entering_angle_deg() - TRAIL_CLEARANCE_DEG).max(0.0)
    }

    /// Steepest ascent (degrees above `-z`) the leading edge can climb, e.g. 90 for a
    /// tool that can face up a square shoulder.
    #[must_use]
    pub fn max_ascent_deg(&self) -> f64 {
        self.entering_angle_deg.min(90.0)
    }

    /// Closed outline of the cutting part relative to the nose centre, in the
    /// half-plane, for an external tool (mirror `r` for internal tools). Used for
    /// material-removal simulation and gouge checks.
    #[must_use]
    pub fn outline(&self) -> Vec<Zr> {
        let rn = self.nose_radius.max(0.0);
        if self.width > 0.0 && (self.entering_angle_deg - 90.0).abs() < 1e-9 {
            // Blade: a rectangle `width` wide with rounded bottom corners, nose centre at
            // the leading (−z) corner.
            let w = self.width;
            let h = self.edge_length.max(w);
            let mut pts = arc(Zr::new(0.0, 0.0), rn, 180.0, 270.0, 4);
            pts.extend(arc(Zr::new(w - 2.0 * rn, 0.0), rn, 270.0, 360.0, 4));
            pts.push(Zr::new(w - rn, h));
            pts.push(Zr::new(-rn, h));
            return pts;
        }
        let lead = self.lead_direction_deg().to_radians();
        let trail = self.trail_direction_deg().to_radians();
        let l = self.edge_length.max(rn * 2.0 + 0.5);
        // The nose arc spans the outward normals between the two edges.
        let n_lead = lead + std::f64::consts::FRAC_PI_2;
        let n_trail = trail - std::f64::consts::FRAC_PI_2;
        let mut pts = arc(
            Zr::new(0.0, 0.0),
            rn,
            n_lead.to_degrees(),
            (n_trail + std::f64::consts::TAU).to_degrees(),
            8,
        );
        let t_end =
            Zr::new(rn * n_trail.cos(), rn * n_trail.sin()) + Zr::new(trail.cos(), trail.sin()) * l;
        let l_end =
            Zr::new(rn * n_lead.cos(), rn * n_lead.sin()) + Zr::new(lead.cos(), lead.sin()) * l;
        pts.push(t_end);
        pts.push(l_end);
        pts
    }
}

fn arc(c: Zr, r: f64, from_deg: f64, to_deg: f64, n: usize) -> Vec<Zr> {
    if r <= 0.0 {
        return vec![c];
    }
    (0..=n)
        .map(|i| {
            #[allow(clippy::cast_precision_loss)]
            let a = (from_deg + (to_deg - from_deg) * i as f64 / n as f64).to_radians();
            Zr::new(c.z + r * a.cos(), c.r + r * a.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turning(insert: &str, holder: &str) -> Tool {
        Tool {
            id: "t".into(),
            name: "t".into(),
            number: 1,
            kind: ToolKind::Turning {
                insert: insert.into(),
                holder: holder.into(),
                internal: false,
                min_bore_diameter: 0.0,
                body: None,
            },
        }
    }

    #[test]
    fn rough_tool_cannot_plunge_profile_tool_can() {
        let rough = turning("CNMG 120408", "PCLNR 2525M12").geometry().unwrap();
        // Reference: ISO 5608 style L → κr = 95°; ISO 1832 shape C → εr = 80°;
        // ISO 3002-1 κr' = 180 − 95 − 80 = 5°.
        assert!((rough.entering_angle_deg - 95.0).abs() < 1e-9);
        assert!((rough.minor_entering_angle_deg() - 5.0).abs() < 1e-9);
        assert!(rough.max_descent_deg() < 5.0);
        assert!((rough.max_ascent_deg() - 90.0).abs() < 1e-9);
        let finish = turning("VBMT 160404", "SVJBR 2525M16").geometry().unwrap();
        assert!(
            finish.max_descent_deg() > 45.0,
            "{}",
            finish.max_descent_deg()
        );
    }

    #[test]
    fn outline_is_counter_clockwise_and_below_edges() {
        let g = turning("CNMG 120408", "PCLNR 2525M12").geometry().unwrap();
        let o = g.outline();
        assert!(intuicam_geom::lathe::polygon_area(&o).abs() > 1.0);
        // the nose bottom is one nose radius below the centre
        let min_r = o.iter().map(|p| p.r).fold(f64::INFINITY, f64::min);
        assert!((min_r + 0.8).abs() < 0.01, "{min_r}");
    }

    fn boring(holder: &str, body: Option<HolderBody>) -> Tool {
        Tool {
            id: "bar".into(),
            name: "bar".into(),
            number: 1,
            kind: ToolKind::Turning {
                insert: "WCMT06T304".into(),
                holder: holder.into(),
                internal: true,
                min_bore_diameter: 0.0,
                body,
            },
        }
    }

    /// (lowest, highest) `r` of a convex counter-clockwise polygon at `z`.
    fn slice(p: &[Zr], z: f64) -> Option<(f64, f64)> {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            if (a.z - z) * (b.z - z) <= 0.0 && (b.z - a.z).abs() > 1e-12 {
                let r = a.r + (z - a.z) / (b.z - a.z) * (b.r - a.r);
                lo = lo.min(r);
                hi = hi.max(r);
            } else if (a.z - z).abs() < 1e-12 {
                lo = lo.min(a.r);
                hi = hi.max(a.r);
            }
        }
        (lo <= hi).then_some((lo, hi))
    }

    /// The parts' `r` range at `z`, over all parts.
    fn parts_range(parts: &[Vec<Zr>], z: f64) -> Option<(f64, f64)> {
        parts
            .iter()
            .filter_map(|p| slice(p, z))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    fn assert_convex_ccw(parts: &[Vec<Zr>]) {
        for part in parts {
            assert!(intuicam_geom::lathe::polygon_area(part) > 0.0, "CCW");
            for i in 0..part.len() {
                let (a, b, c) = (
                    part[i],
                    part[(i + 1) % part.len()],
                    part[(i + 2) % part.len()],
                );
                let cross = (b.z - a.z) * (c.r - b.r) - (b.r - a.r) * (c.z - b.z);
                assert!(cross > -1e-9, "not convex at {b:?}");
            }
        }
    }

    // Reference: closed form for a bar whose axis is parallel to the spindle axis, offset
    // e from it, of circular section radius a: a point (x, y) lies sqrt(x² + y²) from the
    // axis, so the radial projection is r ∈ [max(0, e − a), e + a]. The ISO 5608:2012
    // §2.2 code S10K-SWUCR06 gives a = 5 mm, l1 = 125 mm (Table 6, K); the tip at
    // r_tip = e + f − rε, f = 7 mm for a 10 mm bar (Hoffmann Group article 260342 10/07,
    // "centre-line offset"), rε = 0.4 mm, as r_tip is the nose centre's radius.
    #[test]
    fn round_bar_projects_to_closed_form_interval() {
        let t = boring("S10K-SWUCR06", None);
        assert!(t.geometry().is_ok());
        for (r_tip, near, far) in [(12.0, 0.4, 10.4), (8.0, 0.0, 6.4), (5.0, 0.0, 6.6)] {
            // e = r_tip − 6.6
            let parts = t.boring_bar_parts(r_tip);
            assert_eq!(parts.len(), 1);
            assert_convex_ccw(&parts);
            let (lo, hi) = slice(&parts[0], 60.0).unwrap();
            assert!((lo - (near - r_tip)).abs() < 1e-12, "{r_tip}: {lo}");
            assert!((hi - (far - r_tip)).abs() < 1e-12, "{r_tip}: {hi}");
            let zs = parts[0].iter().map(|p| p.z);
            assert!((zs.clone().fold(f64::NEG_INFINITY, f64::max) - 124.6).abs() < 1e-12);
            // the front 0.5 mm behind the nose centre: an assumption, no reference
            assert!((zs.fold(f64::INFINITY, f64::min) - 0.5).abs() < 1e-12);
        }
        // a left-hand bar clamps towards −z
        let l = boring("S10K-SWUCL06", None).boring_bar_parts(12.0);
        assert!(l[0]
            .iter()
            .all(|p| p.z <= -0.5 + 1e-12 && p.z >= -124.6 - 1e-12));
        assert_convex_ccw(&l);
        // external tools and non-positive radii give nothing
        assert!(turning("SCMT09T304", "SSSCR1215H09")
            .boring_bar_parts(10.0)
            .is_empty());
        assert!(t.boring_bar_parts(0.0).is_empty());
    }

    // Reference: closed form for a square shank of side 2a (a = 5), axis e from the
    // spindle axis, centred at the cutting edge's height: nearest point at y = 0,
    // max(0, e − a); farthest corner sqrt((e + a)² + a²). Tip on the shank's near-tip
    // face (f = b).
    #[test]
    fn square_bar_projects_nearest_and_farthest_corner() {
        let body = HolderBody {
            h: 10.0,
            b: 10.0,
            f: 10.0,
            l1: 80.0,
            l2: 13.0,
            source: "closed-form test".into(),
            plan: Vec::new(),
            round: false,
        };
        for (r_tip, near, far) in [
            (15.0, 5.0, 15.0_f64.hypot(5.0)), // e = 10
            (8.0, 0.0, 8.0_f64.hypot(5.0)),   // shank spans x ∈ [−2, 8]
            (4.0, 1.0, 6.0_f64.hypot(5.0)),   // x ∈ [−6, 4]: axis inside
        ] {
            let near = if r_tip < 10.0 { 0.0 } else { near };
            let parts = body.internal_parts(r_tip, Hand::Right);
            assert_convex_ccw(&parts);
            let (lo, hi) = slice(&parts[0], 40.0).unwrap();
            assert!((lo - (near - r_tip)).abs() < 1e-12, "{r_tip}: {lo}");
            assert!((hi - (far - r_tip)).abs() < 1e-12, "{r_tip}: {hi}");
        }
    }

    // Reference: Paulimot article 2285 (SWUCR1012J06): minimum bore Ø17, i.e. the tip at
    // r_tip = 8.5; the body measured on the seller's photo (±0.5 mm,
    // tests/reference/tooling/paulimot_holders_photo.json), h = 10 from the code
    // (unverified). Closed form at the minimum bore: shank x ∈ [8.5 − 15.45, 8.5 − 3.45]
    // straddles the axis, so near = 0 and far = sqrt(6.95² + 5²) = 8.563 mm, 0.063 mm
    // beyond the bore wall of 8.5: inside the photo's ±0.5 mm. A Ø18 bore admits it.
    // TODO(measure): re-derive with the owner's caliper measurement of the head.
    #[test]
    fn paulimot_bar_fits_its_minimum_bore() {
        let lib = crate::ToolLibrary::paulimot_12mm_with_drills();
        let bar = lib.get("swucr-1012").unwrap();
        let ToolKind::Turning {
            min_bore_diameter, ..
        } = &bar.kind
        else {
            panic!("boring bar");
        };
        assert_eq!(*min_bore_diameter, 17.0);
        let r_min = min_bore_diameter / 2.0;
        let parts = bar.boring_bar_parts(r_min);
        assert!(!parts.is_empty());
        assert_convex_ccw(&parts);
        let r_max = parts
            .iter()
            .flatten()
            .map(|p| p.r)
            .fold(f64::NEG_INFINITY, f64::max);
        let r_low = parts
            .iter()
            .flatten()
            .map(|p| p.r)
            .fold(f64::INFINITY, f64::min);
        assert!(
            (r_max - (6.95_f64.hypot(5.0) - r_min)).abs() < 1e-9,
            "{r_max}"
        );
        assert!(r_max <= 0.5, "far side {r_max} beyond the photo tolerance");
        assert!((r_low + r_min).abs() < 1e-9, "reaches the axis: {r_low}");
        // shank length: the plan ends at 105.8 (l1 106 measured)
        let z_max = parts.iter().flatten().map(|p| p.z).fold(0.0, f64::max);
        assert!((z_max - 105.8).abs() < 1e-9);
        // a Ø18 bore admits it outright
        let p18 = bar.boring_bar_parts(9.0);
        assert!(p18.iter().flatten().all(|p| p.r <= 1e-9), "Ø18");
    }

    // Reference: radial projection of a 3D solid maps every surface point (x, y, z) to
    // (z, sqrt(x² + y²)); dense surface samples must lie inside the parts and reach their
    // bounds (as `drill_holder` radial_projection_matches_dense_3d_surface_oracle).
    #[test]
    fn bar_projection_matches_dense_3d_surface_oracle() {
        let n: u32 = 60;
        let lerp = |a: f64, b: f64, i: u32| a + (b - a) * f64::from(i) / f64::from(n);
        // (x_lo, x_hi, y half) of the section at s, as the bar's own definition
        type Section = Box<dyn Fn(f64) -> (f64, f64, f64)>;
        let lib = crate::ToolLibrary::paulimot_12mm_with_drills();
        let paulimot = lib.get("swucr-1012").unwrap().clone();
        let rows = paulimot.body().unwrap().plan.clone();
        let r_p = 8.5;
        let sec_p: Section = Box::new(move |s: f64| {
            // the plan's rows interpolated; at a step the later row
            let i = rows
                .windows(2)
                .position(|w| s >= w[0][0] && s <= w[1][0] && w[1][0] > w[0][0])
                .unwrap();
            let (a, b) = (rows[i], rows[i + 1]);
            let t = (s - a[0]) / (b[0] - a[0]);
            let c = |k: usize| a[k] + t * (b[k] - a[k]);
            (r_p - c(2), r_p - c(1), 5.0)
        });
        let cases: Vec<(Tool, f64, Vec<f64>, Section, bool)> = vec![
            (
                paulimot,
                r_p,
                (0..=n).map(|i| lerp(1.5, 105.8, i)).collect(),
                sec_p,
                false,
            ),
            (
                boring("S10K-SWUCR06", None),
                12.0,
                (0..=n).map(|i| lerp(0.5, 124.6, i)).collect(),
                Box::new(|_| (0.4, 10.4, 5.0)),
                true,
            ),
        ];
        for (tool, r_tip, zs, sec, round) in cases {
            let parts = tool.boring_bar_parts(r_tip);
            assert!(!parts.is_empty());
            // surface samples: side faces and top/bottom faces along s, and the end caps
            let mut samples: Vec<(f64, f64)> = Vec::new();
            for &s in &zs {
                let (x0, x1, hh) = sec(s);
                for i in 0..=n {
                    if round {
                        let a = std::f64::consts::TAU * f64::from(i) / f64::from(n);
                        let (cx, a_r) = ((x0 + x1) / 2.0, (x1 - x0) / 2.0);
                        samples.push((s, (cx + a_r * a.cos()).hypot(a_r * a.sin())));
                    } else {
                        let x = lerp(x0, x1, i);
                        let y = lerp(-hh, hh, i);
                        samples.push((s, x.hypot(hh)));
                        samples.push((s, x.hypot(-hh)));
                        samples.push((s, x0.hypot(y)));
                        samples.push((s, x1.hypot(y)));
                    }
                }
            }
            for &(z, r) in &samples {
                let (lo, hi) = parts_range(&parts, z).unwrap_or_else(|| panic!("z {z}"));
                assert!(
                    r - r_tip >= lo - 1e-9 && r - r_tip <= hi + 1e-9,
                    "sample z={z:.3} r={r:.4} outside [{:.4}, {:.4}]",
                    lo + r_tip,
                    hi + r_tip
                );
            }
            // tight: at every sampled station the part's far bound equals the sampled
            // maximum there, and the global nearest distance agrees
            let max_gap = zs
                .iter()
                .map(|&z| {
                    let top = samples
                        .iter()
                        .filter(|(sz, _)| (sz - z).abs() < 1e-9)
                        .map(|s| s.1)
                        .fold(f64::NEG_INFINITY, f64::max);
                    let (_, hi) = parts_range(&parts, z).unwrap();
                    hi + r_tip - top
                })
                .fold(0.0_f64, f64::max);
            assert!(max_gap < 5e-3, "far bound loose by {max_gap}");
            let near = samples.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
            let part_near = parts
                .iter()
                .flatten()
                .map(|p| p.r + r_tip)
                .fold(f64::INFINITY, f64::min);
            // the sampled surface misses y = 0 inside the bar when it crosses the axis
            assert!(part_near <= near + 1e-9);
            if round {
                assert!((part_near - near).abs() < 1e-2, "{part_near} vs {near}");
            }
        }
    }
}
