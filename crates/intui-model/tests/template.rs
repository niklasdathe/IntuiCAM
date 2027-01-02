//! Parts from templates.
#![allow(clippy::unwrap_used)]

#[path = "common/parts.rs"]
mod parts;

use std::f64::consts::PI;

use intui_model::*;
use intuicam_tooling::fits::ToleranceClass;
use intuicam_tooling::thread::MetricThread;
use parts::{all, ids, named, profile};

fn volume(t: &Template) -> f64 {
    profile(&t.part("part", ids()).unwrap())
        .volume_mm3()
        .unwrap()
}

/// Pappus: a ring whose section is a triangle with legs `w` along the axis and `h` across, its
/// right angle on the diameter `d`, pointing to the axis (an outer edge) or away from it.
fn edge(d: f64, w: f64, h: f64, outside: bool) -> f64 {
    let centroid = d / 2.0 + if outside { -h / 3.0 } else { h / 3.0 };
    2.0 * PI * centroid * w * h / 2.0
}

fn disc(d: f64, l: f64) -> f64 {
    PI * d * d / 4.0 * l
}

fn same(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-6, "{got} {want}");
}

#[test]
fn volumes_are_those_of_pappus() {
    // Reference: Pappus and the volume of a frustum, from the sizes alone
    let e = |d, w| edge(d, w, w, true);
    same(
        volume(&parts::spacer()),
        disc(30.0, 12.0)
            - disc(20.0, 12.0)
            - 2.0 * e(30.0, 0.5)
            - 2.0 * edge(20.0, 0.5, 0.5, false),
    );
    let h = 1.2 * 15.0_f64.to_radians().tan();
    same(
        volume(&parts::pin()),
        disc(6.0, 30.0) - 2.0 * edge(6.0, 1.2, h, true),
    );
    same(
        volume(&parts::sleeve()),
        disc(28.0, 21.0) + disc(35.0, 4.0)
            - disc(20.0, 25.0)
            - e(28.0, 0.5)
            - 2.0 * e(35.0, 0.5)
            - 2.0 * edge(20.0, 0.5, 0.5, false),
    );
    same(volume(&parts::washer()), disc(16.0, 1.6) - disc(8.4, 1.6));
    // a fillet adds (1 - π/4)·R², its centroid R·(10 - 3π)/(12 - 3π) from the corner
    let fillet = |d: f64, r: f64| {
        let centroid = d / 2.0 + r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
        2.0 * PI * centroid * (1.0 - PI / 4.0) * r * r
    };
    same(
        volume(&parts::filleted()),
        disc(20.0, 30.0) + disc(30.0, 20.0) + fillet(20.0, 2.0) - e(20.0, 1.0) - 2.0 * e(30.0, 1.0),
    );
    // undercut E 0.6 × 0.3 on Ø25: run-out of 15°, bottom, radius at the shoulder
    let shaft = |corner| Template::Shaft {
        steps: vec![
            ShaftStep {
                corner,
                ..ShaftStep::new(Seat::plain(25.0), 30.0)
            },
            ShaftStep::new(Seat::plain(40.0), 10.0),
        ],
        chamfer: None,
    };
    let run_out = 0.3 / 15.0_f64.to_radians().tan();
    let (big, small): (f64, f64) = (12.5, 12.2);
    let cone = PI * run_out / 3.0 * (big * big + big * small + small * small);
    same(
        volume(&shaft(Corner::Sharp)) - volume(&shaft(Corner::UndercutE)),
        disc(25.0, 2.5) - cone - disc(24.4, 2.5 - run_out) - fillet(24.4, 0.6),
    );
}

#[test]
fn undercut_f_goes_as_high_up_the_shoulder_as_published() {
    // Reference: HEIDENHAIN MANUALplus 620, software 54843x-03, page 619: for diameters over 18
    // to 80, DIN 509 F is 0.3 deep and 2.5 wide, R 0.6, 0.2 into the shoulder, 15° and 8°. So
    // it leaves the shoulder 0.2 / tan 8° above its bottom.
    let facts = parts::shaft().part("shaft", ids()).unwrap();
    let shapes = profile(&facts).shapes().unwrap();
    let Shape::Cone { front, back, .. } =
        &shapes[&named(&facts, "step 4 undercut in the shoulder")]
    else {
        panic!()
    };
    // the seat is behind the shoulder, so the relief is in front of it
    let high = 29.4 + 2.0 * 0.2 / 8.0_f64.to_radians().tan();
    assert!((back.diameter_mm - high).abs() < 2e-6 || (front.diameter_mm - high).abs() < 2e-6);
    assert!(
        front.z_mm < -59.8 && back.z_mm >= -60.0 - 1e-9,
        "{front:?} {back:?}"
    );
    let Shape::Round { radius_mm, .. } = shapes[&named(&facts, "step 4 undercut radius")] else {
        panic!()
    };
    assert_eq!(radius_mm, 0.6);
}

#[test]
fn every_part_can_be_saved_and_read_again() {
    // Reference: docs/format/record.schema.json, which `write` and `read` check against
    for (name, t) in all() {
        let part = Part::new(t.part(name, ids()).unwrap());
        let saved = part.write().unwrap();
        let again = Part::read(&saved.record, &[], &[]).unwrap();
        assert_eq!(again.facts, part.facts, "{name}");
        // every surface has a name of its own
        let mut names: Vec<_> = part.facts.surfaces.values().map(|s| &s.name).collect();
        let n = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), n, "{name}");
    }
}

