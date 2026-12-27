//! Holder keep-out for transverse (G72-pattern) roughing, issue #251.
//!
//! Reference: the swept envelope of the holder, simulated. A convex outline translated
//! from `a` to `b` sweeps exactly the convex hull of its two positions
//! (`simulate::sweep`), and `simulate::verify_with` sweeps every holder part along every
//! move against the stock standing at that moment, less what its own insert has cut:
//! an exact Boolean evaluation, independent of the configuration spaces the passes are
//! planned in. A safe plan runs no holder through material; a tight one runs a holder
//! into material as soon as a pass goes lower than it does.
//!
//! The part puts a collar in front of a smaller diameter (the shaft of
//! `back_turning.rs`, with a 25 mm rear step): Ø20 × 15, a Ø36 collar over
//! z ∈ [−35, −15] and Ø24 behind it, on Ø38 bar. The tool is the Paulimot SCLCR1212-06
//! (CCMT060204, rε 0.4 per ISO 1832:2017 code 04), whose measured holder trails 16.8 mm
//! towards +z: transverse passes behind the collar are held up by it.

use geo::MultiPolygon;
use intuicam_analysis::{recognize_features, StockSpec, TurnProfile};
use intuicam_cam::config::ConfigSpace;
use intuicam_cam::ops::{rough_face, rough_face_with_holder};
use intuicam_cam::shape::turning_outline;
use intuicam_cam::simulate::{verify_with, Cut, Verification};
use intuicam_cam::workpiece::Workpiece;
use intuicam_cam::{
    plan_setup, OperationKind, OperationOverride, PlanOverrides, PlanRequest, RoughingStrategy,
    SetupPlanOptions, Toolpath,
};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

const D: f64 = 0.2;
const AP: f64 = 1.0;

fn profile() -> TurnProfile {
    TurnProfile {
        face_recesses: Vec::new(),
        outer: [
            (0.0, 0.0),
            (0.0, 10.0),
            (-15.0, 10.0),
            (-15.0, 18.0),
            (-35.0, 18.0),
            (-35.0, 12.0),
            (-60.0, 12.0),
            (-60.0, 0.0),
        ]
        .iter()
        .map(|&(z, r)| Zr::new(z, r))
        .collect(),
        inner: vec![],
        length: 60.0,
        max_radius: 18.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    }
}

fn stock() -> StockSpec {
    StockSpec {
        form: intuicam_analysis::StockForm::RoundBar,
        diameter: 38.0,
        length: 90.0,
        front_allowance: 0.0,
        chuck_face_z: -70.0,
        parting_z: -60.0,
        fits_chuck: true,
        reason: String::new(),
    }
}

struct Setup {
    wp: Workpiece,
    part: MultiPolygon<f64>,
    insert: Vec<Zr>,
    holder: Vec<Vec<Zr>>,
    rn: f64,
}

fn setup() -> Setup {
    let wp = Workpiece::new(&profile(), &stock(), 3.0);
    let lib = ToolLibrary::paulimot_12mm();
    let tool = lib.get("sclcr-1212").expect("Paulimot SCLCR1212");
    let g = tool.geometry().unwrap();
    Setup {
        part: wp.protected(D),
        insert: turning_outline(&g),
        holder: tool.holder_parts(),
        rn: g.nose_radius,
        wp,
    }
}

fn simulate(s: &Setup, path: &Toolpath) -> Verification {
    verify_with(
        &s.wp.stock(),
        &s.part,
        &s.part,
        &MultiPolygon(vec![]),
        &[Cut {
            outline: s.insert.clone(),
            holder: s.holder.clone(),
            bar: None,
            path: path.clone(),
            centre: Vec::new(),
        }],
    )
    .0
}

/// The transverse passes the keep-out plans, and the holder's sweep against the part
/// alone (the obstacle the passes are planned in, without the stock left standing).
fn keep_out(s: &Setup) -> (ConfigSpace, Toolpath) {
    let cs = ConfigSpace::with_holder_obstacle(&s.part, &s.part, &s.insert, &s.holder);
    let (path, _) = rough_face_with_holder(
        &cs,
        &s.insert,
        &s.holder,
        s.wp.stock_radius,
        0.0,
        s.wp.remnant_start(),
        s.rn,
        s.rn,
        AP,
        0.2,
    );
    (cs, path)
}

