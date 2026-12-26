//! Where the scanner's carriage has to stop, so that [`gdt`](crate::gdt) can judge form and
//! run-out.
//!
//! While the carriage moves, IntuiSCAN sees a section from about a dozen angles. Roundness,
//! cylindricity and run-out are only proved with two sections seen from 105 angles
//! ([`FORM_GAP`]). So the scan stops at a few places on every outside cylinder with such a
//! tolerance and on its datum, at a spindle speed that shows every frame another angle.
//!
//! * **Places.** [`PER_CYLINDER`] on each cylinder, spread over all of it that is clear of
//!   steps, threads and the chuck: the farther apart, the better they give its axis.
//! * **Speed.** At most speeds the frames soon see the same angles again: 25 of them at
//!   600 /min and 125 frames/s. The speed taken needs the fewest frames for no gap to be
//!   wider than [`FORM_GAP`], also when the spindle is off by up to [`SPEED_ERROR`].
//! * **When to go on.** A spindle may be off by more, and no speed allows for much: within
//!   any band of `w` turns per frame there is a fraction with a denominator of about
//!   `1/√w`, where only that many angles are seen (Dirichlet's approximation theorem). So
//!   `frames` is the plan, not the proof: the scan has to stay until the spindle encoder
//!   shows no gap wider than [`ScanStops::max_gap_rad`], and change the speed a little when
//!   that does not happen.
//!
//! No standard is known to the authors that fixes the number of sections; it is this
//! module's choice. Nothing here moves a machine.

use std::f64::consts::PI;

use intuicam_analysis::features::Side;
use intuicam_analysis::TurnProfile;
use intuicam_geom::exact::{
    ExactSection, GeometricCharacteristic as G, GeometricSpecification, GeometricTolerance,
};
use serde::{Deserialize, Serialize};

use crate::gdt::{cylinders, Cylinder, FORM_GAP};
use crate::scan::{radius_range, STEP_MM};

/// Stops on each cylinder where they fit: two are needed, the third is there for one that
/// the scanner flags.
pub const PER_CYLINDER: usize = 3;

/// Distance (mm) of a stop from the next step, thread or end: IntuiSCAN's line of pixels is
/// 0.4 mm high on the part (200 µm at a magnification of 0.5, its `params/tls2.yaml`), and
/// the sample next to a step is left out.
pub const CLEAR: f64 = 0.5;

/// Smallest distance (mm) between two stops: they have to be different samples.
const APART: f64 = 0.5;

/// Relative error of the spindle speed that `frames` allows for: ±0.2 /min at 600 /min
/// (assumption, no lathe measured).
pub const SPEED_ERROR: f64 = 0.0003;

/// How far the planned speed may be from the wanted one.
const SPEED_RANGE: f64 = 0.1;

/// Speeds tried on each side of the wanted one.
const SPEED_STEPS: u32 = 100;

/// Most frames of a stop (6 s at 125 frames/s).
const MOST_FRAMES: u32 = 750;

/// Stops are at multiples of this (mm). IntuiSCAN sorts frames into samples centred on the
/// multiples of its spacing (0.1 by default, 0.2 in the simulated scans): at a border
/// between two, a trembling carriage would split the angles of a stop.
const GRID: f64 = 0.2;

/// The scanner and the spindle during the stops.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StopOptions {
    /// Frames per second (IntuiSCAN TLS-2e: 125).
    pub frame_rate_hz: f64,
    /// Wanted spindle speed (1/min).
    pub rpm: f64,
    /// The scanner sees nothing behind this `z` (mm), such as the chuck's face with room for
    /// the scanner.
    pub back_limit: Option<f64>,
}

impl Default for StopOptions {
    fn default() -> Self {
        Self {
            frame_rate_hz: 125.0,
            rpm: 600.0,
            back_limit: None,
        }
    }
}

/// One place where the carriage stops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    /// Where (mm, ISO 841, 0 on the finished front face).
    pub z: f64,
    /// Planned diameter there (mm).
    pub diameter: f64,
}

/// A tolerance or datum the stops cannot serve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotServed {
    /// As the report names the tolerance ([`GeometryCheck::label`](crate::gdt::GeometryCheck::label)).
    pub tolerance: String,
    /// Why not.
    pub why: String,
}

