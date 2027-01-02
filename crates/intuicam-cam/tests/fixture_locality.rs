//! Setup 1's toolpaths do not depend on fixture geometry that no tool reaches
//! (issue #322).
//!
//! Reference: the Minkowski sum distributes over union, `(A ∪ B) ⊕ K = (A ⊕ K) ∪
//! (B ⊕ K)` (Lozano-Pérez, "Spatial planning: a configuration space approach", IEEE
//! Trans. Computers C-32, 1983, which builds the configuration-space obstacle this
//! way). Material `B` whose obstacle `B ⊕ K` stays away from the free space the tool
//! moves in therefore leaves the boundary the tool follows unchanged, exactly. The
//! ModuLathe v2 chuck's Ø30 through bore lies under the bar, behind the jaws: in setup 1
//! the bar fills it, so cutting it out of the body must change nothing.
//! No outside implementation is compared; the expected value is the identity itself.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::{plan_setup, PlanRequest, SetupPlanOptions};
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

#[test]
fn opening_the_chuck_bore_leaves_setup_one_unchanged() {
    let machine = MachineProfile::modulathe_v2();
    assert!(
        machine.chuck.bore_radius.is_some(),
        "the ModuLathe v2 chuck has a through bore"
    );
    let mesh = intuicam_cam::samples::collar_shaft_mesh();
    let a = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).expect("analysis");
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::default_lathe();
    let req = PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    };
    let solid = plan_setup(&req, &SetupPlanOptions::default()).expect("plan, solid body");
    // a custom chuck is placed with its through bore open (the setup 2 path, #315)
    let open = plan_setup(
        &req,
        &SetupPlanOptions {
            custom_chuck: Some(machine.chuck.clone()),
            ..SetupPlanOptions::default()
        },
    )
    .expect("plan, open bore");
    assert_eq!(solid.operations.len(), open.operations.len());
    for (s, o) in solid.operations.iter().zip(&open.operations) {
        assert_eq!(s.kind, o.kind);
        // the polygon grid's step is 2.3e-10 mm (`intuicam_cam::grid`)
        let same = s.path.moves.len() == o.path.moves.len()
            && s.path
                .segments()
                .zip(o.path.segments())
                .all(|(a, b)| a.1.kind == b.1.kind && a.1.to.distance(b.1.to) < 1e-9);
        assert!(
            same,
            "{:?}: the toolpath must not depend on the chuck bore no tool reaches: {:?}, {:?}",
            s.kind, s.path, o.path
        );
    }
}
