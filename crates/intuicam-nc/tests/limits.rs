//! Machine-limit and LinuxCNC configuration verification tests.
//!
//! References:
//! * LinuxCNC Configuration documentation ("INI Configuration", `[TRAJ] LINEAR_UNITS`,
//!   `[AXIS_X]`/`[AXIS_Z]` `MIN_LIMIT`/`MAX_LIMIT`, `[EMCIO] TOOL_CHANGE_POSITION`) and
//!   "Tool Table Format" (`T`, `P`, `X`, `Z`, `D`, `Q`).
//! * ISO 31-1 / NIST SP 811: `1 in = 25.4 mm` exact.
//! * Closed form for circular arc bounding boxes: endpoints plus cardinal angles
//!   `0, π/2, π, 3π/2` within the swept angular range.
//! * Closed form for the feasible `G54` work-zero interval across multiple tools:
//!   `⋂_i [MIN_LIMIT - (p_min,i + o_i), MAX_LIMIT - (p_max,i + o_i)]`.
//! * DIN 6350 / ISO 3442: chuck maximum rotational speed caps spindle speed.

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::samples::collar_shaft_mesh;
use intuicam_cam::{plan, PlanRequest};
use intuicam_geom::lathe::Zr;
use intuicam_nc::{check_limits, read, Dialect, MachineSetup, ToolOffset};
use intuicam_post::{post, Dialect as PostDialect, PostOptions};
use intuicam_tooling::{
    builtin_material, parse_tool_table, AxisLimits, LinuxCncIni, MachineProfile, Quality,
    ToolLibrary, Travel,
};

/// A LinuxCNC inch-mode lathe INI matching the structure and limits of
/// `configs/sim/axis/lathe.ini` (`X ∈ [-1, 10] in`, `Z ∈ [-18, 2] in`,
/// `TOOL_CHANGE_POSITION = 2 0 1`).
const SIM_LATHE_INI: &str = r#"
[EMC]
MACHINE = LinuxCNC-Sim-Lathe

[DISPLAY]
LATHE = 1

[TRAJ]
COORDINATES = X Z
LINEAR_UNITS = inch
MAX_LINEAR_VELOCITY = 2.0

[EMCIO]
TOOL_TABLE = lathe.tbl
TOOL_CHANGE_POSITION = 2.0 0.0 1.0

[SPINDLE_0]
MAX_FORWARD_VELOCITY = 3000

[AXIS_X]
MIN_LIMIT = -1.0
MAX_LIMIT = 10.0
MAX_VELOCITY = 1.5

[AXIS_Z]
MIN_LIMIT = -18.0
MAX_LIMIT = 2.0
MAX_VELOCITY = 1.5
"#;

const SIM_LATHE_TBL: &str = r#"
T1 P1 X0.5 Z-1.0 D0.03125 Q2 ; OD rough
T2 P2 X0.4 Z-1.1 D0.015625 Q2 ; OD finish
T3 P3 X0.3 Z-1.2 D0.008 Q2 ; OD groove
T5 P5 X0.2 Z-1.0 D0.004 Q2 ; Parting
T7 P7 X-0.1 Z-1.5 D0.008 Q3 ; Boring
T10 P10 X0.0 Z-2.0 D0.0 Q9 ; Drill
"#;

