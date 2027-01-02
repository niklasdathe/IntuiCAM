//! A surface is the same one after the part was saved again or changed (issue #754).
//!
//! Reference files: `tests/reference/identity/` (one SolidCraft design after several edits, and
//! copies written by Open CASCADE) and the examples of `docs/format`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use intui_model::{
    Certainty, Design, Drawing, Evidence, Extensions, Facts, Frame, Id, Inspection, Link,
    MeasuredOn, Part, Piece, Place, Requirement, Shape, Side, Surface, Tolerance, Towards, Want,
    WantedBy,
};
use intuicam_analysis::{
    add_drawing, add_scan, analyze_with_faces, settle, surfaces, surfaces_of_outline,
    AnalysisOptions, Found, Recognised, Says,
};
use intuicam_geom::Zr;
use intuicam_tooling::machine::MachineProfile;

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> Found {
    let bytes = std::fs::read(repository().join(path)).expect(path);
    found(&intuicam_io::read_model(path, &bytes).expect(path))
}

fn found(m: &intuicam_io::Model) -> Found {
    let chuck = MachineProfile::builtin()[0].chuck.clone();
    let a = analyze_with_faces(&m.merged(), &m.faces, &chuck, &AnalysisOptions::default());
    surfaces(&a.expect("a turned part"), &m.faces, &m.labels)
}

const VERSIONS: [&str; 7] = [
    "a",
    "groove",
    "groove-moved",
    "collar",
    "longer",
    "seat",
    "many",
];

fn version(name: &str) -> Found {
    read(&format!("tests/reference/identity/{name}.step"))
}

fn without_marks(mut f: Found) -> Found {
    for s in &mut f.surfaces {
        s.names.clear();
        s.uuids.clear();
    }
    f
}

fn design(n: u8) -> Id<Design> {
    Id::random([n; 16])
}

fn drawing() -> Drawing {
    Drawing {
        file: "design/shaft.step".into(),
        part_frame: Frame::default(),
        original_name: None,
        unit_mm: None,
        extensions: Extensions::new(),
    }
}

fn facts() -> Facts {
    Facts::new(Id::random([99; 16]), "Shaft")
}

fn add(facts: &mut Facts, n: u8, found: &Found) -> Recognised {
    add_drawing(facts, design(n), drawing(), found, &[n; 32]).expect("added")
}

fn holds(facts: &Facts) {
    let part = Part::new(facts.clone());
    assert_eq!(part.problems(), []);
    let again = part.write().expect("can be saved");
    assert_eq!(
        Part::read(&again.record, &[], &[]).expect("can be read"),
        part
    );
}

fn state(facts: &Facts, n: u8, id: Id<Surface>) -> Option<Certainty> {
    let seen = facts
        .surfaces
        .get(&id)?
        .seen
        .get(&Place::Design(design(n)))?;
    Some(seen.state)
}

/// Before and after as the record has it: for each new surface those it was before.
fn from(facts: &Facts, before: &Recognised, after: &Recognised) -> Vec<BTreeSet<usize>> {
    let index = |id: Id<Surface>| before.ids.iter().position(|i| *i == Some(id));
    let of = |id: Id<Surface>| {
        let replaced = facts.links.keys().filter_map(|l| match *l {
            Link::ReplacesSurface { new, old } if new == id => index(old),
            _ => None,
        });
        index(id).into_iter().chain(replaced).collect()
    };
    after.ids.iter().map(|id| of(id.unwrap())).collect()
}

/// The same by SolidCraft's names: the face of the same name, or else, as `X#[...]` is a part of
/// the face `X`, all that are or were of `X`.
fn by_names(before: &Found, after: &Found) -> Vec<BTreeSet<usize>> {
    let base = |n: &String| n.split("#[").next().unwrap().to_owned();
    let all =
        |s: &intuicam_analysis::FoundSurface| s.names.iter().map(base).collect::<BTreeSet<_>>();
    after
        .surfaces
        .iter()
        .map(|n| {
            let olds = 0..before.surfaces.len();
            let exact = |o: &usize| {
                before.surfaces[*o]
                    .names
                    .iter()
                    .any(|x| n.names.contains(x))
            };
            let same = |o: &usize| !all(&before.surfaces[*o]).is_disjoint(&all(n));
            let it: BTreeSet<_> = olds.clone().filter(exact).collect();
            if it.is_empty() {
                olds.filter(same).collect()
            } else {
                it
            }
        })
        .collect()
}

