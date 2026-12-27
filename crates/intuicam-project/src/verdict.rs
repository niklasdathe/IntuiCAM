//! Whether the part can be made, in one line, and what is left to look at in plain sentences
//! (#671).
//!
//! The findings of the plan name the standard, the clause and the numbers; that is what someone
//! needs who wants to check them. This says first what each means for the part. No outside
//! reference: the wording and the sorting are ours, the severities are the findings' own.

use intuicam_cam::{Finding, Severity};

use crate::{Job, JobError};

/// One thing to look at: what it means for the part, and the findings that say it exactly.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// The worst severity of its findings.
    pub severity: Severity,
    /// A plain sentence; the finding itself where there is none for it.
    pub text: String,
    /// The findings behind it.
    pub details: Vec<String>,
}

/// Whether the part can be made as planned ([`Job::readiness`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Readiness {
    /// `Ready to make`, `2 things to look at` or `Cannot be made yet`.
    pub headline: String,
    /// The worst severity of the points; `None` without any.
    pub severity: Option<Severity>,
    /// The points, the worst first.
    pub points: Vec<Point>,
}

/// What `message` means for the part; `None` for a finding without a plain sentence of its own.
#[must_use]
pub fn plain(message: &str, severity: Severity) -> Option<&'static str> {
    let says = |part: &str| message.contains(part);
    let critical = severity == Severity::Critical;
    let text = if critical && (says("can be gripped") || says("nothing to grip")) {
        "The second side cannot be clamped: no length of the part fits the jaws"
    } else if says("yields in the soft jaws") {
        "The wall in the jaws is thin: clamp gently"
    } else if says("exact section was not used") {
        "The shape is read from triangles, not exactly: check the sizes"
    } else if says("not made: ") {
        "One feature cannot be made safely with these tools: make it by hand"
    } else if critical && (says("slips or tips") || says("no clamping force holds")) {
        "The part would move in the chuck"
    } else if critical
        && (says("hits the")
            || says("runs into the tailstock")
            || says("into the chuck")
            || says("runs through")
            || says("crosses the spindle axis"))
    {
        "A tool would run into the part, the chuck or the tailstock"
    } else if critical && says("cut from the part") {
        "The program would cut into the finished part"
    } else if says("larger than the chuck grips") || says("largest turning diameter") {
        "The bar is too thick for this lathe"
    } else if says("longest turning length") {
        "The part is too long for this lathe"
    } else if critical && (says("slender") || says("bends") || says("too thin") || says("yield")) {
        "The part is too thin or too slender for these cuts"
    } else if critical {
        return None;
    } else if says("PARTIAL PARTING") {
        "The part stays on the bar by a thin web: saw it off"
    } else if says("the part is not cut off") {
        "The part is not cut off: saw it off the bar"
    } else if says("left as parted off") {
        "The edges of the back face stay sharp: break them by hand"
    } else if says("no drill in the library")
        || says("not machined: ")
        || says("not used for boring")
        || says("drill holder limits hole depth")
        || says("the bore narrows in front of")
    {
        "A bore is not made, or not all of it: no tool here reaches it"
    } else if says("is not finish-bored") {
        "A bore is not finished to its tolerance"
    } else if says("left uncut") || says("grooving blade fits") || says("grooving blade does not") {
        "A groove is not made: no tool fits it"
    } else if says("material stays")
        || says("stays in the bore")
        || says("the drills leave")
        || says("its rear end keeps")
    {
        "A little material stays on the part: take it off by hand"
    } else if says("workholding: VDI 3106") {
        "The chuck holds the part with little reserve: clamp firmly and stand clear at first"
    } else if says("jaw grip length") {
        "The jaws hold only a short piece of the bar"
    } else if says("only under the best conditions") {
        "One size is tight: measure it and correct the tool"
    } else if says("finer than finish turning holds") {
        "One size is finer than turning holds: it has to be ground"
    } else if says("tailstock centre backed off") {
        "A thread or groove may come out too large: measure it and cut it again"
    } else if says("the centre hole ") {
        "A centre hole stays in the front face"
    } else if says("no thread undercut") || says("short of its undercut") {
        "A thread ends a little before its shoulder"
    } else if says("threading tool")
        || says("to thread")
        || says("thread's length")
        || says("not cut: ")
    {
        "A thread is not made"
    } else if says("edge break at") {
        "One edge is broken a little less than asked"
    } else if says("bends")
        || says("can bend")
        || says("grow")
        || says("comes out")
        || says("slender part")
    {
        "The part bends a little under the cut: measure it"
    } else if says("override")
        || says("choice is kept")
        || says("planner's bar is kept")
        || says("is outside 0 to")
    {
        "A value you set cannot be used"
    } else if says("gives Ra") || says("µm asked") {
        "The surface comes out a little rougher than asked"
    } else if says("where a lathe cannot reach it") || says("is not rotationally symmetric") {
        "Part of the surface cannot be turned and is left out"
    } else {
        return None;
    };
    Some(text)
}

/// `true` for a finding that asks nothing of anyone: a note, or a program that agrees with
/// the plan within the tolerance it is posted with.
fn asks_nothing(f: &Finding) -> bool {
    f.severity == Severity::Info
        || (f.severity == Severity::Quality
            && f.message.starts_with("posted program: ")
            && f.message.contains("within the post's"))
}

/// The readiness behind `findings`.
#[must_use]
pub fn readiness<'a>(findings: impl IntoIterator<Item = &'a Finding>) -> Readiness {
    let mut points: Vec<Point> = Vec::new();
    for f in findings {
        if asks_nothing(f) {
            continue;
        }
        let text = plain(&f.message, f.severity).unwrap_or(&f.message);
        match points.iter_mut().find(|p| p.text == text) {
            Some(p) => {
                p.severity = p.severity.max(f.severity);
                if !p.details.contains(&f.message) {
                    p.details.push(f.message.clone());
                }
            }
            None => points.push(Point {
                severity: f.severity,
                text: text.to_string(),
                details: vec![f.message.clone()],
            }),
        }
    }
    points.sort_by_key(|p| std::cmp::Reverse(p.severity));
    let severity = points.first().map(|p| p.severity);
    let headline = match (severity, points.len()) {
        (None, _) => "Ready to make".to_string(),
        (Some(Severity::Critical), _) => "Cannot be made yet".to_string(),
        (_, 1) => "One thing to look at".to_string(),
        (_, n) => format!("{n} things to look at"),
    };
    Readiness {
        headline,
        severity,
        points,
    }
}

impl Job {
    /// Whether the part can be made as planned: the findings of every setup, of its program
    /// read back, and what the analysis left out.
    ///
    /// # Errors
    ///
    /// When there is no plan, as [`Job::setups`].
    pub fn readiness(&mut self) -> Result<Readiness, JobError> {
        let left_out = self.analysis()?.warnings.clone();
        let multi = self.setups()?;
        let two = multi.op2.is_some();
        let mut all: Vec<Finding> = crate::setup_notes(multi, &left_out)
            .into_iter()
            .map(Finding::quality)
            .collect();
        all.extend(multi.op1.plan.warnings.iter().cloned());
        all.extend(multi.op2.iter().flat_map(|s| s.plan.warnings.clone()));
        // a setup without a program has said why in its plan
        for n in if two { 1..=2 } else { 0..=0 } {
            let read = match n {
                0 => self.readback(),
                n => self.setup_readback(n),
            };
            all.extend(read.iter().flat_map(|r| r.findings.iter().cloned()));
        }
        Ok(readiness(&all))
    }
}
