//! The turned outline that can be edited: pieces that say only what they are themselves. Where
//! one ends follows from its neighbours, so a changed size is one changed number.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::words::words;
use crate::{Bulge, Extensions, Id, Point, Problem, Shape, Side, Surface, Towards, Unknown};

/// Shorter than this is nothing, mm.
const TOL: f64 = 1e-6;

/// One closed loop of pieces: from the front face over the outside to the back face, then
/// through the bores back to the front.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Profile {
    pub segments: Vec<Segment>,
    pub extensions: Extensions,
}

/// One piece of the outline. (`piece` in the format; here that word is for a part of metal.)
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub kind: SegmentKind,
    /// The surface it is. Every kind but `Axis` and `Unseen` has one.
    pub surface: Option<Id<Surface>>,
    /// Where its sizes come from. Every kind but `Axis` and `Unseen` says it.
    pub origin: Option<SizedBy>,
    pub extensions: Extensions,
}

impl Segment {
    /// A piece that is a surface of the part.
    #[must_use]
    pub fn new(kind: SegmentKind, surface: Id<Surface>, origin: SizedBy) -> Self {
        let (surface, origin) = (Some(surface), Some(origin));
        Self {
            kind,
            surface,
            origin,
            extensions: Extensions::new(),
        }
    }

    /// `Axis` or `Unseen`, which are none.
    #[must_use]
    pub fn bare(kind: SegmentKind) -> Self {
        Self {
            kind,
            surface: None,
            origin: None,
            extensions: Extensions::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SegmentKind {
    /// Plane square to the axis.
    Face {
        z_mm: f64,
    },
    /// Cylinder about the axis.
    Cylinder {
        diameter_mm: f64,
    },
    /// Cone through two places. It ends where its neighbours cut it, not there.
    Cone {
        front: Point,
        back: Point,
    },
    /// Between a cylinder and a face: width along the cylinder, angle against the axis.
    Chamfer {
        width_mm: f64,
        angle_deg: f64,
    },
    /// Arc that touches both neighbours.
    Round {
        radius_mm: f64,
    },
    /// Along the axis: behind a solid end, or in front of the bottom of a blind bore.
    Axis,
    /// Nobody knows the shape between these places.
    Unseen {
        front: Point,
        back: Point,
    },
    Other(Unknown),
}

words! {
    /// Where the sizes of a piece come from.
    SizedBy {
        Drawing = "drawing", Typed = "typed", Template = "template", Measured = "measured",
    }
}

/// A piece with its ends, in the order of the loop; `[z, r]` in mm, `r` a radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch<'a> {
    pub segment: &'a Segment,
    pub start: [f64; 2],
    pub end: [f64; 2],
    /// Of an arc, whose sweep is less than half a turn.
    pub centre: Option<[f64; 2]>,
}

type Result<T> = std::result::Result<T, Problem>;

fn no<T>(why: impl Into<String>) -> Result<T> {
    Err(Problem(why.into()))
}

impl Profile {
    /// Each piece with its ends.
    ///
    /// # Errors
    /// Why the pieces make no outline: neighbours that never meet, a chamfer or radius that does
    /// not fit, something beyond the axis, a loop that runs the wrong way round.
    pub fn outline(&self) -> Result<Vec<Stretch<'_>>> {
        let loop_ = self.stretches()?;
        if volume(&loop_) <= 0.0 {
            return no("the outline runs the wrong way round");
        }
        Ok(loop_)
    }

    /// Volume by Pappus, arcs exactly. What is not seen counts as a straight line.
    ///
    /// # Errors
    /// As [`Self::outline`].
    pub fn volume_mm3(&self) -> Result<f64> {
        Ok(volume(&self.outline()?))
    }

    /// The shape of each surface, to a nanometre.
    ///
    /// # Errors
    /// As [`Self::outline`], and if a surface is there twice.
    pub fn shapes(&self) -> Result<BTreeMap<Id<Surface>, Shape>> {
        let mut out = BTreeMap::new();
        for s in self.outline()? {
            let (Some(surface), Some(shape)) = (s.segment.surface, shape(&s)) else {
                continue;
            };
            if out.insert(surface, shape).is_some() {
                return no(format!("the surface {surface} is there twice"));
            }
        }
        Ok(out)
    }

    fn stretches(&self) -> Result<Vec<Stretch<'_>>> {
        let all = &self.segments;
        let is_blend = |s: &Segment| {
            matches!(
                s.kind,
                SegmentKind::Chamfer { .. } | SegmentKind::Round { .. }
            )
        };
        if let Some(SegmentKind::Other(u)) = all
            .iter()
            .map(|s| &s.kind)
            .find(|k| matches!(k, SegmentKind::Other(_)))
        {
            return no(format!(
                "the outline has a {}, which is not known here",
                u.kind
            ));
        }
        let main: Vec<usize> = (0..all.len()).filter(|&i| !is_blend(&all[i])).collect();
        let n = main.len();
        if n < 3 {
            return no("an outline has three pieces or more, chamfers and radii aside");
        }
        // the corners between neighbours, as if there were no chamfers and radii
        let mut corners = Vec::with_capacity(n);
        for k in 0..n {
            corners.push(self.corner(&main, k)?);
        }
        let mut ends = vec![([0.0; 2], [0.0; 2], None); all.len()];
        for k in 0..n {
            ends[main[k]].0 = corners[(k + n - 1) % n];
            ends[main[k]].1 = corners[k];
        }
        for k in 0..n {
            let (a, b) = (main[k], main[(k + 1) % n]);
            let between = (b + all.len() - a - 1) % all.len();
            if between > 1 {
                return no("more than one chamfer or radius on one edge");
            }
            if between == 1 {
                let i = (a + 1) % all.len();
                let corner = corners[k];
                let (from, to) = (corners[(k + n - 1) % n], corners[(k + 1) % n]);
                let (start, end, centre) = blend(&all[i], [&all[a], &all[b]], from, corner, to)?;
                ends[a].1 = start;
                ends[b].0 = end;
                ends[i] = (start, end, centre);
            }
        }
        let out: Vec<Stretch<'_>> = all
            .iter()
            .zip(ends)
            .map(|(segment, (start, end, centre))| Stretch {
                segment,
                start,
                end,
                centre,
            })
            .collect();
        for k in 0..n {
            // turned round: its chamfers and radii overlap
            let whole = sub(corners[k], corners[(k + n - 1) % n]);
            let s = &out[main[k]];
            if dot(whole, sub(s.end, s.start)) < 0.0 {
                let what = name(s.segment);
                return no(format!(
                    "the chamfers or radii on a {what} do not fit on it"
                ));
            }
        }
        for s in &out {
            if s.start[1].min(s.end[1]) < -TOL {
                return no(format!("the {} goes beyond the axis", name(s.segment)));
            }
            if length(sub(s.end, s.start)) < TOL {
                return no(format!("nothing is left of a {}", name(s.segment)));
            }
        }
        Ok(out)
    }