// Reference: the names SolidCraft gives the faces of one design before and after an edit. Every
// version against every other, with the names in the file and, which is the real test, without.
#[test]
fn every_surface_is_found_again_as_solidcraft_says() {
    let all: Vec<Found> = VERSIONS
        .iter()
        .map(|v| version(&format!("{v}_solidcraft")))
        .collect();
    let (mut open, mut certain) = (BTreeMap::new(), 0);
    for (i, old) in all.iter().enumerate() {
        for (j, new) in all.iter().enumerate() {
            for names in [true, false] {
                let name = format!("{} to {}, names: {names}", VERSIONS[i], VERSIONS[j]);
                let strip = |f: &Found| {
                    if names {
                        f.clone()
                    } else {
                        without_marks(f.clone())
                    }
                };
                let mut facts = facts();
                let before = add(&mut facts, 1, &strip(old));
                let after = add(&mut facts, 2, &strip(new));
                holds(&facts);
                let is = from(&facts, &before, &after);
                let truth = by_names(old, new);
                for (n, id) in after.ids.iter().enumerate() {
                    if state(&facts, 2, id.unwrap()) == Some(Certainty::Check) {
                        *open.entry(name.clone()).or_insert(0) += 1;
                    } else {
                        assert_eq!(is[n], truth[n], "{name}: {:?}", new.surfaces[n]);
                        certain += 1;
                    }
                }
                // none is called gone that SolidCraft still has
                for (o, id) in before.ids.iter().enumerate() {
                    let id = id.unwrap();
                    let went_on = truth.iter().any(|t| t.contains(&o));
                    if state(&facts, 2, id) == Some(Certainty::Gone) && went_on {
                        let parts = is.iter().any(|t| t.contains(&o));
                        assert!(parts, "{name}: {:?}", old.surfaces[o]);
                    }
                }
            }
        }
    }
    eprintln!("{certain} certain; to check: {open:#?}");
    // With names nothing is asked, but where the groove moves by chance onto the place another
    // face had: name and shape then say two things. No reference for how often to ask; regression.
    let named: Vec<_> = open.iter().filter(|(k, _)| k.ends_with("true")).collect();
    assert_eq!(named.len(), 2, "{open:?}");
    assert!(named
        .iter()
        .all(|(k, n)| k.contains("groove-moved") && k.contains("many") && **n <= 3));
    let without: i32 = open
        .iter()
        .filter(|(k, _)| k.ends_with("false"))
        .map(|(_, n)| n)
        .sum();
    assert!(without <= 26, "{open:?}");
}

// Reference: the same shaft written by Open CASCADE from SolidCraft's file, without names; the
// second time turned end for end and moved by (5, 7, 11) mm.
#[test]
fn saved_by_another_program_it_has_the_same_surfaces() {
    for (one, other) in [
        ("a_solidcraft", "a_occt"),
        ("groove_solidcraft", "groove_occt"),
        ("groove_solidcraft", "groove_elsewhere_occt"),
        ("groove_elsewhere_occt", "groove_solidcraft"),
    ] {
        let (old, new) = (version(one), version(other));
        let mut facts = facts();
        let before = add(&mut facts, 1, &old);
        let after = add(&mut facts, 2, &new);
        holds(&facts);
        let ids = |r: &Recognised| r.ids.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(ids(&before), ids(&after), "{other}");
        let part = Part::new(facts);
        let view = part.view().unwrap();
        assert_eq!(view.to_check().count(), 0, "{other}");
        // the last digits of the other program change nothing, so no step gets out of date
        assert_eq!(
            view.shapes_in(design(1)),
            view.shapes_in(design(2)),
            "{other}"
        );
    }
}

