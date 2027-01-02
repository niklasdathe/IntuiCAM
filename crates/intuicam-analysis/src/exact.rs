//! Turning profile from the exact B-rep section (`intuicam_geom::exact`) instead of a mesh
//! slice: corners are exactly the piece end points and arcs are densified from their true
//! circles.
//!
//! The pieces of a solid of revolution form one closed loop with the spindle axis (open
//! chain from axis to axis) or, for a through bore, a loop of their own. The loop is cut
//! at the front annulus to give `outer` and `inner` in the conventions of
//! [`crate::profile::TurnProfile`]: `outer` runs from the front face to the back, with its
//! first point at the bore radius when a bore opens at the front.
//!
//! Section pieces are read from analytic faces per ISO 10303-42:2022 §4.4; there is no
//! standard for the densification, the sagitta bound below is ours.

use intuicam_geom::exact::{
    exact_section, ExactFace, ExactSection, PartAxis, SectionPiece, SectionShape, EXACT_TOL,
};
use intuicam_geom::lathe::{point_segment_distance, Zr};

use crate::profile::TurnProfile;
use crate::setup::LatheSetup;

/// Largest distance (mm) of a densified arc's chord from its circle: 0.5 µm.
pub const ARC_SAGITTA: f64 = 5e-4;

/// Largest disagreement (mm) between exact and mesh profile before the exact one is
/// rejected: the 2 µm meshing chord plus the mesh profile's own 0.5 µm simplification.
pub const MESH_AGREEMENT: f64 = 2.5e-3;

/// A piece directed from `a` to `b`.
#[derive(Clone, Copy)]
struct Dir {
    a: Zr,
    b: Zr,
    shape: SectionShape,
}

fn same(p: Zr, q: Zr) -> bool {
    (p.z - q.z).abs() < EXACT_TOL && (p.r - q.r).abs() < EXACT_TOL
}

impl Dir {
    fn reversed(self) -> Self {
        let shape = match self.shape {
            SectionShape::Line { a, b } => SectionShape::Line { a: b, b: a },
            SectionShape::Arc {
                a,
                b,
                centre,
                radius,
                ccw,
            } => SectionShape::Arc {
                a: b,
                b: a,
                centre,
                radius,
                ccw: !ccw,
            },
        };
        Self {
            a: self.b,
            b: self.a,
            shape,
        }
    }
    /// Points after `a` up to and including `b`.
    fn points(&self, out: &mut Vec<Zr>) {
        if let SectionShape::Arc {
            a,
            b,
            centre,
            radius,
            ccw,
        } = self.shape
        {
            let ang = |p: Zr| (p.r - centre.r).atan2(p.z - centre.z);
            let tau = std::f64::consts::TAU;
            let sweep = if ccw {
                (ang(b) - ang(a)).rem_euclid(tau)
            } else {
                -(ang(a) - ang(b)).rem_euclid(tau)
            };
            let step = 2.0 * (1.0 - (ARC_SAGITTA / radius).min(1.0)).acos();
            let n = ((sweep.abs() / step).ceil() as usize).max(1);
            for i in 1..n {
                let t = ang(a) + sweep * i as f64 / n as f64;
                out.push(Zr::new(
                    centre.z + radius * t.cos(),
                    centre.r + radius * t.sin(),
                ));
            }
        }
        out.push(self.b);
    }
}

/// Joins pieces end to end into one sequence; `None` when they do not form a single open
/// chain or loop.
fn chain(pieces: &[SectionPiece]) -> Option<(Vec<Dir>, bool)> {
    let mut left: Vec<Dir> = pieces
        .iter()
        .map(|p| {
            let (a, b) = match p.shape {
                SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => (a, b),
            };
            Dir {
                a,
                b,
                shape: p.shape,
            }
        })
        .collect();
    let n = left.len();
    if n == 0 {
        return None;
    }
    // an open chain starts at a vertex used once
    let uses = |p: Zr, v: &[Dir]| {
        v.iter()
            .map(|d| usize::from(same(d.a, p)) + usize::from(same(d.b, p)))
            .sum::<usize>()
    };
    let start = left
        .iter()
        .flat_map(|d| [d.a, d.b])
        .find(|&p| uses(p, &left) == 1);
    let open = start.is_some();
    let mut at = start.unwrap_or(left[0].a);
    let mut seq = Vec::with_capacity(n);
    while !left.is_empty() {
        let i = left.iter().position(|d| same(d.a, at) || same(d.b, at))?;
        let d = left.swap_remove(i);
        let d = if same(d.a, at) { d } else { d.reversed() };
        at = d.b;
        seq.push(d);
    }
    (seq.len() == n).then_some((seq, open))
}

