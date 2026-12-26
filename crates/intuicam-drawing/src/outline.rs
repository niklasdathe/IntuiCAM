//! What is seen of a turned part from the side, and in a cut through its axis.
//!
//! The part is a surface of revolution, so both follow from its exact section in closed
//! form. Seen square to the axis, every circle about the axis is a straight line, and what
//! hides it lies in the same plane `z`: a point is covered exactly by the material farther
//! from the axis at its own `z`. The section is therefore split at every `z` where something
//! begins or ends; between two of these its pieces neither meet nor change their order.

use intuicam_geom::exact::{ExactSection, SectionShape};
use intuicam_geom::lathe::Zr;

use crate::view::ViewError;

/// Ends closer than this (mm) are the same point: ten times what the section counts as
/// coaxial, far under what a drawing resolves.
const SAME: f64 = 1e-5;
/// Surfaces meeting with less than this turn (rad) run into each other without an edge.
const SMOOTH: f64 = 1e-3;
/// The same where a swept curve is given as chords: they turn by √(8·s/ρ) at a sagitta `s`
/// of 0.5 µm, less than this down to a radius ρ of 0.1 mm.
const SMOOTH_CHORDS: f64 = 0.2;

/// A stretch of radii at one `z`.
pub type Radii = (f64, f64);

/// Straight lines at one `z` (circles or faces seen from the side).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Upright {
    pub z: f64,
    pub radii: Radii,
}

/// What one half of the drawing, above or below the axis, shows.
#[derive(Debug, Clone, Default)]
pub struct Half {
    /// Visible pieces of the section, by index.
    pub visible: Vec<(usize, SectionShape)>,
    /// Hidden ones.
    pub hidden: Vec<(usize, SectionShape)>,
    /// Visible edges.
    pub edges: Vec<Upright>,
    /// Hidden edges.
    pub hidden_edges: Vec<Upright>,
}

#[derive(Debug, Clone, Copy)]
enum Curve {
    Line,
    /// Above (`true`) or below its centre.
    Arc {
        centre: Zr,
        radius: f64,
        above: bool,
    },
}

/// A piece, or a part of an arc, with one radius at each `z`.
#[derive(Debug, Clone, Copy)]
struct Run {
    piece: usize,
    /// Ends, the lower `z` first.
    a: Zr,
    b: Zr,
    curve: Curve,
}

impl Run {
    fn radius(&self, z: f64) -> f64 {
        if (z - self.a.z).abs() <= SAME {
            return self.a.r;
        }
        if (z - self.b.z).abs() <= SAME {
            return self.b.r;
        }
        match self.curve {
            Curve::Line => {
                self.a
                    .lerp(self.b, (z - self.a.z) / (self.b.z - self.a.z))
                    .r
            }
            Curve::Arc {
                centre,
                radius,
                above,
            } => {
                let h = (radius * radius - (z - centre.z).powi(2)).max(0.0).sqrt();
                centre.r + if above { h } else { -h }
            }
        }
    }

    /// The part of it between two `z`.
    fn between(&self, z0: f64, z1: f64) -> SectionShape {
        let (a, b) = (Zr::new(z0, self.radius(z0)), Zr::new(z1, self.radius(z1)));
        match self.curve {
            Curve::Line => SectionShape::Line { a, b },
            // towards larger z an arc above its centre turns clockwise
            Curve::Arc {
                centre,
                radius,
                above,
            } => SectionShape::Arc {
                a,
                b,
                centre,
                radius,
                ccw: !above,
            },
        }
    }
}

/// The section, ordered along the axis.
#[derive(Debug, Clone)]
pub struct Meridian {
    shapes: Vec<SectionShape>,
    runs: Vec<Run>,
    /// Faces square to the axis: piece, place in `zs`, radii.
    faces: Vec<(usize, usize, Radii)>,
    /// Every `z` where a run begins or ends.
    zs: Vec<f64>,
    /// Between `zs[i]` and `zs[i + 1]`: the runs there, from the axis outwards.
    cells: Vec<Vec<usize>>,
    /// Edges: place in `zs` and radius.
    edges: Vec<(usize, f64)>,
}