// Reference: the surfaces written by hand for the examples of `docs/format`, from their drawings.
#[test]
fn the_examples_have_the_surfaces_written_down_for_them() {
    for (example, file) in [
        ("1-collar-shaft", "collar-shaft.step"),
        ("2-two-sides", "bearing-shaft.step"),
        ("5-flat-and-cross-hole", "lever-shaft.step"),
        ("6-inch-changed-drawing", "spacer-a.step"),
        ("6-inch-changed-drawing", "spacer-b.step"),
    ] {
        let path = format!("docs/format/examples/{example}");
        let record = std::fs::read(repository().join(format!("{path}/record.json"))).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&record).unwrap();
        let designs = record["designs"].as_object().unwrap();
        let (id, _) = designs
            .iter()
            .find(|(_, d)| d["file"] == format!("design/{file}"))
            .unwrap();
        let found = read(&format!("{path}/design/{file}"));
        let text = |v: &serde_json::Value| -> String {
            // numbers to a tenth of a micrometre, and not what a file cannot say
            let Some(o) = v.as_object() else {
                return String::new();
            };
            let number = |v: &serde_json::Value| match v.as_f64() {
                Some(x) => format!("{:.4}", x + 0.0).replace("-0.0000", "0.0000"),
                None => v.to_string(),
            };
            let value = |v: &serde_json::Value| match v {
                serde_json::Value::Array(a) => a.iter().map(number).collect::<Vec<_>>().join(" "),
                serde_json::Value::Object(o) => {
                    o.values().map(number).collect::<Vec<_>>().join(" ")
                }
                v => number(v),
            };
            let mut o = o.clone();
            o.remove("through");
            // any point of the plane will do: how far out the plane is counts
            if o["kind"] == "milling:flat" {
                let v = |k: &str| -> Vec<f64> {
                    let v = o[k].as_array().unwrap();
                    v.iter().map(|x| x.as_f64().unwrap()).collect()
                };
                let (p, n) = (v("point_mm"), v("normal"));
                let out: f64 = (0..3).map(|k| p[k] * n[k]).sum();
                o.insert("point_mm".into(), out.into());
            }
            let o = o.iter();
            o.map(|(k, v)| format!("{k} {} ", value(v))).collect()
        };
        let mut facts = facts();
        let ids = add(&mut facts, 1, &found);
        assert!(ids.ids.iter().all(Option::is_some));
        let written = Part::new(facts).write().unwrap().record;
        let written: serde_json::Value = serde_json::from_slice(&written).unwrap();
        let shapes = |r: &serde_json::Value, design: &str| -> BTreeSet<String> {
            let all = r["surfaces"].as_object().unwrap().values();
            let seen = all.map(|s| &s["seen"][design]["shape"]);
            seen.filter(|s| !s.is_null()).map(text).collect()
        };
        assert_eq!(
            shapes(&written, &design(1).to_string()),
            shapes(&record, id),
            "{example} {file}"
        );
    }
}

fn h6(facts: &mut Facts, on: Id<Surface>) -> Id<Requirement> {
    let want = Want::Size {
        characteristic: intui_model::SizeKind::Diameter,
        tolerance: Tolerance::class("h6"),
        nominal_mm: None,
        nominal_deg: None,
    };
    let id = Id::random([77; 16]);
    let since = Some(design(1));
    let r = Requirement::new(want, WantedBy::Drawing, since);
    facts.requirements.insert(id, r);
    facts.link(Link::Constrains {
        requirement: id,
        surface: on,
    });
    id
}

/// The surface that is a cylinder of this diameter and covers `z`.
fn cylinder(facts: &Facts, n: u8, diameter: f64, z: f64) -> Id<Surface> {
    let shapes = facts.shapes_in(design(n)).unwrap();
    let mut on = shapes.iter().filter(|(_, s)| {
        matches!(s, Shape::Cylinder { diameter_mm, z_front_mm, z_back_mm, side: Side::Outer, .. }
            if (diameter_mm - diameter).abs() < 1e-6 && *z_front_mm >= z && z >= *z_back_mm)
    });
    let id = *on.next().expect("a cylinder").0;
    assert!(on.next().is_none());
    id
}

