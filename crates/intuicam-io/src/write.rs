//! Writing turned parts as STEP: a closed (z, r) section revolved a full turn about the
//! `z` axis in the solidcore kernel and written as AP242 by solidcore-step.

use std::f64::consts::PI;

use intui_model::{Profile, SegmentKind};
use intuicam_geom::lathe::Zr;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_step::write::product::{bodies, ExportBody, Header};

/// Why a section could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriteError {
    /// The kernel could not revolve the section.
    #[error("cannot revolve the section: {0}")]
    Revolve(String),
    /// The solid could not be written as STEP.
    #[error("cannot write STEP: {0}")]
    Step(String),
    /// The outline is none, or a stretch of it was never seen.
    #[error("no solid: {0}")]
    Outline(String),
}

/// The AP242 exchange structure of the part with this outline, its arcs as true arcs
/// (`toroidal_surface`). The `z` axis of the file is that of the part.
///
/// # Errors
///
/// [`WriteError`] when the outline does not close or is not known everywhere, and when the
/// kernel cannot build or write the solid.
pub fn profile_step(
    profile: &Profile,
    name: &str,
    description: &str,
) -> Result<String, WriteError> {
    let outline = profile
        .outline()
        .map_err(|e| WriteError::Outline(e.to_string()))?;
    let mut curves = Vec::new();
    for s in outline {
        let ([z0, r0], [z1, r1]) = (s.start, s.end);
        let centre = match s.segment.kind {
            SegmentKind::Axis => continue, // bounds no face
            SegmentKind::Unseen { .. } => {
                return Err(WriteError::Outline(format!(
                    "nobody knows the shape from z {z0} to {z1} mm"
                )))
            }
            _ => s.centre,
        };
        let Some([z, r]) = centre else {
            curves.push(Curve::Line {
                start: [r0, 0.0, z0],
                end: [r1, 0.0, z1],
            });
            continue;
        };
        // the angle grows from x towards z about -y; the other way round it is about +y
        let angle = |turn: f64, z1: f64, r1: f64| (turn * (z1 - z)).atan2(r1 - r);
        let sweep = |turn| (angle(turn, z1, r1) - angle(turn, z0, r0)).rem_euclid(2.0 * PI);
        let turn = if sweep(1.0) < PI { 1.0 } else { -1.0 };
        let start = angle(turn, z0, r0);
        curves.push(Curve::Arc {
            center: [r, 0.0, z],
            axis: [0.0, -turn, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: (z0 - z).hypot(r0 - r),
            start,
            end: start + sweep(turn),
        });
    }
    body_step(&revolved(&curves)?, name, description)
}

/// The AP242 exchange structure of the solid made by revolving `section` (closed, in
/// (z, r), mm) about the `z` axis. Edges on the axis are left out: they bound no face.
///
/// # Errors
///
/// [`WriteError`] when the kernel cannot build or write the solid.
pub fn revolved_section_step(
    section: &[Zr],
    name: &str,
    description: &str,
) -> Result<String, WriteError> {
    body_step(&revolve_section(section)?, name, description)
}

fn body_step(
    body: &solidcore_ops::Body,
    name: &str,
    description: &str,
) -> Result<String, WriteError> {
    let (record, _) = body
        .to_record()
        .map_err(|e| WriteError::Revolve(format!("{e:?}")))?;
    bodies(
        vec![ExportBody {
            name: name.into(),
            record: &record,
            color: None,
            faces: vec![],
            layer: String::new(),
            material: None,
        }],
        &Header {
            file_name: format!("{name}.step"),
            description: description.into(),
            preprocessor_version: "solidcore-step".into(),
            originating_system: "IntuiCAM".into(),
            ..Header::default()
        },
    )
    .map_err(|e| WriteError::Step(format!("{e:?}")))
}

/// The solid made by revolving `section` (closed, in (z, r), mm) a full turn about the `z`
/// axis. Edges on the axis are left out: they bound no face.
///
/// # Errors
///
/// [`WriteError::Revolve`] when the kernel cannot build the solid.
pub fn revolve_section(section: &[Zr]) -> Result<solidcore_ops::Body, WriteError> {
    let n = section.len();
    let curves: Vec<Curve> = (0..n)
        .map(|i| (section[i], section[(i + 1) % n]))
        .filter(|(a, b)| a.r > 0.0 || b.r > 0.0)
        .map(|(a, b)| Curve::Line {
            start: [a.r, 0.0, a.z],
            end: [b.r, 0.0, b.z],
        })
        .collect();
    revolved(&curves)
}

fn revolved(curves: &[Curve]) -> Result<solidcore_ops::Body, WriteError> {
    revolve(curves, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false)
        .map_err(|e| WriteError::Revolve(format!("{e:?}")))
}
