//! Turning a plain cylinder: every expected value follows from the geometry.

use intuicam_analysis::{StockSpec, TurnProfile};
use intuicam_cam::config::ConfigSpace;
use intuicam_cam::ops::{contour_chain, contour_pass, facing, levels, rough_turn};
use intuicam_cam::shape::{turning_outline, ARC_TOLERANCE};
use intuicam_cam::simulate::verify;
use intuicam_cam::workpiece::Workpiece;
use intuicam_geom::lathe::Zr;
use intuicam_tooling::ToolLibrary;

fn cylinder() -> Workpiece {
    // Ø20 × 40 from a Ø32 bar, 1 mm to face, chuck face 46 mm behind the front
    let profile = TurnProfile {
        face_recesses: Vec::new(),
        outer: vec![
            Zr::new(0.0, 0.0),
            Zr::new(0.0, 10.0),
            Zr::new(-40.0, 10.0),
            Zr::new(-40.0, 0.0),
        ],
        inner: vec![],
        length: 40.0,
        max_radius: 10.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 32.0,
        length: 77.0,
        front_allowance: 1.0,
        chuck_face_z: -50.0,
        parting_z: -40.0,
        fits_chuck: true,
        reason: String::new(),
    };
    Workpiece::new(&profile, &stock, 3.0)
}

#[test]
fn face_rough_finish_a_cylinder() {
    let wp = cylinder();
    let lib = ToolLibrary::default_lathe();
    let rough = lib.get("od-rough").unwrap().geometry().unwrap();
    let finish = lib.get("od-finish").unwrap().geometry().unwrap();
    let k_rough = turning_outline(&rough);
    let k_finish = turning_outline(&finish);
    let allowance = 0.2;

    let face = facing(
        &levels(1.0, 0.0, 0.5),
        intuicam_cam::shape::front_reach(&k_rough),
        wp.stock_radius,
        0.25,
        -0.1,
    );
    let cs_rough = ConfigSpace::new(&wp.protected(allowance), &k_rough);
    let z_limit = wp.remnant_start();
    let roughing = rough_turn(
        &cs_rough,
        wp.stock_radius,
        0.0,
        z_limit,
        rough.nose_radius,
        rough.nose_radius,
        2.0,
        0.3,
    );

    // Reference: closed form ⌈(16 − 10.2) / 2⌉ = 3 equal passes, the last at 10.2.
    let pass_radii: Vec<f64> = roughing
        .segments()
        .filter(|(a, m)| {
            matches!(m.kind, intuicam_cam::MoveKind::Feed { .. }) && (a.r - m.to.r).abs() < 1e-12
        })
        .map(|(a, _)| a.r - rough.nose_radius)
        .collect();
    assert_eq!(pass_radii.len(), 3, "{pass_radii:?}");
    assert!((pass_radii[2] - 10.2).abs() < 1e-3, "{pass_radii:?}");

    let cs_finish = ConfigSpace::new(&wp.protected(0.0), &k_finish);
    let chain = contour_chain(&cs_finish, 5.0, z_limit + 1.0).expect("a contour");
    // Reference: offset of a cylinder r = 10 by the nose radius is r = 10 + rε exactly;
    // the circumscribed tool polygon may add at most ARC_TOLERANCE.
    for q in chain.iter().filter(|q| q.z < -1.0 && q.z > -39.0) {
        let e = q.r - (10.0 + finish.nose_radius);
        assert!((-1e-9..=ARC_TOLERANCE + 1e-9).contains(&e), "{q:?}");
    }
    let home = Zr::new(5.0, wp.stock_radius + 5.0);
    let finishing = contour_pass(&cs_finish, &chain, 0.1, home);

    let cuts = vec![
        (k_rough.clone(), face),
        (k_rough, roughing),
        (k_finish, finishing),
    ];
    let (v, _) = verify(&wp.stock(), &wp.part(), &wp.keep_after_turning(), &cuts);
    assert!(v.gouge_area < 1e-6, "{v:?}");
    assert!(v.rapid_collision_area < 1e-9, "{v:?}");
    // Nothing is left on the part: a plain cylinder is fully reachable.
    assert!(v.leftover_area < 1e-3, "{v:?}");
}