/// Index of each pass's feed towards the axis, with where it ends.
fn passes(path: &Toolpath) -> Vec<(usize, Zr)> {
    let mut at = path.start;
    let mut out = Vec::new();
    for (i, m) in path.moves.iter().enumerate() {
        if m.kind.cuts() && (at.z - m.to.z).abs() < 1e-12 && at.r - m.to.r > 0.6 {
            out.push((i, m.to));
        }
        at = m.to;
    }
    out
}

// Reference: the simulated swept holder envelope (module doc). The keep-out runs no
// holder through material. Planned against the part alone, the same passes run the
// holder through the stock the passes before left behind the collar; with the
// longitudinal trailing-edge shadow (the old obstacle) they stop higher and leave more.
#[test]
fn keep_out_is_safe_and_leaves_less_than_the_longitudinal_shadow() {
    let s = setup();
    let (_, path) = keep_out(&s);
    let v = simulate(&s, &path);
    assert_eq!(v.holder_collision_area, 0.0, "{v:?}");
    assert!(v.gouge_area < 1e-6, "{v:?}");
    assert_eq!(v.rapid_collision_area, 0.0, "{v:?}");

    let bare = ConfigSpace::with_holder_obstacle(&s.part, &s.part, &s.insert, &s.holder);
    let shadow = ConfigSpace::with_holder(&s.part, &s.insert, &s.holder, s.rn);
    let run = |cs: &ConfigSpace| {
        rough_face(
            cs,
            s.wp.stock_radius,
            0.0,
            s.wp.remnant_start(),
            s.rn,
            s.rn,
            AP,
            0.2,
        )
    };
    let vb = simulate(&s, &run(&bare));
    assert!(
        vb.holder_collision_depth > 1.0,
        "the part alone is not enough: {vb:?}"
    );
    let vs = simulate(&s, &run(&shadow));
    // measured on this part with the caliper-measured SCLCR1212 (#277): 137 mm² left
    // with the shadow, 123 mm² with the keep-out (110 with the photo's body)
    assert!(
        v.leftover_area < vs.leftover_area - 10.0,
        "keep-out {:.1} mm², shadow {:.1} mm²",
        v.leftover_area,
        vs.leftover_area
    );
}

// Reference: the simulated swept holder envelope (module doc). Tight: a pass that the
// stock left standing holds up (not the part) runs its holder into that stock when it
// goes 0.1 mm lower — 5 columns of the keep-out's grid (`standing::COLUMN`) at the
// holder's 45° chamfers, the most the column rounding can cost.
#[test]
fn keep_out_is_tight_against_the_swept_envelope() {
    let s = setup();
    let (cs, path) = keep_out(&s);
    let held: Vec<(usize, Zr)> = passes(&path)
        .into_iter()
        .filter(|&(_, end)| {
            // the part alone would let it go lower
            cs.free_intervals_at_z(end.z, s.rn, end.r)
                .first()
                .is_some_and(|&(lo, _)| lo < end.r - 0.5)
        })
        .collect();
    assert!(held.len() >= 10, "{} passes held up", held.len());
    for &(i, end) in held.iter().step_by(4) {
        let mut lower = path.clone();
        lower.moves[i].to.r -= 0.1;
        // its lift-off starts from there
        lower.moves[i + 1].to.r -= 0.1;
        let v = simulate(&s, &lower);
        assert!(
            v.holder_collision_area > 0.0,
            "pass at z {:.2} ending at r {:.2} could go 0.1 mm lower",
            end.z,
            end.r
        );
    }
}

