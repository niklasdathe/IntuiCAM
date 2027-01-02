//! The surfaces of a part, as the shared record of it describes them (`intui-model`): one for
//! every cylinder, face, cone and arc of the turned outline, and one for what is not turned.
//!
//! - From a STEP file each surface is read off the exact face it comes from, with the name and
//!   the UUIDs the file gives that face. Every face of the finished part is in a surface. Two
//!   faces that are one surface (the halves of a cylinder) are in one.
//! - Without exact faces (STL, a mesh, a scanned outline) they are the segments of the profile, a
//!   groove being three.
//!
//! [`crate::identity`] finds out which surface of the record each of them is.

use intui_model::{Bulge, Extensions, Frame, Point, Shape, Side, Towards, Unknown};
use intuicam_geom::exact::{
    exact_section, ExactFace, ExactSection, ExactSurface, FaceLabel, PartAxis, SectionShape,
    EXACT_TOL,
};
use intuicam_geom::{DVec3, Zr};
use serde_json::{json, Map, Value};

use crate::features::{segments, Feature, FeatureKind};
use crate::PartAnalysis;

/// Least share of the full ring a plane square to the axis has to fill to count as turned. Below
/// it the plane is the end of a milled flat or the floor of a slot, and its corners do not say
/// which ring it lies in. Our own value, no outside reference.
const MIN_RING: f64 = 0.5;

/// A surface where it was found, before anybody knows which of the record it is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FoundSurface {
    /// In the frame of [`Found`]; `None` for a free form that is not turned.
    pub shape: Option<Shape>,
    /// The faces it is made of (`face_index`); empty without exact faces.
    pub faces: Vec<usize>,
    /// Names the file gives these faces.
    pub names: Vec<String>,
    /// UUIDs the file gives them.
    pub uuids: Vec<String>,
}

/// The surfaces of one drawing, mesh or scan.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    /// Where the frame of the part lies in the coordinates of the drawing.
    pub frame: Frame,
    /// The turned ones along the outline, outside first, each side front to back; then the rest.
    pub surfaces: Vec<FoundSurface>,
}

/// The surfaces of an analysed part. `faces` and `labels` are those its file was read with
/// (`intuicam_io::Model`); without them the surfaces are those of the profile.
#[must_use]
pub fn surfaces(analysis: &PartAnalysis, faces: &[ExactFace], labels: &[FaceLabel]) -> Found {
    let setup = &analysis.setup.frame;
    if !labels.is_empty() {
        let axis = crate::exact::refined_axis(faces, &analysis.setup);
        if let Some(found) = of_faces(faces, labels, axis, setup.x) {
            return found;
        }
    }
    let p = &analysis.profile;
    let mut all = analysis.all_features();
    all.sort_by_key(|f| f.side == crate::features::Side::Inner);
    let mut shapes: Vec<Shape> = all.iter().flat_map(Feature::shapes).collect();
    shapes.extend(p.face_recesses.iter().flat_map(|r| recess(r)));
    Found {
        frame: frame(setup.origin, setup.z, setup.x),
        surfaces: shapes.into_iter().map(of_shape).collect(),
    }
}

/// The surfaces of an outline that was measured, each side from the front to the back; `frame` is
/// where the part lies in the coordinates of the scan.
#[must_use]
pub fn surfaces_of_outline(outer: &[Zr], inner: &[Zr], frame: Frame) -> Found {
    let length = outer.iter().chain(inner).map(|p| -p.z).fold(0.0, f64::max);
    let of = |line, side| segments(line, side, length);
    let mut all = of(outer, crate::features::Side::Outer);
    all.extend(of(inner, crate::features::Side::Inner));
    Found {
        frame,
        surfaces: all.iter().flat_map(Feature::shapes).map(of_shape).collect(),
    }
}

fn of_shape(shape: Shape) -> FoundSurface {
    FoundSurface {
        shape: Some(shape),
        ..FoundSurface::default()
    }
}

/// A frame with `z` along the axis and `x` as near to the one given as it can be.
fn frame(origin: DVec3, z: DVec3, x: DVec3) -> Frame {
    let z = z.normalize();
    let x = (x - z * x.dot(z))
        .try_normalize()
        .unwrap_or_else(|| z.any_orthonormal_vector());
    let tidy = |v: DVec3| v.to_array().map(tidy);
    Frame {
        origin_mm: tidy(origin),
        z_axis: unit(z),
        x_axis: unit(x),
        extensions: Extensions::new(),
    }
}

