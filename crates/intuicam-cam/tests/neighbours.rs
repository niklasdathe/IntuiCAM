//! The tools beside the cutting one on the Intui lathe's turret.

use geo::MultiPolygon;
use intuicam_cam::config::rect;
use intuicam_cam::neighbours::{gap, slide_part_at, StationedTool};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{
    DrillHolder, DrillHolderKind, ErNutType, MachineProfile, Tool, ToolKind, ToolLibrary,
};
use serde_json::Value;

const LIMIT: f64 = 60.0;

/// Reference: IntuiLATHE's `turret.reach` on the solid models of the same tools
/// (`tests/reference/turret/SOURCE.md`): 3D distances by manifold3d for the cuts of the
/// lathe's four acceptance jobs. The half-plane gap may exceed the solid one by 0.5 mm
/// (the tooth of a thread bar is not in its plan) and fall 4 mm below it, the safe side
/// (heads of tools and points of drills are full circles here; the most, 3.7, is the grooving
/// tool two stations from T4, over 30 mm from the chuck).
#[test]
fn gaps_match_the_solid_models() {
    let rows: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/reference/turret/neighbour_gaps.json"
    ))
    .unwrap();
    let lib = ToolLibrary::intui_standard();
    let m = MachineProfile::intui_lathe();
    let turret = m.turret_geometry.unwrap();
    let mut checked = 0;
    let (mut hi, mut lo) = (0.0_f64, 0.0_f64);
    for r in &rows {
        let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
        let tool = |k: &str| -> &Tool {
            let n = r[k].as_u64().unwrap();
            lib.tools.iter().find(|t| u64::from(t.number) == n).unwrap()
        };
        let (cutting, beside) = (tool("tool"), tool("neighbour"));
        let nose = cutting.nose_radius();
        let side = if cutting.is_internal() { -nose } else { nose };
        let at = if cutting.category().contains("drill") {
            Zr::new(f("z"), 0.0)
        } else {
            Zr::new(f("z") + nose + f("longer"), f("x") + side)
        };
        let steps = i64::from(lib.station_of(beside.number).unwrap())
            - i64::from(lib.station_of(cutting.number).unwrap());
        let slices = StationedTool::new(beside, &turret).unwrap().beside(
            &StationedTool::new(cutting, &turret).unwrap(),
            at,
            steps,
            8,
        );
        let jaws = if r["outer_jaws"].as_bool().unwrap() {
            62.0
        } else {
            50.0
        };
        let chuck = MultiPolygon(vec![
            rect(-74.5, -19.5, 0.0, 50.0),
            rect(-19.5, 0.0, 0.0, jaws),
        ]);
        let work = MultiPolygon(
            r["work"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| {
                    let v: Vec<f64> = w
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_f64().unwrap())
                        .collect();
                    rect(v[0], v[1], v[3], v[2])
                })
                .collect(),
        );
        for (name, body) in [("chuck", &chuck), ("work", &work)] {
            let Some(want) = r["gap_mm"][name].as_f64() else {
                continue;
            };
            let got = gap(&slices, body, LIMIT);
            println!(
                "{:42} T{} beside T{} {name:5} {got:6.2} solid {want:6.2}",
                r["cut"].as_str().unwrap(),
                beside.number,
                cutting.number
            );
            hi = hi.max(got - want);
            lo = lo.min(got - want);
            checked += 1;
        }
    }
    println!("{checked} gaps, {lo:.2} to {hi:.2} mm off");
    assert!(checked >= 40, "{checked}");
    assert!(hi <= 0.5, "{hi}");
    assert!(lo >= -4.0, "{lo}");
}

