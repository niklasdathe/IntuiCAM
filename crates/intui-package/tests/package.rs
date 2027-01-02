//! `.intui` files made and opened. The six parts of docs/format/examples are packed by another
//! ZIP implementation (the crate `zip`, MIT) and read here; what is written here is read by that
//! one and by Info-ZIP.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use intui_model::{Digest, Id, Outcome, Piece, Refused, Run, RunOn, DRAFT};
use intui_package::{entry_name, is_entry_name, Limits, Package};
use serde_json::{json, Value};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

type Entries = BTreeMap<String, Vec<u8>>;

fn examples() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/examples");
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    all.sort();
    assert_eq!(all.len(), 6);
    all
}

fn collect(top: &Path, dir: &Path, out: &mut Entries) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            collect(top, &path, out);
        } else {
            let name = path.strip_prefix(top).unwrap().to_str().unwrap();
            out.insert(name.replace('\\', "/"), std::fs::read(&path).unwrap());
        }
    }
}

fn folder(top: &Path) -> Entries {
    let mut out = Entries::new();
    collect(top, top, &mut out);
    out
}

fn manifest(entries: &Entries) -> Value {
    let list: serde_json::Map<String, Value> = entries
        .iter()
        .map(|(n, b)| {
            let about = json!({"sha256": Digest::of(b).hex(), "bytes": b.len(),
                               "media_type": "application/octet-stream"});
            (n.clone(), about)
        })
        .collect();
    json!({"format": "intui", "version": 1, "draft": DRAFT, "entries": list,
           "writer": {"name": "test", "version": "1"}})
}

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    let how = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        z.start_file(*name, how).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn with_manifest(manifest: &Value, entries: &Entries) -> Vec<u8> {
    let m = manifest.to_string();
    let mut all = vec![("manifest.json", m.as_bytes())];
    all.extend(entries.iter().map(|(n, b)| (n.as_str(), b.as_slice())));
    zipped(&all)
}

fn packed(entries: &Entries) -> Vec<u8> {
    with_manifest(&manifest(entries), entries)
}

fn read(file: &[u8]) -> Result<Package, Refused> {
    Package::read(file, &[], Limits::default())
}

fn why(file: &[u8]) -> String {
    read(file).unwrap_err().to_string()
}

fn unzipped(file: &[u8]) -> Entries {
    let mut z = ZipArchive::new(Cursor::new(file)).unwrap();
    let names: Vec<String> = z.file_names().map(Into::into).collect();
    names
        .into_iter()
        .map(|n| {
            let mut b = Vec::new();
            z.by_name(&n).unwrap().read_to_end(&mut b).unwrap();
            (n, b)
        })
        .collect()
}

// Reference: the example files themselves, packed and unpacked by the crate `zip`; RFC 8785 for
// the JSON of the format (serde_json compares the values).
#[test]
fn every_example_is_opened_and_saved_without_a_change() {
    for dir in examples() {
        let before = folder(&dir);
        let mut package = read(&packed(&before)).unwrap();
        let file = package.write("IntuiCAM", "1").unwrap();
        let mut after = unzipped(&file);
        let m: Value = serde_json::from_slice(&after.remove("manifest.json").unwrap()).unwrap();
        assert_eq!(m["writer"]["name"], "IntuiCAM");
        assert_eq!(
            after.keys().collect::<Vec<_>>(),
            before.keys().collect::<Vec<_>>()
        );
        for (name, b) in &before {
            if name == "record.json" || name.ends_with(".intuijob") {
                let v = |b: &[u8]| serde_json::from_slice::<Value>(b).unwrap();
                assert_eq!(v(&after[name]), v(b), "{name}");
            } else {
                assert_eq!(&after[name], b, "{name}");
            }
        }
        // and again: the same bytes
        let mut again = read(&file).unwrap();
        assert_eq!(again.write("IntuiCAM", "1").unwrap(), file, "{dir:?}");
        assert_eq!(again.part, package.part);
    }
}

