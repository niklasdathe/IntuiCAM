//! Threading passes compared with LinuxCNC's G76 cycle.
//!
//! Reference: the canonical machine commands LinuxCNC's interpreter produces for three
//! G76 cycles (`tests/reference/linuxcnc/g76_*.ngc` and `.canon`, see `SOURCE.md`): an
//! external M20×2.5 at constant chip area with a 29.5° compound angle and a spring pass,
//! an internal M24×1.5 with depth degression 1.5 and two spring passes, and an external
//! M10×1.5 at constant depth with radial infeed. Our [`ThreadCycle`] built from the same
//! words must move exactly as LinuxCNC does: every traverse and every synchronised feed,
//! in order, to the 0.1 µm the canon is printed to.

use intuicam_cam::{MoveKind, ThreadCycle};
use intuicam_geom::lathe::Zr;

/// LinuxCNC's motion: (synchronised feed?, position), from the start position on.
fn canon(text: &str) -> Vec<(bool, Zr)> {
    let mut out: Vec<(bool, Zr)> = Vec::new();
    let mut synced = false;
    for line in text.lines() {
        if line.starts_with("START_SPEED_FEED_SYNC") {
            synced = true;
        } else if line.starts_with("STOP_SPEED_FEED_SYNCH") {
            synced = false;
        }
        let feed = line.starts_with("STRAIGHT_FEED");
        if !(feed || line.starts_with("STRAIGHT_TRAVERSE")) {
            continue;
        }
        let a: Vec<f64> = line
            .split('(')
            .nth(1)
            .unwrap()
            .trim_end_matches(')')
            .split(',')
            .map(|v| v.trim().parse().unwrap())
            .collect();
        assert!(!feed || synced, "a feed outside synchronisation: {line}");
        let p = Zr::new(a[2], a[0]);
        // moves that go nowhere (the cycle ends with one) are no motion
        if out.last().is_some_and(|(_, q)| q.distance(p) < 1e-9) {
            continue;
        }
        out.push((feed, p));
    }
    out
}

fn ours(c: &ThreadCycle) -> Vec<(bool, Zr)> {
    let p = c.path();
    std::iter::once((false, p.start))
        .chain(p.moves.iter().map(|m| (m.kind.cuts(), m.to)))
        .collect()
}

fn assert_same_motion(c: &ThreadCycle, reference: &str) {
    let want = canon(reference);
    let got = ours(c);
    for (i, ((f1, p1), (f2, p2))) in got.iter().zip(&want).enumerate() {
        assert_eq!(f1, f2, "move {i}: cut vs traverse");
        assert!(
            (p1.z - p2.z).abs() <= 6e-5 && (p1.r - p2.r).abs() <= 6e-5,
            "move {i}: ours {p1:?}, LinuxCNC {p2:?}"
        );
    }
    assert_eq!(got.len(), want.len(), "number of moves");
    // every cut is a synchronised move at the pitch
    for m in &c.path().moves {
        if let MoveKind::Thread { lead } = m.kind {
            assert_eq!(lead, c.pitch);
        } else {
            assert!(!m.kind.cuts());
        }
    }
}

/// A cycle from the G76 words of a reference program (diameter mode: I, J, K on the
/// diameter) and the position before it.
fn from_g76(x0: f64, z0: f64, words: [(char, f64); 8]) -> ThreadCycle {
    let w = |c: char| words.iter().find(|(k, _)| *k == c).unwrap().1;
    let drive_r = x0 / 2.0;
    let c = ThreadCycle {
        pitch: w('P'),
        z_start: z0,
        z_end: w('Z'),
        drive_r,
        crest_r: drive_r + w('I') / 2.0,
        depth: w('K') / 2.0,
        first_depth: w('J') / 2.0,
        degression: w('R'),
        compound_deg: w('Q'),
        spring_passes: w('H') as u32,
    };
    // and the cycle writes the same words back
    for ((a, x), (b, y)) in c.g76_words().iter().zip(words) {
        assert_eq!(*a, b);
        assert!((x - y).abs() < 1e-12, "{a}: {x} vs {y}");
    }
    c
}

