//! # intuicam-step
//!
//! A dependency-free reader for STEP files (ISO 10303-21 "Part 21" exchange
//! structure) with the boundary-representation subset of AP203, AP214 and AP242.
//!
//! Two layers, usable separately:
//!
//! - [`part21`]: a generic Part 21 parser producing an instance graph of
//!   [`part21::Record`]s. It knows nothing about geometry.
//! - [`reader`]: interprets that graph — units, assembly placements, solids,
//!   shells, faces, edges, curves and surfaces — into an
//!   [`intuicam_geom::brep::BrepModel`].
//!
//! ```no_run
//! let bytes = std::fs::read("part.step").unwrap();
//! let model = intuicam_step::read_step(&bytes).unwrap();
//! println!("{} bodies", model.bodies.len());
//! ```

pub mod part21;
pub mod reader;

pub use reader::read_step;

/// Errors of STEP reading.
#[derive(Debug, thiserror::Error)]
pub enum StepError {
    /// The exchange structure is malformed.
    #[error("STEP syntax error at byte {offset}: {message}")]
    Syntax {
        /// Byte offset of the problem.
        offset: usize,
        /// Description.
        message: String,
    },
    /// The file parsed but holds no usable B-rep geometry.
    #[error("no B-rep geometry found in STEP file")]
    NoGeometry,
}