// Reference: Info-ZIP's `unzip -t` and `zipinfo` for the ZIP (ISO/IEC 21320-1: stored or
// deflated, no encryption), coreutils' `sha256sum` for the fingerprints.
#[cfg(target_os = "linux")]
#[test]
fn info_zip_and_sha256sum_agree() {
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("intui-package-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (i, example) in examples().iter().enumerate() {
        let file = read(&packed(&folder(example)))
            .unwrap()
            .write("IntuiCAM", "1")
            .unwrap();
        let path = dir.join(format!("{i}.intui"));
        std::fs::write(&path, &file).unwrap();
        let out = dir.join(i.to_string());
        let run = |program: &str, args: &[&str]| {
            let done = Command::new(program).args(args).output().unwrap();
            let text = String::from_utf8_lossy(&done.stdout).into_owned();
            assert!(done.status.success(), "{program}: {text}");
            text
        };
        let p = path.to_str().unwrap();
        assert!(run("unzip", &["-t", p]).contains("No errors detected"));
        run("unzip", &["-q", p, "-d", out.to_str().unwrap()]);
        let list = run("unzip", &["-v", p]);
        let first = list.lines().nth(3).unwrap();
        assert!(
            first.contains("Stored") && first.contains("manifest.json"),
            "{list}"
        );
        let m: Value =
            serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
        for (name, e) in m["entries"].as_object().unwrap() {
            let sum = run("sha256sum", &[out.join(name).to_str().unwrap()]);
            assert_eq!(sum.split(' ').next(), e["sha256"].as_str(), "{name}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

// Reference: docs/format/README.md, "The ZIP": the fingerprint is the SHA-256 of the RFC 8785
// form of {entry: its sha256} without manifest, preview and results. The keys are plain ASCII
// and the values texts, so that form is the one `serde_json` writes for a sorted map.
#[test]
fn the_fingerprint_is_of_the_facts() {
    for dir in examples() {
        let e = folder(&dir);
        let mut p = read(&packed(&e)).unwrap();
        let sums: BTreeMap<&String, String> = e
            .iter()
            .filter(|(n, _)| !n.starts_with("results/"))
            .map(|(n, b)| {
                // the examples lie there indented for people
                let canonical = |b: &[u8]| {
                    intui_model::canonical(&serde_json::from_slice::<Value>(b).unwrap())
                        .into_bytes()
                };
                let ours = n == "record.json" || n.ends_with(".intuijob");
                let b = if ours { canonical(b) } else { b.clone() };
                (n, Digest::of(&b).hex())
            })
            .collect();
        let want = Digest::of(serde_json::to_string(&sums).unwrap().as_bytes());
        assert_eq!(p.fingerprint().unwrap(), want);
        p.put("preview.png", vec![1]).unwrap();
        p.drop_results();
        assert_eq!(p.fingerprint().unwrap(), want);
        p.part.facts.name.push('!');
        assert_ne!(p.fingerprint().unwrap(), want);
    }
}

// Reference: docs/format/README.md, "The ZIP" and "Room to grow", which say what is refused.
#[test]
fn what_is_damaged_changed_or_badly_named_is_refused_with_its_name() {
    let good = folder(&examples()[0]);
    let step = "design/collar-shaft.step";
    let m = manifest(&good);

    let mut e = good.clone();
    e.get_mut(step).unwrap()[100] ^= 1;
    assert_eq!(
        why(&with_manifest(&m, &e)),
        format!("{step}: changed since the file was written")
    );
    e.remove(step);
    assert!(why(&with_manifest(&m, &e)).contains("missing"));
    e = good.clone();
    e.insert("design/other.step".into(), vec![1]);
    assert!(why(&with_manifest(&m, &e)).contains("design/other.step: not in the manifest"));

    for name in [
        "../x",
        "/x",
        "design/../../x",
        "a//b",
        ".hidden",
        "design/ö.step",
        "a\\b",
        "c:x",
    ] {
        assert!(!is_entry_name(name), "{name}");
        let mut e = good.clone();
        e.insert(name.into(), vec![1]);
        let text = why(&with_manifest(&m, &e));
        assert!(
            text.contains("name this format does not allow"),
            "{name}: {text}"
        );
    }

    // a program that is not the one that was checked, its fingerprint in the manifest renewed
    let mut e = good.clone();
    e.get_mut("jobs/1/collar-shaft.ngc").unwrap()[10] ^= 1;
    assert!(why(&packed(&e)).contains("not the program that was checked"));
    e.remove("jobs/1/collar-shaft.ngc");
    assert!(why(&packed(&e)).contains("collar-shaft.ngc is missing"));
    // a drawing the record speaks of
    let mut e = good.clone();
    e.remove(step);
    assert!(why(&packed(&e)).contains("no design/collar-shaft.step in the file"));
    let mut e = good.clone();
    e.remove("record.json");
    assert!(why(&packed(&e)).contains("no record.json"));

    assert!(why(b"no zip").contains("no ZIP file"));
    assert!(why(&zipped(&[("a", b"b")])).contains("no manifest.json"));
    let mut later = m.clone();
    later["draft"] = json!(DRAFT + 1);
    later["new key"] = json!(1);
    assert!(why(&with_manifest(&later, &good)).contains(&format!("draft {}", DRAFT + 1)));
    let mut needs = m.clone();
    needs["extensions_used"] = json!(["com.example.laser"]);
    needs["extensions_required"] = json!(["com.example.laser"]);
    let file = with_manifest(&needs, &good);
    assert!(why(&file).contains("does not know com.example.laser"));
    assert!(Package::read(&file, &["com.example.laser"], Limits::default()).is_ok());
}

// Reference: ISO/IEC 21320-1 (no encryption, stored or deflate only, no entry twice by this
// format); field places from PKWARE's APPNOTE 4.3.7 and 4.3.12. Every cut and every changed byte
// of a small file is refused or changes nothing, and none of them stops the program.
#[test]
fn a_damaged_zip_is_refused() {
    let entries = folder(&examples()[3]);
    let file = read(&packed(&entries)).unwrap().write("t", "1").unwrap();
    let whole = read(&file).unwrap();
    let find = |sig: &[u8]| file.windows(4).position(|w| w == sig).unwrap();
    let central = find(b"PK\x01\x02");

    let change = |at: usize, v: u8| {
        let mut f = file.clone();
        f[at] = v;
        why(&f)
    };
    assert!(change(central + 8, 1).contains("encrypted"));
    assert!(change(central + 10, 12).contains("method 12")); // bzip2
                                                             // a size that grows when unpacked
    let limits = Limits {
        entry: 1000,
        total: 1 << 20,
    };
    let e = Package::read(&file, &[], limits).unwrap_err().to_string();
    assert!(e.contains("too large"), "{e}");
    let limits = Limits {
        entry: 1 << 20,
        total: 1000,
    };
    assert!(Package::read(&file, &[], limits).is_err());

    // the same entry twice in the directory: it lies over itself
    let end = file.len() - 22;
    let one = 46 + "manifest.json".len();
    let mut twice = file[..end].to_vec();
    twice.extend(&file[central..central + one]);
    let mut tail = file[end..].to_vec();
    let count = u16::from_le_bytes([tail[8], tail[9]]) + 1;
    tail[8..10].copy_from_slice(&count.to_le_bytes());
    tail[10..12].copy_from_slice(&count.to_le_bytes());
    let size = u32::from_le_bytes(tail[12..16].try_into().unwrap()) + one as u32;
    tail[12..16].copy_from_slice(&size.to_le_bytes());
    twice.extend(tail);
    assert!(
        why(&twice).contains("lies over another entry"),
        "{}",
        why(&twice)
    );

    for cut in (0..file.len()).step_by(37) {
        assert!(read(&file[..cut]).is_err(), "{cut}");
    }
    for at in (0..file.len()).step_by(11) {
        let mut f = file.clone();
        f[at] ^= 0x55;
        if let Ok(p) = read(&f) {
            assert_eq!(p, whole, "{at}"); // a date, say
        }
    }
}

// Reference: docs/format/README.md, "Room to grow": what a reader does not know it keeps.
#[test]
fn what_it_does_not_know_is_kept() {
    let mut e = folder(&examples()[4]);
    e.insert("results/other/heat.bin".into(), vec![7; 9]);
    e.insert("resources/someone/else.dat".into(), vec![8]);
    let mut m = manifest(&e);
    m["extensions_used"] = json!(["milling"]);
    m["extensions"] = json!({"milling": {"a": 1}});
    m["entries"]["resources/someone/else.dat"]["extensions"] = json!({"milling": {"b": 2}});
    m["entries"]["resources/someone/else.dat"]["media_type"] = json!("x/y");
    let file = read(&with_manifest(&m, &e))
        .unwrap()
        .write("t", "1")
        .unwrap();
    let after = unzipped(&file);
    assert_eq!(after["results/other/heat.bin"], [7; 9]);
    let got: Value = serde_json::from_slice(&after["manifest.json"]).unwrap();
    let other = "resources/someone/else.dat";
    assert_eq!(got["extensions"], m["extensions"]);
    assert_eq!(got["entries"][other], m["entries"][other]);
    assert_eq!(got["extensions_used"], json!(["milling"]));
}

// Reference: docs/format/README.md, "Facts and results": a job moves from results/ to jobs/
// when it is run for the first time.
#[test]
fn a_job_that_is_run_moves_to_the_facts_with_its_program() {
    let dir = examples()
        .into_iter()
        .find(|d| d.ends_with("3-scanned-shaft"))
        .unwrap();
    let mut p = read(&packed(&folder(&dir))).unwrap();
    let before = p.fingerprint().unwrap();
    let job = *p.part.results.jobs.keys().next().unwrap();
    let text = p.program(job, "rework.ngc").unwrap().to_vec();
    let piece = Id::random([7; 16]);
    p.part.facts.pieces.insert(piece, Piece::default());
    let run = Run {
        piece,
        job,
        program: "rework.ngc".into(),
        origin: RunOn::Simulated,
        outcome: Outcome::Completed,
        started: None,
        ended: None,
        machine: None,
        last_step: None,
        extensions: Default::default(),
    };
    p.part.start(Id::random([8; 16]), run).unwrap();
    let after = unzipped(&p.write("t", "1").unwrap());
    assert_eq!(after[&format!("jobs/{job}/rework.ngc")], text);
    assert!(after.contains_key(&format!("jobs/{job}/job.intuijob")));
    assert!(
        !after.keys().any(|n| n.starts_with("results/job/")),
        "{:?}",
        after.keys()
    );
    p.drop_results();
    assert_eq!(p.program(job, "rework.ngc").unwrap(), text);
    assert_ne!(p.fingerprint().unwrap(), before);
}

// Reference: docs/format/README.md: drawings are never changed; names as the schema has them.
#[test]
fn files_are_put_where_they_belong() {
    let mut p = read(&packed(&folder(&examples()[0]))).unwrap();
    let step = "design/collar-shaft.step";
    let same = p.file(step).unwrap().to_vec();
    assert!(p.put(step, same).is_ok());
    assert!(p.put(step, vec![1]).is_err());
    for name in [
        "jobs/x.ngc",
        "x",
        "design/../x",
        "results/a.intuijob",
        "manifest.json",
    ] {
        assert!(p.put(name, vec![1]).is_err(), "{name}");
    }
    assert!(p.put("resources/a.json", vec![1]).is_ok());
    assert!(p.put("resources/a.json", vec![2]).is_ok());
    let job = *p.part.facts.jobs.keys().next().unwrap();
    assert!(p.add_program(job, "collar-shaft.ngc", vec![1]).is_err());
    assert!(p.add_program(job, "other.ngc", vec![1]).is_err());

    for (from, to) in [
        ("shaft.step", "shaft.step"),
        ("Welle Ø20 (2).STEP", "Welle--20--2-.STEP"),
        ("../../x", "x"),
        ("轴", "file"),
    ] {
        assert_eq!(entry_name(from), to);
        assert!(is_entry_name(&entry_name(from)));
    }
    assert!(is_entry_name(&format!(
        "design/{}",
        entry_name(&"a".repeat(500))
    )));
}
