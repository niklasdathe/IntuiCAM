//! The six parts of docs/format/examples in the model.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;

use common::{example, part, surface, EXAMPLES};
use intui_model::*;
use serde_json::{json, Value};

#[test]
fn saved_as_it_was_read() {
    // Reference: the examples themselves, in the form of RFC 8785
    for name in EXAMPLES {
        let e = example(name);
        let w = e.read().unwrap().write().unwrap();
        assert_eq!(
            String::from_utf8(w.record).unwrap(),
            canonical(&e.record),
            "{name}"
        );
        for (files, out) in [(&e.kept, &w.kept_jobs), (&e.planned, &w.planned_jobs)] {
            assert_eq!(files.len(), out.len());
            for (file, out) in files.iter().zip(out.values()) {
                assert_eq!(std::str::from_utf8(out).unwrap(), canonical(file), "{name}");
            }
        }
    }
}

#[test]
fn what_extensions_add_anywhere_is_kept() {
    // Reference: docs/format/README.md, "Room to grow": a reader keeps what it does not know
    fn mark(v: &mut Value) {
        match v {
            Value::Object(map) => {
                // what has fields of its own has a lower-case word as its first key; maps by
                // ID, standard or symbol do not
                let first = map.keys().next().cloned().unwrap_or_default();
                let fields = !first.contains('-')
                    && !first.contains(' ')
                    && first.starts_with(|c: char| c.is_ascii_lowercase());
                map.values_mut().for_each(mark);
                let foreign = map.get("kind").and_then(Value::as_str);
                if fields && !foreign.is_some_and(|k| k.starts_with("milling:")) {
                    map.insert(
                        "extensions".into(),
                        json!({"com.example.laser": {"power": 3}}),
                    );
                }
            }
            Value::Array(all) => all.iter_mut().for_each(mark),
            _ => {}
        }
    }
    for name in EXAMPLES {
        let mut e = example(name);
        e.kept.iter_mut().chain(&mut e.planned).for_each(mark);
        // the marks are facts too, so steps are not what they were made from; nobody asks here
        mark(&mut e.record);
        e.record["requirements"]["00000000-0000-4000-8000-000000000001"] =
            json!({"kind": "com.example:colour", "shade": "red", "origin": "typed"});
        let part = e.read().unwrap();
        let w = part.write().unwrap();
        assert_eq!(
            String::from_utf8(w.record).unwrap(),
            canonical(&e.record),
            "{name}"
        );
        for (file, out) in e.kept.iter().zip(w.kept_jobs.values()) {
            assert_eq!(std::str::from_utf8(out).unwrap(), canonical(file), "{name}");
        }
        let used = part.facts.extensions_used().unwrap();
        assert!(used.contains("com.example.laser") && used.contains("com.example"));
    }
}

#[test]
fn extensions_are_named_for_the_manifest() {
    // Reference: docs/format/README.md, the fifth example uses milling and nothing else does
    for name in EXAMPLES {
        let used = part(name).facts.extensions_used().unwrap();
        let want: Vec<&str> = if name.starts_with('5') {
            vec!["milling"]
        } else {
            vec![]
        };
        assert!(used.iter().eq(want), "{name}: {used:?}");
    }
}

// --- the questions of issue #761 ---------------------------------------------------------

