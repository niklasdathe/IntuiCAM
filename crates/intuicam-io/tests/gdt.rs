//! Geometrical tolerances and datums from STEP semantic PMI.
//!
//! References: two independent writers given the same tolerances on the same part, Open
//! CASCADE's XDE GD&T writer (`tests/reference/step/write_gdt.py`) and SolidCraft's
//! `file.export_step` (`solidcraft_gdt.json`); and NIST's drawings of its MBE PMI models.

use intuicam_geom::exact::{ExactSurface, GeometricCharacteristic as G};
use intuicam_io::{read_model, Model};

fn read(name: &str) -> Model {
    let path = format!(
        "{}/../../tests/reference/step/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    read_model(name, &std::fs::read(path).unwrap()).unwrap()
}

/// The surface of the one face an annotation is on: radius of its cylinder, 0 for a plane,
/// and the ends of its vertices along the axis.
fn on(m: &Model, faces: &[usize]) -> (f64, f64, f64) {
    let [i] = faces else {
        panic!("one face expected: {faces:?}")
    };
    let f = m.faces.iter().find(|f| f.face_index == *i).unwrap();
    let z = |g: fn(f64, f64) -> f64, s| f.vertices.iter().map(|v| v[2]).fold(s, g);
    let r = match f.surface {
        ExactSurface::Cylinder { radius, .. } => radius,
        ExactSurface::Plane { .. } => 0.0,
        ref s => panic!("{s:?}"),
    };
    (
        r,
        z(f64::max, f64::NEG_INFINITY),
        z(f64::min, f64::INFINITY),
    )
}

const FRONT: (f64, f64, f64) = (10.0, -1.0, -21.0);
const BACK: (f64, f64, f64) = (10.0, -24.0, -30.0);
const COLLAR: (f64, f64, f64) = (15.0, -30.0, -60.0);
const SHOULDER: (f64, f64, f64) = (0.0, -30.0, -30.0);
const BORE: (f64, f64, f64) = (6.0, 0.0, -10.0);

type Expected = (G, f64, bool, bool, (f64, f64, f64));

fn check(name: &str, expected: &[Expected]) {
    let m = read(name);
    let is: Vec<_> = m
        .gdt
        .tolerances
        .iter()
        .map(|t| {
            assert!(t.modifiers.is_empty());
            let to_a = !t.datums.is_empty();
            assert!(!to_a || t.datums == ["A"], "{t:?}");
            (
                t.characteristic,
                (t.value * 1e6).round() / 1e6,
                t.diametral,
                to_a,
                {
                    let (r, f, b) = on(&m, &t.face_indices);
                    (r, (f * 1e6).round() / 1e6, (b * 1e6).round() / 1e6)
                },
            )
        })
        .collect();
    assert_eq!(is, expected, "{name}");
    let [a] = m.gdt.datums.as_slice() else {
        panic!("{:?}", m.gdt.datums)
    };
    assert_eq!(a.letter, "A");
    assert_eq!(on(&m, &a.face_indices), COLLAR);
}

#[test]
fn open_cascades_tolerances_are_read_on_their_faces() {
    check(
        "collar_shaft_gdt_occt.step",
        &[
            (G::Cylindricity, 0.01, false, false, COLLAR),
            (G::CircularRunout, 0.02, false, true, FRONT),
            (G::Coaxiality, 0.008, true, true, FRONT),
            (G::Roundness, 0.008, false, false, FRONT),
            (G::TotalRunout, 0.01, false, true, BACK),
            (G::Perpendicularity, 0.02, false, true, SHOULDER),
            (G::Coaxiality, 0.02, true, true, BORE),
        ],
    );
}

#[test]
fn solidcrafts_tolerances_are_read_on_their_faces() {
    check(
        "collar_shaft_gdt_solidcraft.step",
        &[
            (G::Cylindricity, 0.01, false, false, COLLAR),
            (G::CircularRunout, 0.02, false, true, FRONT),
            (G::Roundness, 0.008, false, false, FRONT),
            (G::TotalRunout, 0.01, false, true, BACK),
            (G::Perpendicularity, 0.02, false, true, SHOULDER),
        ],
    );
}

// Reference: Open CASCADE's writer, whose untouched output gives the tolerances' millimetre
// values the unit metre (`write_gdt.py` corrects it); ISO 10303-41 `si_unit` for the units.
#[test]
fn tolerances_in_metres_on_a_millimetre_part_are_doubted() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/reference/step/collar_shaft_gdt_occt.step"
    );
    let text = std::fs::read_to_string(path).unwrap();
    let read = |text: &str| {
        read_model("gdt.step", text.as_bytes())
            .unwrap()
            .gdt
            .tolerances
    };
    let (mm, m) = ("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.METRE.)");
    // the first is the unit of the shape
    let at = text.find(mm).unwrap() + mm.len();
    let as_written = format!("{}{}", &text[..at], text[at..].replace(mm, m));

    let right = read(&text);
    assert!(right.iter().all(|t| !t.unit_doubtful), "{right:?}");
    let wrong = read(&as_written);
    assert_eq!(wrong.len(), right.len());
    for (w, r) in wrong.iter().zip(&right) {
        assert!(w.unit_doubtful, "{w:?}");
        assert!((w.value - 1000.0 * r.value).abs() < 1e-9, "{w:?}");
    }
    // a part that is in metres itself has its tolerances in metres too
    assert!(read(&text.replace(mm, m)).iter().all(|t| !t.unit_doubtful));
}