/// A number without the last digits of a calculation: 15 and not 14.999999999999996.
pub(crate) fn tidy(v: f64) -> f64 {
    let v = (v * 1e9).round() / 1e9;
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// An axis that runs along one of the coordinates does so exactly.
fn unit(v: DVec3) -> [f64; 3] {
    let near = DVec3::from_array(v.to_array().map(f64::round));
    if (near - v).length() < 1e-9 {
        near.to_array().map(tidy)
    } else {
        v.to_array()
    }
}

fn point(p: Zr) -> Point {
    Point::new(tidy(p.z), tidy(p.diameter()))
}

pub(crate) fn face(z: f64, towards: Towards, r: (f64, f64)) -> Shape {
    Shape::Face {
        z_mm: tidy(z),
        towards,
        inner_diameter_mm: Some(tidy(2.0 * r.0.min(r.1))),
        outer_diameter_mm: Some(tidy(2.0 * r.0.max(r.1))),
        extensions: Extensions::new(),
    }
}

pub(crate) fn cylinder(side: Side, r: f64, z: (f64, f64)) -> Shape {
    Shape::Cylinder {
        side,
        diameter_mm: tidy(2.0 * r),
        z_front_mm: tidy(z.0.max(z.1)),
        z_back_mm: tidy(z.0.min(z.1)),
        extensions: Extensions::new(),
    }
}

fn front_to_back(a: Zr, b: Zr) -> (Point, Point) {
    let (front, back) = if a.z >= b.z { (a, b) } else { (b, a) };
    (point(front), point(back))
}

pub(crate) fn cone(side: Side, a: Zr, b: Zr) -> Shape {
    let (front, back) = front_to_back(a, b);
    Shape::Cone {
        side,
        front,
        back,
        extensions: Extensions::new(),
    }
}

pub(crate) fn round(side: Side, radius: f64, bulge: Bulge, a: Zr, b: Zr) -> Shape {
    let (front, back) = front_to_back(a, b);
    Shape::Round {
        side,
        radius_mm: tidy(radius),
        bulge,
        front,
        back,
        extensions: Extensions::new(),
    }
}

pub(crate) fn contour(side: Side, a: Zr, b: Zr) -> Shape {
    let (front, back) = front_to_back(a, b);
    Shape::Contour {
        side,
        front,
        back,
        extensions: Extensions::new(),
    }
}

/// The surfaces of a ring-shaped recess in an end face, from the inner edge of its mouth to the
/// outer one. Its inner wall is turned from outside, its outer wall from inside.
fn recess(section: &[Zr]) -> Vec<Shape> {
    let deepest = section.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let wall = |a: Zr, b: Zr| {
        if b.z < a.z || (b.z == a.z && a.z > deepest) {
            Side::Outer
        } else {
            Side::Inner
        }
    };
    section
        .windows(2)
        .filter(|w| w[0].distance(w[1]) > EXACT_TOL)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            if (a.z - b.z).abs() < EXACT_TOL {
                face(a.z, Towards::Front, (a.r, b.r))
            } else if (a.r - b.r).abs() < EXACT_TOL {
                cylinder(wall(a, b), a.r, (a.z, b.z))
            } else {
                cone(wall(a, b), a, b)
            }
        })
        .collect()
}

/// The outline of a turned surface and the faces that have it.
struct Turned {
    outline: Outline,
    faces: Vec<usize>,
}

#[derive(Clone, Copy)]
enum Outline {
    Piece(SectionShape),
    /// Any other line, from its front end to its back end.
    Free(Zr, Zr),
}

impl Outline {
    /// Of one face, from its pieces of the section.
    fn of(pieces: &[SectionShape]) -> Option<Self> {
        let (&first, more) = pieces.split_first()?;
        let mut whole = first;
        for p in more {
            let (SectionShape::Line { a, b }, SectionShape::Line { a: c, b: d }) = (whole, *p)
            else {
                return Self::free(pieces);
            };
            let u = (b - a).normalized();
            if u.cross(c - a).abs() > EXACT_TOL || u.cross(d - a).abs() > EXACT_TOL {
                return Self::free(pieces);
            }
            whole = union(whole, *p);
        }
        Some(Self::Piece(whole))
    }

