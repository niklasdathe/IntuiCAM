//! Saving a job as an `.intui` file and opening it again (issue #757). The program a job gives is
//! the yardstick: a file that lost anything would give another one.

use std::io::Write;
use std::path::Path;

use intui_model::{Choice, Design, Link, Want};
use intuicam_cam::{OperationKind, OperationOverride, PlanOverrides, RoughingStrategy};
use intuicam_geom::Zr;
use intuicam_project::record::{Opened, Saved, EXTENSION};
use intuicam_project::samples::{showcase_shaft_settings, showcase_sleeve_settings};
use intuicam_project::{
    ChamferRequest, EdgeFinish, FitRequest, Job, Settings, SetupStrategy, ThreadRequest,
};
use intuicam_tooling::workholding::StockForm;
use intuicam_tooling::{GeneralTolerance, MachineProfile, MetricThread, TailstockUse};
use serde_json::{json, Value};

mod saved;

const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/models");

/// A job as the front ends make it from a file.
fn job(file: &str, settings: Settings) -> Job {
    let bytes = std::fs::read(format!("{MODELS}/{file}")).unwrap();
    let m = saved::model(file, &bytes);
    let mut job = Job::new(settings);
    job.set_model(file.split('.').next().unwrap(), m);
    job.set_drawing(file, bytes);
    job
}

fn open(saved: &Saved) -> (Job, Vec<String>) {
    let r = saved::open(&saved.bytes);
    (r.job, r.notes)
}

fn plain(mut s: Settings) -> Settings {
    s.fits.clear();
    s.threads.clear();
    s.edges = EdgeFinish::default();
    s
}

/// Settings that differ from the defaults wherever they can without a surface.
fn unusual() -> Settings {
    let mut s = plain(showcase_shaft_settings());
    s.machine = MachineProfile::modulathe_v2();
    s.quality.roughness_ra_um = 0.8;
    s.quality.general_tolerance = GeneralTolerance::Fine;
    s.quality.tolerance_mm = Some(0.03);
    s.edges.break_size = 0.3;
    s.analysis.flip = true;
    s.analysis.stock.diameter = Some(45.0);
    s.analysis.stock.face_allowance = 1.5;
    s.setup_strategy = SetupStrategy::SingleSetup;
    s.tailstock = TailstockUse::At(210.5);
    s.bar_stop = true;
    s.partial_parting = false;
    s.part_off_separately = true;
    s.post.program_number = 42;
    s.post.decimals = 4;
    s.overrides = PlanOverrides {
        operations: vec![
            OperationOverride {
                kind: OperationKind::RoughTurning,
                cutting_speed: Some(150.0),
                depth_of_cut: Some(0.9),
                tool_id: Some(s.tools.tools[0].id.clone()),
                ..OperationOverride::default()
            },
            OperationOverride {
                kind: OperationKind::FaceGrooving,
                enabled: false,
                ..OperationOverride::default()
            },
        ],
        finish_allowance: Some(0.35),
        roughing: Some(RoughingStrategy::Transverse),
    };
    s.op2_overrides.finish_allowance = Some(0.25);
    s
}

// Reference: docs/format/README.md (issue #757): "without results/ the file opens and gets the
// same results back"; the settings before are the yardstick.
#[test]
fn settings_come_back() {
    let mut j = job("collar_shaft.step", unusual());
    let saved = j.save().unwrap();
    assert_eq!(saved.notes, [""; 0]);
    let (back, notes) = open(&saved);
    assert_eq!(notes, [""; 0]);
    assert_eq!(back.settings, j.settings);
    assert_eq!(back.part_name(), "collar_shaft");
    assert_eq!(back.part(), j.part());
    assert_eq!(back.callouts(), j.callouts());
}

// Reference: the same; the G-code is compared as text.
#[test]
fn the_opened_file_gives_the_same_program() {
    let mut j = job("collar_shaft.step", plain(showcase_shaft_settings()));
    let (mut back, _) = open(&j.save().unwrap());
    assert_eq!(back.program().unwrap().text, j.program().unwrap().text);
}

