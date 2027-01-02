//! The outline that can be edited.
#![allow(clippy::unwrap_used)]

mod common;

use std::f64::consts::PI;

use common::{part, surface};
use intui_model::*;

fn seg(n: u8, kind: SegmentKind) -> Segment {
    Segment::new(kind, Id::random([n; 16]), SizedBy::Typed)
}

fn face(n: u8, z_mm: f64) -> Segment {
    seg(n, SegmentKind::Face { z_mm })
}

fn cyl(n: u8, diameter_mm: f64) -> Segment {
    seg(n, SegmentKind::Cylinder { diameter_mm })
}

fn profile(segments: Vec<Segment>) -> Profile {
    Profile {
        segments,
        extensions: Extensions::new(),
    }
}

/// A Ø20 × 30 bar with a Ø8 × 10 flat-bottomed bore, a 1 × 45° chamfer and a R2 edge.
fn bar() -> Vec<Segment> {
    vec![
        face(1, 0.0),
        seg(
            2,
            SegmentKind::Chamfer {
                width_mm: 1.0,
                angle_deg: 45.0,
            },
        ),
        cyl(3, 20.0),
        seg(4, SegmentKind::Round { radius_mm: 2.0 }),
        face(5, -30.0),
        Segment::bare(SegmentKind::Axis),
        face(6, -10.0),
        cyl(7, 8.0),
    ]
}