    /// From end to end; a closed line from its frontmost point to its rearmost.
    fn free(pieces: &[SectionShape]) -> Option<Self> {
        let all: Vec<Zr> = pieces
            .iter()
            .flat_map(|p| <[Zr; 2]>::from(ends(p)))
            .collect();
        let once = |p: &&Zr| all.iter().filter(|q| q.distance(**p) < EXACT_TOL).count() == 1;
        let open: Vec<&Zr> = all.iter().filter(once).collect();
        let of = if open.len() >= 2 {
            open
        } else {
            all.iter().collect()
        };
        let front = of.iter().max_by(|p, q| p.z.total_cmp(&q.z))?;
        let back = of.iter().min_by(|p, q| p.z.total_cmp(&q.z))?;
        Some(Self::Free(**front, **back))
    }

    fn same_surface(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Piece(s), Self::Piece(t)) => one_surface(s, t),
            (Self::Free(a, b), Self::Free(c, d)) => {
                a.distance(*c) < EXACT_TOL && b.distance(*d) < EXACT_TOL
            }
            _ => false,
        }
    }

    fn join(&mut self, other: &Self) {
        if let (Self::Piece(s), Self::Piece(t)) = (&mut *self, other) {
            *s = union(*s, *t);
        }
    }
}

fn ends(s: &SectionShape) -> (Zr, Zr) {
    match *s {
        SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => (a, b),
    }
}

/// Whether two pieces are parts of one surface: on the same line or circle, and more than
/// touching.
fn one_surface(s: &SectionShape, t: &SectionShape) -> bool {
    let close = |p: f64, q: f64| (p - q).abs() < EXACT_TOL;
    let ((a, b), (c, d)) = (ends(s), ends(t));
    match (s, t) {
        (SectionShape::Line { .. }, SectionShape::Line { .. }) => {
            let (u, len) = ((b - a).normalized(), a.distance(b));
            let off = |p: Zr| u.cross(p - a).abs();
            let (p, q) = (u.dot(c - a), u.dot(d - a));
            off(c) < EXACT_TOL
                && off(d) < EXACT_TOL
                && len.min(p.max(q)) - p.min(q).max(0.0) > EXACT_TOL
        }
        (SectionShape::Arc { .. }, SectionShape::Arc { .. }) => {
            let same = |p: Zr, q: Zr| close(p.z, q.z) && close(p.r, q.r);
            same(a, c) && same(b, d) || same(a, d) && same(b, c)
        }
        _ => false,
    }
}

fn union(s: SectionShape, t: SectionShape) -> SectionShape {
    let SectionShape::Line { a, b } = s else {
        return s;
    };
    let (c, d) = ends(&t);
    let along = |p: &Zr| (b - a).dot(*p - a);
    let all = [a, b, c, d];
    let first = all.iter().min_by(|p, q| along(p).total_cmp(&along(q)));
    let last = all.iter().max_by(|p, q| along(p).total_cmp(&along(q)));
    SectionShape::Line {
        a: *first.unwrap_or(&a),
        b: *last.unwrap_or(&b),
    }
}