/// Moves the end of `d` (`start` or end) to `p`, in `d.a`/`d.b` and the shape.
fn set_end(d: &mut Dir, start: bool, p: Zr) {
    if start {
        d.a = p;
    } else {
        d.b = p;
    }
    match &mut d.shape {
        SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => {
            *(if start { a } else { b }) = p;
        }
    }
}

/// The constraint a line or arc end imposes through its surface: `(z = c)` for a plane,
/// `(r = c)` for a cylinder; `None` for cones and arcs.
fn axis_aligned(d: &Dir) -> Option<(bool, f64)> {
    if !matches!(d.shape, SectionShape::Line { .. }) {
        return None;
    }
    if (d.a.z - d.b.z).abs() < EXACT_TOL {
        Some((true, d.a.z))
    } else if (d.a.r - d.b.r).abs() < EXACT_TOL {
        Some((false, d.a.r))
    } else {
        None
    }
}

/// STEP files store vertices to about 1e-8; the corner where a plane or cylinder meets a
/// plane, cylinder or circle is known exactly from the surfaces, so put it there.
fn snap_junction(x: &mut Dir, y: &mut Dir) {
    let p = x.b;
    let new = match (axis_aligned(x), axis_aligned(y), x.shape, y.shape) {
        (Some((zx, cx)), Some((zy, cy)), ..) if zx != zy => {
            let (z, r) = if zx { (cx, cy) } else { (cy, cx) };
            Some(Zr::new(z, r))
        }
        (Some((is_z, c)), None, _, SectionShape::Arc { centre, radius, .. })
        | (None, Some((is_z, c)), SectionShape::Arc { centre, radius, .. }, _) => {
            // intersect the circle with z = c (or r = c), root nearest the stored vertex
            let (fixed, other, ctr_fixed, ctr_other) = if is_z {
                (c, p.r, centre.z, centre.r)
            } else {
                (c, p.z, centre.r, centre.z)
            };
            let h2 = radius * radius - (fixed - ctr_fixed).powi(2);
            (h2 >= 0.0).then(|| {
                let h = h2.sqrt();
                let o = [ctr_other - h, ctr_other + h]
                    .into_iter()
                    .min_by(|u, v| (u - other).abs().total_cmp(&(v - other).abs()))
                    .unwrap_or(other);
                if is_z {
                    Zr::new(c, o)
                } else {
                    Zr::new(o, c)
                }
            })
        }
        _ => None,
    };
    if let Some(q) = new {
        if q.distance(p) < 1e-5 {
            set_end(x, false, q);
            set_end(y, true, q);
        }
    }
}

fn snap_corners(seq: &mut [Dir], closed: bool) {
    let n = seq.len();
    for i in 0..n.saturating_sub(1) {
        let (l, r) = seq.split_at_mut(i + 1);
        snap_junction(&mut l[i], &mut r[0]);
    }
    if closed && n > 1 {
        let (l, r) = seq.split_at_mut(n - 1);
        snap_junction(&mut r[0], &mut l[0]);
    }
}

fn is_radial_at(d: &Dir, z: f64) -> bool {
    matches!(d.shape, SectionShape::Line { .. })
        && (d.a.z - z).abs() < EXACT_TOL
        && (d.b.z - z).abs() < EXACT_TOL
        && (d.a.r - d.b.r).abs() > EXACT_TOL
}

fn polyline(first: Zr, ds: &[Dir]) -> Vec<Zr> {
    let mut v = vec![first];
    for d in ds {
        d.points(&mut v);
    }
    v
}