fn ends(s: &SectionShape) -> (Zr, Zr) {
    match *s {
        SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => (a, b),
    }
}

/// Direction of a shape at its start or end, pointing into it.
fn into(s: &SectionShape, at_start: bool) -> Zr {
    match *s {
        SectionShape::Line { a, b } => {
            if at_start {
                (b - a).normalized()
            } else {
                (a - b).normalized()
            }
        }
        SectionShape::Arc {
            a, b, centre, ccw, ..
        } => {
            let q = if at_start { a } else { b } - centre;
            let left = Zr::new(-q.r, q.z).normalized();
            left * if ccw == at_start { 1.0 } else { -1.0 }
        }
    }
}

/// `from` without `cuts`; both as stretches of radii.
pub fn without(from: &[Radii], cuts: &[Radii]) -> Vec<Radii> {
    let mut left: Vec<Radii> = from.to_vec();
    for c in cuts {
        left = left
            .iter()
            .flat_map(|l| [(l.0, l.1.min(c.0)), (l.0.max(c.1), l.1)])
            .collect();
    }
    left.retain(|l| l.1 - l.0 > SAME);
    left
}

/// Stretches joined where they overlap or touch.
fn joined(mut v: Vec<Radii>) -> Vec<Radii> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Radii> = Vec::new();
    for s in v {
        match out.last_mut() {
            Some(l) if s.0 <= l.1 + SAME => l.1 = l.1.max(s.1),
            _ => out.push(s),
        }
    }
    out
}

impl Meridian {
    pub fn new(section: &ExactSection) -> Result<Self, ViewError> {
        let shapes: Vec<SectionShape> = section.pieces.iter().map(|p| p.shape).collect();
        if shapes.is_empty() {
            return Err(ViewError::NoSection);
        }
        let mut runs = Vec::new();
        let mut uprights = Vec::new();
        for (piece, s) in shapes.iter().enumerate() {
            match *s {
                SectionShape::Line { a, b } if (a.z - b.z).abs() <= SAME => {
                    uprights.push((piece, a.z, (a.r.min(b.r), a.r.max(b.r))));
                }
                SectionShape::Line { a, b } => {
                    let (a, b) = if a.z < b.z { (a, b) } else { (b, a) };
                    runs.push(Run {
                        piece,
                        a,
                        b,
                        curve: Curve::Line,
                    });
                }
                SectionShape::Arc { .. } => arc_runs(piece, s, &mut runs),
            }
        }

        let mut zs: Vec<f64> = runs.iter().flat_map(|r| [r.a.z, r.b.z]).collect();
        zs.extend(uprights.iter().map(|u| u.1));
        zs.sort_by(f64::total_cmp);
        zs.dedup_by(|b, a| *b - *a <= SAME);
        let place = |z: f64| {
            zs.iter()
                .position(|q| (q - z).abs() <= 2.0 * SAME)
                .expect("every end is in the list")
        };
        let faces = uprights
            .iter()
            .map(|(p, z, r)| (*p, place(*z), *r))
            .collect();

        let mut cells = vec![Vec::new(); zs.len() - 1];
        for (i, r) in runs.iter().enumerate() {
            for cell in &mut cells[place(r.a.z)..place(r.b.z)] {
                cell.push(i);
            }
        }
        for (c, cell) in cells.iter_mut().enumerate() {
            let middle = 0.5 * (zs[c] + zs[c + 1]);
            cell.sort_by(|a, b| runs[*a].radius(middle).total_cmp(&runs[*b].radius(middle)));
        }

        let edges = edges(section, &shapes)?
            .into_iter()
            .map(|p| (place(p.z), p.r))
            .collect();
        Ok(Self {
            shapes,
            runs,
            faces,
            zs,
            cells,
            edges,
        })
    }

    /// Least and greatest `z`.
    pub fn extent(&self) -> Radii {
        (self.zs[0], self.zs[self.zs.len() - 1])
    }

