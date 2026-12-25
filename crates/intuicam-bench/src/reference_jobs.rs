//! Reference jobs: turned parts with the order of operations their own programmer chose
//! (issue #184, P6), read from `tests/reference/order/jobs.json`.
//!
//! Each job holds facts only: the part's dimensions and the published order of work, with
//! the source named. The planner plans the same part, and the two orders are compared by
//! Kendall's τ, the tools used and the tool changes made. Where the planner is known to
//! order a pair the other way round, the job says so and why
//! ([`ReferenceJob::differs`]): a new difference fails the test, and so does a listed one
//! that has gone.
//!
//! A source that only says how a part is machined, without all its dimensions, has no
//! [`ReferenceJob::part`]; its order still tests the rules of [`crate::order`].

use intuicam_analysis::TurnProfile;
use intuicam_geom::lathe::Zr;
use intuicam_project::{Job, Settings};
use intuicam_tooling::{MachineProfile, MetricThread, ToolLibrary};
use serde::{Deserialize, Serialize};

use crate::order::{
    changes, first_works, judge, kendall_tau, steps_of_plan, OrderStep, PartFacts, Rule, Verdict,
    Work,
};

/// The jobs shipped with the repository.
pub const BUILTIN: &str = include_str!("../../../tests/reference/order/jobs.json");

/// One corner of a contour, as a drawing gives it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Corner {
    /// Position along the axis (mm, 0 on the front face, negative towards the chuck).
    pub z: f64,
    /// Diameter (mm).
    pub d: f64,
    /// Radius that rounds the corner (mm).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub r: f64,
    /// Leg of a chamfer across the corner (mm).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub c: f64,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

/// Segments a rounded corner is drawn with.
const ARC_SEGMENTS: usize = 8;

/// The polyline through `corners`, rounded and chamfered.
#[must_use]
pub fn contour(corners: &[Corner]) -> Vec<Zr> {
    let at = |c: &Corner| Zr::new(c.z, c.d / 2.0);
    let mut out = Vec::new();
    for (i, c) in corners.iter().enumerate() {
        let p = at(c);
        let (Some(a), Some(b)) = (i.checked_sub(1).map(|j| &corners[j]), corners.get(i + 1)) else {
            out.push(p);
            continue;
        };
        let (u, v) = ((at(a) - p).normalized(), (at(b) - p).normalized());
        if c.c > 0.0 {
            out.extend([p + u * c.c, p + v * c.c]);
        } else if c.r > 0.0 {
            // tangent points at r/tan(θ/2) from the corner, the centre on its bisector
            let half = u.dot(v).clamp(-1.0, 1.0).acos() / 2.0;
            let leg = c.r / half.tan();
            let centre = p + (u + v).normalized() * (c.r / half.sin());
            let (s, e) = (p + u * leg - centre, p + v * leg - centre);
            let turn = s.cross(e).atan2(s.dot(e));
            for k in 0..=ARC_SEGMENTS {
                #[allow(clippy::cast_precision_loss)]
                let t = turn * k as f64 / ARC_SEGMENTS as f64;
                let (sin, cos) = t.sin_cos();
                out.push(centre + Zr::new(s.z * cos - s.r * sin, s.z * sin + s.r * cos));
            }
        } else {
            out.push(p);
        }
    }
    out
}

/// A thread of a reference part.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct JobThread {
    /// Nominal diameter (mm).
    pub diameter: f64,
    /// Pitch (mm).
    pub pitch: f64,
    /// Length from the front end of its cylinder (mm).
    pub length: f64,
}

/// The part of a reference job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobPart {
    /// Length (mm).
    pub length: f64,
    /// The outside, front to back.
    pub outer: Vec<Corner>,
    /// The bore from the front, front to back; ends on the axis for a blind hole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inner: Vec<Corner>,
    /// Its thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<JobThread>,
    /// What the source does not give and was assumed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assumed: String,
}

impl JobPart {
    /// The part's profile in setup coordinates.
    #[must_use]
    pub fn profile(&self) -> TurnProfile {
        let mut outer = contour(&self.outer);
        let inner = contour(&self.inner);
        let through = inner.last().is_some_and(|p| p.r > 1e-6);
        if inner.is_empty() {
            outer.insert(0, Zr::new(0.0, 0.0));
        } else {
            outer.insert(0, inner[0]);
        }
        outer.push(Zr::new(
            -self.length,
            if through {
                inner[inner.len() - 1].r
            } else {
                0.0
            },
        ));
        TurnProfile {
            face_recesses: Vec::new(),
            max_radius: outer.iter().map(|p| p.r).fold(0.0, f64::max),
            outer,
            inner,
            back_inner: Vec::new(),
            length: self.length,
            through_bore: through,
            warnings: Vec::new(),
        }
    }
}

/// A pair of works the planner is known to order the other way round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Difference {
    /// What the source does first.
    pub first: Work,
    /// What it does after that.
    pub then: Work,
    /// Why the planner differs, honestly.
    pub why: String,
}

/// A published process plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceJob {
    /// Short name.
    pub id: String,
    /// What the part is, in the source's words or ours.
    pub title: String,
    /// Publisher, title and page or section.
    pub source: String,
    /// Where it is published.
    pub url: String,
    /// The published order of work; milling and off-axis drilling are left out.
    pub steps: Vec<OrderStep>,
    /// The part, where the source gives its dimensions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<JobPart>,
    /// Pairs the planner orders differently today.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub differs: Vec<Difference>,
}

