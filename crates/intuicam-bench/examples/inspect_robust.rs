//! Per-operation and per-move gouges of a mesh robustness case:
//! `cargo run --example inspect_robust -- "<case name>"`.
use geo::{Area, BooleanOps, BoundingRect};
use intuicam_bench::robust::{robust_cases, Input};
use intuicam_project::{Job, Settings};

fn main() {
    let name = std::env::args().nth(1).expect("case name");
    let case = robust_cases()
        .into_iter()
        .find(|c| c.name == name)
        .expect("no such case");
    let Input::Mesh(mesh) = case.input else {
        panic!("not a mesh case")
    };
    let mut job = Job::new(Settings::default());
    job.set_part("p", mesh);
    let a = job.analysis().expect("analysis").clone();
    println!("analysis warnings {:?}", a.warnings);
    let p = job.plan().expect("plan").clone();
    println!("plan warnings {:?}", p.warnings);
    let wp = &p.workpiece;
    for o in &p.operations {
        let (feeds, _) = intuicam_cam::simulate::swept(&o.outline, &o.path);
        let g = feeds.intersection(&wp.part());
        println!(
            "{:?} {} nose {} gouge {:.3e}",
            o.kind,
            o.tool_id,
            o.nose_radius,
            g.unsigned_area()
        );
        for poly in g.0.iter().filter(|q| q.unsigned_area() > 1e-6) {
            println!(
                "   gouge {:.3e} at {:?}",
                poly.unsigned_area(),
                poly.bounding_rect()
            );
        }
        for (from, m) in o.path.segments() {
            let sw = intuicam_cam::simulate::sweep(&o.outline, from, m.to);
            let area = geo::MultiPolygon(vec![sw])
                .intersection(&wp.part())
                .unsigned_area();
            if area > 1e-6 {
                println!(
                    "   move {:?} ({:.4}, {:.4}) -> ({:.4}, {:.4}) cuts {area:.3e} mm² of the part",
                    m.kind, from.z, from.r, m.to.z, m.to.r
                );
            }
        }
    }
}
