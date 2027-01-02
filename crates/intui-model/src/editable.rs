//! From the surfaces of an imported part to an outline that can be edited, if the outline gives
//! every one of them back.

use crate::profile::{cross, label, length, scale, sub, sweep, Stretch};
use crate::{
    Bulge, Certainty, Design, Extensions, Facts, Id, Place, Point, Problem, Profile, Refused,
    Segment, SegmentKind, Shape, Side, SizedBy, Surface, Towards,
};

/// A surface as it is drawn, in the direction of the loop: the material is on its left.
struct Drawn<'a> {
    id: Id<Surface>,
    name: String,
    shape: &'a Shape,
    /// `[z, r]`
    start: [f64; 2],
    end: [f64; 2],
    centre: Option<[f64; 2]>,
}

impl Facts {
    /// The outline of a design, ready to be edited. Of a drawing it is made from the surfaces
    /// found in it: every piece keeps the ID of its surface, and a cone that breaks an edge
    /// between a cylinder and a face becomes a chamfer, so that it goes with them.
    ///
    /// It is given only if each surface comes out again within `tolerance_mm`: its two ends,
    /// and the centre of an arc.
    ///
    /// # Errors
    /// Every surface that an outline cannot explain, by name: one that is not round about the
    /// axis, one a person has yet to point out, one that nothing continues. The part can then
    /// be looked at and made, and not changed.
    pub fn editable(&self, design: Id<Design>, tolerance_mm: f64) -> Result<Profile, Refused> {
        let one = |why: String| Refused(vec![Problem(why)]);
        match self.designs.get(&design) {
            Some(Design::Drawing(_)) => {}
            Some(Design::Profile(p)) => return Ok(p.clone()),
            Some(Design::Other(u)) => {
                return Err(one(format!("the design is a {}, not known here", u.kind)))
            }
            None => return Err(one(format!("there is no design {design}"))),
        }
        let (mut drawn, mut bad) = (Vec::new(), Vec::new());
        for (id, surface) in &self.surfaces {
            let Some(seen) = surface.seen.get(&Place::Design(design)) else {
                continue;
            };
            let name = surface.name.clone();
            let name = name.unwrap_or_else(|| describe(*id, seen.shape.as_ref()));
            match (seen.state, &seen.shape) {
                (Certainty::Gone, _) => {}
                (Certainty::Check, _) => {
                    bad.push(format!("{name}: a person has to say first which it is"));
                }
                (Certainty::Certain, None) => bad.push(format!("{name}: its shape is not known")),
                (Certainty::Certain, Some(shape)) => match Drawn::new(*id, &name, shape) {
                    Ok(d) => drawn.push(d),
                    Err(why) => bad.push(format!("{name}: {why}")),
                },
            }
        }
        if bad.is_empty() && drawn.is_empty() {
            bad.push("no surface was found in the drawing".to_owned());
        }
        if bad.is_empty() {
            match chain(drawn, tolerance_mm) {
                Ok(all) => return outline(&all, tolerance_mm).map_err(Refused),
                Err(why) => bad = why,
            }
        }
        Err(Refused(bad.into_iter().map(Problem).collect()))
    }
}

/// A surface without a name of its own.
fn describe(id: Id<Surface>, shape: Option<&Shape>) -> String {
    match shape {
        Some(Shape::Face { z_mm, .. }) => format!("face at z {z_mm} mm"),
        Some(Shape::Cylinder {
            diameter_mm,
            z_front_mm,
            z_back_mm,
            ..
        }) => format!("cylinder Ø{diameter_mm} mm from z {z_front_mm} to {z_back_mm} mm"),
        Some(Shape::Cone { front, back, .. }) => format!(
            "cone from Ø{} to Ø{} mm at z {} mm",
            front.diameter_mm, back.diameter_mm, front.z_mm
        ),
        Some(Shape::Round {
            radius_mm, front, ..
        }) => format!("radius {radius_mm} mm at z {} mm", front.z_mm),
        Some(Shape::Other(u)) => format!("{} {id}", u.kind),
        _ => format!("surface {id}"),
    }
}

