//! Roughing a valley behind a collar that stands almost as high as the bar, issue #299.
//!
//! Reference: the swept envelope of the tool and its holder, simulated. A convex outline
//! translated from `a` to `b` sweeps exactly the convex hull of its two positions
//! (`simulate::sweep`), and `simulate::verify_with` sweeps the insert and every holder
//! part along every move against the stock standing at that moment: an exact Boolean
//! evaluation, independent of the configuration spaces the passes are planned in (the
//! pattern of `transverse_holder.rs`). A safe plan runs no holder and no rapid through
//! material.
//!
//! The part is seed 120 of the adversarial generator (`gen.py` on the branch that filed
//! #299): an exact body of revolution whose collar at z ≈ −24 reaches r 26.8 on r 27.5
//! bar, with a valley down to r 10.2 behind it. Before the fix no level from the front ran
//! over the valley, so neither the roughing tool nor the finishing tool's rest roughing
//! roughed it: the rest roughing's contour took it in one cut, up to 12 mm deep, and the
//! SDJCR1212's holder ran 2.0 mm through 284 mm² of the stock its insert could not reach.
//! The tools are the Paulimot set (SCLCR1212 roughing, SDJCR1212 finishing), as in the
//! issue.

use intuicam_analysis::{recognize_features, StockSpec, TurnProfile};
use intuicam_cam::{plan_setup, OperationKind, PlanRequest, SetupPlanOptions};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn profile() -> TurnProfile {
    let outer: Vec<Zr> = [
        (0.0000, 0.0000),
        (0.0000, 21.6120),
        (-4.0264, 21.6120),
        (-4.0264, 24.4742),
        (-24.3264, 20.8014),
        (-24.3264, 26.8429),
        (-32.9039, 20.4613),
        (-39.2225, 20.5269),
        (-39.5759, 17.8428),
        (-40.6119, 15.3416),
        (-42.2600, 16.8604),
        (-44.4078, 11.5457),
        (-46.9089, 10.5097),
        (-49.5930, 10.1563),
        (-52.2771, 10.5097),
        (-54.7783, 11.5457),
        (-56.9261, 13.1938),
        (-58.5742, 17.9343),
        (-59.6102, 19.1849),
        (-59.9636, 20.5269),
        (-59.9636, 14.5106),
        (-64.7647, 14.5106),
        (-64.7647, 20.5269),
        (-64.7647, 17.2963),
        (-65.2048, 17.2963),
        (-65.2048, 20.5269),
        (-85.5030, 26.7812),
        (-85.5030, 24.4762),
        (-85.5777, 23.9087),
        (-85.7968, 23.9281),
        (-86.1452, 22.9258),
        (-86.5994, 22.5773),
        (-87.1282, 22.3583),
        (-87.6957, 23.3799),
        (-88.2632, 22.3583),
        (-88.7920, 22.5773),
        (-89.2462, 23.7010),
        (-89.5946, 23.9281),
        (-89.8137, 23.9087),
        (-89.8884, 24.4762),
        (-89.8884, 0.0000),
    ]
    .iter()
    .map(|&(z, r)| Zr::new(z, r))
    .collect();
    TurnProfile {
        face_recesses: Vec::new(),
        outer,
        inner: vec![],
        length: 89.8884,
        max_radius: 26.8429,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    }
}

fn stock() -> StockSpec {
    StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 55.0,
        length: 110.0,
        front_allowance: 1.0,
        chuck_face_z: -97.8884,
        parting_z: -89.8884,
        fits_chuck: true,
        reason: String::new(),
    }
}

// Reference: `simulate::verify_with` on the whole plan (`Plan::verification`), within
// the 1 µm resolution of a CNC axis as in `transverse_holder.rs`. The valley is roughed
// level by level from above (G71 type II pockets), not left to one contour cut: some
// roughing feed runs along a level inside it, below the collar's top and over its floor.
#[test]
fn valley_behind_a_high_collar_is_roughed_without_holder_or_rapid_collisions() {
    let prof = profile();
    let features = recognize_features(&prof);
    let machine = MachineProfile::modulathe_v2();
    let material = builtin_material("c45").unwrap();
    let lib = ToolLibrary::paulimot_12mm();
    let plan = plan_setup(
        &PlanRequest {
            profile: &prof,
            features: &features,
            stock: &stock(),
            material: &material,
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        },
        &SetupPlanOptions::default(),
    )
    .expect("plan");
    let v = &plan.verification;
    assert!(v.holder_collision_depth < 1e-3, "{v:?}");
    assert!(v.rapid_collision_depth < 1e-3, "{v:?}");
    assert!(v.gouge_depth < 1e-3, "{v:?}");
    let level_in_valley = plan
        .operations
        .iter()
        .filter(|o| o.kind == OperationKind::RoughTurning)
        .flat_map(|o| o.path.segments())
        .any(|(a, m)| {
            m.kind.cuts()
                && (a.r - m.to.r).abs() < 1e-9
                && a.r < 20.0
                && a.z.min(m.to.z) < -45.0
                && a.z.max(m.to.z) > -55.0
        });
    assert!(level_in_valley, "no roughing level inside the valley");
}
