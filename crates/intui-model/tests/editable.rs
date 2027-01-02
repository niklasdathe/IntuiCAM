//! An imported part as an outline that can be edited.
#![allow(clippy::unwrap_used)]

#[path = "common/parts.rs"]
mod parts;

use std::collections::BTreeMap;

use intui_model::*;
use parts::{all, ids, named, profile};

const DRAWING: [u8; 16] = [200; 16];

/// The same surfaces, as if they had been found in a drawing.
fn drawn(facts: &Facts) -> Facts {
    let design = Id::random(DRAWING);
    let mut out = Facts::new(facts.id, "imported");
    out.designs.insert(
        design,
        Design::Drawing(Drawing {
            file: "design/part.step".into(),
            part_frame: Frame::default(),
            original_name: None,
            unit_mm: None,
            extensions: Extensions::new(),
        }),
    );
    for (id, shape) in profile(facts).shapes().unwrap() {
        out.surfaces.insert(
            id,
            Surface {
                name: facts.surfaces[&id].name.clone(),
                seen: BTreeMap::from([(Place::Design(design), seen(Some(shape)))]),
                extensions: Extensions::new(),
            },
        );
    }
    out
}

fn seen(shape: Option<Shape>) -> Sighting {
    Sighting {
        state: Certainty::Certain,
        shape,
        evidence: vec![Evidence::Shape {
            extensions: Extensions::new(),
        }],
        extensions: Extensions::new(),
    }
}

fn sighting<'a>(facts: &'a mut Facts, name: &str) -> &'a mut Sighting {
    let id = named(facts, name);
    let place = Place::Design(Id::random(DRAWING));
    let surface = facts.surfaces.get_mut(&id).unwrap();
    surface.seen.get_mut(&place).unwrap()
}

fn why(facts: &Facts) -> String {
    facts
        .editable(Id::random(DRAWING), 1e-3)
        .unwrap_err()
        .to_string()
}

#[test]
fn a_drawn_part_comes_back_with_its_chamfers_and_ids() {
    // Reference: the template it was drawn from: the same pieces with the same sizes and IDs
    for (name, t) in all() {
        let facts = t.part(name, ids()).unwrap();
        let want = profile(&facts);
        let got = drawn(&facts).editable(Id::random(DRAWING), 1e-3).unwrap();
        assert_eq!(got.segments.len(), want.segments.len(), "{name}");
        for (g, w) in got.segments.iter().zip(&want.segments) {
            assert_eq!(g.surface, w.surface, "{name}");
            assert_eq!(
                std::mem::discriminant(&g.kind),
                std::mem::discriminant(&w.kind),
                "{name}: {g:?} {w:?}"
            );
        }
        let (g, w) = (got.volume_mm3().unwrap(), want.volume_mm3().unwrap());
        assert!((g - w).abs() < 1e-6 * w, "{name}: {g} {w}");
    }
}

#[test]
fn a_surface_that_is_not_turned_is_named() {
    // Reference: issue #758: "it says which face it cannot explain"
    let facts = parts::sleeve().part("sleeve", ids()).unwrap();
    let mut with_hole = drawn(&facts);
    let hole = Shape::Other(Unknown {
        kind: "milling:hole".into(),
        rest: serde_json::Map::new(),
    });
    for (n, name, shape) in [(210, "oil hole", Some(hole)), (211, "free form", None)] {
        with_hole.surfaces.insert(
            Id::random([n; 16]),
            Surface {
                name: Some(name.into()),
                seen: BTreeMap::from([(Place::Design(Id::random(DRAWING)), seen(shape))]),
                extensions: Extensions::new(),
            },
        );
    }
    let why = why(&with_hole);
    assert!(
        why.contains("oil hole: milling:hole, which is not turned"),
        "{why}"
    );
    assert!(why.contains("free form: its shape is not known"), "{why}");
}

#[test]
fn nothing_is_guessed() {
    // Reference: geometry; docs/format/README.md, "Surfaces", for `check`
    let facts = parts::filleted().part("shaft", ids()).unwrap();

    let mut open = drawn(&facts);
    open.surfaces.remove(&named(&facts, "shoulder 1"));
    let text = why(&open);
    assert!(
        text.contains("step 1 fillet: no surface goes on from it at z -30.000"),
        "{text}"
    );

    let mut unsure = drawn(&facts);
    sighting(&mut unsure, "step 1").state = Certainty::Check;
    assert!(why(&unsure).contains("step 1: a person has to say"));

    // a radius of 2.5 between the same two ends does not touch the cylinder and the shoulder
    let mut wrong = drawn(&facts);
    let Some(Shape::Round { radius_mm, .. }) = &mut sighting(&mut wrong, "step 1 fillet").shape
    else {
        panic!()
    };
    *radius_mm = 2.5;
    let text = why(&wrong);
    assert!(
        text.contains("step 1 fillet: as radius 2.5 mm it would be"),
        "{text}"
    );

    // a part of two pieces that do not hang together
    let mut two = drawn(&facts);
    let washer = parts::washer();
    let mut n = 100;
    let other = washer.part("washer", || {
        n += 1;
        [n; 16]
    });
    for (id, mut surface) in drawn(&other.unwrap()).surfaces {
        surface.name = surface.name.map(|n| format!("washer {n}"));
        two.surfaces.insert(id, surface);
    }
    assert!(!why(&two).is_empty());

    // a surface that went away is none
    let mut gone = drawn(&facts);
    gone.surfaces.insert(
        Id::random([212; 16]),
        Surface {
            name: Some("old groove".into()),
            seen: BTreeMap::from([(
                Place::Design(Id::random(DRAWING)),
                Sighting {
                    state: Certainty::Gone,
                    ..seen(None)
                },
            )]),
            extensions: Extensions::new(),
        },
    );
    assert!(gone.editable(Id::random(DRAWING), 1e-3).is_ok());
}

#[test]
fn a_taper_is_no_chamfer() {
    // Regression: our own rule (a quarter of the diameter), no standard has one. A taper of 20
    // mm on a Ø20 shaft keeps its two places when the diameter changes.
    let cone = SegmentKind::Cone {
        front: Point::new(0.0, 14.0),
        back: Point::new(-20.0, 20.0),
    };
    let mut facts = parts::pin().part("pin", ids()).unwrap();
    let n = facts.surfaces.len();
    let Some(Design::Profile(p)) = facts.designs.values_mut().next() else {
        panic!()
    };
    p.segments[1].kind = cone.clone();
    p.segments[2].kind = SegmentKind::Cylinder { diameter_mm: 20.0 };
    let got = drawn(&facts).editable(Id::random(DRAWING), 1e-3).unwrap();
    assert_eq!(
        (got.segments[1].kind.clone(), got.segments.len()),
        (cone, n + 1)
    );
}