impl<'a> Drawn<'a> {
    fn new(id: Id<Surface>, name: &str, shape: &'a Shape) -> Result<Self, String> {
        let at = |p: &Point| [p.z_mm, p.diameter_mm / 2.0];
        // the loop runs towards the chuck outside and back in a bore
        let turned = |side: Side, front, back| match side {
            Side::Outer => (front, back),
            Side::Inner => (back, front),
        };
        let mut centre = None;
        let (start, end) = match shape {
            Shape::Face {
                z_mm,
                towards,
                inner_diameter_mm: Some(inner),
                outer_diameter_mm: Some(outer),
                ..
            } => {
                let (inner, outer) = ([*z_mm, inner / 2.0], [*z_mm, outer / 2.0]);
                match towards {
                    Towards::Front => (inner, outer),
                    Towards::Back => (outer, inner),
                }
            }
            Shape::Face { .. } => return Err("its edge is not known".to_owned()),
            Shape::Cylinder {
                side,
                diameter_mm,
                z_front_mm,
                z_back_mm,
                ..
            } => turned(
                *side,
                [*z_front_mm, diameter_mm / 2.0],
                [*z_back_mm, diameter_mm / 2.0],
            ),
            Shape::Cone {
                side, front, back, ..
            } => turned(*side, at(front), at(back)),
            Shape::Round {
                side,
                radius_mm,
                bulge,
                front,
                back,
                ..
            } => {
                let (start, end) = turned(*side, at(front), at(back));
                centre = Some(middle(start, end, *radius_mm, *bulge));
                (start, end)
            }
            Shape::Contour { .. } => {
                return Err("neither a face, a cylinder, a cone nor a plain radius".to_owned())
            }
            Shape::Other(_) => return Err("it is not turned".to_owned()),
        };
        Ok(Self {
            id,
            name: name.to_owned(),
            shape,
            start,
            end,
            centre,
        })
    }
}

/// The centre of an arc of less than half a turn: to the left of the way if it bulges out.
fn middle(start: [f64; 2], end: [f64; 2], radius: f64, bulge: Bulge) -> [f64; 2] {
    let way = sub(end, start);
    let chord = length(way);
    let far = (radius * radius - chord * chord / 4.0).max(0.0).sqrt();
    let left = scale([-way[1], way[0]], far / chord);
    let turn = match bulge {
        Bulge::Out => 1.0,
        Bulge::In => -1.0,
    };
    [0, 1].map(|i| (start[i] + end[i]) / 2.0 + turn * left[i])
}