// Reference: docs/format/README.md, "the same content gives the same bytes" and "an ID is given
// once".
#[test]
fn saving_again_changes_nothing() {
    let mut j = job("collar_shaft.step", unusual());
    let first = j.save().unwrap();
    assert!(j.save().unwrap() == first, "saved twice");
    let (mut back, _) = open(&first);
    assert!(back.save().unwrap() == first, "opened and saved");
}

// Reference: docs/format/README.md: a changed fact keeps its ID, and a fact nobody decided any
// more is not in the file.
#[test]
fn a_changed_setting_changes_its_fact() {
    let mut j = job("collar_shaft.step", unusual());
    let before = j.record().unwrap().facts.clone();
    j.settings.quality.roughness_ra_um = 3.2;
    j.settings.tailstock = TailstockUse::Off;
    let after = j.record().unwrap().facts.clone();
    for (id, r) in &before.requirements {
        let now = &after.requirements[id];
        match now.want {
            Want::Finish { max_um, .. } => assert_eq!(max_um, 3.2),
            _ => assert_eq!(now, r),
        }
    }
    let tailstock = |c: &Choice| matches!(c, Choice::Tailstock { .. });
    assert!(before.making.choices.values().any(tailstock));
    assert!(!after.making.choices.values().any(tailstock));
    assert_eq!(after.making.choices.len() + 1, before.making.choices.len());
}

// Reference: docs/format/README.md: the frame of a design is never changed, a new design
// replaces it.
#[test]
fn a_part_turned_round_is_a_new_design() {
    let mut j = job("collar_shaft.step", unusual());
    j.record().unwrap();
    j.settings.analysis.flip = false;
    let facts = &j.record().unwrap().facts;
    assert_eq!(facts.designs.len(), 2);
    let replaced = |l: &&Link| matches!(l, Link::ReplacesDesign { .. });
    assert_eq!(facts.links.keys().filter(replaced).count(), 1);
    let axes: Vec<[f64; 3]> = facts
        .designs
        .values()
        .filter_map(|d| match d {
            Design::Drawing(d) => Some(d.part_frame.z_axis),
            _ => None,
        })
        .collect();
    assert!(axes[0]
        .iter()
        .zip(axes[1])
        .all(|(a, b)| (a + b).abs() < 1e-12));
    let (back, _) = open(&j.save().unwrap());
    assert!(!back.settings.analysis.flip);
}

// No outside reference: what every kind of bar is saved as, and comes back from.
#[test]
fn every_bar_comes_back() {
    for (form, diameter, length) in [
        (StockForm::RoundBar, None, Some(140.0)),
        (
            StockForm::Tube {
                inner_diameter: 9.0,
            },
            Some(45.0),
            None,
        ),
        (
            StockForm::Tube {
                inner_diameter: 9.0,
            },
            None,
            None,
        ),
        (StockForm::HexBar { across_flats: 46.0 }, None, Some(150.0)),
    ] {
        let mut s = plain(showcase_shaft_settings());
        s.analysis.stock.form = form;
        s.analysis.stock.diameter = diameter;
        s.analysis.stock.length = length;
        let (back, _) = open(&job("collar_shaft.step", s.clone()).save().unwrap());
        assert_eq!(back.settings.analysis.stock, s.analysis.stock);
    }
}

// No outside reference: the refusals a user reads.
#[test]
fn what_cannot_be_saved_or_opened_says_why() {
    let mut j = job("collar_shaft.step", unusual());
    let (name, mesh) = (j.part_name().to_owned(), j.part().unwrap().clone());
    j.set_part(name, mesh);
    let why = j.save().unwrap_err().to_string();
    assert!(why.contains("not read from a drawing"), "{why}");
    assert!(Opened::read(b"{}").is_err());
    assert_eq!(EXTENSION, "intui");
}