// Reference: issue #754, its first picture: a groove splits the seat, both parts keep its h6, and
// the other Ø20, which has none, still has none. Names are taken away: by shape alone.
#[test]
fn a_split_seat_keeps_its_tolerance_and_the_other_seat_gets_none() {
    let mut facts = facts();
    add(&mut facts, 1, &without_marks(version("a_solidcraft")));
    let (seat, other) = (
        cylinder(&facts, 1, 20.0, -5.0),
        cylinder(&facts, 1, 20.0, -50.0),
    );
    assert_ne!(seat, other, "two cylinders of one size are two surfaces");
    let tolerance = h6(&mut facts, seat);
    add(&mut facts, 2, &without_marks(version("groove_solidcraft")));
    let parts = [
        cylinder(&facts, 2, 20.0, -5.0),
        cylinder(&facts, 2, 20.0, -18.0),
    ];
    let still = cylinder(&facts, 2, 20.0, -50.0);
    assert_eq!(still, other);
    assert_eq!(state(&facts, 2, seat), Some(Certainty::Gone));
    // and back again: the groove is filled, the seat is one
    add(&mut facts, 3, &without_marks(version("a_solidcraft")));
    let whole = cylinder(&facts, 3, 20.0, -5.0);
    holds(&facts);

    let wants = |facts: &Facts, until: u8, s| {
        let mut f = facts.clone();
        if until == 2 {
            f.designs.remove(&design(3));
            f.links
                .retain(|l, _| !matches!(l, Link::ReplacesDesign { new, .. } if *new == design(3)));
            for s in f.surfaces.values_mut() {
                s.seen.remove(&Place::Design(design(3)));
            }
        }
        let part = Part::new(f);
        let view = part.view().unwrap();
        view.wanted(s)
            .own
            .iter()
            .map(|(i, _)| *i)
            .collect::<Vec<_>>()
    };
    for part in parts {
        assert_eq!(wants(&facts, 2, part), [tolerance]);
    }
    assert!(wants(&facts, 2, other).is_empty());
    assert_eq!(wants(&facts, 3, whole), [tolerance]);
    assert!(wants(&facts, 3, other).is_empty());
}

fn zr(points: &[(f64, f64)]) -> Vec<Zr> {
    points.iter().map(|(z, d)| Zr::new(*z, d / 2.0)).collect()
}

fn outline(points: &[(f64, f64)]) -> Found {
    surfaces_of_outline(&zr(points), &[], Frame::default())
}

/// A shaft with two grooves of one size in one seat.
fn one_groove_two_grooves() -> (Found, Found) {
    let one = outline(&[
        (0.0, 0.0),
        (0.0, 20.0),
        (-20.0, 20.0),
        (-20.0, 17.0),
        (-23.0, 17.0),
        (-23.0, 20.0),
        (-43.0, 20.0),
        (-43.0, 0.0),
    ]);
    let two = outline(&[
        (0.0, 0.0),
        (0.0, 20.0),
        (-10.0, 20.0),
        (-10.0, 17.0),
        (-13.0, 17.0),
        (-13.0, 20.0),
        (-30.0, 20.0),
        (-30.0, 17.0),
        (-33.0, 17.0),
        (-33.0, 20.0),
        (-43.0, 20.0),
        (-43.0, 0.0),
    ]);
    (one, two)
}

