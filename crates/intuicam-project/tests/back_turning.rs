//! Back turning through the whole chain: the job plans it, posts it and reads the
//! program back.
//!
//! Reference: ISO 6983-1 G-code read back by `intuicam_nc::check` (the program's own
//! motion re-simulated against the plan's bar, holders and chuck); the plan's
//! left-hand tool feeds towards +z (ISO 5608:2012 hand L). Otherwise a regression test.

use intuicam_cam::OperationKind;
use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::revolve;
use intuicam_geom::Frame;
use intuicam_project::{Job, Settings};
use intuicam_tooling::ToolLibrary;

#[test]
fn back_turned_shaft_posts_and_reads_back_without_critical_findings() {
    // Ø20 × 15, Ø36 collar over z ∈ [-35, -15], Ø24 × 20 behind it (L = 55)
    let p = Zr::new;
    let section = [
        p(0.0, 0.0),
        p(0.0, 10.0),
        p(-15.0, 10.0),
        p(-15.0, 18.0),
        p(-35.0, 18.0),
        p(-35.0, 12.0),
        p(-55.0, 12.0),
        p(-55.0, 0.0),
    ];
    let mut tools = ToolLibrary::default_lathe();
    let mut left = ToolLibrary::paulimot_12mm()
        .get("sclcl-1212")
        .unwrap()
        .clone();
    left.number = 20; // the generic library already uses 1-9
    tools.tools.push(left);
    let mut settings = Settings {
        tools,
        // the generic turret lathe: these cases are about back turning, not about the
        // default ModuLathe's one-tool manual toolpost (which reports the tool reloads)
        machine: intuicam_tooling::MachineProfile::generic_fanuc(),
        ..Settings::default()
    };
    // the analysis puts the Ø24 end first by itself; turn it round so that the collar's
    // back face looks towards the chuck, as in the plan tests
    settings.analysis.flip = true;
    let mut job = Job::new(settings);
    job.set_part(
        "collar shaft with rear step",
        revolve(&section, 96, &Frame::WORLD),
    );
    let plan = job.plan().unwrap().clone();
    let back = plan
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::BackTurning)
        .unwrap_or_else(|| panic!("no back turning: {:?}", plan.warnings));
    assert_eq!(back.tool_id, "sclcl-1212");
    assert!(
        plan.warnings
            .iter()
            .all(|w| w.severity < intuicam_cam::Severity::Incomplete),
        "{:?}",
        plan.warnings
    );
    assert!(
        plan.warnings.iter().all(|w| !w.is_critical()),
        "{:?}",
        plan.warnings
    );
    assert!(
        plan.verification.holder_collision_depth < 1e-3,
        "{:?}",
        plan.verification
    );
    let rb = job.readback().unwrap();
    assert!(
        rb.findings.iter().all(|f| !f.is_critical()),
        "readback: {:?}",
        rb.findings
    );
}

// Regression (no outside reference): the plan must not hinge on rounding. A mesh moved
// by 1e-12 … 1e-6 mm (below the 1 µm resolution of a CNC axis) once left a sliver along
// the finished collar that joined the wedge behind it, so back turning gave up; on CI a
// newer libm's trigonometry was enough to move the mesh that much.
#[test]
fn back_turning_does_not_hinge_on_rounding() {
    for eps in [1e-12, -1e-12, 1e-9, 1e-8, 1e-6, -1e-6] {
        let p = |z: f64, r: f64| Zr::new(z + eps * (z * 0.37).sin(), r + eps * (r * 0.53).cos());
        let section = [
            p(0.0, 0.0),
            p(0.0, 10.0),
            p(-15.0, 10.0),
            p(-15.0, 18.0),
            p(-35.0, 18.0),
            p(-35.0, 12.0),
            p(-55.0, 12.0),
            p(-55.0, 0.0),
        ];
        let mut tools = ToolLibrary::default_lathe();
        let mut left = ToolLibrary::paulimot_12mm()
            .get("sclcl-1212")
            .unwrap()
            .clone();
        left.number = 20;
        tools.tools.push(left);
        let mut settings = Settings {
            tools,
            // the generic turret lathe: these cases are about back turning, not about the
            // default ModuLathe's one-tool manual toolpost (which reports the tool reloads)
            machine: intuicam_tooling::MachineProfile::generic_fanuc(),
            ..Settings::default()
        };
        settings.analysis.flip = true;
        let mut job = Job::new(settings);
        job.set_part("perturbed shaft", revolve(&section, 96, &Frame::WORLD));
        let plan = job.plan().unwrap().clone();
        assert!(
            plan.operations
                .iter()
                .any(|o| o.kind == OperationKind::BackTurning),
            "eps {eps}: {:?}",
            plan.warnings
        );
        assert!(
            plan.warnings
                .iter()
                .all(|w| w.severity < intuicam_cam::Severity::Incomplete),
            "eps {eps}: {:?}",
            plan.warnings
        );
    }
}
