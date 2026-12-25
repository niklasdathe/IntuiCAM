//! Writing turned parts as STEP: a closed (z, r) section revolved a full turn about the
//! `z` axis in the solidcore kernel and written as AP242 by solidcore-step.

use std::f64::consts::PI;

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
    let body = revolve_section(section)?;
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
    revolve(&curves, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false)
        .map_err(|e| WriteError::Revolve(format!("{e:?}")))
}
