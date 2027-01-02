//! The schema check against an independent one, and the one form of JSON.
#![allow(clippy::unwrap_used)]

mod common;

use intui_model::{canonical, schema, Digest, Schema};
use jsonschema::{Registry, Resource, Validator};
use serde_json::{json, Value};

fn load(name: &str) -> Value {
    let path = common::format_dir().join(format!("{name}.schema.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn oracle(name: &str) -> Validator {
    let common = load("common");
    let uri = common["$id"].as_str().unwrap().to_owned();
    let registry = Registry::new()
        .add(uri, Resource::from_contents(common))
        .unwrap()
        .prepare()
        .unwrap();
    jsonschema::options()
        .with_registry(&registry)
        .build(&load(name))
        .unwrap()
}

/// Every place in a document, as a JSON pointer.
fn places(v: &Value, at: &str, out: &mut Vec<String>) {
    out.push(at.to_owned());
    match v {
        Value::Object(map) => {
            for (k, v) in map {
                places(v, &format!("{at}/{}", k.replace('/', "~1")), out);
            }
        }
        // the first two of a list: the others are alike
        Value::Array(all) => {
            for (i, v) in all.iter().take(2).enumerate() {
                places(v, &format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
}

/// `doc` broken at one place in several ways. Some are still good.
fn broken(doc: &Value, at: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut with = |new: Value| {
        let mut d = doc.clone();
        *d.pointer_mut(at).unwrap() = new;
        out.push(d);
    };
    let old = doc.pointer(at).unwrap();
    match old {
        Value::Object(map) => {
            for key in map.keys() {
                let mut less = map.clone();
                less.remove(key);
                with(Value::Object(less));
            }
            for (key, value) in [
                ("colour", json!("red")),
                ("extensions", json!({"laser": 1})),
            ] {
                let mut more = map.clone();
                more.insert(key.into(), value);
                with(Value::Object(more));
            }
            with(json!({}));
            with(json!([]));
        }
        Value::Array(all) => {
            with(json!([]));
            let mut more = all.clone();
            more.extend(all.first().cloned());
            with(Value::Array(more));
            with(json!("x"));
        }
        Value::Number(_) => [json!(-1), json!(0), json!(1.5), json!(90), json!("1")]
            .into_iter()
            .for_each(with),
        Value::String(s) => {
            let longer = json!(format!("{s}~"));
            [
                json!(""),
                longer,
                json!(s.to_uppercase()),
                json!("laser:mark"),
                json!(3),
            ]
            .into_iter()
            .for_each(with)
        }
        _ => [json!(false), json!(null)].into_iter().for_each(with),
    }
    out
}

fn same_verdicts(name: &str, which: Schema, docs: &[Value]) {
    let oracle = oracle(name);
    let (mut good, mut bad) = (0, 0);
    for doc in docs {
        assert_eq!(schema::problems(which, doc), [], "{name}");
        let mut all = Vec::new();
        places(doc, "", &mut all);
        for at in all {
            for doc in broken(doc, &at) {
                let ours = schema::problems(which, &doc);
                let valid = oracle.is_valid(&doc);
                // what milling says of its own objects is not in the three schemas
                let ours_valid = ours.is_empty() || at.contains("shape") && valid;
                assert_eq!(ours_valid, valid, "{name} at {at}: {ours:?}\n{}", {
                    doc.pointer(&at).unwrap()
                });
                *if valid { &mut good } else { &mut bad } += 1;
            }
        }
    }
    assert!(
        good + bad > 700 || name == "manifest",
        "{name}: {good} good, {bad} bad"
    );
}

// Reference: JSON Schema 2020-12, judged by the jsonschema crate
#[test]
fn records_are_judged_as_by_an_independent_validator() {
    let docs: Vec<_> = ["2-two-sides", "3-scanned-shaft", "5-flat-and-cross-hole"]
        .map(|n| common::example(n).record)
        .into();
    same_verdicts("record", Schema::Record, &docs);
}

#[test]
fn jobs_are_judged_as_by_an_independent_validator() {
    let mut job = common::example("4-foreign-program").kept.remove(0);
    job["findings"] = json!([{"source": "plan", "severity": "info", "message": "x",
        "action": {"when": "before", "text": "y"}}]);
    job["setups"][0]["holding"] = json!({"diameter_mm": 20, "stop": {"tool": 3,
        "loose_stick_out_mm": 9}, "tailstock": {"reading_mm": 1, "quill_out_mm": 0, "supports": true}});
    same_verdicts("job", Schema::Job, &[job]);
}

#[test]
fn manifests_are_judged_as_by_an_independent_validator() {
    let sha = "0".repeat(64);
    let doc = json!({"format": "intui", "version": 1, "draft": 2,
        "writer": {"name": "x", "version": "1"}, "extensions_used": ["milling", "com.example"],
        "entries": {"design/a.step": {"sha256": sha, "bytes": 3, "media_type": "model/step"}}});
    same_verdicts("manifest", Schema::Manifest, &[doc]);
}

#[test]
fn objects_of_a_described_extension_are_checked() {
    // Reference: docs/format/extensions/milling.schema.json
    let mut record = common::example("5-flat-and-cross-hole").record;
    let mut hole = record["surfaces"].as_object_mut().unwrap().values_mut();
    let hole = hole.find(|s| s["name"] == "cross hole").unwrap();
    let seen = hole["seen"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    seen["shape"].as_object_mut().unwrap().remove("diameter_mm");
    let bad = schema::problems(Schema::Record, &record);
    assert_eq!(bad.len(), 1);
    assert!(
        bad[0].0.ends_with("shape: diameter_mm is missing"),
        "{bad:?}"
    );
}

#[test]
fn words_of_a_described_extension_are_checked() {
    // Reference: docs/format/extensions/turning.schema.json, judged by the jsonschema crate
    let text = std::fs::read(common::format_dir().join("extensions/turning.schema.json")).unwrap();
    let schema: Value = serde_json::from_slice(&text).unwrap();
    let id = "00000000-0000-4000-8000-000000000001";
    let choice = |v: Value| json!({"making": {"choices": {id: v}}});
    let want = |v: Value| json!({"requirements": {id: v}});
    let turning = |v: Value| {
        choice(json!({"kind": "operation", "operation": "contouring_rough",
            "extensions": {"turning": v}}))
    };
    let operation = |o: &str| choice(json!({"kind": "operation", "operation": o}));
    for (part, doc, at, good) in [
        (
            "/$defs/operation",
            operation("turning:back_turning"),
            "operation",
            true,
        ),
        (
            "/$defs/operation",
            operation("turning:back_turing"),
            "operation",
            false,
        ),
        (
            "/$defs/extension",
            turning(json!({"roughing": "transverse"})),
            "extensions/turning",
            true,
        ),
        (
            "/$defs/extension",
            turning(json!({"roughing": "across"})),
            "extensions/turning",
            false,
        ),
        (
            "",
            want(
                json!({"kind": "turning:chamfer", "width_mm": 1, "angle_deg": 45,
            "origin": "typed"}),
            ),
            "",
            true,
        ),
        (
            "",
            want(
                json!({"kind": "turning:chamfer", "width_mm": 1, "angle_deg": 90,
            "origin": "typed"}),
            ),
            "",
            false,
        ),
        (
            "",
            want(json!({"kind": "turning:round", "origin": "typed"})),
            "",
            false,
        ),
        (
            "",
            want(json!({"kind": "turning:groove", "origin": "typed"})),
            "",
            false,
        ),
    ] {
        let mut record = json!({"id": "00000000-0000-4000-8000-000000000002", "name": "x"});
        for (k, v) in doc.as_object().unwrap() {
            record[k] = v.clone();
        }
        let top = if part.is_empty() {
            "/requirements"
        } else {
            "/making/choices"
        };
        let object = format!("{top}/{id}");
        let value = doc.pointer(&object).unwrap();
        let value = if at.is_empty() {
            value
        } else {
            value.pointer(&format!("/{at}")).unwrap()
        };
        let judge = jsonschema::validator_for(schema.pointer(part).unwrap()).unwrap();
        assert_eq!(judge.is_valid(value), good, "{value}");
        let bad = schema::problems(Schema::Record, &record);
        assert_eq!(bad.is_empty(), good, "{value}: {bad:?}");
        assert!(bad.iter().all(|b| b.0.starts_with(&object[1..])), "{bad:?}");
    }
}

#[test]
fn a_refusal_names_the_place() {
    // No outside reference: what people get to read
    let mut record = common::example("1-collar-shaft").record;
    record["making"]["stock"]["diameter_mm"] = json!(-3);
    let bad = schema::problems(Schema::Record, &record);
    assert_eq!(
        bad[0].0,
        "making/stock/diameter_mm: -3 is out of range (exclusiveMinimum 0)"
    );
}

#[test]
fn canonical_json_is_that_of_rfc_8785() {
    // Reference: RFC 8785, the samples of sections 3.2.2 and 3.2.3
    let sample = r#"{"numbers":[333333333.33333329,1E30,4.50,2e-3,0.000000000000000000000000001],
        "string":"\u20ac$\u000F\u000aA'\u0042\u0022\u005c\\\"\/","literals":[null,true,false]}"#;
    let want = concat!(
        r#"{"literals":[null,true,false],"numbers":[333333333.3333333,1e+30,4.5,0.002,1e-27],"#,
        r#""string":"€$\u000f\nA'B\"\\\\\"/"}"#
    );
    assert_eq!(canonical(&serde_json::from_str(sample).unwrap()), want);
    let sample = r#"{"\u20ac":1,"\r":2,"\ufb33":3,"1":4,"\ud83d\ude00":5,"\u0080":6,"\u00f6":7}"#;
    let values: String = canonical(&serde_json::from_str(sample).unwrap())
        .split(':')
        .skip(1)
        .map(|s| s.chars().next().unwrap())
        .collect();
    assert_eq!(values, "2467153");
}

#[test]
fn numbers_are_those_of_rfc_8785() {
    // Reference: RFC 8785, appendix B
    for (bits, want) in [
        (0x0000_0000_0000_0000_u64, "0"),
        (0x8000_0000_0000_0000, "0"),
        (0x0000_0000_0000_0001, "5e-324"),
        (0x8000_0000_0000_0001, "-5e-324"),
        (0x7fef_ffff_ffff_ffff, "1.7976931348623157e+308"),
        (0x4340_0000_0000_0000, "9007199254740992"),
        (0xc340_0000_0000_0000, "-9007199254740992"),
        (0x4430_0000_0000_0000, "295147905179352830000"),
        (0x44b5_2d02_c7e1_4af5, "9.999999999999997e+22"),
        (0x44b5_2d02_c7e1_4af6, "1e+23"),
        (0x44b5_2d02_c7e1_4af7, "1.0000000000000001e+23"),
        (0x444b_1ae4_d6e2_ef4e, "999999999999999700000"),
        (0x444b_1ae4_d6e2_ef4f, "999999999999999900000"),
        (0x444b_1ae4_d6e2_ef50, "1e+21"),
        (0x3eb0_c6f7_a0b5_ed8c, "9.999999999999997e-7"),
        (0x3eb0_c6f7_a0b5_ed8d, "0.000001"),
        (0x41b3_de43_5555_5553, "333333333.3333332"),
        (0x41b3_de43_5555_5555, "333333333.3333333"),
        (0x41b3_de43_5555_5557, "333333333.33333343"),
        (0xbecb_f647_612f_3696, "-0.0000033333333333333333"),
        (0x4314_3ff3_c1cb_0959, "1424953923781206.2"),
    ] {
        assert_eq!(canonical(&json!(f64::from_bits(bits))), want);
    }
}

#[test]
fn a_fingerprint_is_sha_256() {
    // Reference: FIPS 180-4, the example "abc"
    let d = Digest::of(b"abc");
    let hex = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(d.hex(), hex);
    assert_eq!(Digest::parse(&d.to_string()), Some(d));
    assert_eq!(Digest::parse("sha256:BA"), None);
}