/// Splits a walk along the outside after the back annulus, where a blind bore opens at the
/// back: the outside, ending at the bore's rim, and the pieces of that bore (none without
/// one).
fn split_back(arm: &[Dir], z_lo: f64) -> (&[Dir], &[Dir]) {
    let rim = arm
        .iter()
        .position(|d| is_radial_at(d, z_lo) && d.a.r.min(d.b.r) > EXACT_TOL);
    arm.split_at(rim.map_or(arm.len(), |i| i + 1))
}

/// The bore [`split_back`] found, from its bottom to its mouth.
fn back_bore(bore: &[Dir]) -> Vec<Zr> {
    let Some(rim) = bore.first() else {
        return vec![];
    };
    let mut v = polyline(rim.a, bore);
    v.reverse();
    v
}

/// The polylines [`build`] makes from the section pieces.
struct Built {
    outer: Vec<Zr>,
    inner: Vec<Zr>,
    through_bore: bool,
    /// A blind bore that opens at the back, from its bottom to its mouth
    /// ([`TurnProfile::back_inner`]).
    back_inner: Vec<Zr>,
}

/// The polylines of a ring without a flat front face, such as one of round wire (#529): the
/// closed walk `seq` is split at its frontmost and its rearmost point.
fn build_rounded(seq: &[Dir], z_hi: f64, z_lo: f64) -> Option<Built> {
    let at = |z: f64| {
        let mut on = (0..seq.len()).filter(|&i| (seq[i].a.z - z).abs() < EXACT_TOL);
        // two of them are a flat end, or two rims with a recess between them
        on.next().filter(|_| on.next().is_none())
    };
    let (front, back) = (at(z_hi)?, at(z_lo)?);
    let n = seq.len();
    let walk = |from: usize, to: usize| -> Vec<Dir> {
        let steps = (to + n - from) % n;
        (0..steps).map(|k| seq[(from + k) % n]).collect()
    };
    let one = polyline(seq[front].a, &walk(front, back));
    let mut other = polyline(seq[back].a, &walk(back, front));
    other.reverse();
    let widest = |v: &[Zr]| v.iter().map(|p| p.r).fold(0.0, f64::max);
    let (outer, inner) = if widest(&one) > widest(&other) {
        (one, other)
    } else {
        (other, one)
    };
    Some(Built {
        outer,
        inner,
        through_bore: true,
        back_inner: vec![],
    })
}

/// The outside as a function of z, as [`crate::profile`] takes it from the mesh: the largest
/// radius at every z. Where the section runs back under itself, in a groove narrower at its
/// mouth than inside (#709), a step stands at the mouth instead. An outside that never runs
/// back is returned as it is.
fn envelope(outer: Vec<Zr>) -> Vec<Zr> {
    if outer.windows(2).all(|w| w[1].z <= w[0].z + EXACT_TOL) {
        return outer;
    }
    let (Some(&first), Some(&last)) = (outer.first(), outer.last()) else {
        return outer;
    };
    let mut zs: Vec<f64> = outer.iter().map(|p| p.z).collect();
    zs.sort_by(|a, b| b.total_cmp(a));
    zs.dedup_by(|a, b| (*a - *b).abs() < EXACT_TOL);
    let mut out = vec![first];
    for w in zs.windows(2) {
        let (from, to) = (w[0], w[1]);
        let middle = 0.5 * (from + to);
        // the section does not cross itself, so one piece is outermost all the way
        let top = outer
            .windows(2)
            .filter(|s| (s[0].z - middle) * (s[1].z - middle) < 0.0)
            .map(|s| {
                let at = |z: f64| {
                    s[0].r + (s[1].r - s[0].r) * ((z - s[0].z) / (s[1].z - s[0].z)).clamp(0.0, 1.0)
                };
                (at(middle), Zr::new(from, at(from)), Zr::new(to, at(to)))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, a, b)) = top {
            out.extend([a, b]);
        }
    }
    out.push(last);
    out.dedup_by(|a, b| same(*a, *b));
    // points the other branches left on a line that runs straight on
    let mut i = 1;
    while i + 1 < out.len() {
        let (a, p, b) = (out[i - 1], out[i], out[i + 1]);
        if (a.r - p.r).abs() < EXACT_TOL && (b.r - p.r).abs() < EXACT_TOL {
            out.remove(i);
        } else {
            i += 1;
        }
    }
    out
}

