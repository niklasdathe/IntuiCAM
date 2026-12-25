//! The drill to get for a hole the tool set has none for (issue #544).

use intuicam_tooling::{ToolKind, ToolLibrary};

/// The set without its spotting drill and its extra small drills.
fn few_drills() -> ToolLibrary {
    let mut set = ToolLibrary::intui_standard();
    let extra = |n: u32| n == 10 || (41..=45).contains(&n);
    set.tools.retain(|t| !extra(t.number));
    set.stations.retain(|s| !extra(s.tool));
    set
}

fn near(tolerance: f64, hole: f64) -> impl Fn(f64) -> bool {
    move |d| (d - hole).abs() <= tolerance + 1e-9
}

// Reference: Dormer's table of HSS stub drills to DIN 1897 (Farnell data sheet 33632),
// flute lengths; sizes there run in steps of 0.1 mm. The chuck holds the drill as it holds
// the set's own drill of the nearest size, 4 mm beyond the flutes.
#[test]
fn it_is_the_nearest_size_with_the_flutes_of_the_makers_table() {
    let set = few_drills();
    for (hole, tolerance, size, flutes) in [
        (2.3, 0.1, 2.3, 13.0),
        (2.05, 0.1, 2.0, 12.0),
        (7.5, 0.2, 7.5, 34.0),
        (7.8, 0.2, 7.8, 37.0),
        (9.0, 0.2, 9.0, 40.0),
    ] {
        let d = set.drill_to_get(hole, near(tolerance, hole)).unwrap();
        assert!((d - size).abs() < 1e-9, "{hole}: {d}");
        let with = set.with_drill(d);
        assert_eq!(with.tools.len(), set.tools.len() + 1);
        let t = with.tools.last().unwrap();
        let ToolKind::Drill {
            diameter,
            flute_length,
            holder: Some(h),
            ..
        } = &t.kind
        else {
            panic!("{t:?}")
        };
        assert_eq!((*diameter, *flute_length), (d, flutes));
        assert!((h.stickout.unwrap() - flutes - 4.0).abs() < 1e-9);
        // a number of its own, in the station of the drill chuck
        assert!(set.tools.iter().all(|x| x.number != t.number));
        assert_eq!(with.station_of(t.number), set.station_of(6));
        // once is enough
        assert_eq!(with.with_drill(d), with);
    }
}

// Reference: the largest drill of the same table is 13 mm; a library without a drill has no
// holder to put one in.
#[test]
fn there_is_none_beyond_the_series_or_without_a_chuck() {
    let set = ToolLibrary::intui_standard();
    assert_eq!(set.drill_to_get(18.0, near(0.2, 18.0)), None);
    let none = ToolLibrary::default();
    assert_eq!(none.drill_to_get(2.3, near(0.1, 2.3)), None);
    assert_eq!(none.with_drill(2.3), none);
}