// Reference: issue #754, "if two surfaces fit equally well, both are marked". Mirror-like by
// construction: the old groove lies in the middle between the two new ones.
#[test]
fn where_two_fit_equally_well_a_person_is_asked() {
    let (one, two) = one_groove_two_grooves();
    let mut facts = facts();
    let before = add(&mut facts, 1, &one);
    let after = add(&mut facts, 2, &two);
    holds(&facts);
    let floor = |f: &Found, z: f64| {
        let at = |s: &Option<Shape>| {
            matches!(s, Some(Shape::Cylinder { diameter_mm, z_front_mm, .. })
            if *diameter_mm == 17.0 && *z_front_mm == z)
        };
        f.surfaces.iter().position(|s| at(&s.shape)).unwrap()
    };
    let old = before.ids[floor(&one, -20.0)].unwrap();
    let news = [-10.0, -30.0].map(|z| after.ids[floor(&two, z)].unwrap());
    for s in [old, news[0], news[1]] {
        assert_eq!(state(&facts, 2, s), Some(Certainty::Check));
    }
    let part = Part::new(facts.clone());
    assert!(part.view().unwrap().to_check().any(|s| s == old));

    // nothing else can follow before it is answered
    let early = add_drawing(&mut facts.clone(), design(3), drawing(), &one, &[3; 32]);
    assert!(early.unwrap_err().0.contains("still to be checked"));
    // answers that make no sense change nothing
    let unchanged = facts.clone();
    for (s, says) in [
        (old, Says::New),
        (old, Says::Is(old)),
        (news[0], Says::Gone),
        (news[0], Says::Is(news[1])),
    ] {
        assert!(settle(&mut facts, design(2), s, says).is_err(), "{says:?}");
        assert_eq!(facts, unchanged);
    }

    settle(&mut facts, design(2), news[1], Says::Is(old)).unwrap();
    settle(&mut facts, design(2), news[0], Says::New).unwrap();
    assert!(!facts.surfaces.contains_key(&news[1]));
    let seen = &facts.surfaces[&old].seen[&Place::Design(design(2))];
    assert!(seen
        .evidence
        .iter()
        .any(|e| matches!(e, Evidence::Person { .. })));
    // the rest: everything found is new, everything of before is gone
    let open: Vec<_> = Part::new(facts.clone())
        .view()
        .unwrap()
        .to_check()
        .collect();
    for s in open {
        let was = before.ids.contains(&Some(s));
        let says = if was { Says::Gone } else { Says::New };
        settle(&mut facts, design(2), s, says).unwrap();
    }
    holds(&facts);
    assert_eq!(
        Part::new(facts.clone()).view().unwrap().to_check().count(),
        0
    );
    add(&mut facts, 3, &two);
    assert_eq!(state(&facts, 3, old), Some(Certainty::Certain));
}

// Reference: how programs without lasting names number faces: by their place in the file. The
// numbers of SolidCraft's two files then name other faces after the edit.
#[test]
fn names_that_are_only_numbers_lead_nowhere_silently() {
    let numbered = |v: &str| {
        let mut f = version(v);
        for (i, s) in f.surfaces.iter_mut().enumerate() {
            s.names = vec![format!("Face{}", i + 1)];
        }
        f
    };
    for (one, other) in [
        ("a", "groove"),
        ("groove", "a"),
        ("a", "many"),
        ("longer", "groove"),
    ] {
        let [old, new] = [one, other].map(|v| numbered(&format!("{v}_solidcraft")));
        let truth = by_names(
            &version(&format!("{one}_solidcraft")),
            &version(&format!("{other}_solidcraft")),
        );
        let mut facts = facts();
        let before = add(&mut facts, 1, &old);
        let after = add(&mut facts, 2, &new);
        let is = from(&facts, &before, &after);
        for (n, id) in after.ids.iter().enumerate() {
            if state(&facts, 2, id.unwrap()) == Some(Certainty::Certain) {
                assert_eq!(is[n], truth[n], "{one} to {other}: {:?}", new.surfaces[n]);
            }
        }
    }
}

