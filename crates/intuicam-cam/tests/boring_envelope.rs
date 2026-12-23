//! Internal boring checks the boring bar's own envelope against the bore wall.
//!
//! References: closed-form geometry of a rectangular shank projected onto the radius
//! (the far corner of a head of half-height hh standing x from the axis is at
//! hypot(x, hh)), the ISO 5608:2012 holder code (SWUCR1012J06: h = 10, b = 12) and the
//! minimum bore of the Paulimot article 2285 (Ø17).

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::bore::{bar_section_conflict, bar_wall_conflict, BoreSection};
use intuicam_cam::{plan, OperationKind, PlanRequest, Severity};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{
    builtin_material, HolderBody, MachineProfile, Quality, Tool, ToolKind, ToolLibrary,
};

fn inner(pts: &[(f64, f64)]) -> Vec<Zr> {
    pts.iter().map(|&(z, r)| Zr::new(z, r)).collect()
}

// Reference: closed-form geometry of a rectangular shank projected onto the radius, as
// in ISO 5608:2012 §3.6.1 (tip at centre height): a head of half-height hh = 2.5 whose
// farthest face stands x = r_tip from the axis has its far corner at hypot(x, hh). With
// the nose centre a nose radius 0.4 inside the wall: Ø18 section, r_tip = 8.6,
// hypot(8.6, 2.5) = 8.956 < 9 fits; Ø16 section, r_tip = 7.6, hypot(7.6, 2.5) = 8.0006
// > 8 does not.
fn bar_h5() -> Tool {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    let mut t = lib
        .tools
        .remove(lib.tools.iter().position(|t| t.id == "swucr-1012").unwrap());
    if let ToolKind::Turning { body, .. } = &mut t.kind {
        *body = Some(HolderBody {
            h: 5.0,
            b: 6.0,
            f: 6.0,
            l1: 80.0,
            l2: 10.0,
            source: "closed-form test".into(),
            plan: Vec::new(),
            round: false,
        });
    }
    t
}

#[test]
fn bar_fits_the_o18_section_but_not_the_o16_section() {
    let bar = bar_h5();
    let wall = inner(&[(0.0, 9.0), (-20.0, 9.0), (-20.0, 8.0), (-40.0, 8.0)]);
    let s18 = BoreSection {
        z_front: 0.0,
        z_back: -20.0,
        radius: 9.0,
    };
    let s16 = BoreSection {
        z_front: -20.0,
        z_back: -40.0,
        radius: 8.0,
    };
    let rn = 0.4;
    // Ø18: far corner hypot(8.6, 2.5) = 8.9560 < 9
    assert!(8.6_f64.hypot(2.5) < 9.0);
    // the shank spans r_tip − f .. r_tip, so the farthest |x| is r_tip
    let p = bar.boring_bar_parts(9.0 - rn);
    let far = p.iter().flatten().map(|q| q.r).fold(f64::MIN, f64::max) + (9.0 - rn);
    assert!((far - 8.6_f64.hypot(2.5)).abs() < 1e-9, "{far}");
    assert!(bar_section_conflict(&bar, rn, &wall, &[s18], f64::NEG_INFINITY).is_none());
    // Ø16: hypot(7.6, 2.5) = 8.0006 > 8
    let (sec, c) = bar_section_conflict(&bar, rn, &wall, &[s18, s16], f64::NEG_INFINITY)
        .expect("conflict in the Ø16 section");
    assert_eq!(sec, s16);
    assert!((c.bar_radius - 7.6_f64.hypot(2.5)).abs() < 1e-9, "{c:?}");
    assert!((c.wall_radius - 8.0).abs() < 1e-12);
    // and directly: the head in the Ø16 wall
    assert!(bar_wall_conflict(&wall, &bar.boring_bar_parts(7.6), 7.6, -30.0).is_some());
    assert!(bar_wall_conflict(&wall, &bar.boring_bar_parts(8.6), 8.6, -10.0).is_none());
}

// Reference: closed-form geometry plus the ISO 5608 holder code and Paulimot 2285
// (minimum bore Ø17, photo-measured body, TODO(measure) in the library): the library's
// minimum bore stays a hard limit. Sample 2 (Ø36 sleeve with Ø22.376 / Ø16 sections) is
// planned as before: boring bar present, no new critical finding.
#[test]
fn sample_2_sleeve_still_plans_boring() {
    let lib = ToolLibrary::paulimot_12mm_with_drills();
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    for k in [OperationKind::RoughBoring, OperationKind::FinishBoring] {
        assert!(p.operations.iter().any(|o| o.kind == k), "{k:?}");
    }
    let critical: Vec<_> = p
        .warnings
        .iter()
        .filter(|w| w.severity == Severity::Critical)
        .collect();
    assert!(critical.is_empty(), "{critical:?}");
    let ToolKind::Turning {
        min_bore_diameter, ..
    } = lib.get("swucr-1012").unwrap().kind
    else {
        panic!()
    };
    assert_eq!(min_bore_diameter, 17.0);
}

// Reference: closed-form geometry. The Paulimot bar's measured plan (rows [s, c_lo, c_hi],
// x = r_tip − c) with every c_lo set to −5 stands 5 mm beyond the tip towards the wall:
// at the Ø22.376 section's finishing nose centre r_tip = 11.188 − 0.4 the envelope
// reaches at least 11.188 − 0.4 + 5 > 11.188. The measured body is rejected for boring
// and the finding names the section; the library's minimum bore (Ø17) is not touched.
#[test]
fn a_measured_bar_that_hits_the_wall_is_rejected_by_section() {
    let mut lib = ToolLibrary::paulimot_12mm_with_drills();
    for t in &mut lib.tools {
        if let ToolKind::Turning {
            body: Some(b),
            internal: true,
            ..
        } = &mut t.kind
        {
            for row in &mut b.plan {
                row[1] = -5.0;
            }
        }
    }
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::threaded_sleeve_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .expect("analysis");
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .expect("plan");
    assert!(p.operations.iter().all(|o| !matches!(
        o.kind,
        OperationKind::RoughBoring | OperationKind::FinishBoring
    )));
    let f = p
        .warnings
        .iter()
        .find(|w| w.message.contains("section") && w.message.contains("not used for boring"))
        .unwrap_or_else(|| panic!("{:?}", p.warnings));
    assert_eq!(f.severity, Severity::Incomplete);
    assert!(f.message.contains("Ø22.376"), "{}", f.message);
}