// Reference: the simulated swept holder envelope, as the planner runs it for the whole
// plan (`Plan::verification`). With transverse roughing the plan's holders hit nothing:
// also the cleanup contour, after the extra pass where the insert just clears the
// collar's front face.
#[test]
fn planned_transverse_roughing_runs_no_holder_through_material() {
    let prof = profile();
    let features = recognize_features(&prof);
    let machine = MachineProfile::generic_fanuc();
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
        &SetupPlanOptions {
            overrides: PlanOverrides {
                operations: vec![OperationOverride {
                    kind: OperationKind::RoughTurning,
                    tool_id: Some("sclcr-1212".into()),
                    ..OperationOverride::default()
                }],
                roughing: Some(RoughingStrategy::Transverse),
                ..PlanOverrides::default()
            },
            ..SetupPlanOptions::default()
        },
    )
    .expect("plan");
    let rough = plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::RoughTurning)
        .expect("roughing");
    assert_eq!(rough.tool_id, "sclcr-1212");
    // (within the 1 µm resolution of a CNC axis, as in back_turning.rs: the polygon
    // arithmetic of the whole plan grazes at 0.1 µm). Before the keep-out the cleanup
    // contour ran the holder 0.41 mm into a sliver the passes left against the collar.
    let v = &plan.verification;
    assert!(v.holder_collision_depth < 1e-3, "{v:?}");
    assert!(v.gouge_depth < 1e-3, "{v:?}");
}

// Reference: LinuxCNC's G72 cycle (documentation, "G72 Facing Roughing Cycle"; recorded in
// tests/reference/linuxcnc/g72_stepped_disc.canon): each pass runs down to the contour plus
// the allowance, one depth of cut behind the last. In front of a collar nothing stands in
// the way, so every pass reaches the spigot's allowance and the closing contour pass is left
// no more than one step. The default library's holders begin flush with the insert's edge,
// which stopped every pass at the bar's surface (issue #657).
#[test]
fn transverse_passes_reach_the_spigot_in_front_of_a_collar() {
    let mut prof = profile();
    prof.outer = [
        (0.0, 0.0),
        (0.0, 9.0),
        (-20.0, 9.0),
        (-20.0, 15.0),
        (-32.0, 15.0),
        (-32.0, 11.0),
        (-50.0, 11.0),
        (-50.0, 0.0),
    ]
    .iter()
    .map(|&(z, r)| Zr::new(z, r))
    .collect();
    prof.length = 50.0;
    prof.max_radius = 15.0;
    let bar = StockSpec {
        diameter: 32.0,
        chuck_face_z: -60.0,
        parting_z: -50.0,
        ..stock()
    };
    let plan = plan_setup(
        &PlanRequest {
            profile: &prof,
            features: &recognize_features(&prof),
            stock: &bar,
            material: &builtin_material("c45").unwrap(),
            machine: &MachineProfile::generic_fanuc(),
            tools: &ToolLibrary::default_lathe(),
            quality: Quality::default(),
            threads: &[],
            fits: &[],
        },
        &SetupPlanOptions {
            overrides: PlanOverrides {
                roughing: Some(RoughingStrategy::Transverse),
                ..PlanOverrides::default()
            },
            ..SetupPlanOptions::default()
        },
    )
    .expect("plan");
    let rough = plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::RoughTurning)
        .expect("roughing");
    let (ap, rn) = (rough.cutting.depth_of_cut, rough.nose_radius);
    // the 0.4 mm allowance roughing leaves, and the polygonal nose within a hundredth
    let floor = 9.0 + 0.4 + rn + 0.01;
    let mut last = 0.0 + rn;
    for (a, m) in rough.path.segments() {
        let down = (a.z - m.to.z).abs() < 1e-9 && a.r > 16.0 && m.to.r < a.r - 1.0;
        if down && m.kind != intuicam_cam::MoveKind::Rapid && m.to.z > -19.0 {
            assert!(
                m.to.r <= floor,
                "pass at z {:.2} ends at r {:.2}",
                a.z,
                m.to.r
            );
            assert!(last - m.to.z <= ap + 1e-6, "step to z {:.2}", m.to.z);
            last = m.to.z;
        }
    }
    // the last pass clears the collar's face with its allowance
    assert!(last < -20.0 + 0.4 + rn + 0.01, "last pass at z {last:.2}");
    let v = &plan.verification;
    assert!(
        v.holder_collision_depth < 1e-3 && v.gouge_depth < 1e-3,
        "{v:?}"
    );
}
