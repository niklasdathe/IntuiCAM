//! The posted program, read back and judged: each plan is posted in both dialects
//! (LinuxCNC and Fanuc), read back by the independent ISO 6983 reader of `intuicam-nc`
//! (validated against LinuxCNC's rs274 canon in `tests/reference/linuxcnc/`), simulated
//! with the tools' holders and the chuck, and checked against the machine profile's
//! travel. A collision is also located: the move, the position of the tool and the
//! deepest point, so that the drawing can show it.
//!
//! References: the reader above for what the program does; the chuck's outline from the
//! machine's chuck profile as placed in the plan's workpiece (ISO 841 half-plane); the
//! strokes from the `MachineProfile`.

use geo::{Area, BooleanOps, BoundingRect, MultiPolygon, Polygon, Rect};
use intuicam_cam::config::union_all;
use intuicam_cam::simulate::{holder_sweeps, sweep};
use intuicam_cam::{Finding, Plan};
use intuicam_geom::lathe::{point_segment_distance, Zr};
use intuicam_nc::{MotionKind, ToolTableEntry};
use intuicam_post::{Dialect, Program};
use intuicam_project::{post_checked, release, Settings};

use crate::case::{GOUGE_DEPTH, RAPID_LIMIT};
use crate::check::CheckResult;

/// What a collision ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Material standing in the bar.
    Material,
    /// The chuck's jaws or body.
    Chuck,
}

/// Where the deepest collision of one kind happens in the program read back.
#[derive(Debug, Clone, PartialEq)]
pub struct Collision {
    /// What was hit.
    pub target: Target,
    /// The tool (number) whose holder or insert hits.
    pub tool: u32,
    /// The program line of the move.
    pub line: usize,
    /// The deepest point of the overlap, `(z, r)`.
    pub at: Zr,
    /// How far the overlap reaches into what it hit (mm).
    pub depth: f64,
    /// Where the tool's reference point stood, of the positions sampled on that move,
    /// when the overlap with what it hit was largest.
    pub pose: Zr,
    /// The tool's cutting outline about its reference point.
    pub outline: Vec<Zr>,
    /// The tool's holder about its reference point, in convex parts.
    pub holder: Vec<Vec<Zr>>,
    /// Positions of the reference point sampled along the tool's whole path.
    pub poses: Vec<Zr>,
}

/// One posted dialect, read back.
#[derive(Debug, Clone)]
pub struct DialectReadback {
    /// `linuxcnc` or `fanuc`.
    pub dialect: &'static str,
    /// `false` when the plan or the program read back had a critical finding, so that
    /// the program was only posted by asking for `release_unverified`.
    pub released: bool,
    /// Lines in the program.
    pub lines: usize,
    /// What the read-back simulation and checks found.
    pub report: intuicam_nc::CheckReport,
    /// What `check_limits` found against the machine profile's travel; `None` when the
    /// profile has no travel or the program did not read.
    pub travel: Option<Vec<Finding>>,
    /// The deepest holder-in-material collision.
    pub holder: Option<Collision>,
    /// The deepest tool or holder in the chuck.
    pub chuck: Option<Collision>,
    /// The program read back, with the tool table it was posted with; `None` when it
    /// did not read.
    pub program: Option<(intuicam_nc::NcProgram, Vec<ToolTableEntry>)>,
}

fn nc_dialect(d: Dialect) -> intuicam_nc::Dialect {
    match d {
        Dialect::Fanuc => intuicam_nc::Dialect::Fanuc,
        Dialect::LinuxCnc => intuicam_nc::Dialect::LinuxCnc,
    }
}

/// A tool's cutting outline and its holder's convex parts, about the reference point, and
/// for an inside tool half the height of its bar ([`intuicam_cam::simulate::Cut::bar`]).
pub type ToolShape = (Vec<Zr>, Vec<Vec<Zr>>, Option<f64>);

