//! What several passes along one contour cut (`simulate::swept`), on the first 64 feed
//! moves of the showcase shaft's boring path (`data/boring_passes.txt`: the insert's
//! outline, then the moves).

use geo::{Area, BooleanOps, MultiPolygon, Polygon};
use intuicam_cam::simulate::{sweep, swept};
use intuicam_cam::Toolpath;
use intuicam_geom::lathe::Zr;

fn numbers(line: &str) -> Vec<f64> {
    line.split(' ')
        .skip(1)
        .map(|n| n.parse().unwrap())
        .collect()
}

fn boring_passes() -> (Vec<Zr>, Toolpath, Vec<Polygon<f64>>) {
    let text = include_str!("data/boring_passes.txt");
    let outline: Vec<Zr> = text
        .lines()
        .filter(|l| l.starts_with("outline"))
        .map(|l| Zr::new(numbers(l)[0], numbers(l)[1]))
        .collect();
    let moves: Vec<(Zr, Zr)> = text
        .lines()
        .filter(|l| l.starts_with("feed"))
        .map(numbers)
        .map(|n| (Zr::new(n[0], n[1]), Zr::new(n[2], n[3])))
        .collect();
    let mut path = Toolpath::new(moves[0].0);
    for &(a, b) in &moves {
        if path.end() != a {
            path.rapid(a);
        }
        path.feed(b, 0.1);
    }
    let sweeps = moves.iter().map(|&(a, b)| sweep(&outline, a, b)).collect();
    (outline, path, sweeps)
}

// Reference: geo 0.34 `BooleanOps::union`, one sweep after the other on geo's own adaptive
// grid (a known implementation, independent of the fixed grid and of the order used here).
#[test]
fn passes_along_one_contour_cut_the_union_of_their_sweeps() {
    let (outline, path, sweeps) = boring_passes();
    assert_eq!(sweeps.len(), 64);
    let start = std::time::Instant::now();
    let (cut, _) = swept(&outline, &path);
    let took = start.elapsed();
    let reference = sweeps
        .into_iter()
        .fold(MultiPolygon::<f64>(vec![]), |u, s| u.union(&s));
    assert!(reference.unsigned_area() > 600.0);
    let off = cut.xor(&reference).unsigned_area();
    assert!(off < 1e-4, "differs by {off} mm²");
    // no outside reference, a regression guard for issue #422: the union took 7 s in one
    // pass and takes 5 ms in runs (release build); the bound leaves room for a debug build
    // on a busy machine
    assert!(took.as_secs_f64() < 2.0, "took {took:?}");
}