#[test]
fn external_constant_area_with_compound_angle() {
    let c = from_g76(
        21.958,
        7.5,
        [
            ('P', 2.5),
            ('Z', -26.0),
            ('I', -2.0),
            ('J', 0.97),
            ('K', 3.0672),
            ('R', 2.0),
            ('Q', 29.5),
            ('H', 1.0),
        ],
    );
    assert_same_motion(
        &c,
        include_str!("../../../tests/reference/linuxcnc/g76_external_m20.canon"),
    );
}

#[test]
fn internal_with_degression_and_spring_passes() {
    let c = from_g76(
        20.3762,
        4.5,
        [
            ('P', 1.5),
            ('Z', -20.0),
            ('I', 2.0),
            ('J', 0.574),
            ('K', 1.6238),
            ('R', 1.5),
            ('Q', 29.5),
            ('H', 2.0),
        ],
    );
    assert_same_motion(
        &c,
        include_str!("../../../tests/reference/linuxcnc/g76_internal_m24.canon"),
    );
}

#[test]
fn external_constant_depth_radial_infeed() {
    let c = from_g76(
        11.968,
        4.5,
        [
            ('P', 1.5),
            ('Z', -15.0),
            ('I', -2.0),
            ('J', 0.3),
            ('K', 1.8402),
            ('R', 1.0),
            ('Q', 0.0),
            ('H', 0.0),
        ],
    );
    assert_same_motion(
        &c,
        include_str!("../../../tests/reference/linuxcnc/g76_external_m10_radial.canon"),
    );
}

mod planned {
    //! Threads planned on the collar shaft (Ø20 × 20 behind a 1 mm chamfer, then a 3 mm
    //! groove to Ø17). References: ISO 965-1 (crest at d + es), DIN 13-1 (depth h3),
    //! the simulation (no gouge outside the thread's own groove) and t = L/(P·n).

    use intuicam_analysis::{analyze, AnalysisOptions};
    use intuicam_cam::samples::collar_shaft_mesh;
    use intuicam_cam::{plan, MoveKind, OperationKind, Plan, PlanRequest, ThreadRequest};
    use intuicam_geom::lathe::Zr;
    use intuicam_tooling::{builtin_material, MachineProfile, MetricThread, Quality, ToolLibrary};

    /// The plan's findings apart from the clamping force: the generic chuck holds these parts
    /// but gives less than VDI 3106 asks for with its safety factors (#443).
    fn findings(p: &Plan) -> Vec<intuicam_cam::Finding> {
        p.warnings
            .iter()
            .filter(|w| w.is_critical() || !w.contains("workholding: VDI 3106 asks for"))
            .cloned()
            .collect()
    }

    fn planned(threads: &[ThreadRequest]) -> Plan {
        planned_on(&collar_shaft_mesh(), threads)
    }