/// One move of one tool, its reference point's start and end.
#[derive(Debug, Clone, Copy)]
pub struct Step {
    /// Program line.
    pub line: usize,
    /// Tool number.
    pub tool: u32,
    /// Reference point at the start.
    pub from: Zr,
    /// Reference point at the end.
    pub to: Zr,
    /// `true` for a cutting (feed) move.
    pub cuts: bool,
}

/// The deepest hit found by [`scan`] for one target.
#[derive(Debug, Clone, Copy)]
pub struct Hit {
    /// Index into the steps.
    pub step: usize,
    /// Overlap area on that step (mm²).
    pub area: f64,
    /// Depth of the overlap into what it hit (mm).
    pub depth: f64,
    /// Deepest point.
    pub at: Zr,
}

fn overlaps(a: Option<Rect<f64>>, b: Option<Rect<f64>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.min().x <= b.max().x
                && b.min().x <= a.max().x
                && a.min().y <= b.max().y
                && b.min().y <= a.max().y
        }
        _ => false,
    }
}

/// The point of `region` (inside `part`) farthest from `part`'s boundary, with that
/// distance: the same measure as [`depth_into`], whose deepest points are corners.
#[must_use]
pub fn deepest_point(region: &MultiPolygon<f64>, part: &MultiPolygon<f64>) -> Option<(f64, Zr)> {
    let segs: Vec<(Zr, Zr)> = part
        .0
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .flat_map(|r| {
            r.0.windows(2)
                .map(|w| (Zr::new(w[0].x, w[0].y), Zr::new(w[1].x, w[1].y)))
                .collect::<Vec<_>>()
        })
        .collect();
    let to_boundary = |q: Zr| {
        segs.iter()
            .map(|&(a, b)| point_segment_distance(q, a, b))
            .fold(f64::INFINITY, f64::min)
    };
    region
        .0
        .iter()
        .flat_map(|p| p.exterior().0.iter())
        .map(|c| {
            let q = Zr::new(c.x, c.y);
            (to_boundary(q), q)
        })
        .filter(|(d, _)| d.is_finite())
        .fold(None, |best: Option<(f64, Zr)>, c| match best {
            Some(b) if b.0 >= c.0 => Some(b),
            _ => Some(c),
        })
}

fn overlap_with(
    region: &Polygon<f64>,
    inside: &MultiPolygon<f64>,
    bbox: Option<Rect<f64>>,
) -> Option<(f64, f64, Zr)> {
    if !overlaps(region.bounding_rect(), bbox) {
        return None;
    }
    let met = MultiPolygon(vec![region.clone()]).intersection(inside);
    let area = met.unsigned_area();
    if area <= 0.0 {
        return None;
    }
    deepest_point(&met, inside).map(|(d, p)| (area, d, p))
}

/// Moves `steps` in order with the tool's `outline` and `holder` (about the reference
/// point; the same for every step), cutting `stock` with the outline, and finds the
/// step where a holder part reaches deepest into the material standing then (less what
/// the insert has cut on that step, as [`intuicam_cam::simulate::verify_with`] does) and
/// where the tool or holder reaches deepest into `fixture`.
#[must_use]
pub fn scan(
    stock: &MultiPolygon<f64>,
    fixture: &MultiPolygon<f64>,
    steps: &[Step],
    tools: &dyn Fn(u32) -> Option<ToolShape>,
) -> (Option<Hit>, Option<Hit>) {
    let mut wp = stock.clone();
    let fixture_box = fixture.bounding_rect();
    let mut holder_hit: Option<Hit> = None;
    let mut chuck_hit: Option<Hit> = None;
    for (i, st) in steps.iter().enumerate() {
        let Some((outline, holder, bar)) = tools(st.tool) else {
            continue;
        };
        let s = sweep(&outline, st.from, st.to);
        let hs: Vec<Polygon<f64>> = holder_sweeps(&holder, bar, st.from, st.to)
            .into_iter()
            .map(|h| h.region)
            .collect();
        for p in std::iter::once(&s).chain(&hs) {
            if let Some((area, depth, at)) = overlap_with(p, fixture, fixture_box) {
                if chuck_hit.is_none_or(|h| depth > h.depth) {
                    chuck_hit = Some(Hit {
                        step: i,
                        area,
                        depth,
                        at,
                    });
                }
            }
        }
        if st.cuts {
            wp = wp.difference(&MultiPolygon(vec![s]));
        }
        let wp_box = wp.bounding_rect();
        for h in &hs {
            if let Some((area, depth, at)) = overlap_with(h, &wp, wp_box) {
                if holder_hit.is_none_or(|b| depth > b.depth) {
                    holder_hit = Some(Hit {
                        step: i,
                        area,
                        depth,
                        at,
                    });
                }
            }
        }
    }
    (holder_hit, chuck_hit)
}