/// Outer and inner polylines and the through-bore flag from the section pieces.
fn build(pieces: &[SectionPiece]) -> Option<Built> {
    let (mut seq, open) = chain(pieces)?;
    snap_corners(&mut seq, !open);
    let pts = || seq.iter().flat_map(|d| [d.a, d.b]);
    let z_hi = pts().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
    let z_lo = pts().map(|p| p.z).fold(f64::INFINITY, f64::min);
    if z_hi - z_lo < EXACT_TOL {
        return None;
    }
    let annulus = seq
        .iter()
        .position(|d| is_radial_at(d, z_hi) && d.a.r.min(d.b.r) > EXACT_TOL);
    let Some(ai) = annulus else {
        if !open {
            return build_rounded(&seq, z_hi, z_lo);
        }
        // no bore at the front: an open chain from axis to axis, front first
        if seq.first()?.a.r > EXACT_TOL || seq.last()?.b.r > EXACT_TOL {
            return None;
        }
        if seq.first()?.a.z < seq.last()?.b.z {
            seq = seq.iter().rev().map(|d| d.reversed()).collect();
        }
        let first = seq.first()?.a;
        if (first.z - z_hi).abs() > EXACT_TOL {
            return None;
        }
        let (outside, bore) = split_back(&seq, z_lo);
        return Some(Built {
            outer: polyline(first, outside),
            inner: vec![],
            through_bore: false,
            back_inner: back_bore(bore),
        });
    };
    let ann = seq[ai];
    let (lo, hi) = if ann.a.r < ann.b.r {
        (ann.a, ann.b)
    } else {
        (ann.b, ann.a)
    };
    let rev = |v: &[Dir]| -> Vec<Dir> { v.iter().rev().map(|d| d.reversed()).collect() };
    let before = &seq[..ai];
    let after = &seq[ai + 1..];
    // walking on from the annulus's end `b` (`after`, then round the loop to `before`) and
    // back from its start `a` (`before` reversed)
    let (hi_arm, lo_arm) = if same(ann.b, hi) {
        if open {
            (after.to_vec(), rev(before))
        } else {
            ([after, before].concat(), vec![])
        }
    } else if open {
        (rev(before), after.to_vec())
    } else {
        (rev(&[after, before].concat()), vec![])
    };
    if open {
        // blind bore: arms end on the axis, the outer one on the back face unless a second
        // blind bore opens there
        let (outside, bore) = split_back(&hi_arm, z_lo);
        let end = hi_arm.last()?.b;
        if end.r > EXACT_TOL
            || (bore.is_empty() && !same(end, Zr::new(z_lo, 0.0)))
            || lo_arm.last()?.b.r > EXACT_TOL
        {
            return None;
        }
        let mut outer = vec![lo];
        outer.extend(polyline(hi, outside));
        return Some(Built {
            outer,
            inner: polyline(lo, &lo_arm),
            through_bore: false,
            back_inner: back_bore(bore),
        });
    }
    // loop: `hi_arm` runs hi → ... → lo; split at the back annulus
    let all = hi_arm;
    let bi = all
        .iter()
        .position(|d| is_radial_at(d, z_lo) && d.a.r.min(d.b.r) > EXACT_TOL)?;
    // the walk goes outwards along the front, over the outside, down the back annulus
    // and home along the bore, so the back annulus already runs outer → bore radius
    let back = all[bi];
    let mut outer = vec![lo];
    outer.extend(polyline(hi, &all[..=bi]));
    let mut inner = polyline(lo, &rev(&all[bi + 1..]));
    if !same(*inner.last()?, back.b) {
        return None;
    }
    inner.dedup_by(|a, b| same(*a, *b));
    Some(Built {
        outer,
        inner,
        through_bore: true,
        back_inner: vec![],
    })
}