// Reference: MBx-IF Recommended Practices for Persistent IDs 1.7, 4.3.2: a `V5_UUID_ATTRIBUTE`
// with an `UUID_SET_ITEM`; 4.3.3: the ANCHOR section is not to be used. No program at hand writes
// them yet, so they are put into SolidCraft's files by hand, on the faces its names say.
#[test]
fn uuids_of_the_file_lead_to_the_surface() {
    let with = |file: &str| {
        let path = repository().join(format!("tests/reference/identity/{file}_solidcraft.step"));
        let text = std::fs::read_to_string(path).unwrap();
        let mut extra = String::new();
        let mut out = String::new();
        for line in text.lines() {
            let face = line.split_once("=ADVANCED_FACE('");
            let name = face.and_then(|(id, rest)| Some((id, rest.split_once('\'')?)));
            if let Some((id, (name, rest))) = name {
                if let Some(l) = name.strip_prefix("F2:side:l") {
                    let l: usize = l.split('#').next().unwrap().parse().unwrap();
                    extra += &format!(
                        "#{}=V5_UUID_ATTRIBUTE('6BA7B810-9DAD-51D1-80B4-00C04FD4300{l}',UUID_SET_ITEM(({id})));\n",
                        9000 + extra.lines().count()
                    );
                }
                out += &format!("{id}=ADVANCED_FACE(''{rest}\n");
            } else if line == "ENDSEC;" && !extra.is_empty() {
                out += &std::mem::take(&mut extra);
                out += "ENDSEC;\n";
            } else {
                out += &format!("{line}\n");
            }
        }
        found(&intuicam_io::read_model("x.step", out.as_bytes()).unwrap())
    };
    let (old, new) = (with("a"), with("many"));
    let marked = |f: &Found| f.surfaces.iter().filter(|s| !s.uuids.is_empty()).count();
    assert_eq!((marked(&old), marked(&new)), (8, 9));
    assert!(old.surfaces.iter().all(|s| s.names.is_empty()));
    let mut facts = facts();
    let before = add(&mut facts, 1, &old);
    add(&mut facts, 2, &new);
    // every one that was not split has its ID by its UUID
    for (s, id) in old.surfaces.iter().zip(&before.ids) {
        let Some(uuid) = s.uuids.first() else {
            continue;
        };
        assert_eq!(uuid, &uuid.to_lowercase());
        let split = new
            .surfaces
            .iter()
            .filter(|n| n.uuids.contains(uuid))
            .count()
            > 1;
        let now = state(&facts, 2, id.unwrap());
        let want = if split {
            Certainty::Gone
        } else {
            Certainty::Certain
        };
        assert_eq!(now, Some(want), "{s:?}");
    }
}

// Reference: docs/format/README.md: the ID is given once. Opening a saved part looks it up.
#[test]
fn the_same_file_once_more_changes_nothing() {
    let (a, groove) = (version("a_solidcraft"), version("groove_solidcraft"));
    let mut facts = facts();
    let first = add(&mut facts, 1, &a);
    let second = add(&mut facts, 2, &groove);
    let before = facts.clone();
    assert_eq!(add(&mut facts, 1, &a), first);
    assert_eq!(add(&mut facts, 2, &groove), second);
    assert_eq!(facts, before);
    let other = add_drawing(&mut facts, design(1), drawing(), &groove, &[1; 32]);
    assert!(other.unwrap_err().0.contains("not the file"));
    // the first import of one file gives the same IDs everywhere
    let mut elsewhere = self::facts();
    assert_eq!(add(&mut elsewhere, 1, &a), first);
}

// Reference: the faces Open CASCADE was told to put the sizes on (`write_fits.py`): h6 on both
// Ø20 and H7 on the bore of the collar shaft.
#[test]
fn a_callout_leads_to_its_surfaces() {
    let path = repository().join("tests/reference/step/collar_shaft_fits_occt.step");
    let m = intuicam_io::read_model("x.step", &std::fs::read(path).unwrap()).unwrap();
    let found = found(&m);
    let mut facts = facts();
    let r = add(&mut facts, 1, &found);
    let shapes = facts.shapes_in(design(1)).unwrap();
    let mut on = BTreeMap::new();
    for c in &m.callouts {
        for id in r.of_faces(&found, &c.face_indices) {
            let Shape::Cylinder {
                side, diameter_mm, ..
            } = shapes[&id]
            else {
                panic!("{:?}", shapes[&id]);
            };
            on.insert(
                id,
                format!("{}{} {side:?} {diameter_mm}", c.letter, c.grade),
            );
        }
    }
    let mut on: Vec<_> = on.into_values().collect();
    on.sort();
    assert_eq!(on, ["H7 Inner 12", "h6 Outer 20", "h6 Outer 20"]);
}

// Reference: the drawing the mesh was made from (Open CASCADE's file of the same shaft). A mesh
// has no faces, but the same surfaces.
#[test]
fn a_mesh_has_the_surfaces_of_its_drawing() {
    let path = repository().join("tests/reference/identity/groove_solidcraft.step");
    let m = intuicam_io::read_model("x.step", &std::fs::read(path).unwrap()).unwrap();
    let stl = intuicam_io::write_stl("shaft", &m.merged());
    let mesh = intuicam_io::read_model("x.stl", &stl).unwrap();
    assert!(mesh.labels.is_empty());
    let (drawn, mesh) = (found(&m), found(&mesh));
    let mut facts = facts();
    let before = add(&mut facts, 1, &drawn);
    facts.pieces.insert(Id::random([5; 16]), Piece::default());
    let scan = inspection(&mut facts);
    let seen = add_scan(&mut facts, scan, &mesh, &[5; 32], 0.005).unwrap();
    holds(&facts);
    let ids = |r: &Recognised| r.ids.iter().copied().collect::<BTreeSet<_>>();
    assert_eq!(ids(&seen), ids(&before));
}

