//! IntuiCAM's bench: the whole workflow run on many turned parts, every result compared
//! with an outside reference (issue #184).
//!
//! Parts come from a seeded generator that records how each part was built, so the
//! analysis, the plan and the program can be checked against ground truth: the section
//! against the constructed one, the volume against Pappus's theorem, the features
//! against the constructed ISO 14649-12 features, the toolpaths against the finished
//! section, the material left in corners against the closed-form corner area.

pub mod case;
pub mod check;
pub mod corpus;
pub mod fits;
pub mod generate;
pub mod order;
pub mod process;
pub mod process_svg;
pub mod readback;
pub mod real;
pub mod reference_jobs;
pub mod refusal;
pub mod report;
pub mod rng;
pub mod robust;
pub mod svg;
pub mod threads;
pub mod unmakeable;

pub use case::{run_case, CaseOptions, CaseReport, CaseRun};
pub use check::{CheckResult, Status};
pub use generate::{generate, GeneratedPart, GeneratorOptions, TrueFeature};
pub use report::{BenchReport, CheckSummary};
