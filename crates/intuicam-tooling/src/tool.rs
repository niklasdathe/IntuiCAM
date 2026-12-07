//! Cutting tools and their cutting outline in the lathe half-plane.
//!
//! Conventions (see [`intuicam_geom::lathe`]): `z` runs from the chuck towards the
//! tailstock, `r` is the radius. An external turning tool sits outside the part
//! (`+r` side) and its main edge faces `-z`, the usual direction of feed. Internal tools
//! (boring bars) are the same picture mirrored in `r`: their body is towards the axis.

use crate::drill_holder::{DrillHolder, StationMountKind};
use crate::holder::HolderBody;
use crate::iso::{Hand, HolderSpec, InsertSpec, IsoError};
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
    },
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
            } => CuttingGeometry {
                nose_radius: *corner_radius,
                entering_angle_deg: 90.0,
                included_angle_deg: 0.0,
                edge_length: *max_depth,
                width: *width,
                internal: *internal,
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
                ..
            } => {
                let half = profile_angle_deg / 2.0;
                CuttingGeometry {
                    nose_radius: 0.05,
                    entering_angle_deg: 90.0 - half,
                    included_angle_deg: *profile_angle_deg,
                    edge_length: 3.0,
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
        })
    }

    /// Radial projection of a tool's holder about its reference point: for an external
    /// turning tool from its measured body or else its ISO 5608 code (see
    /// [`HolderBody::outline`]); for a parting or threading tool from its measured plan
    /// ([`HolderBody::plan_outline`], kept whole: the photographed holder there excludes
    /// the insert); for a drill from its [`DrillHolder`] (chuck, ER collet holder, or
    /// Morse taper). `None` for boring bars (a bar's radial projection depends on its
    /// height; [`ToolKind::Turning::min_bore_diameter`] bounds it) and tools without a
    /// known body.
    #[must_use]
    pub fn holder_outline(&self) -> Option<Vec<Zr>> {
        let p = match self.holder()? {
            Holder::Turning(body, g, hand) => body.outline(&g, hand),
            Holder::Measured(body) => body.plan_outline(None),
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
            Some(Holder::Drill(dh, stickout)) => dh.parts(stickout),
            None => Vec::new(),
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
            | ToolKind::Parting { body, .. }
            | ToolKind::Threading { body, .. } => body.as_ref(),
            ToolKind::Grooving { .. } | ToolKind::Drill { .. } => None,
        }
    }

    /// The drill holder, when configured on a [`ToolKind::Drill`].
    #[must_use]
    pub fn drill_holder(&self) -> Option<&DrillHolder> {
        match &self.kind {
            ToolKind::Drill { holder, .. } => holder.as_ref(),
            _ => None,
        }
    }

    /// Station mounting type for this tool (axial or radial turret, toolpost, etc.).
    #[must_use]
    pub fn station_mount(&self) -> StationMountKind {
        match &self.kind {
            ToolKind::Drill {
                holder: Some(h), ..
            } => h.mount,
            ToolKind::Drill { holder: None, .. } => StationMountKind::TurretAxial,
            ToolKind::Turning { internal: true, .. }
            | ToolKind::Grooving { internal: true, .. }
            | ToolKind::Threading { internal: true, .. } => StationMountKind::TurretAxial,
            _ => StationMountKind::TurretRadial,
        }
    }

    fn holder(&self) -> Option<Holder> {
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
            ToolKind::Parting { .. } | ToolKind::Drill { .. } => false,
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
            ToolKind::Parting { .. } => "parting",
            ToolKind::Threading { .. } => "threading",
            ToolKind::Drill { .. } => "drill",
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
}