/// The stops of one scan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanStops {
    /// The places, back to front as the scan runs.
    pub stops: Vec<Stop>,
    /// Spindle speed during the stops (1/min).
    pub rpm: f64,
    /// Frames to take at each.
    pub frames: u32,
    /// Widest gap (rad) between the angles seen before the scan may go on (module docs).
    pub max_gap_rad: f64,
    /// Time of each (s).
    pub dwell_s: f64,
    /// Tolerances that need form and will not get it.
    pub not_served: Vec<NotServed>,
}

/// Why there is no plan.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error, Serialize, Deserialize)]
pub enum StopError {
    /// The frame rate or the speed is not a positive number.
    #[error("the frame rate and the spindle speed must be positive")]
    Options,
    /// No speed near the wanted one shows enough angles.
    #[error("no spindle speed near {0} /min shows a section from enough angles; try a slower one")]
    Speed(f64),
}

/// Whether `t` needs the form of its sections.
fn needs_form(t: &GeometricTolerance) -> bool {
    matches!(
        t.characteristic,
        G::Roundness | G::Cylindricity | G::CircularRunout | G::TotalRunout
    )
}

/// Widest gap (rad) between neighbouring angles of `frames` frames, `turns` turns apart.
#[must_use]
pub fn widest_gap(turns: f64, frames: u32) -> f64 {
    let mut at: Vec<f64> = (0..frames)
        .map(|i| (f64::from(i) * turns).rem_euclid(1.0))
        .collect();
    at.sort_by(f64::total_cmp);
    let (Some(first), Some(last)) = (at.first(), at.last()) else {
        return 2.0 * PI;
    };
    let round = first + 1.0 - last;
    2.0 * PI * at.windows(2).map(|w| w[1] - w[0]).fold(round, f64::max)
}

/// Whether `frames` frames show the form at every speed within [`SPEED_ERROR`] of `turns`
/// per frame.
fn shows_form(turns: f64, frames: u32) -> bool {
    if widest_gap(turns, frames) > FORM_GAP {
        return false;
    }
    // so fine that the last frame moves by a tenth of the gap from one step to the next
    let drift = 2.0 * PI * SPEED_ERROR * turns * f64::from(frames);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let steps = (drift / (0.1 * FORM_GAP)).ceil().max(1.0) as u32;
    (1..=steps).all(|i| {
        let off = SPEED_ERROR * f64::from(i) / f64::from(steps);
        widest_gap(turns * (1.0 + off), frames) <= FORM_GAP
            && widest_gap(turns * (1.0 - off), frames) <= FORM_GAP
    })
}

/// The fewest frames, and the spindle speed (1/min) nearest to `rpm`, that show a section's
/// form.
///
/// # Errors
///
/// [`StopError`] when the numbers are not positive or no such speed is near.
pub fn speed(frame_rate_hz: f64, rpm: f64) -> Result<(f64, u32), StopError> {
    let good = |v: f64| v.is_finite() && v > 0.0;
    if !good(frame_rate_hz) || !good(rpm) {
        return Err(StopError::Options);
    }
    let wanted = rpm / 60.0 / frame_rate_hz;
    // from 105 angles up; more than MOST_FRAMES are not worth the wait
    for frames in (105..=MOST_FRAMES).step_by(15) {
        for i in 0..=SPEED_STEPS {
            let off = SPEED_RANGE * f64::from(i) / f64::from(SPEED_STEPS);
            for turns in [wanted * (1.0 + off), wanted * (1.0 - off)] {
                if shows_form(turns, frames) {
                    return Ok((turns * 60.0 * frame_rate_hz, frames));
                }
            }
        }
    }
    Err(StopError::Speed(rpm))
}