/// `poly` without the points where it runs straight on through the end of a contact
/// (bodies touching there split one line of the part into a piece per body).
fn straight(poly: &[Zr], contacts: &[SectionShape]) -> Vec<Zr> {
    let at_contact = |p: Zr| {
        contacts.iter().any(|c| match *c {
            SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => {
                same(a, p) || same(b, p)
            }
        })
    };
    let mut out: Vec<Zr> = Vec::with_capacity(poly.len());
    for (i, &p) in poly.iter().enumerate() {
        if let (Some(&a), Some(&c)) = (out.last(), poly.get(i + 1)) {
            let (u, v) = (p - a, c - p);
            let len = u.length() * v.length();
            // within the vertices' own precision of the line through its neighbours
            if at_contact(p)
                && len > 0.0
                && u.dot(v) > 0.0
                && point_segment_distance(p, a, c) <= EXACT_TOL
            {
                continue;
            }
        }
        out.push(p);
    }
    out
}

/// Distance from `p` to the polyline.
fn dist(p: Zr, poly: &[Zr]) -> f64 {
    if poly.len() < 2 {
        return poly.first().map_or(f64::INFINITY, |q| p.distance(*q));
    }
    poly.windows(2)
        .map(|w| point_segment_distance(p, w[0], w[1]))
        .fold(f64::INFINITY, f64::min)
}