fn inspection(facts: &mut Facts) -> Id<Inspection> {
    let id = Id::random([6; 16]);
    facts.pieces.insert(Id::random([5; 16]), Piece::default());
    facts.inspections.insert(
        id,
        Inspection {
            piece: Id::random([5; 16]),
            origin: MeasuredOn::Simulated,
            instrument: "IntuiSCAN".into(),
            at: None,
            file: None,
            part_frame: Some(Frame::default()),
            after: None,
            unseen: Vec::new(),
            extensions: Extensions::new(),
        },
    );
    id
}

// Reference: the construction of the outline: the drawing of the grooved shaft with each size off
// by a few hundredths, and nothing seen behind z = -45, where the chuck holds it.
#[test]
fn a_scan_finds_the_surfaces_it_saw() {
    let drawn = version("groove_solidcraft");
    let mut facts = facts();
    add(&mut facts, 1, &drawn);
    let scanned = outline(&[
        (0.01, 0.0),
        (0.01, 18.02),
        (-1.01, 19.99),
        (-10.02, 19.99),
        (-10.02, 17.03),
        (-12.99, 17.03),
        (-12.99, 19.985),
        (-21.02, 19.985),
        (-21.02, 30.04),
        (-32.98, 30.04),
        (-32.98, 20.01),
        (-45.0, 20.01),
    ]);
    let id = inspection(&mut facts);
    let seen = add_scan(&mut facts, id, &scanned, &[7; 32], 0.05).unwrap();
    holds(&facts);
    for (s, id) in scanned.surfaces.iter().zip(&seen.ids) {
        let id = id.unwrap_or_else(|| panic!("{s:?}"));
        let drawn = &facts.shapes_in(design(1)).unwrap()[&id];
        let text = |s: &Shape| format!("{s:?}").split(' ').next().unwrap().to_owned();
        assert_eq!(text(drawn), text(s.shape.as_ref().unwrap()));
    }
    assert_eq!(
        seen.ids.iter().collect::<BTreeSet<_>>().len(),
        scanned.surfaces.len()
    );
    // a part nobody has a drawing of gets its surfaces from the scan
    let mut unknown = self::facts();
    let id = inspection(&mut unknown);
    let first = add_scan(&mut unknown, id, &scanned, &[7; 32], 0.05).unwrap();
    assert!(first.ids.iter().all(Option::is_some));
    let again = add_scan(&mut unknown, id, &scanned, &[7; 32], 0.05).unwrap();
    assert_eq!(first, again);
}

// Reference: the recess is a construction; which wall is turned from where follows from the side
// the material is on (ISO 841 axes).
#[test]
fn faces_look_to_where_the_material_is_not() {
    let f = surfaces_of_outline(
        &zr(&[
            (0.0, 10.0),
            (0.0, 20.0),
            (-10.0, 20.0),
            (-10.0, 30.0),
            (-20.0, 30.0),
            (-20.0, 6.0),
        ]),
        &zr(&[(0.0, 10.0), (-8.0, 10.0), (-8.0, 6.0), (-20.0, 6.0)]),
        Frame::default(),
    );
    let is: Vec<_> = f
        .surfaces
        .iter()
        .map(|s| match s.shape.as_ref().unwrap() {
            Shape::Face { z_mm, towards, .. } => format!("{z_mm} {towards:?}"),
            Shape::Cylinder {
                diameter_mm, side, ..
            } => format!("{diameter_mm} {side:?}"),
            other => panic!("{other:?}"),
        })
        .collect();
    let front = Towards::Front;
    assert_eq!(
        is,
        [
            "0 Front",
            "20 Outer",
            "-10 Front",
            "30 Outer",
            "-20 Back",
            "10 Inner",
            "-8 Front",
            "6 Inner"
        ],
        "{front:?}"
    );
}