/// Reference: distances by manifold3d 4.0.0 between the exported meshes of the turret and its
/// slide and a round bar that reaches past the tool plane
/// (`tests/reference/turret/SOURCE.md`), every station at the work. The outlines hold
/// the part, slab by slab of at least 3 mm, so the half-plane gap may fall short by a slab
/// (safe side) and exceed the solid one only by the 0.1 mm they are drawn to and the chord
/// of the meshes, 0.1 mm.
#[test]
fn slide_parts_match_the_solid_models() {
    let rows: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/reference/turret/slide_gaps.json"
    ))
    .unwrap();
    let lib = ToolLibrary::intui_standard();
    let m = MachineProfile::intui_lathe();
    let turret = m.turret_geometry.unwrap();
    let t1 = lib.tools.iter().find(|t| t.number == 1).unwrap();
    let nose = t1.nose_radius();
    let active = StationedTool::new(t1, &turret).unwrap();
    let (mut hi, mut lo) = (0.0_f64, 0.0_f64);
    for r in &rows {
        let f = |k: &str| r[k].as_f64().unwrap();
        let part = m
            .slide_parts()
            .iter()
            .find(|p| p.part == r["part"].as_str().unwrap())
            .unwrap();
        // the tip, not the nose centre, stands at the station's circle and in the tool plane
        let at = Zr::new(nose, f("tip_x") + nose);
        let pocket = u32::try_from(r["station"].as_u64().unwrap()).unwrap();
        let slices = slide_part_at(part, &turret, &active, at, pocket, 8);
        let bar = MultiPolygon(vec![rect(-20.0, f("behind"), 0.0, f("bar_r"))]);
        let off = gap(&slices, &bar, LIMIT) - f("gap_mm");
        println!("{r} {off:+.2}");
        hi = hi.max(off);
        lo = lo.min(off);
    }
    println!("{} gaps, {lo:.2} to {hi:.2} mm off", rows.len());
    assert!(rows.len() >= 50);
    assert!(hi <= 0.2, "{hi}");
    assert!(lo >= -3.0, "{lo}");
}

/// The set with the drill chuck it had until IntuiLATHE's `tools.yaml` 0.2.1: a 34 mm nut, which
/// reaches the jaws beside a thread tool. Today's 28 mm one does not.
fn with_wide_drill_chuck() -> ToolLibrary {
    let mut lib = ToolLibrary::intui_standard();
    for t in &mut lib.tools {
        if let ToolKind::Drill {
            holder:
                Some(DrillHolder {
                    kind:
                        DrillHolderKind::ErColletChuck {
                            nut,
                            body_diameter,
                            body_length,
                            ..
                        },
                    ..
                }),
            ..
        } = &mut t.kind
        {
            (*nut, *body_diameter, *body_length) = (ErNutType::SlimA, 34.0, 16.4);
        }
    }
    lib
}

/// Beside a thread tool close to the jaws stands the drill that was changed in last, not
/// the one the program started with.
/// Reference: none outside; regression test of the bookkeeping. That the wide drill
/// chuck in station 6 reaches the jaws in this pose, and today's does not, is IntuiLATHE's
/// `turret.reach` on the solids.
#[test]
fn a_shared_station_holds_the_tool_changed_in_last() {
    use intuicam_analysis::{recognize_features, StockForm, StockSpec, TurnProfile};
    use intuicam_cam::neighbours::neighbour_findings;
    use intuicam_cam::stations::plan_stations;
    use intuicam_cam::{plan, PlanRequest, ThreadRequest};
    use intuicam_tooling::{builtin_material, MetricThread, Quality};

    let len = 12.0;
    let prof = TurnProfile {
        face_recesses: Vec::new(),
        outer: [
            (0.0, 0.0),
            (0.0, 1.0),
            (-4.0, 1.0),
            (-4.0, 3.0),
            (-9.0, 3.0),
            (-9.0, 8.0),
            (-len, 8.0),
            (-len, 0.0),
        ]
        .map(|(z, r)| Zr::new(z, r))
        .to_vec(),
        inner: vec![],
        length: len,
        max_radius: 8.0,
        through_bore: false,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: 18.0,
        length: len + 30.0,
        front_allowance: 1.0,
        chuck_face_z: -len - 6.0,
        parting_z: -len,
        fits_chuck: true,
        reason: String::new(),
    };
    let lib = with_wide_drill_chuck();
    let machine = MachineProfile::intui_lathe();
    let p = plan(&PlanRequest {
        profile: &prof,
        features: &recognize_features(&prof),
        stock: &stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[ThreadRequest {
            thread: MetricThread::parse("M2-6g", false).unwrap(),
            length: None,
        }],
    })
    .unwrap();
    // at the jaws' distance of the stock; the planner pulls the bar out (#686)
    let mut wp = p.workpiece.clone();
    wp.chuck_face = stock.chuck_face_z;
    wp.place_chuck_at(&machine.chuck, wp.stock_radius);
    let hits = |lib: &ToolLibrary, drills: &[u32]| {
        let mut ops = Vec::new();
        for &d in drills {
            let mut o = p.operations[0].clone();
            o.tool_number = d;
            ops.push(o);
        }
        ops.extend(p.operations.iter().cloned());
        let d = plan_stations(&ops, lib, &machine);
        neighbour_findings(&ops, lib, &machine, &wp, &d)
            .iter()
            .filter(|f| f.is_critical() && f.contains("in station 6 hits the chuck jaws"))
            .map(|f| f.message.clone())
            .collect::<Vec<_>>()
    };
    let one = |drills: &[u32], tool: &str| {
        let h = hits(&lib, drills);
        assert_eq!(h.len(), 1, "{drills:?}: {h:?}");
        assert!(h[0].contains(tool), "{drills:?}: {h:?}");
    };
    one(&[6], ": T6 ");
    one(&[6, 15], ": T15 ");
    one(&[6, 15, 6], ": T6 ");
    assert!(hits(&ToolLibrary::intui_standard(), &[6, 15]).is_empty());
}

