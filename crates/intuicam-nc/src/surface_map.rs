//! Which line of a program gives which surface of the part its final shape (issue #755).
//!
//! It is worked out from what the program does: the motions as the independent reader
//! ([`mod@crate::read`]) finds them, the outline of each tool and the finished shape. The post says
//! nothing here, because a claim of its own would repeat its mistakes. So it works for a program
//! somebody else wrote too, when the drawing is there.
//!
//! **Contact.** At a place `s` of the finished shape with the normal `n` pointing away from the
//! material, a tool with the outline `O` about its programmed point `p` stands over it at the
//! height `h = (p − s)·n − max(−n·v)`, over the points `v` of `O`, as long as a point of `O` that
//! reaches that far lies over `s`. For a round nose that is the closed form `p = s + n·rε` of the
//! nose centre; for the straight edge of a blade a stretch of `p`. `h = 0` is contact. A line
//! *finishes* a surface where it passes over it at `h = 0` within a tolerance, and comes *near*
//! it up to [`NEAR`].
//!
//! Inside one uninterrupted cut each place belongs to the line that comes closest: where a
//! cylinder runs smoothly into a radius, both lines are within the tolerance of both surfaces
//! for a little way.
//!
//! Lines are counted from 1, as LinuxCNC's `motion_line` does. Axes as in [`mod@crate::read`].

use std::collections::{BTreeMap, BTreeSet};

use intui_model::{Bulge, Frame, Id, Shape, Side, Surface, Towards};
use intuicam_cam::{MoveKind, Toolpath};
use intuicam_geom::lathe::{point_segment_distance, Zr};

use crate::check::{arc_points, cycle_path};
use crate::playback::ToolShape;
use crate::read::{MotionKind, NcProgram};

/// How far (mm) above the finished shape a cut still counts as coming near it: about the
/// allowance roughing leaves. Ours; no standard says it.
pub const NEAR: f64 = 1.0;

/// How far (mm) the finished shape may stand off the drawn surface it is taken for: the middle of
/// a fit is not its nominal size. Ours.
const OFF_NOMINAL: f64 = 0.25;

/// The same for a surface square to the axis: fits move diameters only, and a face further off is
/// stock left for the second clamping. Ours.
const OFF_FACE: f64 = 0.02;

/// How much (cosine, 8°) its direction may differ from the drawn one.
const SAME_WAY: f64 = 0.99;

/// Distance (mm) between the places looked at on a surface.
const STEP: f64 = 0.04;

/// A line passes over a surface when it touches this length of it (mm), or half of the surface or
/// nearly all of its own way where that is less. A nose that stops in a corner touches the wall
/// too, and one that rolls round an edge touches the end of the surface before it: with the
/// radius `r` along `√(2·r·t)`, 0.17 mm for 0.8 mm and a tolerance `t` of 0.018 mm.
const PASSES: f64 = 0.2;

/// How flat (mm) a round nose counts as where it touches: less than the post's last digit.
const FLAT: f64 = 5e-4;

/// Surfaces a thread pass cuts into to the same depth (mm): one thread over a groove.
const SAME_DEPTH: f64 = 0.02;

/// Largest sag (mm) of the chords a drawn arc is followed with.
const SAG: f64 = 1e-4;

/// The finished shape, each stretch with the surface it belongs to, in the coordinates of a
/// program.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Finished {
    spots: Vec<Spot>,
    length: BTreeMap<Id<Surface>, f64>,
}

/// A short stretch of the finished shape.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    surface: Id<Surface>,
    at: Zr,
    /// Away from the material.
    normal: Zr,
    length: f64,
}

/// A piece of a drawn surface, straight.
struct Piece {
    a: Zr,
    b: Zr,
    normal: Zr,
}

impl Finished {
    /// The drawn surfaces themselves, where nobody knows what sizes were aimed at: a program from
    /// elsewhere. A [`Shape::Contour`] is not in it, for its shape stands in the drawing only.
    #[must_use]
    pub fn drawn<'a>(
        surfaces: impl IntoIterator<Item = (Id<Surface>, &'a Shape)>,
        frame: &Frame,
    ) -> Self {
        let mut out = Self::default();
        for (id, shape) in surfaces {
            for p in pieces(shape, frame) {
                out.add(id, p.a, p.b, p.normal);
            }
        }
        out
    }

