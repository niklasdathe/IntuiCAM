//! The plugin's export path, natively.
//!
//! References:
//! - SolidCraft's plugin interface (`wit/plugin.wit`, `craft:plugin@0.2.0`) and its
//!   `model.mesh` reply (`docs/book/src/dev/plugins.md` in SolidCraft): positions in mm in
//!   the component's frame, triangles as index triples, plus `body`, `component`, `frame`.
//! - ISO 2768-1:1989, general tolerance classes f, m, c, v.
//! - Composition: the program must equal what [`Job`] posts for the same part and settings
//!   (the job and each stage are tested against their own references in their crates).
//! - Rigid motion: the part's position and orientation in the design must not change the
//!   program (the analysis finds the spindle axis; ISO 841 work zero on the front face).

use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_geom::{DMat4, DVec3};
use intuicam_plugin::{
    choose_body, parse_options, program, settings, slot_dialect, ExportError, MeshReply, Options,
};
use intuicam_post::Dialect;
use intuicam_project::{FitRequest, Job, Settings, ThreadRequest};
use intuicam_tooling::tolerance::GeneralTolerance;
use intuicam_tooling::MetricThread;
use serde_json::json;

/// The collar shaft as SolidCraft's `model.mesh` would hand it over.
fn reply(transform: DMat4) -> String {
    let mut m = collar_shaft_mesh();
    m.transform(&transform);
    json!({
        "body": "Shaft",
        "component": "root",
        "frame": "component-local-mm",
        "positions": m.positions.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>(),
        "triangles": m.triangles,
    })
    .to_string()
}

fn export(slot: &str, options: &str, transform: DMat4) -> Result<String, ExportError> {
    let dialect = slot_dialect(slot).unwrap();
    let options = parse_options(options)?;
    let s = settings(&options, dialect)?;
    let mesh: MeshReply = serde_json::from_str(&reply(transform)).unwrap();
    program("Shaft", mesh.to_mesh(), s)
}

#[test]
fn program_equals_the_jobs() {
    for (slot, dialect) in [("fanuc", Dialect::Fanuc), ("linuxcnc", Dialect::LinuxCnc)] {
        let got = export(slot, "", DMat4::IDENTITY).unwrap();
        let mut job = Job::new(Settings {
            dialect: Some(dialect),
            ..Settings::for_new_part()
        });
        job.settings.post.program_name = "SHAFT".into();
        job.set_part("Shaft", collar_shaft_mesh());
        assert_eq!(got, job.program().unwrap().text, "{slot}");
    }
}

#[test]
fn threads_are_cut_as_listed() {
    let got = export("linuxcnc", r#"{"threads":" M20x1.5 , "}"#, DMat4::IDENTITY).unwrap();
    let mut job = Job::new(Settings {
        dialect: Some(Dialect::LinuxCnc),
        ..Settings::for_new_part()
    });
    job.settings.post.program_name = "SHAFT".into();
    job.settings.threads.push(ThreadRequest {
        thread: MetricThread::parse("M20x1.5", false).unwrap(),
        length: None,
    });
    job.set_part("Shaft", collar_shaft_mesh());
    assert_eq!(got, job.program().unwrap().text);
    // LinuxCNC's G33 with the pitch as K (LinuxCNC G-code reference, G33)
    assert!(got
        .lines()
        .any(|l| l.starts_with("G33") && l.ends_with("K1.5")));
}

#[test]
fn the_reply_fits_solidcrafts_transfer_budget() {
    // model.mesh returns at most 8192 vertices and 16384 triangles
    let m = collar_shaft_mesh();
    assert!(m.positions.len() <= 8192 && m.triangles.len() <= 16384);
}

#[test]
fn placement_in_the_design_does_not_change_the_program() {
    let at_rest = export("fanuc", "", DMat4::IDENTITY).unwrap();
    // spindle axis turned onto the design's X axis and the part moved away from the origin
    let moved = DMat4::from_translation(DVec3::new(120.0, -35.0, 8.0))
        * DMat4::from_rotation_y(std::f64::consts::FRAC_PI_2);
    assert_eq!(export("fanuc", "", moved).unwrap(), at_rest);
}

#[test]
fn options_read_like_the_form() {
    let o = parse_options(
        r#"{"material":"11smnpb30","machine":"bench-linuxcnc","roughness_ra_um":0.8,
            "tolerance_class":"f","flip":true,"stock_diameter":40,"body":"Shaft"}"#,
    )
    .unwrap();
    let s = settings(&o, Dialect::LinuxCnc).unwrap();
    assert_eq!(s.material.id, "11smnpb30");
    assert_eq!(s.machine.id, "bench-linuxcnc");
    assert_eq!(s.quality.roughness_ra_um, 0.8);
    assert_eq!(s.quality.general_tolerance, GeneralTolerance::Fine);
    assert!(s.analysis.flip);
    assert_eq!(s.analysis.stock.diameter, Some(40.0));
    assert_eq!(s.dialect(), Dialect::LinuxCnc);
    assert_eq!(parse_options("").unwrap(), Options::default());
}