/// A turning tool goes down to Ø16 at 30 mm behind the front of the bar, in one cut straight
/// in: the disc runs into a thick bar in front of the tool, not into a thin one, and not
/// when the tool has turned the bar down on its way.
/// Reference: manifold3d on the exported meshes (`tests/reference/turret/slide_gaps.json`,
/// station 3): the disc behind this tool is in contact with a Ø28 bar that reaches 30 mm
/// past the tool plane with the tip on the axis, and with a Ø40 one with the tip 4 mm above it.
#[test]
fn the_disc_hits_a_thick_bar_behind_a_deep_cut() {
    use intuicam_analysis::{recognize_features, StockForm, StockSpec, TurnProfile};
    use intuicam_cam::neighbours::neighbour_findings;
    use intuicam_cam::path::Toolpath;
    use intuicam_cam::stations::plan_stations;
    use intuicam_cam::{plan, PlanRequest};
    use intuicam_tooling::{builtin_material, Quality};

    let lib = ToolLibrary::intui_standard();
    let machine = MachineProfile::intui_lathe();
    let hits = |d: f64, depth: f64, turned: bool| -> Vec<String> {
        let (len, r) = (40.0, d / 2.0);
        let prof = TurnProfile {
            face_recesses: Vec::new(),
            outer: [(0.0, 0.0), (0.0, r), (-len, r), (-len, 0.0)]
                .map(|(z, r)| Zr::new(z, r))
                .to_vec(),
            inner: vec![],
            length: len,
            max_radius: r,
            through_bore: false,
            back_inner: Vec::new(),
            warnings: vec![],
        };
        let stock = StockSpec {
            form: StockForm::RoundBar,
            diameter: d,
            length: len + 30.0,
            front_allowance: 1.0, // faced with T1
            chuck_face_z: -len - 40.0,
            parting_z: -len,
            fits_chuck: true,
            reason: String::new(),
        };
        let p = plan(&PlanRequest {
            profile: &prof,
            features: &recognize_features(&prof),
            stock: &stock,
            material: &builtin_material("c45").unwrap(),
            machine: &machine,
            tools: &lib,
            quality: Quality::default(),
            fits: &[],
            threads: &[],
        })
        .unwrap();
        let mut op = p
            .operations
            .iter()
            .find(|o| o.tool_number == 1)
            .unwrap()
            .clone();
        let mut path = Toolpath::new(Zr::new(5.0, r + 5.0));
        if turned {
            // passes of 2 mm from the front
            let mut at = r - 2.0;
            while at > depth - 1e-9 {
                path.rapid(Zr::new(5.0, at));
                path.feed(Zr::new(-30.0, at), 0.1);
                path.feed(Zr::new(-30.0, r + 5.0), 0.1);
                path.rapid(Zr::new(5.0, r + 5.0));
                at -= 2.0;
            }
        } else {
            path.rapid(Zr::new(-30.0, r + 5.0));
            path.feed(Zr::new(-30.0, depth), 0.1);
            path.feed(Zr::new(-30.0, r + 5.0), 0.1);
        }
        op.path = path;
        let ops = [op];
        let d = plan_stations(&ops, &lib, &machine);
        neighbour_findings(&ops, &lib, &machine, &p.workpiece, &d)
            .iter()
            .filter(|f| f.is_critical() && f.contains("the turret disc hits the work"))
            .map(|f| f.message.clone())
            .collect()
    };
    let h = hits(50.0, 9.0, false);
    assert_eq!(h.len(), 1, "{h:?}");
    assert!(h[0].contains("(T1)"), "{h:?}");
    assert!(hits(50.0, 9.0, true).is_empty());
    assert!(hits(30.0, 9.0, false).is_empty());
}

