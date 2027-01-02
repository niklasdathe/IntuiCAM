//! Changed sizes, and outlines that cross themselves.
#![allow(clippy::unwrap_used)]

#[path = "common/parts.rs"]
mod parts;

use std::collections::BTreeSet;
use std::f64::consts::PI;

use geo::{LineString, Polygon, Validation};
use intui_model::*;
use parts::{ids, named, profile};

fn segment(n: u8, kind: SegmentKind) -> Segment {
    Segment::new(kind, Id::random([n; 16]), SizedBy::Typed)
}

fn outline(segments: Vec<Segment>) -> Profile {
    Profile {
        segments,
        extensions: Extensions::new(),
    }
}

#[test]
fn the_shoulder_follows_and_fillet_and_chamfers_stay() {
    // Reference: by hand. Ø20 → Ø16 with R2 at a shoulder at z -30 to Ø30 × 1 × 45°: the
    // shoulder begins at Ø16 + 2·2 and still ends at Ø30 - 2·1.
    let facts = parts::filleted().part("shaft", ids()).unwrap();
    let before = profile(&facts);
    let seat = named(&facts, "step 1");
    let after = before.changed(seat, Size::Diameter(16.0)).unwrap();
    let shapes = after.shapes().unwrap();
    let Shape::Face {
        inner_diameter_mm,
        outer_diameter_mm,
        ..
    } = shapes[&named(&facts, "shoulder 1")]
    else {
        panic!()
    };
    assert_eq!(
        (inner_diameter_mm, outer_diameter_mm),
        (Some(20.0), Some(28.0))
    );
    let Shape::Cone { front, back, .. } = &shapes[&named(&facts, "front chamfer")] else {
        panic!()
    };
    assert_eq!(
        (front, back),
        (&Point::new(0.0, 14.0), &Point::new(-1.0, 16.0))
    );
    // one number differs, and every surface is still there
    let differ: Vec<_> = before
        .segments
        .iter()
        .zip(&after.segments)
        .filter(|(a, b)| a != b)
        .map(|(_, b)| (b.surface, b.origin))
        .collect();
    assert_eq!(differ, [(Some(seat), Some(SizedBy::Typed))]);
    assert!(before.shapes().unwrap().keys().eq(shapes.keys()));
}

#[test]
fn a_longer_step_moves_what_is_behind_it() {
    // Reference: 5 mm more of Ø20
    let facts = parts::filleted().part("shaft", ids()).unwrap();
    let p = profile(&facts);
    let behind = BTreeSet::from(["shoulder 1", "back face"].map(|n| named(&facts, n)));
    let longer = p.moved(&behind, -5.0, 0.0).unwrap();
    let more = longer.volume_mm3().unwrap() - p.volume_mm3().unwrap();
    assert!((more - PI * 100.0 * 5.0).abs() < 1e-9, "{more}");
}

#[test]
fn an_undercut_goes_with_its_seat() {
    // Reference: the same template with the other diameter; both are in one range of DIN 509
    let steps = |d| Template::Shaft {
        steps: vec![
            ShaftStep {
                corner: Corner::UndercutE,
                ..ShaftStep::new(Seat::plain(d), 30.0)
            },
            ShaftStep::new(Seat::plain(40.0), 10.0),
        ],
        chamfer: Some(Chamfer::of(1.0)),
    };
    let facts = steps(25.0).part("shaft", ids()).unwrap();
    let p = profile(&facts);
    // alone, the seat would pass the bottom of its undercut
    let seat = named(&facts, "step 1");
    let Problem(why) = p.changed(seat, Size::Diameter(24.0)).unwrap_err();
    assert!(why.contains("turned round"), "{why}");
    let group = ["step 1", "step 1 undercut run-out", "step 1 undercut"];
    let group = BTreeSet::from(group.map(|n| named(&facts, n)));
    let moved = p.moved(&group, 0.0, -1.0).unwrap().volume_mm3().unwrap();
    let want = steps(24.0).part("shaft", ids()).unwrap();
    assert!((moved - profile(&want).volume_mm3().unwrap()).abs() < 1e-9);
}

#[test]
fn a_size_that_cannot_be_is_refused_with_the_reason() {
    // Reference: geometry. Ø20 with R2 beside Ø30 × 1 × 45°: the shoulder is 5 - 2 - 1 high.
    let facts = parts::filleted().part("shaft", ids()).unwrap();
    let p = profile(&facts);
    let says = |name: &str, size: Size, what: &str| {
        let Problem(why) = p.changed(named(&facts, name), size).unwrap_err();
        assert!(why.contains(what), "{what}: {why}");
    };
    says("step 1", Size::Diameter(24.5), "do not fit");
    says("step 1", Size::Diameter(40.0), "turned round");
    says("step 1", Size::Diameter(0.0), "cannot have this size");
    says(
        "step 1",
        Size::Diameter(f64::INFINITY),
        "cannot have this size",
    );
    says("step 1 fillet", Size::Radius(4.5), "do not fit");
    says("front chamfer", Size::Angle(90.0), "cannot have this size");
    says("shoulder 1", Size::Z(-51.0), "do not fit");
    says("shoulder 1", Size::Diameter(3.0), "a face has no diameter");
    assert!(p
        .changed(named(&facts, "step 1"), Size::Diameter(23.9))
        .is_ok());
    assert!(p
        .changed(Id::random([250; 16]), Size::Z(0.0))
        .is_err_and(|e| e.0.contains("no surface")));
}