    /// Greatest radius.
    pub fn radius(&self) -> f64 {
        let arcs = self.shapes.iter().filter_map(|s| match s {
            // the top of an arc lies between its ends when it turns there
            SectionShape::Arc { centre, radius, .. } => {
                let top = centre.r + radius;
                self.runs
                    .iter()
                    .filter(|r| matches!(r.curve, Curve::Arc { centre: c, above: true, .. } if c == *centre))
                    .any(|r| r.a.z < centre.z && centre.z < r.b.z)
                    .then_some(top)
            }
            SectionShape::Line { .. } => None,
        });
        self.shapes
            .iter()
            .flat_map(|s| {
                let (a, b) = ends(s);
                [a.r, b.r]
            })
            .chain(arcs)
            .fold(0.0, f64::max)
    }

    /// Material beside `zs[k]`, on the side of smaller (`false`) or larger `z`.
    fn material(&self, k: usize, larger: bool) -> Vec<Radii> {
        let cell = match (larger, k) {
            (true, k) => k,
            (false, 0) => return Vec::new(),
            (false, k) => k - 1,
        };
        let Some(cell) = self.cells.get(cell) else {
            return Vec::new();
        };
        let mut r: Vec<f64> = cell
            .iter()
            .map(|i| self.runs[*i].radius(self.zs[k]))
            .collect();
        // solid down to the axis
        if r.len() % 2 == 1 {
            r.insert(0, 0.0);
        }
        r.chunks_exact(2).map(|c| (c[0], c[1])).collect()
    }

    fn outermost(&self, k: usize) -> [f64; 2] {
        [false, true].map(|side| self.material(k, side).last().map_or(0.0, |m| m.1))
    }

    /// The part from outside; `hidden` says whether what it covers is wanted too.
    pub fn outside(&self, hidden: bool) -> Half {
        let mut out = Half::default();
        for (piece, shape) in self.shapes.iter().enumerate() {
            let seen = |cell: usize, run: usize| self.cells[cell].last() == Some(&run);
            for (of_visible, wanted) in [(true, true), (false, hidden)] {
                if !wanted {
                    continue;
                }
                let list = if of_visible {
                    &mut out.visible
                } else {
                    &mut out.hidden
                };
                let mut parts = Vec::new();
                let mut whole = true;
                for (i, run) in self.runs.iter().enumerate().filter(|r| r.1.piece == piece) {
                    let mut open: Option<(f64, f64)> = None;
                    for c in 0..self.cells.len() {
                        if !self.cells[c].contains(&i) {
                            continue;
                        }
                        let span = (self.zs[c], self.zs[c + 1]);
                        if seen(c, i) == of_visible {
                            open = Some(open.map_or(span, |o| (o.0, span.1)));
                        } else {
                            whole = false;
                            parts.extend(open.take().map(|o| run.between(o.0, o.1)));
                        }
                    }
                    parts.extend(open.map(|o| run.between(o.0, o.1)));
                }
                if whole && !parts.is_empty() {
                    parts = vec![*shape];
                }
                list.extend(parts.into_iter().map(|s| (piece, s)));
            }
        }
        for k in 0..self.zs.len() {
            let z = self.zs[k];
            let [a, b] = self.outermost(k);
            let step = (a.min(b), a.max(b));
            let mut drawn = Vec::new();
            let mut covered = Vec::new();
            for (piece, _, r) in self.faces.iter().filter(|f| f.1 == k) {
                let open = (r.0.max(step.0), r.1.min(step.1));
                if open.1 - open.0 > SAME {
                    out.visible.push((*piece, upright(z, open)));
                    drawn.push(open);
                    covered.extend(without(&[*r], &[open]).into_iter().map(|c| (*piece, c)));
                } else {
                    covered.push((*piece, *r));
                }
            }
            // a line stands where the surface seen jumps in depth, be its ends sharp or
            // rounded, and where it has a corner
            let corners = || self.edges.iter().filter(|e| e.0 == k).map(|e| e.1);
            let on_outside = |r: f64| (r - a).abs() <= SAME || (r - b).abs() <= SAME;
            let jump = if step.1 - step.0 > SAME { step.1 } else { 0.0 };
            let edge = corners().filter(|r| on_outside(*r)).fold(jump, f64::max);
            for radii in without(&[(0.0, edge)], &drawn) {
                out.edges.push(Upright { z, radii });
                drawn.push(radii);
            }
            if hidden {
                for (piece, r) in covered {
                    for radii in without(&[r], &drawn) {
                        out.hidden.push((piece, upright(z, radii)));
                        drawn.push(radii);
                    }
                }
                let bounds = [false, true].map(|side| {
                    let m = self.material(k, side);
                    m.iter().flat_map(|m| [m.0, m.1]).collect::<Vec<_>>()
                });
                let jumps = |i: usize| {
                    let other = &bounds[1 - i];
                    bounds[i]
                        .iter()
                        .copied()
                        .filter(|r| !other.iter().any(|o| (o - r).abs() <= SAME))
                };
                let inside = jumps(0)
                    .chain(jumps(1))
                    .chain(corners())
                    .filter(|r| !on_outside(*r))
                    .fold(0.0, f64::max);
                for radii in without(&[(0.0, inside)], &drawn) {
                    out.hidden_edges.push(Upright { z, radii });
                }
            }
        }
        out
    }

