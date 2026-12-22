//! ISO 286 fits on generated parts: a tolerance class on some of the cylinders, as a
//! drawing's `Ø20 h6` or `Ø16 H7` callout would put there. The model keeps the nominal
//! diameter; the program must bring the cylinder into the class's zone, which the `fit`
//! check of [`crate::process`] measures.
//!
//! The classes are first choices of ISO 286-1:2019-09, 4.4 (Figures 10 and 11), from
//! grade IT6 up for shafts and IT7 up for holes: finer ones are ground.

use intuicam_analysis::features::Side;
use intuicam_analysis::FeatureKind;
use intuicam_cam::FitRequest;
use intuicam_tooling::ToleranceClass;

use crate::generate::GeneratedPart;
use crate::rng::Rng;

/// Shaft classes put on outer cylinders.
pub const SHAFTS: [&str; 7] = ["g6", "h6", "js6", "k6", "f7", "h7", "h9"];
/// Hole classes put on through bores (a blind hole here is drilled to size, which holds
/// no IT7).
pub const HOLES: [&str; 3] = ["H7", "G7", "H8"];

/// Tolerance classes for `part`, each cylinder diameter getting one with chance
/// `probability`, drawn from their own stream of the seed so that the part itself does
/// not change. The cylinder a thread is cut on gets none.
#[must_use]
pub fn choose(part: &GeneratedPart, probability: f64) -> Vec<FitRequest> {
    let mut rng = Rng::new(part.seed ^ 0x0286_F175);
    let mut out: Vec<FitRequest> = Vec::new();
    for f in &part.features {
        if f.kind != FeatureKind::Diameter {
            continue;
        }
        let threaded = part
            .thread
            .as_ref()
            .is_some_and(|t| (t.diameter - f.d_max).abs() < 1e-6);
        let class = match f.side {
            Side::Outer => rng.pick(&SHAFTS),
            Side::Inner => rng.pick(&HOLES),
        };
        if !rng.chance(probability) || threaded || f.side == Side::Inner && !part.through_bore {
            continue;
        }
        let Some(fit) = ToleranceClass::parse(class).and_then(|c| FitRequest::new(f.d_max, c))
        else {
            continue;
        };
        if out
            .iter()
            .all(|o| o.diameter_um != fit.diameter_um || o.side() != fit.side())
        {
            out.push(fit);
        }
    }
    out
}