/// The surfaces in the order of the loop. Where it meets the axis the next one starts there too.
fn chain(mut left: Vec<Drawn<'_>>, tolerance: f64) -> Result<Vec<Drawn<'_>>, Vec<String>> {
    let near = |a: [f64; 2], b: [f64; 2]| length(sub(a, b)) <= tolerance;
    let on_axis = |p: [f64; 2]| p[1] <= tolerance;
    let follows =
        |a: &Drawn<'_>, b: &Drawn<'_>| near(a.end, b.start) || on_axis(a.end) && on_axis(b.start);
    let mut bad = Vec::new();
    for d in &left {
        match left.iter().filter(|e| follows(d, e)).count() {
            1 => {}
            0 => bad.push(format!(
                "{}: no surface goes on from it at z {:.3}, Ø{:.3} mm",
                d.name,
                d.end[0],
                2.0 * d.end[1]
            )),
            _ => bad.push(format!("{}: more than one surface goes on from it", d.name)),
        }
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    // the front face if there is one, else whatever reaches furthest to the front
    let first = (0..left.len())
        .max_by(|&i, &j| {
            let key = |i: usize| {
                let d: &Drawn<'_> = &left[i];
                let z = d.start[0].max(d.end[0]);
                let front = matches!(
                    d.shape,
                    Shape::Face {
                        towards: Towards::Front,
                        ..
                    }
                );
                (z, front)
            };
            let (a, b) = (key(i), key(j));
            a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
        })
        .unwrap_or(0);
    let mut out = vec![left.swap_remove(first)];
    while let Some(next) = out
        .last()
        .and_then(|d| left.iter().position(|e| follows(d, e)))
    {
        out.push(left.swap_remove(next));
    }
    if left.is_empty() {
        return Ok(out);
    }
    Err(left
        .iter()
        .map(|d| format!("{}: not joined to the front of the part", d.name))
        .collect())
}

/// The outline of the chain, if it is the same as the chain.
fn outline(all: &[Drawn<'_>], tolerance: f64) -> Result<Profile, Vec<Problem>> {
    let n = all.len();
    let mut segments = Vec::with_capacity(n + 1);
    for (i, d) in all.iter().enumerate() {
        let kind = kind(d, &all[(i + n - 1) % n], &all[(i + 1) % n]);
        segments.push(Segment::new(kind, d.id, SizedBy::Drawing));
        if length(sub(d.end, all[(i + 1) % n].start)) > tolerance {
            segments.push(Segment::bare(SegmentKind::Axis));
        }
    }
    let out = Profile {
        segments,
        extensions: Extensions::new(),
    };
    // chamfers and radii that cannot be on a corner are named before the corners are looked for
    let mut bad: Vec<Problem> = Vec::new();
    for (i, d) in all.iter().enumerate() {
        let beside = [&all[(i + n - 1) % n], &all[(i + 1) % n]];
        if d.centre.is_some() && !on_a_corner(beside) {
            bad.push(Problem(format!(
                "{}: a radius can only be on an edge between two other surfaces",
                d.name
            )));
        }
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    let stretches = out.stretches().map_err(|e| vec![e])?;
    let found = stretches
        .iter()
        .filter_map(|s| Some((s.segment.surface?, s)));
    for ((_, s), d) in found.zip(all) {
        let off = off(s, d);
        if off > tolerance {
            bad.push(Problem(format!(
                "{}: as {} it would be {off:.4} mm away from the drawing",
                d.name,
                label(s.segment)
            )));
        }
    }
    if !bad.is_empty() {
        return Err(bad);
    }
    out.outline().map_err(|e| vec![e])?;
    Ok(out)
}

/// Whether the two can meet in a corner that a radius rounds.
fn on_a_corner([a, b]: [&Drawn<'_>; 2]) -> bool {
    let way = |d: &Drawn<'_>| {
        let way = sub(d.end, d.start);
        scale(way, 1.0 / length(way))
    };
    a.centre.is_none()
        && b.centre.is_none()
        && length(sub(a.end, a.start)) > 0.0
        && length(sub(b.end, b.start)) > 0.0
        && cross(way(a), way(b)).abs() > 1e-9
}

/// How far a piece is from the surface it stands for.
fn off(s: &Stretch<'_>, d: &Drawn<'_>) -> f64 {
    let ends = length(sub(s.start, d.start)).max(length(sub(s.end, d.end)));
    match (s.centre, d.centre) {
        (Some(a), Some(b)) => {
            // the same ends and another radius: as far as the middles of the arcs are apart
            let deep = |c, start, end| {
                let radius = length(sub(start, c));
                radius * (1.0 - (sweep(start, end, c) / 2.0).cos())
            };
            ends.max((deep(a, s.start, s.end) - deep(b, d.start, d.end)).abs())
        }
        _ => ends,
    }
}

fn kind(d: &Drawn<'_>, before: &Drawn<'_>, after: &Drawn<'_>) -> SegmentKind {
    match d.shape {
        Shape::Face { z_mm, .. } => SegmentKind::Face { z_mm: *z_mm },
        Shape::Cylinder { diameter_mm, .. } => SegmentKind::Cylinder {
            diameter_mm: *diameter_mm,
        },
        Shape::Round { radius_mm, .. } => SegmentKind::Round {
            radius_mm: *radius_mm,
        },
        Shape::Cone { front, back, .. } => {
            let way = sub(d.end, d.start).map(f64::abs);
            if breaks_an_edge(way, before, after) {
                SegmentKind::Chamfer {
                    width_mm: way[0],
                    angle_deg: way[1].atan2(way[0]).to_degrees(),
                }
            } else {
                SegmentKind::Cone {
                    front: front.clone(),
                    back: back.clone(),
                }
            }
        }
        // refused before
        Shape::Contour { .. } | Shape::Other(_) => SegmentKind::Axis,
    }
}

/// Whether a cone is a chamfer and no taper: between a cylinder and a face, and small beside
/// the cylinder. No standard draws that line; a quarter of the diameter is our own, and the
/// shape is the same either way.
fn breaks_an_edge(way: [f64; 2], before: &Drawn<'_>, after: &Drawn<'_>) -> bool {
    let diameter = match (before.shape, after.shape) {
        (Shape::Cylinder { diameter_mm, .. }, Shape::Face { .. })
        | (Shape::Face { .. }, Shape::Cylinder { diameter_mm, .. }) => *diameter_mm,
        _ => return false,
    };
    way.iter().all(|w| *w > 0.0 && *w <= diameter / 4.0)
}
