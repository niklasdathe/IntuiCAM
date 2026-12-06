//! End-to-end dimensional verification of planned parts against ISO 286, ISO 2768-1,
//! and ISO 14253-1.
//!
//! References:
//! - DIN EN ISO 286-2:2019-09 Tables 22 (`h6`) and 6 (`H7`),
//! - DIN ISO 2768-1:1991-06 Table 1 (general tolerances `m`),
//! - ISO 14253-1:2017 §5.2–5.4 (conformance, indeterminate, non-conformance zones).

use intuicam_analysis::features::Side;
use intuicam_cam::samples::{collar_shaft_mesh, threaded_sleeve_mesh};
use intuicam_cam::{
    verify_dimensions, Decision, DimensionKind, DimensionOptions, FitRequest, OperationKind,
    ThreadRequest, ToleranceSource,
};
use intuicam_geom::Zr;
use intuicam_project::{Job, Settings};
use intuicam_tooling::{MetricThread, ToolLibrary};

fn project_with_turret(name: &str, mesh: intuicam_geom::TriMesh) -> Job {
    let mut job = Job::new(Settings {
        tools: ToolLibrary::default_lathe(),
        ..Settings::default()
    });
    job.set_part(name, mesh);
    job
}

// Reference: DIN EN ISO 286-2 Table 22 (Ø20 h6: 0/−13 µm), Table 6 (Ø12 H7: 0/+18 µm),
// ISO 2768-1 Table 1 class m (Ø17/30: ±0.2 mm; 60 mm: ±0.3 mm), ISO 14253-1:2017 §5.2.
#[test]
fn collar_shaft_with_fits_conforms_to_iso_286_and_iso_2768() {
    let mut job = project_with_turret("collar shaft", collar_shaft_mesh());
    job.settings.fits = vec![
        FitRequest::parse("Ø20 h6").unwrap(),
        FitRequest::parse("Ø12 H7").unwrap(),
    ];
    let report = job.dimensions(DimensionOptions::default()).unwrap();
    assert!(
        report.all_conform(),
        "unexpected non-conforming dimensions: {:?}",
        report.findings()
    );
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::OuterDiameter
            && matches!(&c.zone.source, ToleranceSource::Iso286(t) if t.letter == "h" && t.grade == 6)
            && c.decision == Decision::Conform
    }));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::InnerDiameter
            && matches!(&c.zone.source, ToleranceSource::Iso286(t) if t.letter == "H" && t.grade == 7)
            && c.decision == Decision::Conform
    }));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::GrooveDiameter
            && (c.zone.nominal_mm - 17.0).abs() < 0.05
            && c.decision == Decision::Conform
    }));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::ShoulderPosition
            && (c.zone.nominal_mm - 30.0).abs() < 0.05
            && c.decision == Decision::Conform
    }));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::OverallLength
            && (c.zone.nominal_mm - 60.0).abs() < 0.05
            && c.decision == Decision::Conform
    }));
}

// Reference: ISO 14253-1:2017 §5.3 — leaving the Ø12 blind bore unmachined (no drill or
// small boring bar in the Paulimot set) leaves solid stock at r = 0 (diameter 0 mm) and
// must report the bore non-conforming while outer diameters still conform.
#[test]
fn collar_shaft_without_drill_reports_bore_non_conforming() {
    let mut job = Job::new(Settings::default());
    job.set_part("collar shaft", collar_shaft_mesh());
    let report = job.dimensions(DimensionOptions::default()).unwrap();
    let bore = report
        .checks
        .iter()
        .find(|c| c.kind == DimensionKind::InnerDiameter)
        .expect("inner diameter check");
    assert_eq!(bore.decision, Decision::NonConform);
    assert_eq!(bore.measured_max_mm, Some(0.0));
    assert!(report
        .checks
        .iter()
        .filter(|c| c.kind == DimensionKind::OuterDiameter)
        .all(|c| c.decision == Decision::Conform));
}

// Reference: ISO 286-2 Table 22 (Ø20 h6 width = 13 µm) and ISO 14253-1:2017 §5.3:
// shifting the finishing turning pass by +0.020 mm radially (+40 µm diameter) leaves Ø30
// within ISO 2768-m (±0.2 mm) while pushing Ø20 h6 strictly out of tolerance.
#[test]
fn shifted_toolpath_breaks_iso_286_h6_tolerance() {
    let mut job = project_with_turret("collar shaft", collar_shaft_mesh());
    job.settings.fits = vec![FitRequest::parse("Ø20 h6").unwrap()];
    let analysis = job.analysis().unwrap().clone();
    let plan = job.plan().unwrap().clone();

    let cuts: Vec<_> = plan
        .operations
        .iter()
        .map(|op| {
            let mut path = op.path.clone();
            if op.kind == OperationKind::FinishTurning {
                path.start.r += 0.020;
                for m in &mut path.moves {
                    m.to = Zr::new(m.to.z, m.to.r + 0.020);
                }
            }
            (op.outline.clone(), path)
        })
        .collect();
    let (_, remaining) = plan.simulate_material(&cuts);
    let report = verify_dimensions(
        &remaining,
        &plan.workpiece,
        &analysis.features,
        &job.settings.fits,
        &plan.thread_zones,
        job.settings.quality,
        DimensionOptions::default(),
    );

    let h6_checks: Vec<_> = report
        .checks
        .iter()
        .filter(|c| matches!(&c.zone.source, ToleranceSource::Iso286(t) if t.letter == "h" && t.grade == 6))
        .collect();
    assert!(!h6_checks.is_empty());
    assert!(h6_checks.iter().all(|c| c.decision == Decision::NonConform));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::OuterDiameter
            && (c.zone.nominal_mm - 30.0).abs() < 0.05
            && c.decision == Decision::Conform
    }));
}

// Reference: ISO 2768-1 Table 1 class m on smooth diameters and length; an internal
// thread cut on M24x1.5 removes material beyond D1 into the thread zone, so the smooth
// feature check skips the threaded zone while still verifying Ø36, Ø16 bore, and 30 mm.
#[test]
fn threaded_sleeve_skips_thread_zone_and_checks_smooth_features() {
    let mut job = project_with_turret("threaded sleeve", threaded_sleeve_mesh());
    job.settings.threads = vec![ThreadRequest {
        thread: MetricThread::parse("M24x1.5-6H", true).unwrap(),
        length: None,
    }];
    let analysis = job.analysis().unwrap().clone();
    let bore_d1 = analysis
        .features
        .iter()
        .find(|f| f.side == Side::Inner && (f.d_front - 22.376).abs() < 0.1)
        .expect("M24x1.5 minor diameter feature");
    let _ = bore_d1;

    let report = job.dimensions(DimensionOptions::default()).unwrap();
    assert!(
        report.all_conform(),
        "unexpected non-conforming dimensions: {:?}",
        report.findings()
    );
    // Threaded Ø22.376 minor cylinder must have been skipped, while the Ø16 through-bore is checked.
    assert!(!report
        .checks
        .iter()
        .any(|c| c.kind == DimensionKind::InnerDiameter && c.zone.nominal_mm > 20.0));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::InnerDiameter
            && (c.zone.nominal_mm - 16.0).abs() < 0.05
            && c.decision == Decision::Conform
    }));
    assert!(report.checks.iter().any(|c| {
        c.kind == DimensionKind::OverallLength
            && (c.zone.nominal_mm - 30.0).abs() < 0.05
            && c.decision == Decision::Conform
    }));
}
