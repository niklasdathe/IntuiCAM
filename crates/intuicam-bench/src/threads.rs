//! Threads on generated parts: an ISO 261 coarse-pitch metric thread on an outer
//! cylinder, drawn at the nominal diameter (ISO 724: basic dimensions of the thread),
//! with a thread undercut behind it on the shoulder side (DIN 76-1 form A), and the
//! `thread` check that reads the posted program back.
//!
//! References:
//!
//! - ISO 261: coarse pitch `P` for each nominal diameter `d` (the table is
//!   `intuicam_tooling::thread::COARSE`; the pitches checked here are the standard's).
//! - ISO 724: the basic thread dimensions; a thread is modelled at its major diameter.
//! - DIN 76-1 form A (external thread undercut, "Gewindefreistich"): bottom diameter
//!   `dg = d − x(P)`, width `g2 ≈ 3·P`. The offsets `x(P)` below are transcribed from
//!   memory of the standard's table and are **unverified**: DIN 76-1 is paywalled and
//!   no copy was at hand. The undercut is drawn rectangular (the standard's form A has a
//!   30° flank and a root radius `r`, left out here); the width is never less than the
//!   3 mm of the narrowest grooving blade in the built-in libraries.
//! - ISO 6983-1 / LinuxCNC G33, Fanuc G32: the lead of a threading move is the pitch.

use intuicam_nc::{MotionKind, NcProgram};
use intuicam_project::Job;
use intuicam_tooling::thread::coarse_pitch;
use intuicam_tooling::MetricThread;
use serde::{Deserialize, Serialize};

use crate::check::CheckResult;

/// DIN 76-1 form A, external thread: `(P, x)` with the undercut diameter `dg = d − x`
/// (mm). **Unverified** (see the module docs).
pub const DIN_76_1_A: [(f64, f64); 12] = [
    (1.0, 1.6),
    (1.25, 2.0),
    (1.5, 2.3),
    (1.75, 2.6),
    (2.0, 3.0),
    (2.5, 3.7),
    (3.0, 4.4),
    (3.5, 5.0),
    (4.0, 5.7),
    (4.5, 6.4),
    (5.0, 7.0),
    (5.5, 7.7),
];

/// Narrowest grooving blade of the built-in tool libraries (mm): an undercut is never
/// drawn narrower than this, or no blade could cut it.
pub const NARROWEST_BLADE: f64 = 3.0;

/// ISO 261 coarse-series nominal diameters (mm) a thread is put on: 8 mm to 42 mm.
pub const NOMINAL_DIAMETERS: [f64; 15] = [
    8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 27.0, 30.0, 33.0, 36.0, 39.0, 42.0,
];

/// A thread as it was constructed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrueThread {
    /// Nominal diameter `d` (mm), the diameter the cylinder is drawn at.
    pub diameter: f64,
    /// Coarse pitch `P` (mm), ISO 261.
    pub pitch: f64,
    /// Front end of the threaded length (mm, setup `z`).
    pub z_front: f64,
    /// Back end of the cylinder, where the undercut starts.
    pub z_rim: f64,
    /// Back end of the undercut.
    pub z_undercut_end: f64,
    /// Diameter at the bottom of the undercut (DIN 76-1 `dg`).
    pub undercut_diameter: f64,
    /// Requested thread length from the front (mm); `None`: the whole cylinder.
    pub length: Option<f64>,
}

impl TrueThread {
    /// The thread's designation, `M20x2.5`.
    #[must_use]
    pub fn designation(&self) -> String {
        format!("M{}x{}", self.diameter, self.pitch)
    }
}

/// DIN 76-1 form A offset `x` (mm) for pitch `p`, `None` if the table has no such pitch.
#[must_use]
pub fn undercut_offset(p: f64) -> Option<f64> {
    DIN_76_1_A
        .iter()
        .find(|(q, _)| (q - p).abs() < 1e-9)
        .map(|(_, x)| *x)
}

/// Width of the thread undercut for pitch `p` (mm): `3·P` rounded to 0.5 mm, at least
/// [`NARROWEST_BLADE`].
#[must_use]
pub fn undercut_width(p: f64) -> f64 {
    ((3.0 * p / 0.5).round() * 0.5).max(NARROWEST_BLADE)
}

/// ISO 261 coarse pitch with a DIN 76-1 entry for the nominal diameter `d`.
#[must_use]
pub fn pitch_with_undercut(d: f64) -> Option<(f64, f64)> {
    let p = coarse_pitch(d)?;
    undercut_offset(p).map(|x| (p, x))
}

/// A thread chosen for a cylinder of a part being generated.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chosen {
    /// Index of the cylinder (front to back).
    pub index: usize,
    /// Nominal diameter `d` (mm).
    pub diameter: f64,
    /// ISO 261 coarse pitch (mm).
    pub pitch: f64,
    /// DIN 76-1 offset `x`: the undercut diameter is `d − x`.
    pub offset: f64,
    /// Undercut width (mm).
    pub undercut_width: f64,
    /// Requested thread length (mm).
    pub length: Option<f64>,
}

