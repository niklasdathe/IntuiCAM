//! Faces that are a whole torus.
//!
//! ISO 10303-42 bounds a face that is a whole closed surface by a `VERTEX_LOOP` (clause
//! number **unverified**): a ring of round wire is one such face. The kernel reads a whole
//! sphere written that way, but wants an edge loop for a torus (issue #529). The loop it
//! wants is the one other systems write: the two circles through the vertex on which the
//! surface closes on itself, each used both ways,
//!
//! `u⁺ v⁺ u⁻ v⁻`
//!
//! with `u` the circle round the axis and `v` the circle round the tube. The added edges are
//! the surface's own seams, so the shape does not change.

use intuicam_geom::DVec3;
use solidcore_step::p21::{Entity, Exchange, Param, Record};

/// Gives every torus face bounded by vertex loops alone its two seams for a loop.
pub(crate) fn close_tori(ex: &mut Exchange) {
    let faces: Vec<(u64, u64)> = ex
        .entities
        .iter()
        .filter(|(_, e)| matches!(e.name(), "ADVANCED_FACE" | "FACE_SURFACE"))
        .filter_map(|(id, e)| {
            let bounds = e.params().get(1)?.as_list()?;
            let vertex_only = !bounds.is_empty()
                && bounds.iter().all(|b| {
                    b.as_ref_id()
                        .and_then(|b| ex.get(b)?.params().get(1)?.as_ref_id())
                        .and_then(|l| ex.get(l))
                        .is_some_and(|l| l.name() == "VERTEX_LOOP")
                });
            let surface = e.params().get(2)?.as_ref_id()?;
            (vertex_only && ex.get(surface)?.name() == "TOROIDAL_SURFACE").then_some((*id, surface))
        })
        .collect();
    for (face, surface) in faces {
        if let Some(bound) = seams(ex, surface) {
            if let Some(p) = ex
                .entities
                .get_mut(&face)
                .and_then(|e| e.records.first_mut())
                .and_then(|r| r.params.get_mut(1))
            {
                *p = Param::List(vec![Param::Ref(bound)]);
            }
        }
    }
}

/// The coordinates of a point or direction.
fn triple(ex: &Exchange, id: u64) -> Option<DVec3> {
    let c = ex.get(id)?.params().get(1)?.as_list()?;
    match c {
        [x, y, z] => Some(DVec3::new(x.as_f64()?, y.as_f64()?, z.as_f64()?)),
        _ => None,
    }
}

/// Adds the seams of the torus `surface` to the file: the id of a face bound on them.
/// `None` for a torus whose tube reaches its axis, which has no such seams, or for a
/// placement that cannot be read.
fn seams(ex: &mut Exchange, surface: u64) -> Option<u64> {
    let t = ex.get(surface)?.params();
    let (major, minor) = (t.get(2)?.as_f64()?, t.get(3)?.as_f64()?);
    if !(minor > 0.0 && major > minor) {
        return None;
    }
    let place = ex.get(t.get(1)?.as_ref_id()?)?.params().to_vec();
    let direction = |i: usize| match place.get(i) {
        Some(Param::Ref(id)) => triple(ex, *id).map(Some),
        _ => Some(None),
    };
    let centre = triple(ex, place.get(1)?.as_ref_id()?)?;
    // the defaults of `axis2_placement_3d`: z, then x (or y where the axis is x)
    let axis = direction(2)?.unwrap_or(DVec3::Z).try_normalize()?;
    let towards = direction(3)?.unwrap_or(if axis.cross(DVec3::X).length() > 1e-9 {
        DVec3::X
    } else {
        DVec3::Y
    });
    let x = (towards - axis * towards.dot(axis)).try_normalize()?;

    let mut next = ex.entities.keys().max()? + 1;
    let mut add = |name: &str, params: Vec<Param>| {
        let mut all = vec![Param::Str(String::new())];
        all.extend(params);
        ex.entities.insert(
            next,
            Entity {
                records: vec![Record {
                    name: name.into(),
                    params: all,
                }],
            },
        );
        next += 1;
        next - 1
    };
    let list = |v: DVec3| {
        vec![Param::List(vec![
            Param::Real(v.x),
            Param::Real(v.y),
            Param::Real(v.z),
        ])]
    };
    let yes = |b: bool| Param::Enum(if b { "T" } else { "F" }.into());
    let start = add("CARTESIAN_POINT", list(centre + x * (major + minor)));
    let vertex = add("VERTEX_POINT", vec![Param::Ref(start)]);
    // round the axis on the outer equator, and round the tube from there towards the axis
    // direction: both start at the vertex and run as the surface's parameters do
    let mut circle = |at: DVec3, normal: DVec3, radius: f64| {
        let at = add("CARTESIAN_POINT", list(at));
        let normal = add("DIRECTION", list(normal));
        let from = add("DIRECTION", list(x));
        let frame = add(
            "AXIS2_PLACEMENT_3D",
            vec![Param::Ref(at), Param::Ref(normal), Param::Ref(from)],
        );
        let circle = add("CIRCLE", vec![Param::Ref(frame), Param::Real(radius)]);
        add(
            "EDGE_CURVE",
            vec![
                Param::Ref(vertex),
                Param::Ref(vertex),
                Param::Ref(circle),
                yes(true),
            ],
        )
    };
    let u = circle(centre, axis, major + minor);
    let v = circle(centre + x * major, x.cross(axis), minor);
    let uses: Vec<Param> = [(u, true), (v, true), (u, false), (v, false)]
        .into_iter()
        .map(|(edge, along)| {
            Param::Ref(add(
                "ORIENTED_EDGE",
                vec![Param::Derived, Param::Derived, Param::Ref(edge), yes(along)],
            ))
        })
        .collect();
    let edges = add("EDGE_LOOP", vec![Param::List(uses)]);
    Some(add("FACE_OUTER_BOUND", vec![Param::Ref(edges), yes(true)]))
}