/// The surfaces of exact faces. `None` if none of them is turned about `axis`.
fn of_faces(
    faces: &[ExactFace],
    labels: &[FaceLabel],
    mut axis: PartAxis,
    x: DVec3,
) -> Option<Found> {
    let label = |i: usize| labels.iter().find(|l| l.face_index == i);
    let about =
        |p: [f64; 3], axis: &PartAxis| DVec3::from_array(p) - DVec3::from_array(axis.origin);
    let dir = DVec3::from_array(axis.direction);

    // a plane that fills little of its ring is no turned face
    let mut whole = Vec::new();
    for f in faces {
        let ring = match exact_section(std::slice::from_ref(f), axis)
            .pieces
            .as_slice()
        {
            [p] if matches!(f.surface, ExactSurface::Plane { .. }) => {
                let (a, b) = ends(&p.shape);
                Some(std::f64::consts::PI * (b.r * b.r - a.r * a.r).abs())
            }
            _ => None,
        };
        let twins = || {
            // the halves of a split face fill the ring together
            let same = |g: &&ExactFace| g.surface == f.surface && g.body == f.body;
            let area = |g: &ExactFace| label(g.face_index).map_or(0.0, |l| l.area);
            faces.iter().filter(same).map(area).sum::<f64>()
        };
        if ring.is_none_or(|ring| twins() >= MIN_RING * ring) {
            whole.push(f.clone());
        }
    }
    let section = exact_section(&whole, axis);
    let front = section
        .pieces
        .iter()
        .flat_map(|p| {
            let (a, b) = ends(&p.shape);
            [a.z, b.z]
        })
        .fold(f64::NEG_INFINITY, f64::max);
    if !front.is_finite() {
        return None;
    }
    axis.origin = (DVec3::from_array(axis.origin) + dir * front).to_array();
    let part_frame = frame(DVec3::from_array(axis.origin), dir, x);
    let section = exact_section(&whole, axis);

    let mut turned: Vec<Turned> = Vec::new();
    let mut inside = Vec::new();
    for f in &whole {
        let i = f.face_index;
        let of = |s: &ExactSection| -> Vec<SectionShape> {
            let own = s.pieces.iter().filter(|p| p.face_index == i);
            let long = own.filter(|p| ends(&p.shape).0.distance(ends(&p.shape).1) > EXACT_TOL);
            long.map(|p| p.shape).collect()
        };
        // of faces that lie on each other the section of all keeps one
        let (in_all, alone) = (of(&section), exact_section(std::slice::from_ref(f), axis));
        let (Some(outline), kept) = (match in_all.is_empty() {
            true => (Outline::of(&of(&alone)), false),
            false => (Outline::of(&in_all), true),
        }) else {
            continue;
        };
        match turned.iter_mut().find(|t| t.outline.same_surface(&outline)) {
            Some(t) => {
                t.outline.join(&outline);
                t.faces.push(i);
            }
            // where two bodies touch there is no surface of the finished part
            None if !kept && !section.contacts.is_empty() => inside.push(i),
            None => turned.push(Turned {
                outline,
                faces: vec![i],
            }),
        }
    }

    let mut out: Vec<(Shape, Vec<usize>)> = Vec::new();
    for t in turned {
        let side = t.faces.iter().find_map(|i| {
            let (at, normal) = label(*i)?.outward?;
            let (at, normal) = (about(at, &axis), DVec3::from_array(normal));
            let radial = at - dir * at.dot(dir);
            Some((
                Zr::new(at.dot(dir), radial.length()),
                normal.dot(dir),
                normal.dot(radial.normalize_or_zero()),
            ))
        });
        let (at, nz, nr) = side.unwrap_or((Zr::new(0.0, 0.0), 1.0, 1.0));
        let turned_from = if nr >= 0.0 { Side::Outer } else { Side::Inner };
        let piece = match t.outline {
            Outline::Free(a, b) => {
                out.push((contour(turned_from, a, b), t.faces));
                continue;
            }
            Outline::Piece(piece) => piece,
        };
        let (a, b) = ends(&piece);
        let shape = match piece {
            SectionShape::Line { .. } if (a.z - b.z).abs() < EXACT_TOL => {
                let towards = if nz >= 0.0 {
                    Towards::Front
                } else {
                    Towards::Back
                };
                face(a.z, towards, (a.r, b.r))
            }
            SectionShape::Line { .. } if (a.r - b.r).abs() < EXACT_TOL => {
                cylinder(turned_from, a.r, (a.z, b.z))
            }
            SectionShape::Line { .. } => cone(turned_from, a, b),
            SectionShape::Arc {
                centre,
                radius,
                ccw,
                ..
            } => {
                let angle = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
                let turn = if ccw {
                    angle(b) - angle(a)
                } else {
                    angle(a) - angle(b)
                };
                if turn.rem_euclid(std::f64::consts::TAU) >= std::f64::consts::PI - 1e-9 {
                    contour(turned_from, a, b)
                } else {
                    let out = nz * (at.z - centre.z) + nr * (at.r - centre.r) >= 0.0;
                    let bulge = if out { Bulge::Out } else { Bulge::In };
                    round(turned_from, radius, bulge, a, b)
                }
            }
        };
        out.push((shape, t.faces));
    }
    sort_along_the_outline(&mut out);

    // what is not turned
    let mut done: Vec<usize> = out.iter().flat_map(|(_, f)| f.iter().copied()).collect();
    done.extend(inside);
    let mut milled: Vec<(Shape, Vec<usize>)> = Vec::new();
    for l in labels.iter().filter(|l| !done.contains(&l.face_index)) {
        let Some(f) = faces.iter().find(|f| f.face_index == l.face_index) else {
            continue;
        };
        if let Some(shape) = flat(f, l, &part_frame).or_else(|| hole(f, l, &part_frame)) {
            match milled.iter_mut().find(|(s, _)| *s == shape) {
                Some((_, faces)) => faces.push(f.face_index),
                None => milled.push((shape, vec![f.face_index])),
            }
        }
    }
    done.extend(milled.iter().flat_map(|(_, f)| f.iter().copied()));
    let marked = |shape: Option<Shape>, faces: Vec<usize>| {
        let all = |of: fn(&FaceLabel) -> Vec<String>| {
            let mut v: Vec<String> = faces
                .iter()
                .filter_map(|i| label(*i))
                .flat_map(of)
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        FoundSurface {
            shape,
            names: all(|l| {
                Some(l.name.clone())
                    .filter(|n| !n.is_empty())
                    .into_iter()
                    .collect()
            }),
            uuids: all(|l| l.uuids.clone()),
            faces,
        }
    };
    let mut surfaces: Vec<FoundSurface> = out
        .into_iter()
        .chain(milled)
        .map(|(shape, faces)| marked(Some(shape), faces))
        .collect();
    // free forms: those with a mark of their own one by one, all others are one surface
    let rest = labels.iter().filter(|l| !done.contains(&l.face_index));
    let (own, rest): (Vec<_>, Vec<_>) =
        rest.partition(|l| !l.name.is_empty() || !l.uuids.is_empty());
    surfaces.extend(own.iter().map(|l| marked(None, vec![l.face_index])));
    if !rest.is_empty() {
        surfaces.push(marked(None, rest.iter().map(|l| l.face_index).collect()));
    }
    Some(Found {
        frame: part_frame,
        surfaces,
    })
}

/// Outside first, each side from the front to the back; a face that looks to the front before
/// what begins at its `z`, one that looks back after what ends there.
fn sort_along_the_outline(out: &mut [(Shape, Vec<usize>)]) {
    let key = |s: &Shape| -> (bool, f64, f64) {
        match s {
            Shape::Face {
                z_mm,
                towards,
                inner_diameter_mm,
                ..
            } => (
                false,
                -z_mm,
                match towards {
                    Towards::Front => inner_diameter_mm.unwrap_or(0.0),
                    Towards::Back => -inner_diameter_mm.unwrap_or(0.0),
                } * 1e-9,
            ),
            Shape::Cylinder {
                side,
                z_front_mm,
                z_back_mm,
                ..
            } => (*side == Side::Inner, -0.5 * (z_front_mm + z_back_mm), 0.0),
            Shape::Cone {
                side, front, back, ..
            }
            | Shape::Round {
                side, front, back, ..
            }
            | Shape::Contour {
                side, front, back, ..
            } => (*side == Side::Inner, -0.5 * (front.z_mm + back.z_mm), 0.0),
            Shape::Other(_) => (true, f64::INFINITY, 0.0),
        }
    };
    out.sort_by(|(s, _), (t, _)| {
        let (s, t) = (key(s), key(t));
        s.0.cmp(&t.0)
            .then(s.1.total_cmp(&t.1))
            .then(s.2.total_cmp(&t.2))
    });
}

/// Into the frame of the part.
fn local(frame: &Frame, p: DVec3, is_point: bool) -> [f64; 3] {
    let (z, x) = (
        DVec3::from_array(frame.z_axis),
        DVec3::from_array(frame.x_axis),
    );
    let p = if is_point {
        p - DVec3::from_array(frame.origin_mm)
    } else {
        p
    };
    [p.dot(x), p.dot(z.cross(x)), p.dot(z)].map(tidy)
}

fn other(kind: &str, rest: Value) -> Shape {
    let rest = match rest {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    Shape::Other(Unknown {
        kind: kind.into(),
        rest,
    })
}

/// `milling:flat` of `docs/format/extensions/milling.schema.json`.
fn flat(f: &ExactFace, l: &FaceLabel, frame: &Frame) -> Option<Shape> {
    let ExactSurface::Plane { normal, .. } = f.surface else {
        return None;
    };
    let out = DVec3::from_array(l.outward?.1);
    let normal = DVec3::from_array(normal);
    let normal = if normal.dot(out) < 0.0 {
        -normal
    } else {
        normal
    };
    let z = |p: &[f64; 3]| local(frame, DVec3::from_array(*p), true)[2];
    let (lo, hi) = f
        .vertices
        .iter()
        .map(z)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), z| {
            (lo.min(z), hi.max(z))
        });
    (lo <= hi).then(|| {
        other(
            "milling:flat",
            json!({
                "point_mm": local(frame, DVec3::from_array(l.middle), true),
                "normal": local(frame, normal, false),
                "z_front_mm": hi,
                "z_back_mm": lo,
            }),
        )
    })
}