#[test]
fn collar_shaft_passes_and_fails_soft_limits_from_linuxcnc_ini() {
    let ini = LinuxCncIni::parse(SIM_LATHE_INI).unwrap();
    let unit_mm = ini.linear_unit_mm().unwrap();
    let machine = ini.to_machine_profile("sim-lathe", None).unwrap();
    let tbl = parse_tool_table(SIM_LATHE_TBL, unit_mm).unwrap();
    let offsets: Vec<ToolOffset> = tbl.iter().map(ToolOffset::from).collect();

    // Plan and post the collar shaft for this imported LinuxCNC machine.
    let mesh = collar_shaft_mesh();
    let analysis = analyze(&mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
    let material = builtin_material("c45").unwrap();
    let tools = ToolLibrary::default_lathe();
    let p = plan(&PlanRequest {
        profile: &analysis.profile,
        features: &analysis.features,
        stock: &analysis.stock,
        material: &material,
        machine: &machine,
        tools: &tools,
        quality: Quality::default(),
        threads: &[],
        fits: &[],
    })
    .unwrap();
    let posted = post(&p, &machine, PostDialect::LinuxCnc, &PostOptions::default());
    let nc = read(&posted.text, Dialect::LinuxCnc).unwrap();

    // Without a G54, the feasible work-zero window must be non-empty and clean.
    let report = check_limits(&nc, &machine, None);
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    let fx = report.feasible_x_zero.expect("feasible X window");
    let fz = report.feasible_z_zero.expect("feasible Z window");
    assert!(fx.stroke() > 0.0 && fz.stroke() > 0.0);

    // Place G54 in the middle of the feasible window (taking tool offsets into account).
    let with_offsets = check_limits(
        &nc,
        &machine,
        Some(&MachineSetup {
            work_zero: Zr::new(-100.0, 20.0),
            tool_offsets: offsets.clone(),
        }),
    );
    assert!(
        with_offsets.findings.is_empty(),
        "{:?}",
        with_offsets.findings
    );

    // Push G54 Z so far negative that the deepest cut crosses Z MIN_LIMIT (-457.2 mm).
    let bad_z = check_limits(
        &nc,
        &machine,
        Some(&MachineSetup {
            work_zero: Zr::new(-440.0, 20.0),
            tool_offsets: offsets.clone(),
        }),
    );
    assert!(
        bad_z
            .findings
            .iter()
            .any(|f| f.is_critical() && f.contains("machine Z=") && f.contains("below soft limit")),
        "{:?}",
        bad_z.findings
    );

    // Push G54 X so far positive that the retract crosses X MAX_LIMIT (+254.0 mm).
    let bad_x = check_limits(
        &nc,
        &machine,
        Some(&MachineSetup {
            work_zero: Zr::new(-100.0, 240.0),
            tool_offsets: offsets,
        }),
    );
    assert!(
        bad_x
            .findings
            .iter()
            .any(|f| f.is_critical() && f.contains("machine X=") && f.contains("above soft limit")),
        "{:?}",
        bad_x.findings
    );
}

#[test]
fn arc_cardinal_bulge_past_soft_limit_is_caught() {
    // Reference: closed form. A CCW (G3) semicircle from (Z0, X20 diam -> r10) to
    // (Z0, X60 diam -> r30) about (Z0, r20) (I10 K0) has radius 10 and bulges out
    // to Z = +10.0 mm, even though both endpoints sit at Z = 0.0 mm.
    let gcode = "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z0.0
G3 X60.0 Z0.0 I10.0 K0.0 F0.1
M5
M2
";
    let nc = read(gcode, Dialect::LinuxCnc).unwrap();
    let mut machine = MachineProfile::bench_linuxcnc();
    machine.travel = Some(Travel::from_limits(
        AxisLimits::new(-10.0, 50.0),
        AxisLimits::new(-100.0, 5.0),
    ));

    let report = check_limits(
        &nc,
        &machine,
        Some(&MachineSetup {
            work_zero: Zr::new(0.0, 0.0),
            tool_offsets: vec![],
        }),
    );
    assert_eq!(report.tool_envelopes.len(), 1);
    assert!((report.tool_envelopes[0].z_max - 10.0).abs() < 1e-9);
    assert!(
        report.findings.iter().any(|f| f.is_critical()
            && f.contains("machine Z=10.000 mm")
            && f.contains("above soft limit 5.000 mm")),
        "{:?}",
        report.findings
    );
}

#[test]
fn infeasible_multi_tool_g54_window_is_critical() {
    // Reference: closed form. Tool 1 (oz = 0) moves in Z ∈ [-50, 10] (span 60 mm);
    // Tool 2 (oz = +80) also moves in Z ∈ [-50, 10] (span 60 mm).
    // Combined Z_mach = z_g54 + [-50, 90] requires 140 mm of stroke, which cannot fit
    // in Z ∈ [-100, 0] (100 mm stroke) for ANY G54 Z, even though each tool fits alone.
    let gcode = "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S1000 M3
G0 X20.0 Z10.0
G1 Z-50.0 F0.2
T2 M6 G43
G0 X20.0 Z10.0
G1 Z-50.0 F0.2
M5
M2
";
    let nc = read(gcode, Dialect::LinuxCnc).unwrap();
    let mut machine = MachineProfile::bench_linuxcnc();
    machine.travel = Some(Travel::from_limits(
        AxisLimits::new(-10.0, 100.0),
        AxisLimits::new(-100.0, 0.0),
    ));
    let setup = MachineSetup {
        work_zero: Zr::new(-20.0, 0.0),
        tool_offsets: vec![
            ToolOffset {
                tool: 1,
                x: 0.0,
                z: 0.0,
            },
            ToolOffset {
                tool: 2,
                x: 0.0,
                z: 80.0,
            },
        ],
    };
    let report = check_limits(&nc, &machine, Some(&setup));
    assert!(report.feasible_z_zero.is_none());
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.is_critical() && f.contains("no G54 Z work-zero")),
        "{:?}",
        report.findings
    );
}