    /// Where the `k`-th main piece and the next one meet.
    fn corner(&self, main: &[usize], k: usize) -> Result<[f64; 2]> {
        let n = main.len();
        let (a, b) = (&self.segments[main[k]], &self.segments[main[(k + 1) % n]]);
        let end = match (line(a), line(b)) {
            (Some(p), Some(q)) => {
                let det = cross(p.1, q.1);
                if det.abs() < 1e-12 {
                    return no(format!(
                        "the {} and the {} beside each other never meet",
                        name(a),
                        name(b)
                    ));
                }
                let t = cross(sub(q.0, p.0), q.1) / det;
                return Ok([p.0[0] + t * p.1[0], p.0[1] + t * p.1[1]]);
            }
            (Some(line), None) => (self.unseen_ends(main, (k + 1) % n)?[0], line, a),
            (None, Some(line)) => (self.unseen_ends(main, k)?[1], line, b),
            (None, None) => return no("two unseen stretches beside each other are one"),
        };
        let (place, line, beside) = end;
        if distance(place, line) > TOL {
            return no(format!(
                "the unseen stretch does not reach the {}",
                name(beside)
            ));
        }
        Ok(place)
    }

    /// The two places of an unseen stretch in the order of the loop: front first on the
    /// outside, back first in a bore. Its neighbours say which it is.
    fn unseen_ends(&self, main: &[usize], k: usize) -> Result<[[f64; 2]; 2]> {
        let SegmentKind::Unseen { front, back } = &self.segments[main[k]].kind else {
            return no("not an unseen stretch");
        };
        let (front, back) = (place(front), place(back));
        let n = main.len();
        let off = |place, k: usize| {
            line(&self.segments[main[k % n]]).map_or(0.0, |line| distance(place, line))
        };
        let (before, after) = (k + n - 1, k + 1);
        let forward = off(front, before) + off(back, after);
        let backward = off(back, before) + off(front, after);
        // both lie on both neighbours, as in the middle of a cylinder: the faces before and
        // after say which way the loop runs
        let face = |k: usize| match self.segments[main[k % n]].kind {
            SegmentKind::Face { z_mm } => Some(z_mm),
            _ => None,
        };
        let behind = (1..n).find_map(|i| face(k + n - i));
        let ahead = (1..n).find_map(|i| face(k + i));
        let way_back = matches!((behind, ahead), (Some(a), Some(b)) if b > a);
        let turn = if (forward - backward).abs() < TOL {
            way_back
        } else {
            backward < forward
        };
        Ok(if turn { [back, front] } else { [front, back] })
    }
}