impl Chosen {
    /// Depth of the undercut below the cylinder (mm).
    pub(crate) fn undercut_depth(&self) -> f64 {
        self.offset / 2.0
    }

    /// Shortest cylinder that holds a thread of useful length and its undercut (mm).
    pub(crate) fn min_land(&self) -> f64 {
        self.undercut_width + (5.0 * self.pitch).max(12.0)
    }
}

/// Decides, from its own stream of the seed, whether one of the cylinders `radii` (front
/// to back) gets a thread, and which. The cylinder must have a larger one behind it for
/// the undercut to open into, the part in front of it must stay below the undercut
/// diameter (the tool runs in from the front), and the wall left over a bore (`r_floor`,
/// the smallest radius allowed) must not be cut into.
pub(crate) fn choose(
    seed: u64,
    probability: f64,
    max_pitch: f64,
    radii: &[f64],
    r_floor: f64,
) -> Option<Chosen> {
    let mut rng = crate::rng::Rng::new(seed ^ 0x7123_EAD5_0261);
    if !rng.chance(probability) {
        return None;
    }
    let mut eligible = Vec::new();
    for i in 0..radii.len().saturating_sub(1) {
        for d in NOMINAL_DIAMETERS {
            let Some((p, x)) = pitch_with_undercut(d) else {
                continue;
            };
            if p > max_pitch + 1e-9 {
                continue;
            }
            let (r, r_bottom) = (d / 2.0, (d - x) / 2.0);
            let behind = r <= radii[i + 1] - 1.5;
            let wall = r_bottom >= r_floor;
            let ahead = if i == 0 {
                r >= r_floor + 1.0
            } else {
                r >= radii[i - 1] + 1.0 && radii[i - 1] <= r_bottom - 0.25
            };
            if behind && wall && ahead {
                eligible.push((i, d, p, x));
            }
        }
    }
    if eligible.is_empty() {
        return None;
    }
    let (index, diameter, pitch, offset) = rng.pick(&eligible);
    let c = Chosen {
        index,
        diameter,
        pitch,
        offset,
        undercut_width: undercut_width(pitch),
        length: None,
    };
    // No shorter thread length: a DIN 76-1 undercut is the run-out of the thread that
    // ends at it, so a thread with an undercut runs the whole cylinder up to it. A
    // shorter thread would end in an incomplete run-out instead (ISO 4755 / DIN 76-1 x1),
    // which the generator does not draw yet.
    Some(c)
}

/// Puts the thread of `part` (if any) into the job's settings.
pub fn request(part: &crate::generate::GeneratedPart, job: &mut Job) {
    if let Some(t) = &part.thread {
        job.settings.threads.push(intuicam_cam::ThreadRequest {
            thread: MetricThread::new(t.diameter, t.pitch, false),
            length: t.length,
        });
    }
}

/// The `thread` check: the program as posted, read back by the independent reader, cuts
/// the thread with lead equal to the ISO 261 pitch, and the cutting moves cover the
/// requested length. Returns `None` for parts with no thread request.
///
/// `truth` is the constructed thread, `None` when the part was analysed turned end for
/// end (the thread is then no longer behind its undercut and is not checked).
pub fn check(job: &mut Job, requested: bool, truth: Option<&TrueThread>) -> Option<CheckResult> {
    const NAME: &str = "thread";
    const REF: &str = "ISO 261 coarse pitch is the lead of the threading moves (ISO 6983-1 G33 K / Fanuc G32 F); the thread runs the requested length (DIN 76-1 undercut at its end)";
    if !requested {
        return None;
    }
    let Some(t) = truth else {
        return Some(CheckResult::skipped(
            NAME,
            REF,
            "the part was analysed turned end for end, so the thread no longer runs into its undercut".into(),
        ));
    };
    // the library has no threading tool for the pitch, and the plan says so (an
    // incomplete finding): held to that word, as an unmade bore is (issue #256)
    if let Ok(plan) = job.plan() {
        if let Some(th) = plan.threads_without_tool.first() {
            return Some(CheckResult::skipped(
                NAME,
                "the plan's own finding",
                format!("{th}: no threading tool in the library for its pitch, as the plan says"),
            ));
        }
    }
    let dialect = match job.settings.dialect() {
        intuicam_post::Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
        intuicam_post::Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
    };
    let text = match job.program() {
        Ok(p) => p.text.clone(),
        // a program that is not released is the `program` check's failure, not this one's
        Err(e) => {
            return Some(CheckResult::skipped(
                NAME,
                REF,
                format!("no program to read back: {e}"),
            ))
        }
    };
    // the reader must understand the program (the readback of the job is the same
    // reader; a parse error would already be a finding there)
    if let Err(e) = job.readback() {
        return Some(CheckResult::outcome(NAME, REF, false, e.to_string()));
    }
    let nc: NcProgram = match intuicam_nc::read(&text, dialect) {
        Ok(n) => n,
        Err(e) => return Some(CheckResult::outcome(NAME, REF, false, e.to_string())),
    };
    // An undercut no blade reaches is left uncut (#207): the run-out then stops short of
    // the material standing there, and the plan says so in two findings (the uncut
    // groove, Incomplete, and the shortened run-out). The thread is then held to its
    // lead and to staying out of the undercut, not to its full length.
    let shortened = job.plan().ok().is_some_and(|p| {
        p.uncut_grooves
            .iter()
            .any(|g| g[0] <= t.z_rim + 1e-3 && g[1] >= t.z_undercut_end - 1e-3)
            && p.warnings.iter().any(|w| w.contains("run-out ends"))
    });
    Some(judge_with(&nc, t, shortened))
}