#[test]
fn chuck_max_rpm_and_tool_change_position_are_checked() {
    // Reference: DIN 6350 / ISO 3442 chuck speed rating; LinuxCNC `[EMCIO] TOOL_CHANGE_POSITION`.
    let gcode = "\
G21 G18 G90 G7 G95
T1 M6 G43
G97 S2500 M3
G0 X20.0 Z5.0
G1 Z-10.0 F0.1
M5
M2
";
    let nc = read(gcode, Dialect::LinuxCnc).unwrap();
    let mut machine = MachineProfile::generic_fanuc();
    machine.max_rpm = 4000.0;
    machine.chuck_max_rpm = Some(2000.0);
    machine.travel = Some(Travel::from_limits(
        AxisLimits::new(-10.0, 100.0),
        AxisLimits::new(-200.0, 20.0),
    ));
    machine.tool_change_position = Some(Zr::new(35.0, 100.0)); // Z=35 > MAX_LIMIT 20

    let report = check_limits(&nc, &machine, None);
    assert!(
        report.findings.iter().any(|f| f.is_critical()
            && f.contains("chuck's maximum speed")
            && f.contains("2000 rpm")),
        "{:?}",
        report.findings
    );
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.is_critical() && f.contains("tool-change position Z=35.000 mm")),
        "{:?}",
        report.findings
    );
}

#[test]
fn nc_program_3d_turret_index_and_clearance_checks() {
    use intuicam_geom::{mesh::cylinder, DVec3};
    use intuicam_nc::check_program_3d_clearance;
    use intuicam_tooling::MachineAssembly;

    let mut haas = MachineAssembly::from_profile(&MachineProfile::haas_desktop_lathe(), 8.0, None);
    // Station 1 OD turning tool (at 0 rad), Station 2 long boring bar (at PI rad).
    haas.add_station_tool_box(
        1,
        0.0,
        DVec3::new(-haas.turret_pivot_local.x, -4.0, -4.0),
        DVec3::new(-49.8, 4.0, 4.0),
    );
    haas.add_station_tool_box(
        2,
        std::f64::consts::PI,
        DVec3::new(-95.0, -3.0, -3.0),
        DVec3::new(-49.8, 3.0, 3.0),
    );

    let workpiece = cylinder(0.0, 40.0, 10.0, 32);
    let setup = MachineSetup {
        work_zero: Zr::new(0.0, 0.0),
        tool_offsets: vec![],
    };

    // 1. Unsafe index: T1 cuts down to X30 (r = 15 mm) and switches to T2 without retracting X.
    // Pivot X = 15 + 65 = 80 mm -> swinging 95 mm bar sweeps to X = -15 mm < workpiece R = 10 mm!
    let unsafe_gcode = "\
G21 G18 G90 G7 G95
T1 M6
G97 S1200 M3
G0 X30.0 Z25.0
G1 Z10.0 F0.1
T2 M6
G0 X110.0 Z25.0
M5
M2
";
    let unsafe_nc = read(unsafe_gcode, Dialect::LinuxCnc).unwrap();
    let unsafe_findings =
        check_program_3d_clearance(&unsafe_nc, &haas, &setup, Some(&workpiece), 2.0, 36);
    assert!(
        unsafe_findings
            .iter()
            .any(|f| f.is_critical() && f.contains("unsafe turret index T1 -> T2")),
        "{unsafe_findings:?}"
    );

    // 2. Safe retract before index: retracts to X110 (r = 55 mm -> pivot 120 mm, min gap 15 mm).
    let safe_gcode = "\
G21 G18 G90 G7 G95
T1 M6
G97 S1200 M3
G0 X110.0 Z25.0
G0 X30.0 Z25.0
G1 Z10.0 F0.1
G0 X110.0 Z25.0
T2 M6
G0 X110.0 Z25.0
M5
M2
";
    let safe_nc = read(safe_gcode, Dialect::LinuxCnc).unwrap();
    let safe_findings =
        check_program_3d_clearance(&safe_nc, &haas, &setup, Some(&workpiece), 2.0, 36);
    assert!(safe_findings.is_empty(), "{safe_findings:?}");

    // 3. Rapid move straight into the 3-jaw chuck jaws (Z = -2.0, X = 24.0 diam / r = 12.0 mm).
    let jaw_crash_gcode = "\
G21 G18 G90 G7 G95
T1 M6
G0 X24.0 Z-2.0
M2
";
    let jaw_nc = read(jaw_crash_gcode, Dialect::LinuxCnc).unwrap();
    let jaw_findings =
        check_program_3d_clearance(&jaw_nc, &haas, &setup, Some(&workpiece), 1.0, 24);
    assert!(
        jaw_findings
            .iter()
            .any(|f| f.is_critical() && f.contains("chuck jaw")),
        "{jaw_findings:?}"
    );
}