    /// The closed, counter-clockwise `section` the program was planned for, each stretch given to
    /// the drawn surface it lies on. What lies on none, such as the break of a sharp edge, is left
    /// out.
    #[must_use]
    pub fn planned<'a>(
        section: &[Zr],
        surfaces: impl IntoIterator<Item = (Id<Surface>, &'a Shape)>,
        frame: &Frame,
    ) -> Self {
        let mut drawn = Vec::new();
        let mut contours = Vec::new();
        for (id, shape) in surfaces {
            if let Shape::Contour {
                side, front, back, ..
            } = shape
            {
                let place = |p: &intui_model::Point| {
                    to_program(Zr::new(p.z_mm, p.diameter_mm / 2.0), frame)
                };
                contours.push((id, *side, place(front), place(back)));
            }
            drawn.extend(pieces(shape, frame).into_iter().map(|p| (id, p)));
        }
        let n = section.len();
        let sides = (0..n).map(|i| (section[i], section[(i + 1) % n]));
        let mut out = Self::default();
        for (a, b) in sides {
            let way = b - a;
            // on the axis there is no surface
            if way.length() < 1e-9 || a.r.max(b.r) < 1e-9 {
                continue;
            }
            let way = way.normalized();
            let normal = Zr::new(way.r, -way.z);
            let middle = a.lerp(b, 0.5);
            let off = if normal.r.abs() < 0.1 {
                OFF_FACE
            } else {
                OFF_NOMINAL
            };
            let on = drawn
                .iter()
                .filter(|(_, p)| p.normal.dot(normal) > SAME_WAY)
                .map(|(id, p)| (*id, point_segment_distance(middle, p.a, p.b)))
                .filter(|(_, d)| *d < off)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id)
                .or_else(|| {
                    let inside = |side: Side| (side == Side::Inner) == (normal.r < 0.0);
                    contours
                        .iter()
                        .find(|(_, side, p, q)| {
                            inside(*side)
                                && middle.z < p.z.max(q.z) + 1e-6
                                && middle.z > p.z.min(q.z) - 1e-6
                        })
                        .map(|(id, ..)| *id)
                });
            if let Some(id) = on {
                out.add(id, a, b, normal);
            }
        }
        out
    }

    fn add(&mut self, surface: Id<Surface>, a: Zr, b: Zr, normal: Zr) {
        let length = a.distance(b);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = ((length / STEP).ceil() as usize).max(1);
        #[allow(clippy::cast_precision_loss)]
        let each = 1.0 / n as f64;
        #[allow(clippy::cast_precision_loss)]
        self.spots.extend((0..n).map(|i| Spot {
            surface,
            at: a.lerp(b, (i as f64 + 0.5) * each),
            normal,
            length: length * each,
        }));
        *self.length.entry(surface).or_default() += length;
    }

    /// The diameter that was aimed at on a cylinder (mm); the mean one on anything else.
    #[must_use]
    pub fn diameter(&self, surface: Id<Surface>) -> Option<f64> {
        let spots = self.spots.iter().filter(|s| s.surface == surface);
        let (sum, length) = spots.fold((0.0, 0.0), |(r, l), s| {
            (r + s.at.r * s.length, l + s.length)
        });
        (length > 0.0).then(|| 2.0 * sum / length)
    }

    /// Whether the surface is there before the program starts: nearly all of it lies on an edge of
    /// the `work`.
    #[must_use]
    pub fn is_on(&self, surface: Id<Surface>, work: &[Vec<Zr>]) -> bool {
        let edges = || {
            work.iter()
                .flat_map(|ring| (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()])))
        };
        let (mut there, mut all) = (0.0, 0.0);
        for s in self.spots.iter().filter(|s| s.surface == surface) {
            all += s.length;
            if edges().any(|(a, b)| point_segment_distance(s.at, a, b) < OFF_FACE) {
                there += s.length;
            }
        }
        all > 0.0 && there > 0.9 * all
    }

    /// The surfaces it has.
    pub fn surfaces(&self) -> impl Iterator<Item = Id<Surface>> + '_ {
        self.length.keys().copied()
    }
}