/// The chamfer or radius `s` on the corner between two pieces that come from `from` and go on
/// to `to`: its start, end and centre.
#[allow(clippy::type_complexity)]
fn blend(
    s: &Segment,
    beside: [&Segment; 2],
    from: [f64; 2],
    corner: [f64; 2],
    to: [f64; 2],
) -> Result<([f64; 2], [f64; 2], Option<[f64; 2]>)> {
    if beside
        .iter()
        .any(|b| matches!(b.kind, SegmentKind::Unseen { .. }))
    {
        return no(format!("a {} on an edge that was not seen", name(s)));
    }
    let (u, v) = (sub(from, corner), sub(to, corner));
    if length(u) < TOL || length(v) < TOL {
        return no("two corners of the outline fall together");
    }
    let (u, v) = (scale(u, 1.0 / length(u)), scale(v, 1.0 / length(v)));
    let at = |way: [f64; 2], far: f64| [corner[0] + way[0] * far, corner[1] + way[1] * far];
    match s.kind {
        SegmentKind::Chamfer {
            width_mm,
            angle_deg,
        } => {
            let leg = |b: &Segment| match b.kind {
                SegmentKind::Cylinder { .. } => Some(width_mm),
                SegmentKind::Face { .. } => Some(width_mm * angle_deg.to_radians().tan()),
                _ => None,
            };
            match (leg(beside[0]), leg(beside[1])) {
                (Some(a), Some(b)) if name(beside[0]) != name(beside[1]) => {
                    Ok((at(u, a), at(v, b), None))
                }
                _ => no("a chamfer lies between a cylinder and a face; elsewhere use a cone"),
            }
        }
        SegmentKind::Round { radius_mm } => {
            let half = dot(u, v).clamp(-1.0, 1.0).acos() / 2.0;
            let middle = [u[0] + v[0], u[1] + v[1]];
            let leg = radius_mm / half.tan();
            let centre = at(middle, radius_mm / half.sin() / length(middle));
            Ok((at(u, leg), at(v, leg), Some(centre)))
        }
        _ => no("neither chamfer nor radius"),
    }
}

/// A piece as a place and a direction; `None` for an unseen one.
fn line(s: &Segment) -> Option<([f64; 2], [f64; 2])> {
    match &s.kind {
        SegmentKind::Face { z_mm } => Some(([*z_mm, 0.0], [0.0, 1.0])),
        SegmentKind::Cylinder { diameter_mm } => Some(([0.0, diameter_mm / 2.0], [1.0, 0.0])),
        SegmentKind::Axis => Some(([0.0; 2], [1.0, 0.0])),
        SegmentKind::Cone { front, back } => Some((place(front), sub(place(back), place(front)))),
        _ => None,
    }
}