/// The reference point of a tool from the programmed point, for the tool table's
/// orientation (LinuxCNC user manual, "Lathe Tool Orientation"; the same map the
/// reader's own check uses).
pub(crate) fn to_reference(t: &ToolTableEntry) -> Option<Zr> {
    let r = t.nose_radius;
    match t.orientation {
        0 | 9 => Some(Zr::new(0.0, 0.0)),
        2 => Some(Zr::new(r, r)),
        3 => Some(Zr::new(r, -r)),
        _ => None,
    }
}

/// Points along an arc, coarse (for locating, not for measuring).
pub(crate) fn arc_steps(a: Zr, b: Zr, c: Zr, clockwise: bool) -> Vec<Zr> {
    use std::f64::consts::TAU;
    let ang = |p: Zr| (p.r - c.r).atan2(p.z - c.z);
    let (a0, a1) = (ang(a), ang(b));
    let mut sweep = if clockwise {
        -(a0 - a1).rem_euclid(TAU)
    } else {
        (a1 - a0).rem_euclid(TAU)
    };
    if sweep.abs() < 1e-12 {
        sweep = if clockwise { -TAU } else { TAU };
    }
    let n = 24;
    (1..=n)
        .map(|i| {
            if i == n {
                return b;
            }
            let t = f64::from(i) / f64::from(n);
            let th = a0 + sweep * t;
            let rr = a.distance(c) + (b.distance(c) - a.distance(c)) * t;
            Zr::new(c.z + rr * th.cos(), c.r + rr * th.sin())
        })
        .collect()
}

/// The moves of a program as steps of the tools' reference points.
fn steps_of(nc: &intuicam_nc::NcProgram, table: &[ToolTableEntry]) -> Vec<Step> {
    let mut steps = Vec::new();
    for m in &nc.motions {
        let Some(n) = m.tool else { continue };
        let Some(t) = table.iter().find(|t| t.number == n) else {
            continue;
        };
        let Some(d) = to_reference(t) else { continue };
        let cuts = !matches!(m.kind, MotionKind::Rapid);
        let mut at = m.from + d;
        let ends = match m.kind {
            MotionKind::Arc {
                clockwise, centre, ..
            } => arc_steps(m.from, m.to, centre, clockwise),
            _ => vec![m.to],
        };
        for e in ends {
            let to = e + d;
            steps.push(Step {
                line: m.line,
                tool: n,
                from: at,
                to,
                cuts,
            });
            at = to;
        }
    }
    steps
}