/// A point of the part, given by `z` and radius, in the coordinates of the program.
fn to_program(p: Zr, frame: &Frame) -> Zr {
    let [x, y, z] = frame.place([p.r, 0.0, p.z]);
    Zr::new(z, x.hypot(y))
}

/// The drawn surface in straight pieces, in the coordinates of the program.
fn pieces(shape: &Shape, frame: &Frame) -> Vec<Piece> {
    let at = |p: &intui_model::Point| Zr::new(p.z_mm, p.diameter_mm / 2.0);
    let out_of = |side: Side| if side == Side::Outer { 1.0 } else { -1.0 };
    // points, and the normal of each piece between two of them
    let (points, normal): (Vec<Zr>, Box<dyn Fn(Zr, Zr) -> Zr>) = match shape {
        Shape::Face {
            z_mm,
            towards,
            inner_diameter_mm,
            outer_diameter_mm,
            ..
        } => {
            // one without an outer end reaches as far as anything does
            let (inner, outer) = (
                inner_diameter_mm.unwrap_or(0.0) / 2.0,
                outer_diameter_mm.unwrap_or(2000.0) / 2.0,
            );
            let n = if *towards == Towards::Front {
                1.0
            } else {
                -1.0
            };
            (
                vec![Zr::new(*z_mm, inner), Zr::new(*z_mm, outer)],
                Box::new(move |_, _| Zr::new(n, 0.0)),
            )
        }
        Shape::Cylinder {
            side,
            diameter_mm,
            z_front_mm,
            z_back_mm,
            ..
        } => {
            let (r, n) = (diameter_mm / 2.0, out_of(*side));
            (
                vec![Zr::new(*z_front_mm, r), Zr::new(*z_back_mm, r)],
                Box::new(move |_, _| Zr::new(0.0, n)),
            )
        }
        Shape::Cone {
            side, front, back, ..
        } => {
            let n = out_of(*side);
            (
                vec![at(front), at(back)],
                Box::new(move |a, b| {
                    let w = (b - a).normalized();
                    let up = Zr::new(-w.r, w.z);
                    let s = if up.r * n < 0.0 { -1.0 } else { 1.0 };
                    Zr::new(up.z * s, up.r * s)
                }),
            )
        }
        Shape::Round {
            side,
            radius_mm,
            bulge,
            front,
            back,
            ..
        } => {
            let Some((centre, points)) = arc(*side, *radius_mm, *bulge, at(front), at(back)) else {
                return Vec::new();
            };
            let away = if *bulge == Bulge::Out { 1.0 } else { -1.0 };
            (
                points,
                Box::new(move |a, b| {
                    let n = (a.lerp(b, 0.5) - centre).normalized();
                    Zr::new(n.z * away, n.r * away)
                }),
            )
        }
        Shape::Contour { .. } | Shape::Other(_) => return Vec::new(),
    };
    let turned = |n: Zr| {
        // a direction: the frame without its origin
        Zr::new(frame.z_axis[2] * n.z, n.r)
    };
    points
        .windows(2)
        .filter(|w| w[0].distance(w[1]) > 1e-9)
        .map(|w| Piece {
            a: to_program(w[0], frame),
            b: to_program(w[1], frame),
            normal: turned(normal(w[0], w[1])),
        })
        .collect()
}

