//! Parts from templates, written as STEP and measured by another kernel.
#![allow(clippy::unwrap_used)]

#[path = "../../intui-model/tests/common/parts.rs"]
mod parts;

use std::collections::BTreeMap;
use std::path::Path;

use intui_model::*;
use intuicam_geom::exact::ExactSurface;
use intuicam_io::{profile_step, read_step, StepOptions};
use parts::{all, ids, profile};
use serde_json::Value;

/// What Open CASCADE measured on the files of these parts: tests/reference/profile/SOURCE.md.
fn measured() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/reference/profile/occ.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn shape(f: &Value) -> Shape {
    let extensions = Extensions::new;
    let n = |k: &str| f[k].as_f64().unwrap();
    let word = |k: &str| f[k].as_str().unwrap();
    let at = |k: &str| {
        Point::new(
            f[k]["z_mm"].as_f64().unwrap(),
            f[k]["diameter_mm"].as_f64().unwrap(),
        )
    };
    let side = || Side::from_word(word("side")).unwrap();
    match word("kind") {
        "face" => Shape::Face {
            z_mm: n("z_mm"),
            towards: Towards::from_word(word("towards")).unwrap(),
            inner_diameter_mm: Some(n("inner_diameter_mm")),
            outer_diameter_mm: Some(n("outer_diameter_mm")),
            extensions: extensions(),
        },
        "cylinder" => Shape::Cylinder {
            side: side(),
            diameter_mm: n("diameter_mm"),
            z_front_mm: n("z_front_mm"),
            z_back_mm: n("z_back_mm"),
            extensions: extensions(),
        },
        "cone" => Shape::Cone {
            side: side(),
            front: at("front"),
            back: at("back"),
            extensions: extensions(),
        },
        "round" => Shape::Round {
            side: side(),
            radius_mm: n("radius_mm"),
            bulge: Bulge::from_word(word("bulge")).unwrap(),
            front: at("front"),
            back: at("back"),
            extensions: extensions(),
        },
        other => panic!("{other}"),
    }
}

#[test]
fn open_cascade_measures_the_part_that_was_asked_for() {
    // Reference: Open CASCADE (tests/reference/profile): one valid solid of the same volume,
    // with one face for every surface
    let out = std::env::var_os("INTUI_WRITE_PROFILE_STEP");
    for (name, t) in all() {
        let facts = t.part(name, ids()).unwrap();
        let p = profile(&facts);
        let text = profile_step(p, name, "IntuiCAM template part").unwrap();
        if let Some(dir) = &out {
            std::fs::write(Path::new(dir).join(format!("{name}.step")), &text).unwrap();
            continue;
        }
        // read by our own reader, the arcs are true arcs
        let model = read_step(&text, &StepOptions::default()).unwrap();
        let tori = intuicam_io::step::exact_faces(&model.bodies)
            .iter()
            .filter(|f| matches!(f.surface, ExactSurface::Torus { .. }))
            .count();
        let rounds = p
            .segments
            .iter()
            .filter(|s| matches!(s.kind, SegmentKind::Round { .. }))
            .count();
        assert_eq!(tori, rounds, "{name}");

        let occ = &measured()[name];
        assert_eq!((&occ["valid"], &occ["solids"]), (&true.into(), &1.into()));
        let (got, want) = (p.volume_mm3().unwrap(), occ["volume_mm3"].as_f64().unwrap());
        assert!((got - want).abs() < 1e-5, "{name}: {got} {want}");
        assert_eq!(occ["faces"].as_array().unwrap().len(), facts.surfaces.len());
    }
}

#[test]
fn a_part_as_open_cascade_sees_it_can_be_edited() {
    // Reference: the faces as Open CASCADE reads them, without our own names, IDs or order
    if std::env::var_os("INTUI_WRITE_PROFILE_STEP").is_some() {
        return;
    }
    for (name, t) in all() {
        let occ = &measured()[name];
        let design = Id::random([200; 16]);
        let mut facts = Facts::new(Id::random([201; 16]), name);
        facts.designs.insert(
            design,
            Design::Drawing(Drawing {
                file: format!("design/{name}.step"),
                part_frame: Frame::default(),
                original_name: None,
                unit_mm: None,
                extensions: Extensions::new(),
            }),
        );
        for (i, f) in occ["faces"].as_array().unwrap().iter().enumerate() {
            let seen = Sighting {
                state: Certainty::Certain,
                shape: Some(shape(f)),
                evidence: Vec::new(),
                extensions: Extensions::new(),
            };
            let surface = Surface {
                seen: BTreeMap::from([(Place::Design(design), seen)]),
                ..Surface::default()
            };
            facts
                .surfaces
                .insert(Id::random([255 - i as u8; 16]), surface);
        }
        let got = facts.editable(design, 1e-3).unwrap();
        let want = occ["volume_mm3"].as_f64().unwrap();
        assert!((got.volume_mm3().unwrap() - want).abs() < 1e-2, "{name}");
        let kinds = |p: &Profile| {
            let all = p.segments.iter();
            all.map(|s| std::mem::discriminant(&s.kind))
                .collect::<Vec<_>>()
        };
        let drawn = t.part(name, ids()).unwrap();
        assert_eq!(kinds(&got), kinds(profile(&drawn)), "{name}");
    }
}

#[test]
fn what_nobody_saw_is_not_written() {
    // Reference: docs/format/README.md: between the two places nobody knows the shape
    let facts = parts::washer().part("washer", ids()).unwrap();
    let mut p = profile(&facts).clone();
    let (front, back) = (Point::new(-1.0, 16.0), Point::new(-1.6, 16.0));
    p.segments
        .insert(2, Segment::bare(SegmentKind::Unseen { front, back }));
    assert!(p.outline().is_ok());
    let why = profile_step(&p, "washer", "").unwrap_err().to_string();
    assert!(why.contains("nobody knows"), "{why}");
}
