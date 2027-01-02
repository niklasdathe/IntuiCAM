//! Saving a job as an `.intui` file and opening it again (issue #757). The program a job gives is
//! the yardstick: a file that lost anything would give another one.

use intui_model::{Choice, Design, Link, Want};
use intuicam_cam::{OperationKind, OperationOverride, PlanOverrides, RoughingStrategy};
use intuicam_project::record::{Model, Opened, Saved, EXTENSION};
use intuicam_project::samples::showcase_shaft_settings;
use intuicam_project::{EdgeFinish, Job, Settings, SetupStrategy};
use intuicam_tooling::workholding::StockForm;
use intuicam_tooling::{GeneralTolerance, MachineProfile, TailstockUse};

const MODELS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/models");

fn read(name: &str, bytes: &[u8]) -> Model {
    let m = intuicam_io::read_model(name, bytes).unwrap();
    Model {
        mesh: m.merged(),
        faces: m.faces,
        callouts: m.callouts,
        gdt: m.gdt,
    }
}

/// A job as the front ends make it from a file.
fn job(file: &str, settings: Settings) -> Job {
    let bytes = std::fs::read(format!("{MODELS}/{file}")).unwrap();
    let m = read(file, &bytes);
    let mut job = Job::new(settings);
    job.set_part_with_faces(file.split('.').next().unwrap(), m.mesh, m.faces);
    job.set_callouts(m.callouts);
    job.set_gdt(m.gdt);
    job.set_drawing(file, bytes);
    job
}

fn open(saved: &Saved) -> (Job, Vec<String>) {
    let opened = Opened::read(&saved.bytes).unwrap();
    let (name, bytes) = opened.drawing();
    let model = read(name, bytes);
    let r = opened.into_job(model).unwrap();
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