fn collision(
    target: Target,
    hit: Hit,
    steps: &[Step],
    outline: Vec<Zr>,
    (holder, bar): (Vec<Vec<Zr>>, Option<f64>),
    stock: &MultiPolygon<f64>,
    fixture: &MultiPolygon<f64>,
) -> Collision {
    let st = steps[hit.step];
    // of five positions along the move, the one where the tool overlaps what it hit most
    let inside = match target {
        Target::Material => stock,
        Target::Chuck => fixture,
    };
    let area_at = |p: Zr| -> f64 {
        let mut polys: Vec<Polygon<f64>> = holder_sweeps(&holder, bar, p, p)
            .into_iter()
            .map(|h| h.region)
            .collect();
        if target == Target::Chuck {
            polys.push(sweep(&outline, p, p));
        }
        union_all(polys).intersection(inside).unsigned_area()
    };
    let pose = (0..=4)
        .map(|k| st.from.lerp(st.to, f64::from(k) / 4.0))
        .map(|p| (area_at(p), p))
        .fold(
            (f64::NEG_INFINITY, st.to),
            |b, c| if c.0 > b.0 { c } else { b },
        )
        .1;
    let own: Vec<&Step> = steps.iter().filter(|s| s.tool == st.tool).collect();
    let stride = (own.len() / 8).max(1);
    let poses = own.iter().step_by(stride).map(|s| s.to).collect();
    Collision {
        target,
        tool: st.tool,
        line: st.line,
        at: hit.at,
        depth: hit.depth,
        pose,
        outline,
        holder,
        poses,
    }
}

/// Posts `plan` in `dialect` (writing it even when it was not released, so that the
/// collision is measured and located), reads it back and checks it.
#[must_use]
pub fn read_back_dialect(
    plan: &Plan,
    settings: &Settings,
    notes: &[String],
    dialect: Dialect,
) -> DialectReadback {
    let name = match dialect {
        Dialect::Fanuc => "fanuc",
        Dialect::LinuxCnc => "linuxcnc",
    };
    let plan_ok = release(plan, false).is_ok();
    let posted = post_checked(
        plan,
        &settings.machine,
        dialect,
        &settings.post,
        notes,
        true,
    );
    let (program, report): (Program, _) = match posted {
        Ok(x) => x,
        Err(e) => {
            return DialectReadback {
                dialect: name,
                released: false,
                lines: 0,
                report: intuicam_nc::CheckReport {
                    findings: vec![Finding::critical(e.to_string())],
                    verification: None,
                    motions: 0,
                    material: None,
                },
                travel: None,
                holder: None,
                chuck: None,
                program: None,
            }
        }
    };
    let released = plan_ok && !report.findings.iter().any(Finding::is_critical);
    let table: Vec<ToolTableEntry> = program
        .tools
        .iter()
        .map(|t| ToolTableEntry {
            number: t.number,
            nose_radius: t.nose_radius,
            orientation: t.orientation,
        })
        .collect();
    let nc = intuicam_nc::read(&program.text, nc_dialect(dialect)).ok();
    let travel = nc.as_ref().and_then(|nc| {
        settings
            .machine
            .travel
            .map(|_| intuicam_nc::check_limits(nc, &settings.machine, None).findings)
    });
    let (mut holder, mut chuck) = (None, None);
    if let (Some(nc), Some(v)) = (&nc, &report.verification) {
        let over = |area: f64, depth: f64| area > RAPID_LIMIT && depth > GOUGE_DEPTH;
        let hit_h = over(v.holder_collision_area, v.holder_collision_depth);
        let hit_c = over(v.fixture_collision_area, v.fixture_collision_depth);
        if hit_h || hit_c {
            let steps = steps_of(nc, &table);
            let stock = plan.workpiece.stock();
            let fixture = plan.workpiece.fixture();
            let tools = |n: u32| {
                plan.operations
                    .iter()
                    .find(|o| o.tool_number == n)
                    .map(|o| (o.outline.clone(), o.holder.clone(), o.bar))
            };
            let (h, c) = scan(&stock, &fixture, &steps, &tools);
            let build = |target, hit: Option<Hit>| {
                hit.and_then(|hit| {
                    let (outline, parts, bar) = tools(steps[hit.step].tool)?;
                    Some(collision(
                        target,
                        hit,
                        &steps,
                        outline,
                        (parts, bar),
                        &stock,
                        &fixture,
                    ))
                })
            };
            if hit_h {
                holder = build(Target::Material, h);
            }
            if hit_c {
                chuck = build(Target::Chuck, c);
            }
        }
    }
    DialectReadback {
        dialect: name,
        released,
        lines: program.text.lines().count(),
        report,
        travel,
        holder,
        chuck,
        program: nc.map(|nc| (nc, table)),
    }
}