fn num(x: f64) -> String {
    let text = format!("{x:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn signed(x: f64) -> String {
    format!("{}{}", if x < 0.0 { "" } else { "+" }, x)
}

fn shape_text(s: &Shape) -> String {
    let ends = |what: String, f: &Point, b: &Point| {
        format!(
            "{what}, Ø{} at z {} to Ø{} at z {}",
            num(f.diameter_mm),
            num(f.z_mm),
            num(b.diameter_mm),
            num(b.z_mm)
        )
    };
    match s {
        Shape::Cylinder {
            side,
            diameter_mm,
            z_front_mm,
            z_back_mm,
            ..
        } => format!(
            "{}Ø{}, z {} to {}",
            if *side == Side::Inner { "bore " } else { "" },
            num(*diameter_mm),
            num(*z_front_mm),
            num(*z_back_mm)
        ),
        Shape::Face { z_mm, .. } => format!("face at z {}", num(*z_mm)),
        Shape::Cone { front, back, .. } => ends("cone".into(), front, back),
        Shape::Contour { front, back, .. } => ends("contour".into(), front, back),
        Shape::Round {
            radius_mm,
            front,
            back,
            ..
        } => ends(format!("radius R{}", num(*radius_mm)), front, back),
        Shape::Other(u) => format!("{}, which this program does not know", u.kind),
    }
}

fn requirement_text(part: &Part, id: Id<Requirement>, r: &Requirement) -> String {
    let text = match &r.want {
        Want::Size {
            characteristic,
            tolerance,
            nominal_mm,
            ..
        } => {
            let nominal = nominal_mm.map_or(String::new(), |n| format!(" {}", num(n)));
            let tolerance = match tolerance {
                Tolerance::Class { class, .. } => class.clone(),
                Tolerance::Limits {
                    lower_mm, upper_mm, ..
                } => {
                    format!("{} to {} mm", signed(*lower_mm), signed(*upper_mm))
                }
                Tolerance::Angle {
                    lower_deg,
                    upper_deg,
                    ..
                } => {
                    format!("{} to {} deg", signed(*lower_deg), signed(*upper_deg))
                }
            };
            format!("{}{nominal} {tolerance}", characteristic.word())
        }
        Want::Thread { designation, .. } => format!("thread {designation}"),
        Want::Finish { parameter, max_um } => format!("{} {}", parameter.word(), num(*max_um)),
        Want::Edge { lower_mm, upper_mm } => {
            format!("edge {} to {} mm", signed(*lower_mm), signed(*upper_mm))
        }
        Want::Geometric {
            characteristic,
            zone_mm,
            ..
        } => {
            let mut text = format!(
                "{} {}",
                characteristic.word().replace('_', " "),
                num(*zone_mm)
            );
            for (_, datum) in part.view().unwrap().datums(id) {
                if let Want::Datum { label } = &part.facts.requirements[&datum].want {
                    text += &format!(" {label}");
                }
            }
            text
        }
        Want::Datum { label } => format!("datum {label}"),
        Want::Purpose(p) => p.word().into(),
        Want::Keep => "stays as it is".into(),
        Want::GeneralTolerance { standard, class } => format!("{standard}-{class}"),
        Want::Other(u) => format!("{}, which this program does not know", u.kind),
    };
    r.origin
        .map_or(text.clone(), |o| format!("{text} ({})", o.word()))
}

fn measured_text(m: &MeasuredAt<'_>) -> String {
    let simulated = m.inspection.origin == MeasuredOn::Simulated;
    let how = format!(
        "{}{}",
        m.inspection.instrument,
        if simulated { ", simulated" } else { "" }
    );
    let what = m.measurement.characteristic.replace('_', " ");
    let text = match &m.measurement.result {
        Reading::Not(why) => {
            format!(
                "{what} not measured: {} ({how})",
                why.word().replace('_', " ")
            )
        }
        Reading::Passed(good) => {
            format!("{what} {} ({how})", if *good { "passed" } else { "failed" })
        }
        Reading::Value(v) => {
            let u = v
                .expanded_uncertainty
                .map_or(String::new(), |u| format!(" ± {}", num(u)));
            format!("{what} {}{u} {} ({how})", num(v.value), v.unit.word())
        }
    };
    text + if m.before_change {
        ", before the change"
    } else {
        ""
    }
}

fn input_name(part: &Part, input: Input) -> String {
    let Input::Fact(id) = input else {
        return format!("{input:?}").to_lowercase();
    };
    let f = &part.facts;
    if let Some(s) = f.surfaces.get(&Id::from_uuid(id)) {
        return s.name.clone().unwrap();
    }
    let id = Id::from_uuid(id);
    f.requirements
        .get(&id)
        .map_or(id.to_string(), |r| requirement_text(part, id, r))
}

fn answers(part: &Part) -> Value {
    let view = part.view().unwrap();
    let mut all = BTreeMap::new();
    for (id, shape, _) in view.surfaces() {
        let w = view.wanted(id);
        let text = |r: &Vec<(Id<Requirement>, &Requirement)>| -> Vec<String> {
            r.iter()
                .map(|(i, r)| requirement_text(part, *i, r))
                .collect()
        };
        let mut wanted = text(&w.own);
        let says_how = |r: &Requirement| !matches!(r.want, Want::Purpose(_) | Want::Datum { .. });
        if view.stays(id) && !w.own.iter().any(|(_, r)| says_how(r)) {
            wanted.push("stays as it is (the part exists)".into());
        }
        let (mut made_by, mut check) = (Vec::new(), Vec::new());
        for m in view.made_by(id) {
            let (how, lines) = if m.finishes.is_empty() {
                ("roughed", &m.roughs)
            } else {
                ("finished", &m.finishes)
            };
            let lines: Vec<String> = lines
                .iter()
                .map(|l| {
                    if l.first == l.last {
                        l.first.to_string()
                    } else {
                        format!("{} to {}", l.first, l.last)
                    }
                })
                .collect();
            let lines = lines.join(", ");
            let operation = m.at.step.operation.word().replace('_', " ");
            let tool =
                m.at.step
                    .tool
                    .map_or(String::new(), |t| format!(" with T{t}"));
            let s = if lines.contains([' ', ',']) { "s" } else { "" };
            made_by.push(format!(
                "{how} by {operation}{tool}, {} line{s} {lines}",
                m.at.program.file
            ));
            for i in view.out_of_date(&m.at).unwrap_or_default() {
                let fact = input_name(part, i);
                check.push(format!(
                    "{operation} is out of date: {fact} changed or is new"
                ));
            }
        }
        let expected: Vec<String> = view
            .expected(id)
            .iter()
            .map(|e| {
                let old = if e.before_change {
                    ", for the shape before the change"
                } else {
                    ""
                };
                let e = e.expected;
                format!(
                    "{} {} mm (calculated{old})",
                    e.characteristic,
                    num(e.value_mm)
                )
            })
            .collect();
        let mut measured: Vec<String> = view.measured(id).iter().map(measured_text).collect();
        measured.sort();
        let nothing = |v: Vec<String>| {
            if v.is_empty() {
                vec!["nothing".into()]
            } else {
                v
            }
        };
        let mut answer = json!({
            "is": shape_text(shape), "wanted": wanted, "made_by": nothing(made_by),
            "expected": expected, "measured": nothing(measured), "check": check,
            "for_the_whole_part": text(&w.part),
        });
        answer
            .as_object_mut()
            .unwrap()
            .retain(|_, v| *v != json!([]));
        all.insert(part.facts.surfaces[&id].name.clone().unwrap(), answer);
    }
    json!(all)
}

#[test]
fn the_same_answers_as_the_other_reader() {
    // Reference: docs/format/examples/*.answers.json, given by scripts/format/intui_format.py,
    // a program in another language. Both were made in this project, so this shows that they
    // agree, not that both are right.
    for name in EXAMPLES {
        let path = common::format_dir().join(format!("examples/{name}.answers.json"));
        let mut want: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut ours = answers(&part(name));
        // the order among several outdated facts follows their kind here, their ID there
        for v in [&mut want, &mut ours] {
            for a in v.as_object_mut().unwrap().values_mut() {
                if let Some(check) = a.get_mut("check").and_then(Value::as_array_mut) {
                    check.sort_by_key(Value::to_string);
                }
            }
        }
        for (surface, answer) in want.as_object().unwrap() {
            assert_eq!(&ours[surface], answer, "{name}: {surface}");
        }
        assert_eq!(
            ours.as_object().unwrap().len(),
            want.as_object().unwrap().len(),
            "{name}"
        );
    }
}

#[test]
fn every_line_leads_to_its_surface_and_back() {
    // Reference: the program of the first example. Line 257 ends on X19.992 and line
    // 258 goes along z from there: the front seat, expected at 19.991.
    let part = part("1-collar-shaft");
    let view = part.view().unwrap();
    let (job, _) = view.jobs().next().unwrap();
    let text = std::fs::read(example("1-collar-shaft").programs.join("collar-shaft.ngc")).unwrap();
    let (_, program) = job.program("collar-shaft.ngc").unwrap();
    assert_eq!(program.problems(&text), []);
    let nth = |n: usize| {
        std::str::from_utf8(&text)
            .unwrap()
            .lines()
            .nth(n - 1)
            .unwrap()
            .to_owned()
    };
    assert!(nth(257).contains("X19.992") && nth(258).starts_with("G01 Z-21.198"));
    let line = job.line("collar-shaft.ngc", 258).unwrap();
    let seat = surface(&part, "front seat");
    assert_eq!(line.finishes, [seat]);
    // and back, for all lines of all surfaces
    for (id, ..) in view.surfaces() {
        for m in view.made_by(id) {
            for l in m.finishes.iter().chain(&m.roughs) {
                let found = m.at.job.line(&m.at.program.file, l.first).unwrap();
                assert!(found.finishes.contains(&id) || found.roughs.contains(&id));
                assert_eq!(found.step, Some(m.at.step.id));
            }
        }
    }
    assert!(job.line("collar-shaft.ngc", 1).is_none());
    // one byte more, and it is another program
    let mut other = text.clone();
    other.push(b'\n');
    assert_eq!(program.problems(&other).len(), 1);
}

#[test]
fn values_say_where_they_come_from() {
    // Reference: issue #735, and the texts of the examples
    let origins = |name: &str, s: &str| {
        let part = part(name);
        let id = surface(&part, s);
        let view = part.view().unwrap();
        let out = view.surfaces().find(|(i, ..)| *i == id).unwrap().2;
        out
    };
    assert_eq!(origins("1-collar-shaft", "rear seat"), Origin::Drawing);
    assert_eq!(origins("3-scanned-shaft", "front seat"), Origin::Measured);
    assert_eq!(origins("3-scanned-shaft", "rear seat"), Origin::Typed);
    assert_eq!(origins("4-foreign-program", "thin end"), Origin::Recognised);
}