const fn name(s: &Segment) -> &'static str {
    match s.kind {
        SegmentKind::Face { .. } => "face",
        SegmentKind::Cylinder { .. } => "cylinder",
        SegmentKind::Cone { .. } => "cone",
        SegmentKind::Chamfer { .. } => "chamfer",
        SegmentKind::Round { .. } => "radius",
        SegmentKind::Axis => "axis",
        SegmentKind::Unseen { .. } => "unseen stretch",
        SegmentKind::Other(_) => "piece",
    }
}

/// `-π ∮ r² dz`, positive for a loop that has the material on its left.
fn volume(all: &[Stretch<'_>]) -> f64 {
    let squares: f64 = all
        .iter()
        .map(|s| {
            let ([z0, r0], [z1, r1]) = (s.start, s.end);
            let Some(c) = s.centre else {
                return (z1 - z0) * (r0 * r0 + r0 * r1 + r1 * r1) / 3.0;
            };
            let radius = length(sub(s.start, c));
            let t0 = (r0 - c[1]).atan2(z0 - c[0]);
            let t1 = t0 + sweep(s.start, s.end, c);
            // ∫ (c + R sin t)² · (-R sin t) dt
            let whole = |t: f64| {
                let (sin, cos) = t.sin_cos();
                radius
                    * (c[1] * c[1] * cos - c[1] * radius * (t - sin * cos)
                        + radius * radius * (cos - cos.powi(3) / 3.0))
            };
            whole(t1) - whole(t0)
        })
        .sum();
    -PI * squares
}

/// Angle from `a` to `b` about `c`, the short way; positive is anticlockwise in (z, r).
fn sweep(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    let angle = |p: [f64; 2]| (p[1] - c[1]).atan2(p[0] - c[0]);
    (angle(b) - angle(a) + PI).rem_euclid(TAU) - PI
}

fn shape(s: &Stretch<'_>) -> Option<Shape> {
    let extensions = Extensions::new;
    let at = |p: [f64; 2]| Point::new(tidy(p[0]), tidy(2.0 * p[1]));
    // the loop runs towards the chuck outside and back in a bore
    let (side, front, back) = if s.start[0] > s.end[0] {
        (Side::Outer, s.start, s.end)
    } else {
        (Side::Inner, s.end, s.start)
    };
    Some(match &s.segment.kind {
        SegmentKind::Face { z_mm } => Shape::Face {
            z_mm: tidy(*z_mm),
            towards: if s.end[1] > s.start[1] {
                Towards::Front
            } else {
                Towards::Back
            },
            inner_diameter_mm: Some(tidy(2.0 * s.start[1].min(s.end[1]))),
            outer_diameter_mm: Some(tidy(2.0 * s.start[1].max(s.end[1]))),
            extensions: extensions(),
        },
        SegmentKind::Cylinder { diameter_mm } => Shape::Cylinder {
            side,
            diameter_mm: tidy(*diameter_mm),
            z_front_mm: tidy(front[0]),
            z_back_mm: tidy(back[0]),
            extensions: extensions(),
        },
        SegmentKind::Cone { .. } | SegmentKind::Chamfer { .. } => Shape::Cone {
            side,
            front: at(front),
            back: at(back),
            extensions: extensions(),
        },
        SegmentKind::Round { radius_mm } => Shape::Round {
            side,
            radius_mm: tidy(*radius_mm),
            // the material is on the left of the loop
            bulge: if sweep(s.start, s.end, s.centre?) > 0.0 {
                Bulge::Out
            } else {
                Bulge::In
            },
            front: at(front),
            back: at(back),
            extensions: extensions(),
        },
        SegmentKind::Axis | SegmentKind::Unseen { .. } | SegmentKind::Other(_) => return None,
    })
}

/// To 10⁻⁶, as the format asks; below that is rounding of the sums above.
fn tidy(x: f64) -> f64 {
    format!("{x:.6}").parse::<f64>().unwrap_or(x) + 0.0
}

fn place(p: &Point) -> [f64; 2] {
    [p.z_mm, p.diameter_mm / 2.0]
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: [f64; 2], by: f64) -> [f64; 2] {
    [a[0] * by, a[1] * by]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn length(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}

fn distance(p: [f64; 2], (q, way): ([f64; 2], [f64; 2])) -> f64 {
    cross(way, sub(p, q)).abs() / length(way)
}