/// A ring Ø68 x 8.7 with bore Ø52 on a Ø70 bar: facing it brings the boring bar of the next
/// station into the jaws. The plan pulls the bar out until it passes, and no further than
/// that and 1 mm (#686).
/// Reference: none outside; the plan is held against [`neighbour_findings`], whose tools and
/// turret are checked on the solids above.
#[test]
fn a_bar_is_pulled_out_until_no_tool_hits_the_jaws() {
    use intuicam_analysis::{recognize_features, StockForm, StockSpec, TurnProfile};
    use intuicam_cam::neighbours::neighbour_findings;
    use intuicam_cam::stations::plan_stations;
    use intuicam_cam::{plan, PlanRequest};
    use intuicam_tooling::{builtin_material, Quality};

    let len = 8.7;
    let line = |r: f64| vec![Zr::new(0.0, r), Zr::new(-len, r)];
    let mut outer = line(34.0);
    outer.insert(0, Zr::new(0.0, 26.0));
    outer.push(Zr::new(-len, 26.0));
    let prof = TurnProfile {
        face_recesses: Vec::new(),
        outer,
        inner: line(26.0),
        length: len,
        max_radius: 34.0,
        through_bore: true,
        back_inner: Vec::new(),
        warnings: vec![],
    };
    let stock = StockSpec {
        form: StockForm::RoundBar,
        diameter: 70.0,
        length: 29.7,
        front_allowance: 1.0,
        chuck_face_z: -16.7,
        parting_z: -len,
        fits_chuck: true,
        reason: String::new(),
    };
    let (lib, machine) = (ToolLibrary::intui_standard(), MachineProfile::intui_lathe());
    let p = plan(&PlanRequest {
        profile: &prof,
        features: &recognize_features(&prof),
        stock: &stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &lib,
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let hits = |out: f64| {
        let mut wp = p.workpiece.clone();
        wp.chuck_face = stock.chuck_face_z - out;
        wp.place_chuck_at(&machine.chuck, wp.stock_radius);
        let d = plan_stations(&p.operations, &lib, &machine);
        neighbour_findings(&p.operations, &lib, &machine, &wp, &d)
            .iter()
            .any(|f| f.is_critical() && f.contains("hits the chuck jaws"))
    };
    let out = stock.chuck_face_z - p.workpiece.chuck_face;
    assert!(hits(0.0));
    assert!(out >= 2.0 && hits(out - 2.0) && !hits(out - 1.0), "{out}");
    assert!(!p.warnings.iter().any(|f| f.contains("hits the chuck jaws")));
    assert!((p.workpiece.bar_length() - stock.length - out).abs() < 1e-9);
    let told = format!("saw the bar {:.1} mm long, not 29.7", stock.length + out);
    assert!(
        p.warnings.iter().any(|f| f.contains(&told)),
        "{:?}",
        p.warnings
    );
}
