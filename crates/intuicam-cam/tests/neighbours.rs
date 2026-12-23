//! The tools beside the cutting one on the Intui lathe's turret.

use geo::MultiPolygon;
use intuicam_cam::config::rect;
use intuicam_cam::neighbours::{gap, StationedTool};
use intuicam_geom::lathe::Zr;
use intuicam_tooling::{MachineProfile, Tool, ToolLibrary};
use serde_json::Value;

const LIMIT: f64 = 60.0;

/// Reference: IntuiLATHE's `turret.reach` on the solid models of the same tools
/// (`tests/reference/turret/SOURCE.md`): 3D distances by manifold3d for the cuts of the
/// lathe's four acceptance jobs. The half-plane gap may exceed the solid one by 0.5 mm
/// (the tooth of a thread bar is not in its plan) and fall 3 mm below it (heads of bars and
/// points of drills are full circles here).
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
            rect(-84.0, -22.0, 0.0, 50.0),
            rect(-22.0, 0.0, 0.0, jaws),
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
    assert!(lo >= -3.0, "{lo}");
}