/// A sample part as the app opens it, with the fits its drawing gives.
fn sample(name: &str, settings: Settings) -> Job {
    let mut j = job(&format!("{name}.step"), settings);
    let (fits, _, _) = FitRequest::from_linked_callouts(j.callouts(), j.exact_faces());
    assert!(!fits.is_empty());
    j.settings.fits = fits;
    j
}

// Reference: the job before it was saved (differential), on the two parts that use every
// feature of the planner: fits of the drawing, threads, chamfers and roundovers.
#[test]
fn what_is_wanted_of_a_surface_comes_back() {
    for (name, settings) in [
        ("showcase_shaft", showcase_shaft_settings()),
        ("showcase_sleeve", showcase_sleeve_settings()),
    ] {
        let mut j = sample(name, settings);
        let saved = j.save().unwrap();
        assert_eq!(saved.notes, [""; 0], "{name}");
        let (mut back, notes) = open(&saved);
        assert_eq!(notes, [""; 0], "{name}");
        // by diameter or by face: the drawing names every cylinder of the size
        let (a, b) = (&back.settings, &j.settings);
        assert_eq!(a.threads, b.threads, "{name}");
        assert_eq!(a.fits.len(), b.fits.len(), "{name}");
        let close = |p: Zr, q: Zr| p.distance(q) < 1e-6;
        assert_eq!(a.edges.chamfers.len(), b.edges.chamfers.len());
        for (p, q) in a.edges.chamfers.iter().zip(&b.edges.chamfers) {
            assert!(close(p.corner, q.corner) && p.size == q.size, "{p:?} {q:?}");
        }
        assert_eq!(a.edges.rounds.len(), b.edges.rounds.len());
        for (p, q) in a.edges.rounds.iter().zip(&b.edges.rounds) {
            assert!(close(p.corner, q.corner) && p.radius == q.radius);
        }
        assert!(back.save().unwrap() == saved, "{name}: saved again");
        for setup in [1, 2] {
            let text = |j: &mut Job| j.setup_program(setup).unwrap().text.clone();
            assert_eq!(text(&mut back), text(&mut j), "{name}, setup {setup}");
        }
    }
}

// Reference: ISO 286-1 (h6) on `collar_shaft.step`, which has two cylinders of Ø20: a class on
// one of them is not one on both.
#[test]
fn a_fit_on_one_of_two_equal_cylinders_stays_on_it() {
    let mut j = job("collar_shaft.step", plain(showcase_shaft_settings()));
    let one = {
        let section = j.analysis().unwrap().exact.clone().unwrap();
        let fit = FitRequest::parse("Ø20 h6").unwrap();
        let on = |faces: Vec<usize>| {
            let f = FitRequest {
                faces,
                ..fit.clone()
            };
            f.resolved(Some(&section)).on_um.len()
        };
        let faces: Vec<usize> = j.exact_faces().iter().map(|f| f.face_index).collect();
        let pieces: Vec<usize> = faces.into_iter().filter(|i| on(vec![*i]) == 1).collect();
        let features = j.analysis().unwrap().features.clone();
        let of = |i: &usize| {
            let f = FitRequest {
                faces: vec![*i],
                ..fit.clone()
            };
            !f.resolved(Some(&section)).cylinders(&features).is_empty()
        };
        let seats: Vec<usize> = pieces.into_iter().filter(of).collect();
        FitRequest {
            faces: seats[..1].to_vec(),
            ..fit
        }
    };
    let both = FitRequest {
        faces: Vec::new(),
        ..one.clone()
    };
    let constrained = |j: &mut Job| {
        let facts = &j.record().unwrap().facts;
        let fit = facts
            .requirements
            .iter()
            .find(|(_, r)| matches!(&r.want, Want::Size { .. }))
            .map(|(id, _)| *id)
            .unwrap();
        let on =
            |l: &&Link| matches!(l, Link::Constrains { requirement, .. } if *requirement == fit);
        facts.links.keys().filter(on).count()
    };
    j.settings.fits = vec![both.clone()];
    assert_eq!(constrained(&mut j), 2);
    assert_eq!(open(&j.save().unwrap()).0.settings.fits, [both]);
    j.settings.fits = vec![one.clone()];
    assert_eq!(constrained(&mut j), 1);
    let (back, _) = open(&j.save().unwrap());
    assert_eq!(back.settings.fits.len(), 1);
    assert!(back.settings.fits[0].faces.contains(&one.faces[0]));
}