/// The file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceJobs {
    /// Format version.
    pub version: u32,
    /// The jobs.
    pub jobs: Vec<ReferenceJob>,
}

impl ReferenceJobs {
    /// The jobs shipped with the repository.
    ///
    /// # Panics
    ///
    /// When the shipped file is broken (a test catches that).
    #[must_use]
    pub fn builtin() -> Self {
        serde_json::from_str(BUILTIN).expect("the shipped reference jobs parse")
    }
}

/// The planner's order set against a reference job's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    /// The job.
    pub job: String,
    /// The planner's steps.
    pub ours: Vec<OrderStep>,
    /// Kendall's τ over the works both have.
    pub tau: f64,
    /// Pairs the planner has the other way round, in the source's order.
    pub swapped: Vec<(Work, Work)>,
    /// Works only the source has.
    pub only_theirs: Vec<Work>,
    /// Works only the planner has.
    pub only_ours: Vec<Work>,
    /// Tools used `(ours, theirs)`.
    pub tools: (usize, usize),
    /// Tool changes `(ours, theirs)`.
    pub changes: (usize, usize),
}

fn tools(steps: &[OrderStep]) -> usize {
    let mut t: Vec<&str> = steps.iter().map(|s| s.tool.as_str()).collect();
    t.sort_unstable();
    t.dedup();
    t.len()
}

impl ReferenceJob {
    /// What the order rules need to know about the part.
    #[must_use]
    pub fn facts(&self) -> PartFacts {
        self.part.as_ref().map_or(PartFacts::default(), |p| {
            let p = p.profile();
            PartFacts::of(&p.outer, &p.inner)
        })
    }

    /// The rules of [`crate::order`] on the published order.
    #[must_use]
    pub fn verdicts(&self) -> Vec<(Rule, Verdict)> {
        judge(&self.steps, &self.facts())
    }

    /// Plans the job's part with the generic lathe and tool set and compares the orders;
    /// `None` for a job without dimensions.
    ///
    /// # Errors
    ///
    /// When the part cannot be built, analysed or planned.
    pub fn compare(&self) -> Option<Result<Comparison, String>> {
        let part = self.part.as_ref()?;
        Some(self.compare_part(part))
    }

    fn compare_part(&self, part: &JobPart) -> Result<Comparison, String> {
        let text = intuicam_io::revolved_section_step(
            &part.profile().finished_section(),
            &self.id,
            &self.title,
        )
        .map_err(|e| e.to_string())?;
        let model = intuicam_io::read_model(&format!("{}.step", self.id), text.as_bytes())
            .map_err(|e| e.to_string())?;
        let mut job = Job::new(Settings {
            machine: MachineProfile::generic_fanuc(),
            tools: ToolLibrary::builtin_by_id("generic-25mm").expect("built-in library"),
            ..Settings::default()
        });
        if let Some(t) = part.thread {
            job.settings.threads.push(intuicam_cam::ThreadRequest {
                thread: MetricThread::new(t.diameter, t.pitch, false),
                length: Some(t.length),
            });
        }
        job.set_part_with_faces(self.id.clone(), model.merged(), model.faces.clone());
        let ours = steps_of_plan(job.plan().map_err(|e| e.to_string())?);
        let (a, b) = (first_works(&ours), first_works(&self.steps));
        let (tau, swapped) = kendall_tau(&a, &b).ok_or("fewer than two works in common")?;
        Ok(Comparison {
            job: self.id.clone(),
            tau,
            swapped,
            only_theirs: b.iter().filter(|w| !a.contains(w)).copied().collect(),
            only_ours: a.iter().filter(|w| !b.contains(w)).copied().collect(),
            tools: (tools(&ours), tools(&self.steps)),
            changes: (changes(&ours), changes(&self.steps)),
            ours,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: closed form. Rounding a right-angled corner with R moves its tangent
    // points R from the corner, and every point of the arc lies R from the centre.
    #[test]
    fn corners_are_rounded_and_chamfered() {
        let c = |z, d| Corner {
            z,
            d,
            r: 0.0,
            c: 0.0,
        };
        let p = contour(&[
            c(0.0, 20.0),
            Corner {
                r: 4.0,
                ..c(-17.0, 20.0)
            },
            Corner {
                c: 1.0,
                ..c(-17.0, 40.0)
            },
            c(-30.0, 40.0),
        ]);
        assert!(p[1].distance(Zr::new(-13.0, 10.0)) < 1e-9);
        assert!(p[1 + ARC_SEGMENTS].distance(Zr::new(-17.0, 14.0)) < 1e-9);
        let centre = Zr::new(-13.0, 14.0);
        for q in &p[1..=1 + ARC_SEGMENTS] {
            assert!((q.distance(centre) - 4.0).abs() < 1e-9);
        }
        assert!(p[2 + ARC_SEGMENTS].distance(Zr::new(-17.0, 19.0)) < 1e-9);
        assert!(p[3 + ARC_SEGMENTS].distance(Zr::new(-18.0, 20.0)) < 1e-9);
    }
}