#[test]
fn fits_are_finished_as_listed() {
    // Reference: DIN EN ISO 286-2:2019-09 Tables 22 and 6: the middles of Ø20 h6 and
    // Ø12 H7 are Ø19.9935 and Ø12.009. The passes run a sixth of the zone off them, half
    // the height the feed marks may have (#448; checked in intuicam-cam/tests/plan.rs).
    let got = export(
        "fanuc",
        r#"{"fits":"Ø20 h6, 12H7","tools":"generic-25mm"}"#,
        DMat4::IDENTITY,
    )
    .unwrap();
    let mut job = Job::new(Settings {
        dialect: Some(Dialect::Fanuc),
        tools: intuicam_tooling::ToolLibrary::default_lathe(),
        ..Settings::for_new_part()
    });
    job.settings.post.program_name = "SHAFT".into();
    job.settings.fits = vec![
        FitRequest::parse("Ø20 h6").unwrap(),
        FitRequest::parse("Ø12 H7").unwrap(),
    ];
    job.set_part("Shaft", collar_shaft_mesh());
    assert_eq!(got, job.program().unwrap().text);
    assert!(
        got.contains("D19.9913") && got.contains("D12.0120"),
        "{got}"
    );
}

#[test]
fn bad_options_name_their_field() {
    let field = |json: &str| match parse_options(json).and_then(|o| settings(&o, Dialect::Fanuc)) {
        Err(ExportError::Invalid(f, _)) => f,
        other => panic!("{json}: {other:?}"),
    };
    assert_eq!(field(r#"{"material":"unobtainium"}"#), "material");
    assert_eq!(field(r#"{"machine":"none"}"#), "machine");
    assert_eq!(field(r#"{"tools":"none"}"#), "tools");
    assert_eq!(field(r#"{"roughness_ra_um":0}"#), "roughness_ra_um");
    // ISO 2768-1 has the classes f, m, c and v only
    assert_eq!(field(r#"{"tolerance_class":"x"}"#), "tolerance_class");
    assert_eq!(field(r#"{"feed":1}"#), "options");
    // ISO 965-1 designations start with M
    assert_eq!(field(r#"{"threads":"M20x1.5, 20x1.5"}"#), "threads");
    // ISO 286-1 has no fundamental deviation q (Tables 4 and 5)
    assert_eq!(field(r#"{"fits":"Ø20 q6"}"#), "fits");
    assert_eq!(slot_dialect("heidenhain"), None);
}

#[test]
fn the_body_is_the_one_named_or_the_first() {
    let names = vec!["Shaft".to_string(), "Sleeve".to_string()];
    let named = |b: &str| Options {
        body: b.into(),
        ..Options::default()
    };
    assert_eq!(choose_body(&named(""), &names).unwrap(), "Shaft");
    assert_eq!(choose_body(&named("Sleeve"), &names).unwrap(), "Sleeve");
    assert!(matches!(
        choose_body(&named("Gear"), &names),
        Err(ExportError::Invalid("body", _))
    ));
    assert!(matches!(
        choose_body(&named(""), &[]),
        Err(ExportError::Unsupported(_))
    ));
}

#[test]
fn a_body_that_is_not_turned_is_unsupported() {
    // a box has no axis of revolution
    let mut m = intuicam_geom::mesh::TriMesh::new();
    let c = [
        [0., 0., 0.],
        [10., 0., 0.],
        [10., 20., 0.],
        [0., 20., 0.],
        [0., 0., 30.],
        [10., 0., 30.],
        [10., 20., 30.],
        [0., 20., 30.],
    ];
    for p in c {
        m.push_vertex(DVec3::from_array(p));
    }
    for t in [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ] {
        m.push_triangle(t[0], t[1], t[2]);
    }
    let s = settings(&Options::default(), Dialect::Fanuc).unwrap();
    assert!(matches!(
        program("Box", m, s),
        Err(ExportError::Unsupported(_))
    ));
}

#[test]
fn the_manifest_form_matches_the_options() {
    // the export form SolidCraft draws from plugin.json must offer what the code accepts
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../package/intuicam-lathe/plugin.json")).unwrap();
    let entries = manifest["runtime"]["entries"].as_array().unwrap();
    let names: Vec<&str> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["fanuc", "linuxcnc"]);
    let defaults = Options::default();
    for e in entries {
        assert!(slot_dialect(e["name"].as_str().unwrap()).is_some());
        let props = e["input_schema"]["properties"].as_object().unwrap();
        // every field is an option, with the option's default
        let form: Options = serde_json::from_value(serde_json::Value::Object(
            props
                .iter()
                .map(|(k, v)| (k.clone(), v["default"].clone()))
                .collect(),
        ))
        .unwrap();
        assert_eq!(form, defaults);
        let materials: Vec<String> = intuicam_tooling::builtin_materials()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(props["material"]["enum"], serde_json::json!(materials));
        let machines: Vec<String> = intuicam_tooling::MachineProfile::builtin()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(props["machine"]["enum"], serde_json::json!(machines));
        let libraries: Vec<String> = intuicam_tooling::ToolLibrary::builtin()
            .into_iter()
            .map(|l| l.id)
            .collect();
        assert_eq!(props["tools"]["enum"], serde_json::json!(libraries));
    }
    assert_eq!(
        manifest["runtime"]["commands"],
        serde_json::json!(["document.inspect", "model.mesh"])
    );
}