// No outside reference: what has no surface to be tied to is said, never dropped in silence.
#[test]
fn what_fits_no_surface_is_named() {
    let mut j = job("collar_shaft.step", plain(showcase_shaft_settings()));
    j.settings.fits = vec![FitRequest::parse("Ø77 h6").unwrap()];
    j.settings.threads = vec![ThreadRequest {
        thread: MetricThread::parse("M64", false).unwrap(),
        length: None,
    }];
    j.settings.edges.chamfers = vec![ChamferRequest {
        corner: Zr::new(-3.0, 50.0),
        size: 0.5,
    }];
    let notes = j.save().unwrap().notes;
    assert_eq!(notes.len(), 3, "{notes:?}");
    for (note, name) in notes.iter().zip(["Ø77 h6", "M64-6g", "0.5 × 45°"]) {
        assert!(note.starts_with(name), "{note}");
    }
}

/// An example of the format, packed.
fn example(name: &str) -> Vec<u8> {
    fn collect(top: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                collect(top, &path, out);
            } else {
                let name = path.strip_prefix(top).unwrap().to_str().unwrap();
                out.push((name.replace('\\', "/"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/format/examples");
    let folder = Path::new(examples).join(name);
    let mut files = Vec::new();
    collect(&folder, &folder, &mut files);
    let entries: serde_json::Map<String, Value> = files
        .iter()
        .map(|(n, b)| {
            let sha = intui_model::Digest::of(b).hex();
            let about = json!({"sha256": sha, "bytes": b.len(), "media_type": "text/plain"});
            (n.clone(), about)
        })
        .collect();
    let manifest = json!({"format": "intui", "version": 1, "draft": intui_model::DRAFT,
                          "entries": entries, "writer": {"name": "test", "version": "1"}});
    files.insert(
        0,
        ("manifest.json".into(), manifest.to_string().into_bytes()),
    );
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        let how = zip::write::SimpleFileOptions::default();
        z.start_file(name, how).unwrap();
        z.write_all(&bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

// Reference: the example parts of docs/format, written before IntuiCAM could save and answered
// by the reader in scripts/format: IntuiCAM opens them, and what it has no use for (runs,
// scans, a datum, the surfaces' names) is still there when it has saved.
#[test]
fn what_others_wrote_stays() {
    for name in [
        "1-collar-shaft",
        "2-two-sides",
        "5-flat-and-cross-hole",
        "6-inch-changed-drawing",
    ] {
        let bytes = example(name);
        let before = intui_package::Package::read(&bytes, &[], Default::default()).unwrap();
        let (mut j, notes) = open(&Saved {
            bytes,
            notes: Vec::new(),
        });
        println!("{name}: {notes:#?}");
        let after = j.save().unwrap();
        let after = intui_package::Package::read(&after.bytes, &[], Default::default()).unwrap();
        let (a, b) = (&after.part.facts, &before.part.facts);
        assert_eq!(a.id, b.id);
        assert_eq!(a.designs, b.designs);
        assert_eq!(a.surfaces, b.surfaces);
        assert_eq!(a.pieces, b.pieces);
        assert_eq!(a.runs, b.runs);
        assert_eq!(a.inspections, b.inspections);
        assert_eq!(a.measurements, b.measurements);
        assert_eq!(a.jobs, b.jobs);
        assert_eq!(a.material, b.material);
        for (id, r) in &b.requirements {
            assert_eq!(a.requirements.get(id), Some(r), "{name}");
        }
        for l in b.links.keys() {
            assert!(a.links.contains_key(l), "{name}: {l:?}");
        }
    }
}