    fn planned_on(mesh: &intuicam_geom::mesh::TriMesh, threads: &[ThreadRequest]) -> Plan {
        let machine = MachineProfile::generic_fanuc();
        let a = analyze(mesh, &machine.chuck, &AnalysisOptions::default()).unwrap();
        // shown when a test fails: what the planner was given and what it said
        for f in &a.features {
            eprintln!(
                "{:?} {:?} Ø{:.9}..Ø{:.9} z {:.9}..{:.9} depth {:.9}",
                f.kind, f.side, f.d_front, f.d_back, f.z_front, f.z_back, f.depth
            );
        }
        let p = plan(&PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &ToolLibrary::default_lathe(),
            quality: Quality::default(),
            threads,
            fits: &[],
        })
        .unwrap();
        eprintln!("warnings: {:?}", p.warnings);
        p
    }

    fn thread(s: &str) -> ThreadRequest {
        ThreadRequest {
            thread: MetricThread::parse(s, false).unwrap(),
            length: None,
        }
    }

    #[test]
    fn fine_thread_runs_into_the_groove() {
        let p = planned(&[thread("M20x1.5-6g")]);
        let kinds: Vec<_> = p.operations.iter().map(|o| o.kind).collect();
        let k = kinds
            .iter()
            .position(|k| *k == OperationKind::Threading)
            .expect("a threading operation");
        assert_eq!(kinds[k - 1], OperationKind::Grooving, "{kinds:?}");
        assert_eq!(kinds[k + 1], OperationKind::PartingOff, "{kinds:?}");
        assert!(findings(&p).is_empty(), "{:?}", p.warnings);
        assert!(p.verification.gouge_area < 1e-4, "{:?}", p.verification);
        assert!(
            p.verification.rapid_collision_area < 1e-6,
            "{:?}",
            p.verification
        );

        let op = &p.operations[k];
        let c = op.thread.unwrap();
        let rn = op.nose_radius;
        // ISO 965-1 for P 1.5: es = −32 µm and Td = 236 µm, so the middle of the crest's zone
        // is Ø19.850; DIN 13-1: h3 = 0.9201, of which the crest takes Td/4 and to which the
        // middle of the pitch diameter's zone (Td2 = 140 µm) adds Td2/4
        assert!((2.0 * (c.crest_r - rn) - 19.850).abs() < 1e-9);
        let h3 = 17.0 / 24.0 * 3f64.sqrt() / 2.0 * 1.5;
        assert!((c.depth - (h3 - 0.236 / 4.0 + 0.140 / 4.0)).abs() < 1e-9);
        // from 3 pitches in front of the chamfer to the middle of the undercut
        assert!((c.z_start - 4.5).abs() < 1e-9 && (c.z_end + 22.5).abs() < 1e-9);
        // the finishing pass turns the crest to Ø19.850, not the modelled Ø20
        let fin = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishTurning)
            .unwrap();
        // radius (to the profile) of the long finishing cut that spans [z1, z0]
        let turned = |z0: f64, z1: f64| {
            fin.path
                .segments()
                .find(|(a, m)| a.z >= z0 && m.to.z <= z1 && (a.r - m.to.r).abs() < 1e-12)
                .map(|(a, _)| a.r - fin.nose_radius)
                .unwrap()
        };
        let (crest, plain) = (turned(-2.0, -20.0), turned(-24.1, -29.0));
        // the plain Ø20 behind the groove stays nominal; the thread's crest is lower
        // (to the tessellation noise of the revolved mesh, well below 1 µm)
        assert!((plain - 10.0).abs() < 1e-3, "{plain}");
        assert!((plain - crest - 0.075).abs() < 1e-6, "{crest} vs {plain}");
        // time: each synchronised pass of length L takes L/(P·n) minutes
        let n = match op.spindle {
            intuicam_cam::Spindle::Fixed { rpm } => rpm,
            _ => panic!("threading needs a fixed speed"),
        };
        let cutting: f64 = op
            .path
            .segments()
            .filter(|(_, m)| matches!(m.kind, MoveKind::Thread { .. }))
            .map(|(a, m)| a.distance(m.to) / (1.5 * n) * 60.0)
            .sum();
        let passes = c.depths().len() as f64;
        assert!(cutting > passes * (27.0 - 0.6) / (1.5 * n) * 60.0);
        assert!(op.time_s > cutting);
    }

    #[test]
    fn coarse_thread_stops_short_of_the_shoulder() {
        // M20 coarse (P 2.5): its root Ø16.891 is below the Ø17 groove, so no undercut
        let p = planned(&[thread("M20")]);
        let op = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::Threading)
            .expect("a threading operation");
        let c = op.thread.unwrap();
        let flank = (c.depth + 0.05) * 30f64.to_radians().tan() + 0.05;
        assert!((c.z_end - (-21.0 + flank + 0.5)).abs() < 1e-9);
        assert!(
            p.warnings.iter().any(|w| w.contains("no thread undercut")),
            "{:?}",
            p.warnings
        );
        assert!(p.verification.gouge_area < 1e-4, "{:?}", p.verification);
    }

    #[test]
    fn threads_that_do_not_fit_are_reported() {
        let p = planned(&[thread("M24")]);
        assert!(p
            .operations
            .iter()
            .all(|o| o.kind != OperationKind::Threading));
        assert!(
            p.warnings.iter().any(|w| w.contains("no Ø24.000 cylinder")),
            "{:?}",
            p.warnings
        );
        // M12 inside: its minor diameter D1, 10.106 to 10.441 (DIN 13, 6H), is below the Ø12
        // the internal threading bar needs
        let p = planned(&[ThreadRequest {
            thread: MetricThread::parse("M12-6H", true).unwrap(),
            length: None,
        }]);
        assert!(
            p.warnings
                .iter()
                .any(|w| w
                    .contains("no internal 60° threading tool for pitch 1.75 that enters Ø10.273")),
            "{:?}",
            p.warnings
        );
        // and a bore no thread fits
        let p = planned(&[thread("M10-6H")]);
        assert!(
            p.warnings.iter().any(|w| w.contains("no Ø8.376 bore")),
            "{:?}",
            p.warnings
        );
    }

    // Reference: DIN 76-1 as quoted in the makers' tables, undercut of M20x2: floor d − 3.0
    // (Ø17), which is the collar shaft's groove (values from memory, unverified). Its Ø12 bore
    // is the tap drill of M14 too, but of whole millimetres and without a groove.
    #[test]
    fn a_run_out_groove_behind_a_nominal_size_is_probably_a_thread() {
        let machine = MachineProfile::generic_fanuc();
        let a = analyze(
            &collar_shaft_mesh(),
            &machine.chuck,
            &AnalysisOptions::default(),
        )
        .unwrap();
        let got: Vec<String> = intuicam_cam::thread::likely(&a.features)
            .iter()
            .map(|(t, _, _)| t.to_string())
            .collect();
        assert_eq!(got, ["M20x2-6g"]);
    }

    #[test]
    fn suggestions_are_the_iso_261_threads_of_each_cylinder() {
        // ISO 261: Ø20 coarse 2.5, fine 2 / 1.5 / 1; Ø30 coarse 3.5, fine 3 / 2 / 1.5 / 1;
        // M12 coarse 1.75, fine 1.5 / 1.25 / 1; M14 coarse 2
        let machine = MachineProfile::generic_fanuc();
        let a = analyze(
            &collar_shaft_mesh(),
            &machine.chuck,
            &AnalysisOptions::default(),
        )
        .unwrap();
        let got: Vec<(String, bool)> = intuicam_cam::thread::suggest(&a.features)
            .iter()
            .map(|(t, p)| (t.designation(), p.undercut.is_some()))
            .collect();
        // the Ø17 groove is an undercut where the root d3 + es − Td2/2 (DIN 13-1, ISO 965-1)
        // is not below it: M20x2 17.428, M20x1.5 18.058, M20x1 18.687; M20 16.806 is
        let want: Vec<(String, bool)> = [
            ("M20", false),
            ("M20x2", true),
            ("M20x1.5", true),
            ("M20x1", true),
            ("M30", false),
            ("M30x3", false),
            ("M30x2", false),
            ("M30x1.5", false),
            ("M30x1", false),
            // the Ø12 bore: M12 drawn at its major diameter (a cosmetic thread), and M14,
            // whose tap drill D − P = 12 it is (minor D1 = 11.835 … D1 + P/4 = 12.335)
            ("M12-6H", false),
            ("M14-6H", false),
            ("M12x1.5-6H", false),
            ("M12x1.25-6H", false),
            ("M12x1-6H", false),
        ]
        .iter()
        .map(|(d, u)| {
            let d = if d.contains('-') {
                d.to_string()
            } else {
                format!("{d}-6g")
            };
            (d, *u)
        })
        .collect();
        assert_eq!(got, want);
    }

    /// The radius (to the surface) of the finish-boring cut along the tapped bore.
    fn bored(p: &Plan) -> f64 {
        let op = p
            .operations
            .iter()
            .find(|o| o.kind == OperationKind::FinishBoring)
            .expect("finish boring");
        op.path
            .segments()
            .find(|(a, m)| a.z >= -2.0 && m.to.z <= -15.0 && (a.r - m.to.r).abs() < 1e-12)
            .map(|(a, _)| a.r + op.nose_radius)
            .expect("a cut along the bore")
    }

    #[test]
    fn internal_thread_runs_into_its_undercut() {
        let mesh = intuicam_cam::samples::threaded_sleeve_mesh();
        let p = planned_on(&mesh, &[thread("M24x1.5-6H")]);
        let kinds: Vec<_> = p.operations.iter().map(|o| o.kind).collect();
        let k = kinds
            .iter()
            .position(|k| *k == OperationKind::Threading)
            .expect("a threading operation");
        assert_eq!(kinds[k - 1], OperationKind::Grooving, "{kinds:?}");
        assert_eq!(kinds[k + 1], OperationKind::PartingOff, "{kinds:?}");
        assert!(findings(&p).is_empty(), "{:?}", p.warnings);
        assert!(p.verification.gouge_area < 1e-4, "{:?}", p.verification);
        assert!(
            p.verification.rapid_collision_area < 1e-6,
            "{:?}",
            p.verification
        );
        let op = &p.operations[k];
        assert!(op.internal);
        let c = op.thread.unwrap();
        let h = 3f64.sqrt() / 2.0 * 1.5;
        // ISO 68-1: the crests at D1 = D − (5/4)H = 22.376 (6H: EI = 0), cut (5/8)H deep
        // outwards to D, the nose inside the cut; ISO 965-1: to the middle of TD1 = 300 µm
        // and of TD2 = 200 µm
        let d1 = 24.0 - 1.25 * h + 0.150;
        assert!((2.0 * (c.crest_r + op.nose_radius) - d1).abs() < 1e-9);
        assert!((c.depth - (5.0 / 8.0 * h - 0.300 / 4.0 + 0.200 / 4.0)).abs() < 1e-9);
        assert!(c.root_r() > c.crest_r && c.drive_r < c.crest_r);
        // the full thread reaches the end of the bore (z −16), the run-out stays in the
        // undercut (z −16 … −19)
        assert!(c.z_end <= -16.0 && c.z_end > -19.0, "{}", c.z_end);
        // the bore is finished to D1 (to the tessellation's noise)
        assert!((bored(&p) - d1 / 2.0).abs() < 1e-3, "{}", bored(&p));
    }

    #[test]
    fn a_6g_nut_is_bored_ei_larger() {
        // ISO 965-1 Table 1: EI = +32 µm for G at P 1.5, on every diameter
        let mesh = intuicam_cam::samples::threaded_sleeve_mesh();
        let h6 = planned_on(&mesh, &[thread("M24x1.5-6H")]);
        let g6 = planned_on(&mesh, &[thread("M24x1.5-6G")]);
        assert!(findings(&g6).is_empty(), "{:?}", g6.warnings);
        assert!(((bored(&g6) - bored(&h6)) - 0.016).abs() < 1e-6);
        let c = |p: &Plan| {
            p.operations
                .iter()
                .find_map(|o| o.thread)
                .expect("a threading cycle")
        };
        assert!(((c(&g6).root_r() - c(&h6).root_r()) - 0.016).abs() < 1e-9);
    }

    // Reference: ISO 68-1 / ISO 965-1 (M24x1.5-6H minor diameter D1 = D - (5/4)H = 22.376 mm).
    // When no drill opens the bore (either no suitable drill exists in the crib, drilling is
    // disabled, or a short drill stops before the thread's full depth), internal threading must
    // be skipped cleanly with Finding::incomplete("...not cut: its bore is not machined") and
    // zero rapid-into-material collisions (#388). On pre-bored EN 10305 tube stock matching the
    // Ø16 through bore, the boring bar and threading tool enter without drills and thread cleanly.
    #[test]
    fn internal_thread_in_unmachined_bore_is_skipped_without_rapid_collision() {
        let d1 = 24.0 - 1.25 * 3f64.sqrt() / 2.0 * 1.5;
        let bore_r = d1 / 2.0;
        let plain_sleeve_pts = [
            (0.0, bore_r),
            (0.0, 20.0),
            (-30.0, 20.0),
            (-30.0, 0.0),
            (-20.0, 0.0),
            (-20.0, bore_r),
        ];
        let mut s: Vec<Zr> = plain_sleeve_pts
            .iter()
            .map(|&(z, r)| Zr::new(z, r))
            .collect();
        let area: f64 = s
            .iter()
            .zip(s.iter().cycle().skip(1))
            .map(|(a, b)| a.z * b.r - b.z * a.r)
            .sum();
        if area < 0.0 {
            s.reverse();
        }
        let plain_mesh = intuicam_geom::mesh::revolve(
            &s,
            128,
            &intuicam_geom::Frame::from_z(
                intuicam_geom::DVec3::ZERO,
                intuicam_geom::DVec3::Z,
                intuicam_geom::DVec3::X,
            ),
        );
        let reqs = [ThreadRequest {
            thread: MetricThread::parse("M24x1.5-6H", true).unwrap(),
            length: None,
        }];
        let machine = MachineProfile::generic_fanuc();
        let a = intuicam_analysis::analyze(
            &plain_mesh,
            &machine.chuck,
            &intuicam_analysis::AnalysisOptions::default(),
        )
        .unwrap();
        let mat = builtin_material("c45").unwrap();

        // 1. No drills in the crib -> bore_unmade = true -> skip internal threading.
        let mut no_drills = ToolLibrary::default_lathe();
        no_drills
            .tools
            .retain(|t| !matches!(t.kind, intuicam_tooling::ToolKind::Drill { .. }));
        let p_no_drill = plan(&PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &mat,
            machine: &machine,
            tools: &no_drills,
            quality: Quality::default(),
            threads: &reqs,
            fits: &[],
        })
        .unwrap();
        assert!(
            p_no_drill
                .operations
                .iter()
                .all(|o| o.kind != OperationKind::Threading),
            "unexpected threading op when bore unmade: {:?}",
            p_no_drill
                .operations
                .iter()
                .map(|o| o.kind)
                .collect::<Vec<_>>()
        );
        assert!(
            p_no_drill.warnings.iter().any(|f| {
                f.severity == intuicam_cam::Severity::Incomplete
                    && f.message.contains("not cut: its bore is not machined")
            }),
            "{:?}",
            p_no_drill.warnings
        );
        assert!(
            p_no_drill.warnings.iter().all(|f| !f.is_critical()),
            "{:?}",
            p_no_drill.warnings
        );
        assert!(
            p_no_drill.verification.rapid_collision_area < 1e-6,
            "{:?}",
            p_no_drill.verification
        );

        // 2. Drilling disabled via override -> remaining stock blocks internal thread corridor.
        let mut overrides = intuicam_cam::PlanOverrides::default();
        overrides.operations.push(intuicam_cam::OperationOverride {
            kind: OperationKind::Drilling,
            enabled: false,
            ..intuicam_cam::OperationOverride::default()
        });
        let p_disabled = intuicam_cam::plan_setup(
            &PlanRequest {
                profile: &a.profile,
                features: &a.features,
                stock: &a.stock,
                material: &mat,
                machine: &machine,
                tools: &ToolLibrary::default_lathe(),
                quality: Quality::default(),
                threads: &reqs,
                fits: &[],
            },
            &intuicam_cam::SetupPlanOptions {
                overrides,
                ..intuicam_cam::SetupPlanOptions::default()
            },
        )
        .unwrap();
        assert!(
            p_disabled
                .operations
                .iter()
                .all(|o| o.kind != OperationKind::Threading),
            "{:?}",
            p_disabled
                .operations
                .iter()
                .map(|o| o.kind)
                .collect::<Vec<_>>()
        );
        assert!(
            p_disabled.warnings.iter().any(|f| {
                f.severity == intuicam_cam::Severity::Incomplete
                    && f.message.contains("not cut: its bore is not machined")
            }),
            "{:?}",
            p_disabled.warnings
        );
        assert!(
            p_disabled.warnings.iter().all(|f| !f.is_critical()),
            "{:?}",
            p_disabled.warnings
        );
        assert!(
            p_disabled.verification.rapid_collision_area < 1e-6,
            "{:?}",
            p_disabled.verification
        );

        // 3. Only a short Ø18 drill in an ER20 collet holder that stops short -> bore_unmade
        //    is false, but remaining stock behind the drill limit blocks the thread corridor
        //    -> skipped safely by the geometric material check.
        let mut short_drill = no_drills.clone();
        short_drill.tools.push(intuicam_tooling::Tool {
            id: "stub-short-18".into(),
            name: "Short Ø18 stub drill (ER20)".into(),
            number: 9,
            kind: intuicam_tooling::ToolKind::Drill {
                material: intuicam_tooling::DrillMaterial::Hss,
                diameter: 18.0,
                point_angle_deg: 118.0,
                flute_length: 8.0,
                holder: Some(intuicam_tooling::DrillHolder::er_collet_turret(
                    intuicam_tooling::ErColletSize::Er20,
                )),
            },
        });
        let p_short = plan(&PlanRequest {
            profile: &a.profile,
            features: &a.features,
            stock: &a.stock,
            material: &mat,
            machine: &machine,
            tools: &short_drill,
            quality: Quality::default(),
            threads: &reqs,
            fits: &[],
        })
        .unwrap();
        assert!(
            p_short
                .operations
                .iter()
                .all(|o| o.kind != OperationKind::Threading),
            "{:?}",
            p_short
                .operations
                .iter()
                .map(|o| o.kind)
                .collect::<Vec<_>>()
        );
        assert!(
            p_short.warnings.iter().any(|f| {
                f.severity == intuicam_cam::Severity::Incomplete
                    && f.message.contains("not cut: its bore is not machined")
            }),
            "{:?}",
            p_short.warnings
        );
        assert!(
            p_short.verification.rapid_collision_area < 1e-6,
            "{:?}",
            p_short.verification
        );

        // 4. Tube stock already opened to Ø16 (no drills needed) -> still threads cleanly.
        let sleeve_mesh = intuicam_cam::samples::threaded_sleeve_mesh();
        let a_sleeve = intuicam_analysis::analyze(
            &sleeve_mesh,
            &machine.chuck,
            &intuicam_analysis::AnalysisOptions::default(),
        )
        .unwrap();
        let mut tube_stock = a_sleeve.stock.clone();
        tube_stock.form = intuicam_tooling::workholding::StockForm::Tube {
            inner_diameter: 16.0,
        };
        let p_tube = intuicam_cam::plan_setup(
            &PlanRequest {
                profile: &a_sleeve.profile,
                features: &a_sleeve.features,
                stock: &tube_stock,
                material: &mat,
                machine: &machine,
                tools: &no_drills,
                quality: Quality::default(),
                threads: &reqs,
                fits: &[],
            },
            &intuicam_cam::SetupPlanOptions {
                stock_form: tube_stock.form,
                ..intuicam_cam::SetupPlanOptions::default()
            },
        )
        .unwrap();
        assert!(
            p_tube
                .operations
                .iter()
                .any(|o| o.kind == OperationKind::Threading),
            "expected threading on pre-bored tube stock; warnings: {:?}",
            p_tube.warnings
        );
        assert!(
            p_tube.verification.rapid_collision_area < 1e-6,
            "{:?}",
            p_tube.verification
        );
    }
}