/// Centre and points of the arc with `radius` from `a` to `b` that bulges out of or into the
/// material; the shorter of the two.
fn arc(side: Side, radius: f64, bulge: Bulge, a: Zr, b: Zr) -> Option<(Zr, Vec<Zr>)> {
    let half = a.distance(b) / 2.0;
    if half < 1e-9 || half > radius + 1e-3 {
        return None;
    }
    let up = (radius * radius - half * half).max(0.0).sqrt();
    let way = (b - a).normalized();
    // the centre lies in the material of a rounded edge, and in the air of a fillet
    let material = if side == Side::Outer { -1.0 } else { 1.0 };
    let to_centre = if bulge == Bulge::Out {
        material
    } else {
        -material
    };
    let across = Zr::new(-way.r, way.z);
    let s = if across.r * to_centre < 0.0 {
        -1.0
    } else {
        1.0
    };
    let centre = a.lerp(b, 0.5) + Zr::new(across.z * s * up, across.r * s * up);
    let (u, v) = (a - centre, b - centre);
    let angle = u.cross(v).atan2(u.dot(v));
    let step = 2.0 * (1.0 - (SAG / radius).min(1.0)).acos();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = ((angle.abs() / step).ceil() as usize).max(1);
    #[allow(clippy::cast_precision_loss)]
    let points = (0..=n)
        .map(|i| {
            let (sin, cos) = (angle * i as f64 / n as f64).sin_cos();
            centre + Zr::new(u.z * cos - u.r * sin, u.z * sin + u.r * cos)
        })
        .collect();
    Some((centre, points))
}

/// What one line does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LineCuts {
    /// Surfaces that have their final shape where this line passes, each with how high above the
    /// finished shape it runs there on average (mm, below 0 deeper).
    pub finishes: BTreeMap<Id<Surface>, f64>,
    /// Surfaces it only comes near.
    pub near: BTreeSet<Id<Surface>>,
}

/// What every line of a program does.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfaceMap {
    /// By line number, from 1. Lines that serve no surface are not in it.
    pub lines: BTreeMap<usize, LineCuts>,
}

impl SurfaceMap {
    /// Of `program`, read back, with `tools` and the `finished` shape. `tolerance` is how far
    /// (mm) the program may stand off that shape by design.
    ///
    /// Threads are cut below the cylinder that stands for them in a drawing: the deepest passes
    /// finish it.
    #[must_use]
    pub fn of(
        program: &NcProgram,
        tools: &[ToolShape],
        finished: &Finished,
        tolerance: f64,
    ) -> Self {
        // one tool from one rapid to the next
        let mut cuts: Vec<Cut> = Vec::new();
        let mut open = false;
        for m in &program.motions {
            let Some(tool) = tools.iter().find(|t| Some(t.number) == m.tool) else {
                open = false;
                continue;
            };
            let place = |p: Zr| p + tool.offset;
            let (ways, thread): (Vec<Vec<Zr>>, bool) = match m.kind {
                MotionKind::Rapid => {
                    open = false;
                    continue;
                }
                MotionKind::Linear { .. } => (vec![vec![m.from, m.to]], false),
                MotionKind::Thread { .. } => (vec![vec![m.from, m.to]], true),
                MotionKind::Arc {
                    clockwise, centre, ..
                } => {
                    let mut way = vec![m.from];
                    way.extend(arc_points(m.from, m.to, centre, clockwise));
                    (vec![way], false)
                }
                MotionKind::ThreadCycle(c) => (feeds(&cycle_path(m.from, &c)), true),
            };
            let same = open
                && cuts
                    .last()
                    .is_some_and(|c| c.tool.number == tool.number && c.thread == thread);
            if !same {
                cuts.push(Cut {
                    tool,
                    thread,
                    ways: Vec::new(),
                });
            }
            open = true;
            if let Some(cut) = cuts.last_mut() {
                let ways = ways.into_iter().map(|w| w.into_iter().map(place).collect());
                cut.ways.extend(ways.map(|w| (m.line, w)));
            }
        }
        Self::of_cuts(&cuts, finished, tolerance)
    }

    /// Of a tool moved along `path`, as a planner means it: everything is on line 1. The path and
    /// the `outline` are about the same point.
    #[must_use]
    pub fn of_path(
        outline: &[Zr],
        path: &Toolpath,
        finished: &Finished,
        tolerance: f64,
    ) -> LineCuts {
        let tool = ToolShape {
            number: 0,
            outline: outline.to_vec(),
            offset: Zr::new(0.0, 0.0),
        };
        let cuts: Vec<Cut> = [false, true]
            .into_iter()
            .map(|thread| {
                let mut ways = Vec::new();
                let mut from = path.start;
                for m in &path.moves {
                    let cuts = match m.kind {
                        MoveKind::Feed { .. } => !thread,
                        MoveKind::Thread { .. } => thread,
                        MoveKind::Rapid | MoveKind::Dwell { .. } => false,
                    };
                    if cuts {
                        ways.push((1, vec![from, m.to]));
                    }
                    from = m.to;
                }
                Cut {
                    tool: &tool,
                    thread,
                    ways,
                }
            })
            .collect();
        let mut map = Self::of_cuts(&cuts, finished, tolerance);
        map.lines.remove(&1).unwrap_or_default()
    }