/// `milling:hole`: a cylinder about another axis, hollow. Its point is where its axis comes
/// nearest to that of the part, or for one that runs along it, its front end.
fn hole(f: &ExactFace, l: &FaceLabel, frame: &Frame) -> Option<Shape> {
    let ExactSurface::Cylinder {
        origin,
        axis,
        radius,
    } = f.surface
    else {
        return None;
    };
    let (at, normal) = l.outward?;
    let (o, d) = (
        DVec3::from_array(origin),
        DVec3::from_array(axis).normalize(),
    );
    let from_axis = DVec3::from_array(at) - o;
    if (from_axis - d * from_axis.dot(d)).dot(DVec3::from_array(normal)) >= 0.0 {
        return None; // a boss or a rounded corner
    }
    let o = DVec3::from_array(local(frame, o, true));
    let d = DVec3::from_array(local(frame, d, false)).normalize();
    let along =
        |p: &[f64; 3]| (DVec3::from_array(local(frame, DVec3::from_array(*p), true)) - o).dot(d);
    let t: Vec<f64> = f.vertices.iter().map(along).collect();
    let (lo, hi) = (
        t.iter().copied().fold(f64::INFINITY, f64::min),
        t.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    );
    if lo.partial_cmp(&hi) != Some(std::cmp::Ordering::Less) {
        return None;
    }
    let square = DVec3::new(d.x, d.y, 0.0);
    let (t, turn) = if square.length() < 1e-9 {
        // drilled along the part, from the front
        if d.z < 0.0 {
            (lo, false)
        } else {
            (hi, true)
        }
    } else {
        // the same whichever way the file's axis runs: in from the side where more of the hole
        // is, or for one right through by its coordinates
        let t = -DVec3::new(o.x, o.y, 0.0).dot(square) / square.length_squared();
        let more = hi + lo - 2.0 * t;
        let first = d.to_array().into_iter().find(|c| c.abs() > 1e-9);
        let turn = if more.abs() > 1e-6 {
            more > 0.0
        } else {
            first < Some(0.0)
        };
        (t, turn)
    };
    let p = o + d * t;
    let d = if turn { -d } else { d };
    Some(other(
        "milling:hole",
        json!({
            "point_mm": p.to_array().map(tidy),
            "direction": d.to_array().map(tidy),
            "diameter_mm": tidy(2.0 * radius),
        }),
    ))
}