#[test]
fn volume_is_that_of_pappus() {
    // Reference: Pappus. The chamfer takes a ring with a triangle of 1/2 mm² at r = 10 - 1/3,
    // the edge one of (1 - π/4)·R² whose centroid is R·(10 - 3π)/(12 - 3π) inside the corner.
    let r = 2.0;
    let want = PI * (100.0 * 30.0 - 16.0 * 10.0)
        - 2.0 * PI * (10.0 - 1.0 / 3.0) / 2.0
        - 2.0 * PI * (1.0 - PI / 4.0) * r * r * (10.0 - r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    let got = profile(bar()).volume_mm3().unwrap();
    assert!((got - want).abs() < 1e-9, "{got} {want}");
    let back: Vec<_> = bar().into_iter().rev().collect();
    assert!(profile(back)
        .volume_mm3()
        .unwrap_err()
        .0
        .contains("wrong way"));
}

#[test]
fn a_fillet_adds_what_an_edge_loses() {
    // Reference: Pappus. R3 in the corner between Ø20 and a shoulder: the same area as the
    // edge above, its centroid R·(10 - 3π)/(12 - 3π) outside the smaller diameter.
    let shaft = |fillet: Option<f64>| {
        let mut s = vec![
            face(1, 0.0),
            cyl(2, 20.0),
            face(3, -20.0),
            cyl(4, 30.0),
            face(5, -30.0),
        ];
        s.push(Segment::bare(SegmentKind::Axis));
        if let Some(radius_mm) = fillet {
            s.insert(2, seg(9, SegmentKind::Round { radius_mm }));
        }
        profile(s)
    };
    let (r, edge) = (3.0, (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    let want = 2.0 * PI * (1.0 - PI / 4.0) * r * r * (10.0 + r * edge);
    let with = shaft(Some(r));
    let got = with.volume_mm3().unwrap() - shaft(None).volume_mm3().unwrap();
    assert!((got - want).abs() < 1e-9, "{got} {want}");
    let shape = &with.shapes().unwrap()[&Id::random([9; 16])];
    let Shape::Round {
        bulge,
        side,
        front,
        back,
        ..
    } = shape
    else {
        panic!("{shape:?}")
    };
    assert_eq!((*bulge, *side), (Bulge::In, Side::Outer));
    assert_eq!(
        (front, back),
        (&Point::new(-17.0, 20.0), &Point::new(-20.0, 26.0))
    );
    // the R2 edge of the bar is the other way round
    let shape = &profile(bar()).shapes().unwrap()[&Id::random([4; 16])];
    assert!(matches!(
        shape,
        Shape::Round {
            bulge: Bulge::Out,
            ..
        }
    ));
}

#[test]
fn a_chamfer_of_another_angle() {
    // Reference: 2 mm along the cylinder at 30° against the axis is 2·tan 30° = 1.154701 mm
    // in radius
    let mut s = bar();
    s[1] = seg(
        2,
        SegmentKind::Chamfer {
            width_mm: 2.0,
            angle_deg: 30.0,
        },
    );
    let shape = &profile(s).shapes().unwrap()[&Id::random([2; 16])];
    let Shape::Cone { front, back, .. } = shape else {
        panic!("{shape:?}")
    };
    assert_eq!(
        (front, back),
        (&Point::new(0.0, 17.690599), &Point::new(-2.0, 20.0))
    );
}

#[test]
fn a_tube_may_hide_its_bore() {
    // Reference: geometry. Nobody saw the bore between z -5 and -25, neither its narrow middle;
    // on the way back to the front its rear place comes first. Volume of Ø20 × 30 less Ø8 × 30.
    let unseen = SegmentKind::Unseen {
        front: Point::new(-5.0, 8.0),
        back: Point::new(-25.0, 8.0),
    };
    let tube = profile(vec![
        face(1, 0.0),
        cyl(2, 20.0),
        face(3, -30.0),
        cyl(4, 8.0),
        Segment::bare(unseen),
        cyl(5, 8.0),
    ]);
    let all = tube.outline().unwrap();
    assert_eq!((all[4].start, all[4].end), ([-25.0, 4.0], [-5.0, 4.0]));
    assert!((tube.volume_mm3().unwrap() - PI * (100.0 - 16.0) * 30.0).abs() < 1e-9);
    let front = &tube.shapes().unwrap()[&Id::random([5; 16])];
    assert!(
        matches!(front, Shape::Cylinder { side: Side::Inner, z_front_mm, z_back_mm, .. }
        if (*z_front_mm, *z_back_mm) == (0.0, -5.0))
    );
}

#[test]
fn one_number_changes_and_the_rest_follows() {
    // Reference: the drawing of the third example. Only the number of the rear seat differs
    // between its designs; the walls beside it reach down to the new diameter by themselves.
    let p = part("3-scanned-shaft");
    let view = p.view().unwrap();
    let wall = surface(&p, "groove back wall");
    let outer = |design| match view.shapes_in(design).unwrap()[&wall] {
        Shape::Face {
            outer_diameter_mm, ..
        } => outer_diameter_mm.unwrap(),
        _ => panic!(),
    };
    let designs = view.designs();
    assert_eq!((outer(designs[0]), outer(designs[1])), (19.992, 19.0));
    assert!(view.stays(wall) && !view.stays(surface(&p, "rear seat")));
}

#[test]
fn shapes_that_cannot_be_are_refused_with_the_reason() {
    // Reference: the refusals named in docs/format/README.md, "Designs"
    let says = |change: &dyn Fn(&mut Vec<Segment>), what: &str| {
        let mut s = bar();
        change(&mut s);
        let Problem(why) = profile(s).outline().unwrap_err();
        assert!(why.contains(what), "{what}: {why}");
    };
    let chamfer = |width_mm, angle_deg| SegmentKind::Chamfer {
        width_mm,
        angle_deg,
    };
    says(&|s| s[1].kind = chamfer(29.0, 10.0), "do not fit");
    says(
        &|s| s[3].kind = SegmentKind::Round { radius_mm: 11.0 },
        "do not fit",
    );
    says(&|s| drop(s.remove(4)), "never meet");
    says(&|s| s.insert(2, face(8, -1.0)), "never meet");
    says(
        &|s| s.insert(1, seg(8, chamfer(0.5, 45.0))),
        "more than one",
    );
    says(
        &|s| s.insert(6, seg(8, chamfer(0.5, 45.0))),
        "elsewhere use a cone",
    );
    says(
        &|s| {
            s[2].kind = SegmentKind::Cone {
                front: Point::new(0.0, 20.0),
                back: Point::new(-30.0, 21.0),
            };
        },
        "elsewhere use a cone",
    );
    says(
        &|s| s[7].kind = SegmentKind::Cylinder { diameter_mm: -1.0 },
        "beyond the axis",
    );
    says(&|s| s.truncate(2), "three pieces");
}

#[test]
fn a_frame_places_a_point() {
    // Reference: docs/format/README.md: origin + x·x_axis + y·(z × x) + z·z_axis. A part
    // turned round about x: what is at z -60 is at the front, and y changes its sign.
    let turned = Frame {
        origin_mm: [0.0, 0.0, -60.0],
        z_axis: [0.0, 0.0, -1.0],
        ..Frame::default()
    };
    assert!(turned.is_square());
    assert_eq!(turned.place([3.0, 4.0, -60.0]), [3.0, -4.0, 0.0]);
    assert_eq!(Frame::default().place([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
}