    fn of_cuts(cuts: &[Cut], finished: &Finished, tolerance: f64) -> Self {
        let mut out = Self::default();
        for cut in cuts.iter().filter(|c| !c.thread) {
            let tool = Reach::new(&cut.tool.outline);
            // length touched and height, by surface and line
            let mut touched: BTreeMap<(Id<Surface>, usize), (f64, f64)> = BTreeMap::new();
            let mut over: BTreeMap<(Id<Surface>, usize), f64> = BTreeMap::new();
            tool.over(finished, &cut.ways, |spot, heights| {
                let best = heights
                    .iter()
                    .filter(|(_, h)| h.abs() <= tolerance)
                    .map(|(_, h)| h.abs())
                    .fold(f64::INFINITY, f64::min);
                for &(way, h) in heights {
                    let line = cut.ways[way].0;
                    if h.abs() <= tolerance && h.abs() <= best + FLAT {
                        let t = touched.entry((spot.surface, line)).or_default();
                        t.0 += spot.length;
                        t.1 += spot.length * h;
                    } else if best.is_infinite() && h > tolerance && h <= NEAR {
                        *over.entry((spot.surface, line)).or_default() += spot.length;
                    }
                }
            });
            let mut own: BTreeMap<usize, f64> = BTreeMap::new();
            for (line, way) in &cut.ways {
                let length: f64 = way.windows(2).map(|w| w[0].distance(w[1])).sum();
                *own.entry(*line).or_default() += length;
            }
            let enough = |surface: &Id<Surface>, line: usize, length: f64| {
                let own = own.get(&line).copied().unwrap_or(0.0);
                let whole = finished.length.get(surface).copied().unwrap_or(0.0);
                let least = PASSES.min(0.5 * whole);
                // a plunge touches with its edge and not with its way
                length >= least || (own < 2.0 * least && own > 1e-6 && length >= 0.8 * own)
            };
            for ((surface, line), (length, sum)) in touched {
                if enough(&surface, line, length) {
                    let line = out.lines.entry(line).or_default();
                    line.finishes.insert(surface, sum / length);
                }
            }
            for ((surface, line), length) in over {
                if enough(&surface, line, length) {
                    out.lines.entry(line).or_default().near.insert(surface);
                }
            }
        }
        threads(cuts, finished, &mut out);
        for line in out.lines.values_mut() {
            let LineCuts { finishes, near } = line;
            near.retain(|s| !finishes.contains_key(s));
        }
        out.lines
            .retain(|_, l| !l.finishes.is_empty() || !l.near.is_empty());
        out
    }

    /// Every surface some line finishes.
    #[must_use]
    pub fn finished(&self) -> BTreeSet<Id<Surface>> {
        let all = self.lines.values().flat_map(|l| l.finishes.keys());
        all.copied().collect()
    }
}

/// Thread passes. A pass threads the surface it cuts deepest into: the chamfer before it and the
/// undercut behind it are only passed over. Of the passes over one surface the deepest finish it.
fn threads(cuts: &[Cut], finished: &Finished, out: &mut SurfaceMap) {
    // by surface: line, height of the pass
    let mut passes: BTreeMap<Id<Surface>, Vec<(usize, f64)>> = BTreeMap::new();
    for cut in cuts.iter().filter(|c| c.thread) {
        let tool = Reach::new(&cut.tool.outline);
        let mut over: BTreeMap<(usize, Id<Surface>), (f64, f64)> = BTreeMap::new();
        tool.over(finished, &cut.ways, |spot, heights| {
            // a wall the tool runs towards is not threaded
            if spot.normal.r.abs() < 0.5 {
                return;
            }
            for &(way, h) in heights.iter().filter(|(_, h)| *h <= NEAR) {
                let t = over.entry((way, spot.surface)).or_default();
                t.0 += spot.length;
                t.1 += spot.length * h;
            }
        });
        let mut by_way: BTreeMap<usize, Vec<(Id<Surface>, f64)>> = BTreeMap::new();
        for ((way, surface), (length, sum)) in over {
            by_way.entry(way).or_default().push((surface, sum / length));
        }
        for (way, surfaces) in by_way {
            let deepest = surfaces.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
            for (surface, h) in surfaces {
                if h <= deepest + SAME_DEPTH {
                    passes
                        .entry(surface)
                        .or_default()
                        .push((cut.ways[way].0, h));
                }
            }
        }
    }
    for (surface, passes) in passes {
        let deepest = passes.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        for (line, h) in passes {
            let line = out.lines.entry(line).or_default();
            if deepest < 0.0 && h <= deepest + 2.0 * FLAT {
                line.finishes.insert(surface, h);
            } else {
                line.near.insert(surface);
            }
        }
    }
}