/// Up to [`PER_CYLINDER`] places on `c`.
fn places(
    c: &Cylinder,
    planned: &TurnProfile,
    thread_zones: &[[f64; 4]],
    back_limit: Option<f64>,
) -> Vec<f64> {
    let back = c
        .back
        .max(-planned.length)
        .max(back_limit.unwrap_or(f64::NEG_INFINITY))
        + CLEAR;
    let front = c.front.min(0.0) - CLEAR;
    if front < back {
        return Vec::new();
    }
    let clear = |z: f64| {
        radius_range(&planned.outer, z - CLEAR, z + CLEAR).is_some_and(|(lo, hi)| {
            hi - lo <= STEP_MM && (0.5 * (lo + hi) - c.radius).abs() < crate::gdt::SAME_RADIUS
        }) && !thread_zones.iter().any(|t| {
            z >= t[0].min(t[1]) - CLEAR
                && z <= t[0].max(t[1]) + CLEAR
                && c.radius >= t[2].min(t[3]) - 0.5
                && c.radius <= t[2].max(t[3]) + 0.5
        })
    };
    #[allow(clippy::cast_possible_truncation)]
    let (first, last) = (
        (back / GRID - 1e-6).ceil() as i32,
        (front / GRID + 1e-6).floor() as i32,
    );
    let free: Vec<f64> = (first..=last)
        .map(|i| f64::from(i) * GRID)
        .filter(|z| clear(*z))
        .collect();
    let (Some(&first), Some(&last)) = (free.first(), free.last()) else {
        return Vec::new();
    };
    let mut out: Vec<f64> = Vec::new();
    for i in 0..PER_CYLINDER {
        #[allow(clippy::cast_precision_loss)]
        let want = first + (last - first) * i as f64 / (PER_CYLINDER - 1) as f64;
        let nearest = free
            .iter()
            .copied()
            .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()));
        if let Some(z) = nearest {
            if out.iter().all(|o| (o - z).abs() >= APART) {
                out.push(z);
            }
        }
    }
    out
}

/// The outside cylinders `t` and its datum are on.
fn needed(
    t: &GeometricTolerance,
    spec: &GeometricSpecification,
    section: Option<&ExactSection>,
    planned: &TurnProfile,
) -> Result<Vec<Cylinder>, String> {
    let outside = |faces: &[usize], what: &str| {
        let c = cylinders(faces, section, planned).map_err(|on| format!("{what} is on {on}"))?;
        if c.iter().any(|c| c.side == Side::Inner) {
            return Err(format!(
                "{what} is in a bore, which the scanner does not see"
            ));
        }
        Ok(c)
    };
    if let Some(why) = crate::gdt::doubtful_unit(t) {
        return Err(why);
    }
    let mut out = outside(&t.face_indices, "it")?;
    if matches!(t.characteristic, G::CircularRunout | G::TotalRunout) {
        let [only] = t.datums.as_slice() else {
            return Err("only one datum, single or common, is evaluated".into());
        };
        for letter in only.split('-') {
            let d = spec
                .datums
                .iter()
                .find(|d| d.letter == letter)
                .ok_or_else(|| format!("the model has no datum {letter}"))?;
            out.extend(outside(&d.face_indices, &format!("datum {letter}"))?);
        }
    }
    Ok(out)
}

/// Plans the stops for the tolerances of `spec`. Without one that needs them the list is
/// empty.
///
/// # Errors
///
/// [`StopError`], from [`speed`].
pub fn plan(
    spec: &GeometricSpecification,
    section: Option<&ExactSection>,
    planned: &TurnProfile,
    thread_zones: &[[f64; 4]],
    options: StopOptions,
) -> Result<ScanStops, StopError> {
    let (rpm, frames) = speed(options.frame_rate_hz, options.rpm)?;
    let mut stops: Vec<Stop> = Vec::new();
    let mut not_served = Vec::new();
    for t in spec.tolerances.iter().filter(|t| needs_form(t)) {
        let found = needed(t, spec, section, planned).and_then(|on| {
            on.into_iter()
                .map(|c| {
                    let z = places(&c, planned, thread_zones, options.back_limit);
                    if z.len() < 2 {
                        return Err(format!(
                            "no room for two stops on Ø{:.3} at z {:.2} to {:.2}",
                            2.0 * c.radius,
                            c.front,
                            c.back
                        ));
                    }
                    Ok(z.into_iter().map(move |z| Stop {
                        z,
                        diameter: 2.0 * c.radius,
                    }))
                })
                .collect::<Result<Vec<_>, _>>()
        });
        match found {
            Ok(on) => {
                for s in on.into_iter().flatten() {
                    if stops.iter().all(|o| (o.z - s.z).abs() > 1e-6) {
                        stops.push(s);
                    }
                }
            }
            Err(why) => not_served.push(NotServed {
                tolerance: crate::gdt::label(t),
                why,
            }),
        }
    }
    stops.sort_by(|a, b| a.z.total_cmp(&b.z));
    Ok(ScanStops {
        stops,
        rpm,
        frames,
        max_gap_rad: FORM_GAP,
        dwell_s: f64::from(frames) / options.frame_rate_hz,
        not_served,
    })
}