/// The verdict on a program read back.
#[must_use]
pub fn judge(nc: &NcProgram, t: &TrueThread) -> CheckResult {
    judge_with(nc, t, false)
}

/// The verdict on a program read back; `shortened` when the plan left the thread's
/// undercut uncut and said the run-out ends short of it.
#[must_use]
pub fn judge_with(nc: &NcProgram, t: &TrueThread, shortened: bool) -> CheckResult {
    const NAME: &str = "thread";
    const REF: &str = "ISO 261 coarse pitch is the lead of the threading moves (ISO 6983-1 G33 K / Fanuc G32 F); the thread runs the requested length (DIN 76-1 undercut at its end)";
    // lead of every spindle-synchronised move; G76 carries it as P
    let mut leads = Vec::new();
    let mut z_min = f64::INFINITY;
    for m in &nc.motions {
        match m.kind {
            MotionKind::Thread { lead } => {
                leads.push(lead);
                z_min = z_min.min(m.to.z).min(m.from.z);
            }
            MotionKind::ThreadCycle(c) => {
                leads.push(c.pitch);
                z_min = z_min.min(c.z_end);
            }
            _ => {}
        }
    }
    if leads.is_empty() {
        return CheckResult::outcome(
            NAME,
            REF,
            false,
            format!("{}: no threading move in the program", t.designation()),
        );
    }
    let worst = leads
        .iter()
        .map(|l| (l - t.pitch).abs())
        .fold(0.0, f64::max);
    // the words carry four decimals
    let lead_ok = worst <= 1e-4;
    // covered: DIN 76-1: the undercut is the thread's run-out, so the full thread reaches
    // the undercut (the end of the cylinder) whatever length was requested, and runs no
    // further than the end of the undercut
    let wanted = match t.length {
        Some(l) => (t.z_front - l).min(t.z_rim),
        None => t.z_rim,
    };
    let covered = shortened || z_min <= wanted + 1e-3;
    let stays_in = z_min >= t.z_undercut_end - 1e-3;
    CheckResult::outcome(
        NAME,
        REF,
        lead_ok && covered && stays_in,
        format!(
            "{}: {} threading moves, lead {:.4} (P {}), thread ends at z {:.3}, wanted ≤ {:.3}, \
             undercut ends at {:.3}",
            t.designation(),
            leads.len(),
            leads[0],
            t.pitch,
            z_min,
            wanted,
            t.z_undercut_end
        ) + if shortened {
            "; shorter, as the plan says: the undercut is left uncut"
        } else {
            ""
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: ISO 261 coarse series (M8×1.25, M12×1.75, M20×2.5, M30×3.5): the
    // pitches the generator uses are the standard's.
    #[test]
    fn nominal_diameters_have_the_iso_261_coarse_pitch() {
        for (d, p) in [
            (8.0, 1.25),
            (10.0, 1.5),
            (12.0, 1.75),
            (20.0, 2.5),
            (30.0, 3.5),
            (42.0, 4.5),
        ] {
            assert_eq!(pitch_with_undercut(d).map(|x| x.0), Some(p));
        }
        for d in NOMINAL_DIAMETERS {
            assert!(pitch_with_undercut(d).is_some(), "M{d}");
        }
    }

    // Reference: DIN 76-1 form A (unverified table): the undercut bottom lies below the
    // thread's root diameter d3 = d − 2·h3 = d − (17/12)·H, H = (√3/2)·P (DIN 13-1),
    // so a thread can run out into it.
    #[test]
    fn undercut_is_deeper_than_the_thread_root() {
        for (p, x) in DIN_76_1_A {
            let h = 3f64.sqrt() / 2.0 * p;
            assert!(x > 2.0 * 17.0 / 24.0 * h, "P {p}");
        }
    }
}