/// One tool from one rapid to the next.
struct Cut<'a> {
    tool: &'a ToolShape,
    thread: bool,
    /// Line, and the way of the tool's reference point.
    ways: Vec<(usize, Vec<Zr>)>,
}

/// The stretches of a path that cut, each joined.
fn feeds(path: &Toolpath) -> Vec<Vec<Zr>> {
    let mut from = path.start;
    let mut out = Vec::new();
    for m in &path.moves {
        if matches!(m.kind, MoveKind::Feed { .. } | MoveKind::Thread { .. }) {
            out.push(vec![from, m.to]);
        }
        from = m.to;
    }
    out
}

/// How far a tool reaches each way.
struct Reach<'a> {
    outline: &'a [Zr],
}

impl<'a> Reach<'a> {
    fn new(outline: &'a [Zr]) -> Self {
        Self { outline }
    }

    /// Calls `each` for every spot with the lowest height of each way over it.
    fn over(
        &self,
        finished: &Finished,
        ways: &[(usize, Vec<Zr>)],
        mut each: impl FnMut(&Spot, &[(usize, f64)]),
    ) {
        let mut heights = Vec::new();
        // neighbours share their normal
        let mut last: Option<(Zr, (f64, [f64; 2]))> = None;
        for spot in &finished.spots {
            let n = spot.normal;
            let (reach, [lo, hi]) = match last {
                Some((m, r)) if m == n => r,
                _ => self.towards(n),
            };
            last = Some((n, (reach, [lo, hi])));
            let along = Zr::new(-n.r, n.z);
            heights.clear();
            for (k, (_, way)) in ways.iter().enumerate() {
                let mut lowest = f64::INFINITY;
                for w in way.windows(2) {
                    let (a, b) = (w[0] - spot.at, w[1] - spot.at);
                    // places of the reference point with the edge over the spot
                    let (ta, tb) = (a.dot(along), b.dot(along));
                    let (ha, hb) = (a.dot(n) - reach, b.dot(n) - reach);
                    if ta.max(tb) < lo || ta.min(tb) > hi {
                        continue;
                    }
                    let at = |t: f64| {
                        if (tb - ta).abs() < 1e-12 {
                            return ha.min(hb);
                        }
                        let u = ((t - ta) / (tb - ta)).clamp(0.0, 1.0);
                        ha + (hb - ha) * u
                    };
                    lowest = lowest.min(at(lo)).min(at(hi));
                }
                if lowest.is_finite() {
                    heights.push((k, lowest));
                }
            }
            if !heights.is_empty() {
                each(spot, &heights);
            }
        }
    }

    /// How far the outline reaches against the normal `n`, and where along the surface the
    /// reference point may then stand, seen from the place touched.
    fn towards(&self, n: Zr) -> (f64, [f64; 2]) {
        let along = Zr::new(-n.r, n.z);
        let depth = |v: &Zr| -v.dot(n);
        let reach = self
            .outline
            .iter()
            .map(depth)
            .fold(f64::NEG_INFINITY, f64::max);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for v in self.outline.iter().filter(|v| depth(v) >= reach - FLAT) {
            lo = lo.min(-v.dot(along));
            hi = hi.max(-v.dot(along));
        }
        (reach, [lo, hi])
    }
}