/// Posts `plan` in both dialects and reads each back.
#[must_use]
pub fn read_back_both(plan: &Plan, settings: &Settings, notes: &[String]) -> Vec<DialectReadback> {
    [Dialect::LinuxCnc, Dialect::Fanuc]
        .into_iter()
        .map(|d| read_back_dialect(plan, settings, notes, d))
        .collect()
}

/// Findings the dedicated checks report on their own.
fn is_dedicated(f: &Finding) -> bool {
    let m = &f.message;
    m.contains("tool holder runs")
        || m.contains("into the chuck")
        || m.contains("slide strokes")
        || m.contains("along X;")
        || m.contains("along Z;")
}

fn where_(c: &Option<Collision>) -> String {
    c.as_ref().map_or(String::new(), |c| {
        format!(
            "; deepest at line {} tool T{} z {:.3} r {:.3}, {:.4} mm deep",
            c.line, c.tool, c.at.z, c.at.r, c.depth
        )
    })
}

impl DialectReadback {
    /// The bench checks of this dialect.
    #[must_use]
    pub fn checks(&self) -> Vec<CheckResult> {
        const READER: &str = "the independent ISO 6983 reader (intuicam-nc, validated against LinuxCNC rs274 canon in tests/reference/linuxcnc/)";
        let d = self.dialect;
        let mut out = Vec::new();
        let rest: Vec<&Finding> = self
            .report
            .findings
            .iter()
            .filter(|f| f.is_critical() && !is_dedicated(f))
            .collect();
        let list = |fs: &[&Finding]| {
            fs.iter()
                .map(|f| f.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        };
        out.push(CheckResult::outcome(
            &format!("readback-{d}"),
            READER,
            self.report.verification.is_some() && rest.is_empty(),
            format!(
                "{} lines, {} motions{}{}",
                self.lines,
                self.report.motions,
                if self.released { "" } else { ", not released" },
                if rest.is_empty() {
                    String::new()
                } else {
                    format!(": {}", list(&rest))
                }
            ),
        ));
        let Some(v) = &self.report.verification else {
            for n in ["holder-collision", "chuck-collision", "travel"] {
                out.push(CheckResult::skipped(
                    &format!("{n}-{d}"),
                    READER,
                    "the program did not read back".into(),
                ));
            }
            return out;
        };
        // limits as for the plan's own simulation: a hit counts only deeper than the
        // model is accurate (see `GOUGE_DEPTH`)
        let mut holder = CheckResult::measured(
            &format!("holder-collision-{d}"),
            "read-back simulation of the posted program: no holder through the bar's material (limit 0 within the model accuracy)",
            v.holder_collision_area,
            RAPID_LIMIT,
            format!(
                "{:.4} mm², {:.4} mm deep{}",
                v.holder_collision_area,
                v.holder_collision_depth,
                where_(&self.holder)
            ),
        );
        if v.holder_collision_depth <= GOUGE_DEPTH {
            holder.status = crate::check::Status::Pass;
        }
        out.push(holder);
        let mut chuck = CheckResult::measured(
            &format!("chuck-collision-{d}"),
            "read-back simulation against the chuck outline of the machine's chuck profile: no tool or holder in the jaws or body",
            v.fixture_collision_area,
            RAPID_LIMIT,
            format!(
                "{:.4} mm², {:.4} mm deep{}",
                v.fixture_collision_area,
                v.fixture_collision_depth,
                where_(&self.chuck)
            ),
        );
        if v.fixture_collision_depth <= GOUGE_DEPTH {
            chuck.status = crate::check::Status::Pass;
        }
        out.push(chuck);
        out.push(match &self.travel {
            None => CheckResult::skipped(
                &format!("travel-{d}"),
                "MachineProfile X/Z strokes",
                "the machine profile has no travel".into(),
            ),
            Some(fs) => {
                let crit: Vec<&Finding> = fs.iter().filter(|f| f.is_critical()).collect();
                CheckResult::outcome(
                    &format!("travel-{d}"),
                    "the machine profile's X and Z strokes and soft limits (check_limits)",
                    crit.is_empty(),
                    list(&crit),
                )
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intuicam_cam::config::rect;

    fn mp(z0: f64, z1: f64, r0: f64, r1: f64) -> MultiPolygon<f64> {
        MultiPolygon(vec![rect(z0, z1, r0, r1)])
    }

    fn box_outline(z0: f64, z1: f64, r0: f64, r1: f64) -> Vec<Zr> {
        vec![
            Zr::new(z0, r0),
            Zr::new(z1, r0),
            Zr::new(z1, r1),
            Zr::new(z0, r1),
        ]
    }

    // Reference: closed form. Two axis-parallel rectangles, [0,10]×[0,4] and
    // [5,20]×[0,10], overlap in [5,10]×[0,4]: area 5·4 = 20; the corner (10, 4) of the
    // overlap is 4 from the nearest side (r = 0) of the second rectangle, the others
    // lie on its sides.
    #[test]
    fn overlap_of_two_rectangles() {
        let holder = rect(0.0, 10.0, 0.0, 4.0);
        let material = mp(5.0, 20.0, 0.0, 10.0);
        let (area, depth, at) =
            overlap_with(&holder, &material, material.bounding_rect()).expect("they overlap");
        assert!((area - 20.0).abs() < 1e-9);
        assert!((depth - 4.0).abs() < 1e-9);
        assert!(at.distance(Zr::new(10.0, 4.0)) < 1e-9);
        // disjoint: nothing
        assert!(overlap_with(
            &rect(30.0, 31.0, 0.0, 1.0),
            &material,
            material.bounding_rect()
        )
        .is_none());
    }

    // Reference: closed form. A holder block [−2,2]×[0,1] about the reference point
    // rapids from z = −10 to z = 0 into material [−1,5]×[0,5]; the sweep is the block
    // from z = −12 to 2, which overlaps the material in [−1,2]×[0,1]: area 3, and its
    // deepest corner (2, 1) is 1 from the side r = 0. A chuck block [1,3]×[0,2] meets
    // the same sweep in [1,2]×[0,1]: area 1.
    #[test]
    fn scan_locates_holder_and_chuck() {
        let stock = mp(-1.0, 5.0, 0.0, 5.0);
        let chuck = mp(1.0, 3.0, 0.0, 2.0);
        let steps = [
            Step {
                line: 7,
                tool: 1,
                from: Zr::new(-10.0, 0.0),
                to: Zr::new(0.0, 0.0),
                cuts: false,
            },
            Step {
                line: 8,
                tool: 1,
                from: Zr::new(0.0, 0.0),
                to: Zr::new(0.0, 0.0),
                cuts: false,
            },
        ];
        let tools = |n: u32| {
            (n == 1).then(|| {
                (
                    box_outline(-0.1, 0.1, 0.0, 0.1),
                    vec![box_outline(-2.0, 2.0, 0.0, 1.0)],
                    None,
                )
            })
        };
        let (h, c) = scan(&stock, &chuck, &steps, &tools);
        let h = h.expect("holder hit");
        assert_eq!(h.step, 0);
        assert!((h.area - 3.0).abs() < 1e-9, "{}", h.area);
        assert!((h.depth - 1.0).abs() < 1e-9);
        assert!(h.at.distance(Zr::new(2.0, 1.0)) < 1e-9, "{:?}", h.at);
        // chuck: holder sweep [−12,2]×[0,1] ∩ [1,3]×[0,2] = [1,2]×[0,1], area 1;
        // the first step already reaches it
        let c = c.expect("chuck hit");
        assert_eq!(c.step, 0);
        assert!((c.area - 1.0).abs() < 1e-9, "{}", c.area);
        // no overlap without material
        let (h, _) = scan(&mp(10.0, 12.0, 0.0, 1.0), &chuck, &steps, &tools);
        assert!(h.is_none());
    }
}
