//! The tools beside the cutting one on the Intui lathe's turret.

use geo::MultiPolygon;
use intuicam_cam::config::rect;
use intuicam_cam::neighbours::{gap, StationedTool};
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
    let hits = |lib: &ToolLibrary, drills: &[u32]| {
        let mut ops = Vec::new();
        for &d in drills {
            let mut o = p.operations[0].clone();
            o.tool_number = d;
            ops.push(o);
        }
        ops.extend(p.operations.iter().cloned());
        let d = plan_stations(&ops, lib, &machine);
        neighbour_findings(&ops, lib, &machine, &p.workpiece, &d)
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