    /// The part cut along its axis: the whole section, and the edges behind the cut that
    /// are seen through its bores and grooves.
    pub fn cut(&self) -> Half {
        let mut out = Half {
            visible: self.shapes.iter().copied().enumerate().collect(),
            ..Half::default()
        };
        for (k, z) in self.zs.iter().enumerate() {
            let drawn: Vec<Radii> = self
                .faces
                .iter()
                .filter(|f| f.1 == k)
                .map(|f| f.2)
                .collect();
            let sides = [self.material(k, false), self.material(k, true)];
            let corners: Vec<f64> = self
                .edges
                .iter()
                .filter(|e| e.0 == k)
                .map(|e| e.1)
                .collect();
            let mut radii: Vec<f64> = sides.iter().flatten().flat_map(|m| [m.0, m.1]).collect();
            radii.push(0.0);
            radii.sort_by(f64::total_cmp);
            // the wall behind the cut at a radius: `None` in the material
            let wall = |side: &[Radii], r: f64| {
                let free = !side.iter().any(|m| m.0 < r && r < m.1);
                let next = side.iter().map(|m| m.0).filter(|m| *m > r);
                free.then(|| next.fold(f64::INFINITY, f64::min))
            };
            let mut seen = Vec::new();
            for w in radii.windows(2).filter(|w| w[1] - w[0] > SAME) {
                let r = 0.5 * (w[0] + w[1]);
                let (Some(a), Some(b)) = (wall(&sides[0], r), wall(&sides[1], r)) else {
                    continue; // the cut face itself ends there
                };
                let same = a == b || (a - b).abs() <= SAME;
                if !same || corners.iter().any(|c| (c - a).abs() <= SAME) {
                    seen.push((w[0], w[1]));
                }
            }
            for radii in without(&joined(seen), &drawn) {
                out.edges.push(Upright { z: *z, radii });
            }
        }
        out
    }

    /// Whether something of the section is not seen from outside.
    pub fn has_inside(&self) -> bool {
        let h = self.outside(true);
        !h.hidden.is_empty()
    }

    /// Radius of the outermost (`outer`) or innermost surface at `z`.
    pub fn surface(&self, z: f64, outer: bool) -> Option<f64> {
        let c = self.zs.windows(2).position(|w| w[0] <= z && z <= w[1])?;
        let cell = &self.cells[c];
        let i = if outer { cell.last() } else { cell.first() }?;
        Some(self.runs[*i].radius(z))
    }

    /// Every `z` where a run begins or ends.
    pub fn stations(&self) -> &[f64] {
        &self.zs
    }

    /// The border of the cut face as short straight lines within `chord` (mm) of the arcs,
    /// with the axis where the part is solid there.
    pub fn border(&self, chord: f64) -> Vec<(Zr, Zr)> {
        let mut out = Vec::new();
        for s in &self.shapes {
            match *s {
                SectionShape::Line { a, b } => out.push((a, b)),
                SectionShape::Arc {
                    a,
                    b,
                    centre,
                    radius,
                    ccw,
                } => {
                    let (from, sweep) = sweep(a, b, centre, ccw);
                    let step = 2.0 * (1.0 - (chord / radius).min(1.0)).acos();
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let n = (sweep.abs() / step.max(1e-3)).ceil().max(1.0) as u32;
                    let mut at = a;
                    for i in 1..=n {
                        let to = if i == n {
                            b
                        } else {
                            let t = from + sweep * f64::from(i) / f64::from(n);
                            centre + Zr::new(t.cos(), t.sin()) * radius
                        };
                        out.push((at, to));
                        at = to;
                    }
                }
            }
        }
        for (c, cell) in self.cells.iter().enumerate() {
            if cell.len() % 2 == 1 {
                out.push((Zr::new(self.zs[c], 0.0), Zr::new(self.zs[c + 1], 0.0)));
            }
        }
        out
    }
}