/// The setup's axis is fitted to the mesh and is off the true one by a micron or so, more
/// than the coaxiality tolerance of `exact_section`. The surfaces of revolution know the true
/// axis: take the first coaxial-looking one (within 0.1 mrad and 0.05 mm of the fitted axis),
/// pointing the way the setup's `z` does, with its origin the point nearest the setup's.
pub(crate) fn refined_axis(faces: &[ExactFace], setup: &LatheSetup) -> PartAxis {
    use intuicam_geom::exact::ExactSurface as S;
    let f = &setup.frame;
    let fitted = PartAxis {
        origin: f.origin.to_array(),
        direction: f.z.to_array(),
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    for face in faces {
        let (o, d) = match face.surface {
            S::Cylinder { origin, axis, .. }
            | S::Cone { origin, axis, .. }
            | S::Revolution { origin, axis, .. } => (origin, axis),
            S::Torus { center, axis, .. } => (center, axis),
            _ => continue,
        };
        let sign = dot(d, fitted.direction).signum();
        let d = [d[0] * sign, d[1] * sign, d[2] * sign];
        let c = [
            d[1] * fitted.direction[2] - d[2] * fitted.direction[1],
            d[2] * fitted.direction[0] - d[0] * fitted.direction[2],
            d[0] * fitted.direction[1] - d[1] * fitted.direction[0],
        ];
        if dot(c, c).sqrt() > 1e-4 {
            continue;
        }
        // the point of the face's axis nearest the setup origin
        let w = [
            fitted.origin[0] - o[0],
            fitted.origin[1] - o[1],
            fitted.origin[2] - o[2],
        ];
        let t = dot(w, d);
        let near = [o[0] + t * d[0], o[1] + t * d[1], o[2] + t * d[2]];
        let off = [
            near[0] - fitted.origin[0],
            near[1] - fitted.origin[1],
            near[2] - fitted.origin[2],
        ];
        if dot(off, off).sqrt() < 0.05 {
            return PartAxis {
                origin: near,
                direction: d,
            };
        }
    }
    fitted
}

/// What [`exact_profile`] found.
pub struct ExactProfile {
    /// The exact section, with `z` shifted so the front face is at 0, a blind bore that
    /// opens at the back included.
    pub section: ExactSection,
    /// The turning profile built from it.
    pub profile: TurnProfile,
}

/// The turning profile of `faces` in the setup frame, checked against `mesh_profile`.
///
/// # Errors
///
/// A message (for a warning) naming the faces that stop the exact profile: faces that are
/// not surfaces of revolution about the axis, pieces that do not close into one section, or
/// an exact profile that disagrees with the mesh profile by more than [`MESH_AGREEMENT`].
pub fn exact_profile(
    faces: &[ExactFace],
    setup: &LatheSetup,
    mesh_profile: &TurnProfile,
) -> Result<ExactProfile, String> {
    let axis = refined_axis(faces, setup);
    let mut sec = exact_section(faces, axis);
    let names = |v: &[usize]| {
        v.iter()
            .map(|i| format!("face {i}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let why_not = |detail: String| {
        format!(
            "the exact section was not used (the mesh profile stands): {detail}{}",
            if sec.not_of_revolution.is_empty() {
                String::new()
            } else {
                format!(
                    "; not surfaces of revolution about the axis: {}",
                    names(&sec.not_of_revolution)
                )
            }
        )
    };
    if sec.pieces.is_empty() {
        return Err(why_not("no face gave a section piece".into()));
    }
    // the front face is z = 0 in setup coordinates
    let shift = sec
        .pieces
        .iter()
        .flat_map(|p| match p.shape {
            SectionShape::Line { a, b } | SectionShape::Arc { a, b, .. } => [a.z, b.z],
        })
        .fold(f64::NEG_INFINITY, f64::max);
    let shapes = sec
        .pieces
        .iter_mut()
        .map(|p| &mut p.shape)
        .chain(sec.contacts.iter_mut());
    for shape in shapes {
        let mv = |q: &mut Zr| q.z -= shift;
        match shape {
            SectionShape::Line { a, b } => {
                mv(a);
                mv(b);
            }
            SectionShape::Arc { a, b, centre, .. } => {
                mv(a);
                mv(b);
                mv(centre);
            }
        }
    }
    let Some(Built {
        mut outer,
        mut inner,
        through_bore,
        mut back_inner,
    }) = build(&sec.pieces)
    else {
        return Err(why_not(
            "the section pieces do not close into one turned section".into(),
        ));
    };
    if !sec.contacts.is_empty() {
        // where bodies touch, a face runs on in the next body: one straight line
        outer = straight(&outer, &sec.contacts);
        inner = straight(&inner, &sec.contacts);
        back_inner = straight(&back_inner, &sec.contacts);
    }
    let outer = envelope(outer);
    let length = -outer.iter().chain(&inner).map(|p| p.z).fold(0.0, f64::min);
    let max_radius = outer.iter().map(|p| p.r).fold(0.0, f64::max);
    // where outside and bore of a ring meet on a rounded end, one line of the mesh profile may
    // hold the whole facet there: each is measured against the other with that facet
    let closed = |line: &[Zr], other: &[Zr]| -> Vec<Zr> {
        let n = if through_bore { other.len().min(2) } else { 0 };
        let mut v: Vec<Zr> = other[..n].iter().rev().copied().collect();
        v.extend(line);
        v.extend(other[other.len() - n..].iter().rev());
        v
    };
    let mesh = (&mesh_profile.outer, &mesh_profile.inner);
    let mut worst = 0.0f64;
    for (a, a_closed, b, b_closed) in [
        (
            &outer,
            closed(&outer, &inner),
            mesh.0,
            closed(mesh.0, mesh.1),
        ),
        (
            &inner,
            closed(&inner, &outer),
            mesh.1,
            closed(mesh.1, mesh.0),
        ),
        (
            &back_inner,
            back_inner.clone(),
            &mesh_profile.back_inner,
            mesh_profile.back_inner.clone(),
        ),
    ] {
        for p in a.iter() {
            worst = worst.max(dist(*p, &b_closed));
        }
        for p in b.iter() {
            worst = worst.max(dist(*p, &a_closed));
        }
    }
    if worst > MESH_AGREEMENT || (length - mesh_profile.length).abs() > MESH_AGREEMENT {
        return Err(why_not(format!(
            "it differs from the mesh profile by {:.4} mm (limit {MESH_AGREEMENT} mm)",
            worst.max((length - mesh_profile.length).abs())
        )));
    }
    let mut profile = mesh_profile.clone();
    profile.outer = outer;
    profile.inner = inner;
    profile.back_inner = back_inner;
    profile.length = length;
    profile.max_radius = max_radius;
    profile.through_bore = through_bore;
    Ok(ExactProfile {
        section: sec,
        profile,
    })
}