impl Feature {
    /// The surfaces of the feature, front to back: three for a groove with a flat floor.
    #[must_use]
    pub fn shapes(&self) -> Vec<Shape> {
        let side = match self.side {
            crate::features::Side::Outer => Side::Outer,
            crate::features::Side::Inner => Side::Inner,
        };
        let (Some(&a), Some(&b)) = (self.profile.first(), self.profile.last()) else {
            return Vec::new();
        };
        match self.kind {
            FeatureKind::Groove => {
                let length = f64::INFINITY; // no segment of a groove is an end of the part
                return segments(&self.profile, self.side, length)
                    .iter()
                    .flat_map(Self::shapes)
                    .collect();
            }
            FeatureKind::Contour => return vec![contour(side, a, b)],
            FeatureKind::Round => {
                let m = self.profile[self.profile.len() / 2];
                let left = (m - a).cross(b - m) > 0.0;
                // front to back the material lies below an outer outline and above a bore's
                let out = left == (side == Side::Outer);
                let bulge = if out { Bulge::Out } else { Bulge::In };
                return vec![round(side, self.depth, bulge, a, b)];
            }
            _ => {}
        }
        if (a.z - b.z).abs() <= 1e-3 && (a.r - b.r).abs() > 1e-3 {
            // going back along the outside the radius grows at a face that looks to the front
            let front = (b.r > a.r) == (side == Side::Outer);
            let front = match self.kind {
                FeatureKind::FrontFace => true,
                FeatureKind::BackFace => false,
                _ => front,
            };
            let towards = if front { Towards::Front } else { Towards::Back };
            vec![face(a.z, towards, (a.r, b.r))]
        } else if (a.r - b.r).abs() <= 1e-3 {
            vec![cylinder(side, a.r, (a.z, b.z))]
        } else {
            vec![cone(side, a, b)]
        }
    }
}