#[test]
fn a_bore_that_cuts_into_a_rounded_edge_is_refused() {
    // Reference: geometry. The front edge of Ø20 has R4 about (z -4, r 6). A bore from the back
    // ends at the corner (z, r); it breaks through where that is 4 mm or more from there:
    // 3-4-5 puts (-0.8, 8.4) exactly on the arc.
    let bored = |z: f64, r: f64| {
        outline(vec![
            segment(1, SegmentKind::Face { z_mm: 0.0 }),
            segment(2, SegmentKind::Round { radius_mm: 4.0 }),
            segment(3, SegmentKind::Cylinder { diameter_mm: 20.0 }),
            segment(4, SegmentKind::Face { z_mm: -30.0 }),
            segment(
                5,
                SegmentKind::Cylinder {
                    diameter_mm: 2.0 * r,
                },
            ),
            segment(6, SegmentKind::Face { z_mm: z }),
            Segment::bare(SegmentKind::Axis),
        ])
    };
    assert!(bored(-0.81, 8.39).outline().is_ok());
    for (z, r) in [(-0.8, 8.4), (-0.5, 8.4), (-0.8, 9.0)] {
        let Problem(why) = bored(z, r).outline().unwrap_err();
        assert!(
            why.contains("crosses or touches itself") && why.contains("radius 4 mm"),
            "{why}"
        );
    }
}

#[test]
fn two_grooves_that_meet_inside_are_refused() {
    // Reference: geometry. A wide groove with R1.5 in its corner, and a blind bore whose bottom
    // corner has R1.5 as well: the arcs bulge towards each other. Their centres are 3 mm from
    // touching when they are 3 + gap apart.
    let part = |gap: f64| {
        let d = (3.0 + gap) / 2.0_f64.sqrt();
        // fillet of the groove about (-10, 10); edge of the bore about (-10 - d, 10 - d)
        let (groove_z, groove_r) = (-11.5, 8.5);
        let (bore_z, bore_r) = (-10.0 - d + 1.5, 10.0 - d + 1.5);
        outline(vec![
            segment(1, SegmentKind::Face { z_mm: 0.0 }),
            segment(
                2,
                SegmentKind::Cylinder {
                    diameter_mm: 2.0 * groove_r,
                },
            ),
            segment(3, SegmentKind::Round { radius_mm: 1.5 }),
            segment(4, SegmentKind::Face { z_mm: groove_z }),
            segment(5, SegmentKind::Cylinder { diameter_mm: 40.0 }),
            segment(6, SegmentKind::Face { z_mm: -40.0 }),
            segment(
                7,
                SegmentKind::Cylinder {
                    diameter_mm: 2.0 * bore_r,
                },
            ),
            segment(8, SegmentKind::Round { radius_mm: 1.5 }),
            segment(9, SegmentKind::Face { z_mm: bore_z }),
            Segment::bare(SegmentKind::Axis),
        ])
    };
    assert!(part(0.01).outline().is_ok(), "{:?}", part(0.01).outline());
    for gap in [0.0, -0.01] {
        let Problem(why) = part(gap).outline().unwrap_err();
        assert!(
            why.contains("the radius 1.5 mm and the radius 1.5 mm"),
            "{why}"
        );
    }
}

#[test]
fn crossings_are_those_another_library_finds() {
    // Reference: the `geo` crate (OGC Simple Features, validity of a polygon), a known working
    // implementation, on 4,000 random outlines of cylinders and faces.
    let mut state = 758_u64;
    let mut random = move || {
        // SplitMix64
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    };
    let (mut good, mut crossed) = (0, 0);
    for _ in 0..4000 {
        // faces at any z, cylinders of any diameter, one after the other
        let n = 3 + (random() * 3.0) as usize;
        let sizes: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                let outside = i * 2 < n;
                let z = if outside {
                    -30.0 * i as f64
                } else {
                    -30.0 * (n - i) as f64
                };
                let r = if outside { 12.0 } else { 5.0 };
                (z + 40.0 * (random() - 0.5), r + 8.0 * (random() - 0.5))
            })
            .collect();
        let corners = sizes.iter().enumerate().flat_map(|(i, &(z, r))| {
            let next = sizes[(i + 1) % n].0;
            [(z, r), (next, r)]
        });
        let polygon = Polygon::new(LineString::from(corners.collect::<Vec<_>>()), vec![]);
        let segments = sizes.iter().enumerate().flat_map(|(i, &(z_mm, r))| {
            [
                segment(2 * i as u8 + 1, SegmentKind::Face { z_mm }),
                segment(
                    2 * i as u8 + 2,
                    SegmentKind::Cylinder {
                        diameter_mm: 2.0 * r,
                    },
                ),
            ]
        });
        match outline(segments.collect()).outline() {
            Ok(_) => {
                good += 1;
                assert!(polygon.is_valid(), "{sizes:?}");
            }
            Err(Problem(why)) if why.contains("crosses") => {
                crossed += 1;
                assert!(!polygon.is_valid(), "{sizes:?}");
            }
            Err(Problem(why)) => assert!(why.contains("wrong way"), "{why}"),
        }
    }
    assert!(good > 400 && crossed > 400, "{good} {crossed}");
}
