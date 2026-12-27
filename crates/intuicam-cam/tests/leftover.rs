//! How thick left-over material is ([`intuicam_cam::simulate::leftover_depth`]).

use geo::{polygon, MultiPolygon};
use intuicam_cam::simulate::leftover_depth;

// Reference: closed form. On a rear chamfer c × 45° the left-over triangle has two sides on
// the kept material (the chamfer and the bar's face) and one free side of length c. Its
// thickest place lies on the free side, where the distances to the other two are equal:
// t = (c − t)/√2, so t = c/(1 + √2). All three corners touch the kept material (issue #610).
#[test]
fn a_rear_chamfer_left_uncut_is_as_thick_as_it_is() {
    let c = 0.3;
    // a Ø3 pin with its chamfer at z −10, and the bar behind it
    let keep = MultiPolygon(vec![polygon![
        (x: 0.0, y: 0.0),
        (x: 0.0, y: 1.5),
        (x: -10.0 + c, y: 1.5),
        (x: -10.0, y: 1.5 - c),
        (x: -10.0, y: 2.0),
        (x: -14.0, y: 2.0),
        (x: -14.0, y: 0.0),
    ]]);
    let left = MultiPolygon(vec![polygon![
        (x: -10.0 + c, y: 1.5),
        (x: -10.0, y: 1.5 - c),
        (x: -10.0, y: 1.5),
    ]]);
    let thick = leftover_depth(&left, &keep);
    let want = c / (1.0 + 2f64.sqrt());
    // short by at most a sixteenth of the edge, never more
    assert!(thick <= want + 1e-9 && thick >= want - c / 16.0, "{thick}");
}
