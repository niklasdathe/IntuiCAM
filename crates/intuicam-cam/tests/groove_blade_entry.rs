//! Grooving blades against what stands around a groove (issue #330): a blade a little
//! wider than the groove, within the groove's width tolerance, cuts it in one plunge and
//! takes the excess from its walls on purpose; and a blade that plunges into material an
//! earlier operation left above the groove's rim feeds in from just above it, instead of
//! running into it at rapid.

use geo::{LineString, MultiPolygon, Polygon};
use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::path::Toolpath;
use intuicam_cam::simulate::{material_plunges, Cut};
use intuicam_cam::{plan, OperationKind, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::{DVec3, Frame};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

/// Ø24 × 20, then Ø18 to z −40 with a 2.95 mm groove to Ø14 at z −28…−30.95, then a
/// Ø30 collar to z −50.
fn section() -> Vec<Zr> {
    let pts = [
        (0.0, 0.0),
        (0.0, 12.0),
        (-20.0, 12.0),
        (-20.0, 9.0),
        (-28.0, 9.0),
        (-28.0, 7.0),
        (-30.95, 7.0),
        (-30.95, 9.0),
        (-40.0, 9.0),
        (-40.0, 15.0),
        (-50.0, 15.0),
        (-50.0, 0.0),
    ];
    let mut s: Vec<Zr> = pts.iter().map(|(z, r)| Zr::new(*z, *r)).collect();
    s.reverse(); // counter-clockwise
    s
}

#[test]
fn blade_wider_than_the_groove_within_tolerance_is_released() {
    // Reference: ISO 2768-1 class m (the default general tolerance): ±0.1 mm for sizes
    // over 0.5 up to 6 mm. The library's 3 mm blade makes the 2.95 mm groove 3.00 mm
    // wide, 0.05 over nominal, within ±0.1: the plan cuts it in one plunge and the
    // walls the blade takes back (0.025 mm each) are no gouge.
    let mesh = revolve(
        &section(),
        160,
        &Frame::from_z(DVec3::ZERO, DVec3::Z, DVec3::X),
    );
    let machine = MachineProfile::bench_linuxcnc();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::builtin_by_id("generic-25mm").unwrap();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    assert!(
        p.operations
            .iter()
            .any(|o| o.kind == OperationKind::Grooving),
        "the groove is cut"
    );
    let critical: Vec<_> = p
        .warnings
        .iter()
        .filter(|w| w.severity == Severity::Critical)
        .collect();
    assert!(critical.is_empty(), "{critical:?}");
    // the allowance spans the groove and the blade's excess at each wall, no more
    assert_eq!(p.groove_allowances.len(), 1, "{:?}", p.groove_allowances);
    let [z0, z1, r0, r1] = p.groove_allowances[0];
    assert!((z1 - z0 - 3.0).abs() < 0.01, "allowance z {z0}…{z1}");
    assert!((z0 + 30.975).abs() < 0.01 && (z1 + 27.975).abs() < 0.01);
    assert!(
        (r0 - 7.0).abs() < 0.01 && (r1 - 9.0).abs() < 0.01,
        "r {r0}…{r1}"
    );
    // the simulation sees the walls cut back by the excess only
    let v = &p.verification;
    assert!(v.gouge_area < 1e-4, "gouge {} mm²", v.gouge_area);
}

fn rect(z0: f64, z1: f64, r0: f64, r1: f64) -> Polygon<f64> {
    Polygon::new(
        LineString::from(vec![(z0, r0), (z1, r0), (z1, r1), (z0, r1), (z0, r0)]),
        vec![],
    )
}

fn blade() -> Vec<Zr> {
    vec![
        Zr::new(0.0, 0.0),
        Zr::new(3.0, 0.0),
        Zr::new(3.0, 5.0),
        Zr::new(0.0, 5.0),
    ]
}

#[test]
fn plunge_into_material_left_above_the_rim_feeds_from_just_above_it() {
    // Reference: closed form. The part is r ≤ 8 (z −50…0); a lump an earlier tool left
    // stands at z −32…−26 up to r 10. A 3 × 5 mm blade whose lowest edge is the
    // reference point plunges at rapid at z −30 from r 20 to r 8.5, above the part: its
    // edge meets the lump at r 10, so the rapid turns to feed at r 10 + gap 0.5 = 10.5.
    let part = MultiPolygon(vec![rect(-50.0, 0.0, 0.0, 8.0)]);
    let stock = MultiPolygon(vec![
        rect(-50.0, 0.0, 0.0, 8.0),
        rect(-32.0, -26.0, 8.0, 10.0),
    ]);
    let mut path = Toolpath::new(Zr::new(-30.0, 20.0));
    path.rapid(Zr::new(-30.0, 8.5));
    path.rapid(Zr::new(-30.0, 20.0));
    let cut = Cut {
        outline: blade(),
        holder: Vec::new(),
        bar: None,
        path,
        centre: Vec::new(),
    };
    let got = material_plunges(&stock, &part, std::slice::from_ref(&cut), &[true], 0.5);
    assert_eq!(got.len(), 1, "{got:?}");
    let (ci, mi, r) = got[0];
    assert_eq!((ci, mi), (0, 0));
    assert!((r - 10.5).abs() < 1e-9, "entry r {r}");
    // only blades: a turning tool's rapid is left to the simulation's own finding
    assert!(material_plunges(&stock, &part, &[cut], &[false], 0.5).is_empty());
}

#[test]
fn plunge_that_would_reach_the_part_is_left_a_rapid() {
    // Reference: closed form. The same lump, the blade now plunging to r 7.5, 0.5 mm
    // into the part: feeding it would cut the part, so it stays a rapid and the
    // simulation reports it.
    let part = MultiPolygon(vec![rect(-50.0, 0.0, 0.0, 8.0)]);
    let stock = MultiPolygon(vec![
        rect(-50.0, 0.0, 0.0, 8.0),
        rect(-32.0, -26.0, 8.0, 10.0),
    ]);
    let mut path = Toolpath::new(Zr::new(-30.0, 20.0));
    path.rapid(Zr::new(-30.0, 7.5));
    let cut = Cut {
        outline: blade(),
        holder: Vec::new(),
        bar: None,
        path,
        centre: Vec::new(),
    };
    assert!(material_plunges(&stock, &part, &[cut], &[true], 0.5).is_empty());
}