#[test]
fn fits_and_threads_are_those_of_the_standards() {
    // Reference: ISO 286-2: 25 h6 is 0/-13 µm, 30 k6 is +15/+2 µm, 6 m6 is +12/+4 µm,
    // 20 H7 is +21/0 µm, 28 r6 is +41/+28 µm.
    let classes = |t: Template| {
        let f = t.part("part", ids()).unwrap();
        let v: Vec<_> = f
            .requirements
            .values()
            .filter_map(|r| match &r.want {
                Want::Size {
                    tolerance: Tolerance::Class { class, .. },
                    ..
                } => Some(class.clone()),
                _ => None,
            })
            .collect();
        v
    };
    let mut got = Vec::new();
    for (t, sizes) in [
        (parts::shaft(), &[("h6", 25.0), ("k6", 30.0)][..]),
        (parts::pin(), &[("m6", 6.0)]),
        (parts::sleeve(), &[("r6", 28.0), ("H7", 20.0)]),
    ] {
        let found = classes(t);
        assert_eq!(found.len(), sizes.len());
        for (class, d) in sizes {
            assert!(found.iter().any(|c| c == class));
            let (low, high) = ToleranceClass::parse(class)
                .unwrap()
                .limit_deviations(*d)
                .unwrap();
            got.push([low, high].map(|x| (x * 1000.0).round() as i32));
        }
    }
    assert_eq!(got, [[-13, 0], [2, 15], [4, 12], [28, 41], [0, 21]]);

    // Reference: ISO 261 lists M20 × 1.5; ISO 724 gives its D1 as 18.376
    let nut = Template::Sleeve {
        outside: Seat::plain(30.0),
        bore: Seat::thread(20.0, 1.5),
        length_mm: 16.0,
        collar: None,
        chamfer: None,
    };
    for (t, surface, inside, drawn) in [
        (parts::shaft(), "step 1", false, 20.0),
        (nut, "bore", true, 18.376),
    ] {
        let f = t.part("part", ids()).unwrap();
        let text = f.requirements.values().find_map(|r| match &r.want {
            Want::Thread { designation, .. } => Some(designation.clone()),
            _ => None,
        });
        let thread = MetricThread::parse(&text.unwrap(), !inside).unwrap();
        assert!(thread.is_standard() && thread.internal == inside);
        assert_eq!((thread.diameter, thread.pitch), (20.0, 1.5));
        match profile(&f).shapes().unwrap()[&named(&f, surface)] {
            Shape::Cylinder { diameter_mm, .. } => assert!((diameter_mm - drawn).abs() < 5e-4),
            _ => panic!(),
        }
    }
}

#[test]
fn both_halves_of_a_seat_with_a_groove_keep_its_fit() {
    // Reference: docs/format/README.md, "Requirements": a seat with a groove is two surfaces
    // with one h6. Two seats with the same class are two requirements.
    let f = parts::shaft().part("shaft", ids()).unwrap();
    let of = |name| {
        let s = named(&f, name);
        let mut links = f.links.keys();
        links
            .find_map(|l| match *l {
                Link::Constrains {
                    requirement,
                    surface,
                } if surface == s => Some(requirement),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(of("step 2 part 1"), of("step 2 part 2"));
    let twice = Template::Shaft {
        steps: vec![
            ShaftStep::new(Seat::fit(20.0, "h6"), 10.0),
            ShaftStep::new(Seat::fit(25.0, "h6"), 10.0),
        ],
        chamfer: None,
    };
    assert_eq!(twice.part("x", ids()).unwrap().requirements.len(), 2);
}

#[test]
fn impossible_parts_are_refused_with_the_reason() {
    // Reference: geometry, and the letters of ISO 286-1 for shafts and holes
    let says = |t: Template, what: &str| {
        let Problem(why) = t.part("x", ids()).unwrap_err();
        assert!(why.contains(what), "{what}: {why}");
    };
    let shaft = |steps| Template::Shaft {
        steps,
        chamfer: None,
    };
    let plain = |d, l| ShaftStep::new(Seat::plain(d), l);
    says(
        shaft(vec![plain(20.0, 5.0), plain(20.0, 5.0)]),
        "one diameter",
    );
    says(shaft(vec![plain(20.0, 0.0)]), "needs a length");
    says(shaft(vec![plain(f64::NAN, 5.0)]), "cannot have this size");
    says(shaft(Vec::new()), "at least one step");
    let fit = |class| shaft(vec![ShaftStep::new(Seat::fit(20.0, class), 5.0)]);
    says(fit("H7"), "small letters");
    says(fit("h19"), "no tolerance class");
    says(fit("ö6"), "no tolerance class");
    let groove = |from_front_mm, diameter_mm| {
        shaft(vec![ShaftStep {
            grooves: vec![Groove {
                from_front_mm,
                width_mm: 2.0,
                diameter_mm,
            }],
            ..plain(20.0, 10.0)
        }])
    };
    says(groove(9.0, 18.0), "does not fit");
    says(groove(3.0, 21.0), "no deeper");
    let undercut = vec![
        ShaftStep {
            corner: Corner::UndercutE,
            ..plain(20.0, 2.0)
        },
        plain(30.0, 5.0),
    ];
    says(shaft(undercut), "does not fit");
    let ring = |bore_mm, chamfer| Template::Spacer {
        outside_mm: 30.0,
        bore_mm,
        length_mm: 10.0,
        chamfer,
    };
    says(ring(31.0, None), "as wide as the part");
    says(ring(27.0, Some(Chamfer::of(1.0))), "do not fit");
}
