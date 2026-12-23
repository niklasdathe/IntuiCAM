//! Toolpaths divided along a line (#497) and parts that reach into the air (#496).

use geo::{Area, MultiPolygon};
use intuicam_cam::config::rect;
use intuicam_cam::simulate::{straight_moves, swept, verify};
use intuicam_cam::Toolpath;
use intuicam_geom::Zr;

/// A 16-sided tool nose of circumradius 0.4.
fn nose() -> Vec<Zr> {
    (0..16)
        .map(|k| {
            let a = f64::from(k) * std::f64::consts::TAU / 16.0;
            Zr::new(0.4 * a.cos(), 0.4 * a.sin())
        })
        .collect()
}

fn divided(from: Zr, to: Zr, n: u32) -> Toolpath {
    let mut path = Toolpath::new(from);
    for i in 1..=n {
        path.feed(from.lerp(to, f64::from(i) / f64::from(n)), 0.1);
    }
    path
}

// Reference: closed form (Steiner): a convex outline swept along a line of length L covers
// its own area plus L times its width across the line, however the line is divided.
#[test]
fn a_line_in_many_pieces_sweeps_what_it_sweeps_in_one() {
    let (from, to) = (Zr::new(0.0, 10.0), Zr::new(-61.7, 17.3));
    let k = nose();
    let along = (to - from).normalized();
    let across: Vec<f64> = k.iter().map(|p| along.cross(*p)).collect();
    let width = across.iter().copied().fold(f64::MIN, f64::max)
        - across.iter().copied().fold(f64::MAX, f64::min);
    let own = MultiPolygon(vec![intuicam_cam::config::polygon(&k)]).unsigned_area();
    let want = own + from.distance(to) * width;
    for n in [1, 7, 250, 2000] {
        let path = divided(from, to, n);
        assert_eq!(straight_moves(&path).len(), 1, "{n} pieces");
        let region = swept(&k, &path).0;
        let got = region.unsigned_area();
        assert!((got - want).abs() < 1e-6, "{n} pieces: {got} {want}");
        // the outline's 16 corners, the two it leaves the line at twice, the ring closed;
        // every further one is a sliver the next union has to split again
        assert_eq!(region.0[0].exterior().0.len(), 19, "{n} pieces");
    }
}

// Reference: none outside; a corner, a way back and a rapid are moves of their own.
#[test]
fn only_one_line_is_joined() {
    let mut path = Toolpath::new(Zr::new(0.0, 5.0));
    path.feed(Zr::new(-1.0, 5.0), 0.1);
    path.feed(Zr::new(-2.0, 5.0), 0.2);
    path.feed(Zr::new(-3.0, 5.0 + 1e-6), 0.2);
    path.feed(Zr::new(-2.0, 5.0 + 1e-6), 0.2);
    path.rapid(Zr::new(-1.0, 5.0 + 1e-6));
    assert_eq!(straight_moves(&path).len(), 4);
}

// Reference: closed form. The part's outline runs at r 10.3 over a stock of r 10 with a
// groove to r 8.5. A tool passing at r 10.1 cuts nothing; one at r 9.99 over the whole
// length goes 0.01 mm into the material and not into the air over the groove.
#[test]
fn air_inside_the_outline_is_not_gouged() {
    let part = MultiPolygon(vec![rect(-30.0, 0.0, 0.0, 10.3)]);
    let stock = MultiPolygon(vec![
        rect(-30.0, -18.0, 0.0, 10.0),
        rect(-18.0, -12.0, 0.0, 8.5),
        rect(-12.0, 0.0, 0.0, 10.0),
    ]);
    let stock = intuicam_cam::config::union_all(stock.0);
    let blade = vec![
        Zr::new(-0.5, 0.0),
        Zr::new(0.5, 0.0),
        Zr::new(0.5, 5.0),
        Zr::new(-0.5, 5.0),
    ];
    let pass = |r: f64| {
        let mut p = Toolpath::new(Zr::new(2.0, r));
        p.feed(Zr::new(-28.0, r), 0.1);
        verify(&stock, &part, &part, &[(blade.clone(), p)]).0
    };
    let clear = pass(10.1);
    assert_eq!((clear.gouge_area, clear.gouge_depth), (0.0, 0.0));
    let into = pass(9.99);
    // 28.5 mm of the pass over 22.5 mm of material
    assert!((into.gouge_area - 0.01 * 22.5).abs() < 1e-6, "{into:?}");
    assert!((into.gouge_depth - 0.01).abs() < 1e-6, "{into:?}");
}
