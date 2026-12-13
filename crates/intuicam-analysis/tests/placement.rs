//! The orientation of a part whose ends are alike must not depend on where the part
//! sits in model space (issue #257).
//!
//! Reference: closed form. The part is revolved from an exact (z, r) section with a
//! 0.5 × 45° chamfer at the front only, so the right analysed profile is that section,
//! front face at z = 0, chamfer included, for every rigid placement of the mesh.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::MachineProfile;

/// Ø24 × 72 with 16 grooves 2 wide and 1.5 deep at a 4 mm pitch and a 0.5 × 45° front
/// chamfer: both ends Ø24, the grooves hide the same area either way round.
fn grooved_section() -> Vec<Zr> {
    let mut top = vec![Zr::new(0.0, 11.5), Zr::new(-0.5, 12.0)];
    for i in 0..16 {
        let z0 = -5.0 - 4.0 * f64::from(i);
        top.extend([
            Zr::new(z0, 12.0),
            Zr::new(z0, 10.5),
            Zr::new(z0 - 2.0, 10.5),
            Zr::new(z0 - 2.0, 12.0),
        ]);
    }
    top.push(Zr::new(-72.0, 12.0));
    let mut poly = vec![Zr::new(-72.0, 0.0), Zr::new(0.0, 0.0)];
    poly.extend(top);
    poly
}

#[test]
fn a_chamfered_end_faces_the_tailstock_wherever_the_part_sits() {
    let chuck = MachineProfile::builtin()[0].chuck.clone();
    let placements = [
        Frame::default(),
        // the axis direction of the issue, whose fit came out against the frame's z
        Frame::from_z(
            DVec3::new(15.0, -4.0, 8.0),
            DVec3::new(0.2, -1.0, 0.4).normalize(),
            DVec3::X,
        ),
        Frame::from_z(
            DVec3::new(-3.0, 9.0, 1.0),
            DVec3::new(-0.2, 1.0, -0.4).normalize(),
            DVec3::Y,
        ),
        Frame::from_z(DVec3::ZERO, -DVec3::Z, DVec3::X),
        Frame::from_z(
            DVec3::new(100.0, 0.0, 0.0),
            DVec3::new(1.0, 1.0, 1.0).normalize(),
            DVec3::Z,
        ),
        Frame::from_z(DVec3::new(0.0, -50.0, 20.0), -DVec3::X, DVec3::Y),
    ];
    for (k, frame) in placements.iter().enumerate() {
        let mesh = revolve(&grooved_section(), 128, frame);
        let a = analyze(&mesh, &chuck, &AnalysisOptions::default()).expect("analysed");
        let outer = &a.profile.outer;
        // the front face rises to the chamfer at Ø23, the back face to Ø24
        let front_face = outer
            .iter()
            .filter(|p| p.z > -1e-6)
            .map(|p| p.r)
            .fold(0.0, f64::max);
        let back_face = outer
            .iter()
            .filter(|p| p.z < -a.profile.length + 1e-6)
            .map(|p| p.r)
            .fold(0.0, f64::max);
        assert!(
            (a.profile.length - 72.0).abs() < 1e-6,
            "placement {k}: {}",
            a.profile.length
        );
        assert!(
            (front_face - 11.5).abs() < 1e-4,
            "placement {k}: front face r {front_face} ({})",
            a.setup.reason
        );
        assert!(
            (back_face - 12.0).abs() < 1e-4,
            "placement {k}: back face r {back_face}"
        );
    }
}

#[test]
fn flip_turns_the_automatic_choice_round() {
    // Reference: the option's meaning (turn the part end for end in the chuck) and
    // ISO 841 (Z towards the tailstock: "end for end" puts the other end at z = 0).
    // #298: on a Ø12 × 20 + Ø20 × 20 shaft the size rule and the undercut rule
    // disagree, and flipping the size rule's choice was the automatic choice again.
    let mut s: Vec<Zr> = [
        (0.0, 0.0),
        (0.0, 6.0),
        (20.0, 6.0),
        (20.0, 10.0),
        (40.0, 10.0),
        (40.0, 0.0),
    ]
    .iter()
    .map(|(z, r)| Zr::new(*z, *r))
    .collect();
    let area: f64 = s
        .iter()
        .zip(s.iter().cycle().skip(1))
        .map(|(a, b)| a.z * b.r - b.z * a.r)
        .sum();
    if area < 0.0 {
        s.reverse();
    }
    let mesh = revolve(&s, 128, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X));
    let chuck = MachineProfile::generic_fanuc().chuck;
    let front_r = |flip: bool| {
        let a = analyze(
            &mesh,
            &chuck,
            &AnalysisOptions {
                flip,
                ..AnalysisOptions::default()
            },
        )
        .unwrap();
        // the largest radius in the front 15 mm
        a.profile
            .outer
            .iter()
            .filter(|q| q.z > -15.0)
            .map(|q| q.r)
            .fold(0.0, f64::max)
    };
    let (auto, flipped) = (front_r(false), front_r(true));
    // automatically the diameters grow towards the chuck: Ø12 at the front
    assert!((auto - 6.0).abs() < 0.05, "{auto}");
    assert!((flipped - 10.0).abs() < 0.05, "{flipped}");
}

#[test]
fn separate_bodies_along_the_axis_are_refused() {
    // Reference: closed form (#300). Ø10 × 10 and Ø16 × 10, 10 mm apart on one axis:
    // the model has no surface over z ∈ (10, 20), so no section of one part can be
    // drawn; a profile bridging the gap adds 10 × 6.5 mm² of half section the model
    // doesn't have.
    let body = |z0: f64, z1: f64, r: f64| {
        let s = [(z0, 0.0), (z1, 0.0), (z1, r), (z0, r)].map(|(z, r)| Zr::new(z, r));
        revolve(&s, 96, &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X))
    };
    let (a, b) = (body(0.0, 10.0, 5.0), body(20.0, 30.0, 8.0));
    let mut mesh = a.clone();
    let n = u32::try_from(mesh.positions.len()).unwrap();
    mesh.positions.extend(b.positions);
    mesh.triangles
        .extend(b.triangles.iter().map(|t| t.map(|i| i + n)));
    let chuck = MachineProfile::generic_fanuc().chuck;
    let e = analyze(&mesh, &chuck, &AnalysisOptions::default()).expect_err("refused");
    let msg = e.to_string();
    assert!(
        msg.contains("2 separate bodies") && msg.contains("10.000 mm apart"),
        "{msg}"
    );
    // each body alone is a part
    analyze(&a, &chuck, &AnalysisOptions::default()).unwrap();
}