fn upright(z: f64, r: Radii) -> SectionShape {
    SectionShape::Line {
        a: Zr::new(z, r.0),
        b: Zr::new(z, r.1),
    }
}

/// Start angle and signed sweep of an arc.
fn sweep(a: Zr, b: Zr, centre: Zr, ccw: bool) -> (f64, f64) {
    let angle = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
    let tau = std::f64::consts::TAU;
    let (from, to) = (angle(a), angle(b));
    let s = if ccw {
        (to - from).rem_euclid(tau)
    } else {
        -(from - to).rem_euclid(tau)
    };
    (from, s)
}

/// Splits an arc where it turns back along the axis.
fn arc_runs(piece: usize, s: &SectionShape, runs: &mut Vec<Run>) {
    let SectionShape::Arc {
        a,
        b,
        centre,
        radius,
        ccw,
    } = *s
    else {
        return;
    };
    let (a, b) = if ccw { (a, b) } else { (b, a) };
    let (from, sweep) = sweep(a, b, centre, true);
    let pi = std::f64::consts::PI;
    let mut points = vec![(from, a)];
    let mut k = (from / pi).floor() + 1.0;
    while k * pi < from + sweep {
        let z = centre.z
            + if k.rem_euclid(2.0) < 0.5 {
                radius
            } else {
                -radius
            };
        points.push((k * pi, Zr::new(z, centre.r)));
        k += 1.0;
    }
    points.push((from + sweep, b));
    for w in points.windows(2) {
        let (p, q) = (w[0].1, w[1].1);
        // an end at the turning point leaves nothing beyond it
        if (p.z - q.z).abs() <= SAME {
            continue;
        }
        let above = (0.5 * (w[0].0 + w[1].0)).sin() > 0.0;
        let (a, b) = if p.z < q.z { (p, q) } else { (q, p) };
        runs.push(Run {
            piece,
            a,
            b,
            curve: Curve::Arc {
                centre,
                radius,
                above,
            },
        });
    }
}

/// The points where two pieces meet at an angle: circles seen as edges of the part.
fn edges(section: &ExactSection, shapes: &[SectionShape]) -> Result<Vec<Zr>, ViewError> {
    struct End {
        at: Zr,
        into: Zr,
        chords: bool,
    }
    let mut all: Vec<End> = Vec::new();
    for (i, s) in shapes.iter().enumerate() {
        let face = section.pieces[i].face_index;
        let chords = section
            .pieces
            .iter()
            .filter(|p| p.face_index == face && matches!(p.shape, SectionShape::Line { .. }))
            .count()
            > 2;
        let (a, b) = ends(s);
        for (at, start) in [(a, true), (b, false)] {
            all.push(End {
                at,
                into: into(s, start),
                chords,
            });
        }
    }
    all.retain(|e| e.at.r > SAME);
    let mut out = Vec::new();
    while let Some(e) = all.pop() {
        let mut here = vec![];
        all.retain(|o| {
            let same = o.at.distance(e.at) <= SAME;
            if same {
                here.push((o.into, o.chords));
            }
            !same
        });
        if here.len() % 2 == 0 {
            return Err(ViewError::Open {
                z: e.at.z,
                r: e.at.r,
            });
        }
        // going on in the direction the other came from
        let turn = |o: Zr| e.into.cross(o * -1.0).atan2(e.into.dot(o * -1.0)).abs();
        let limit = if e.chords || here[0].1 {
            SMOOTH_CHORDS
        } else {
            SMOOTH
        };
        if here.len() > 1 || turn(here[0].0) > limit {
            out.push(e.at);
        }
    }
    Ok(out)
}
