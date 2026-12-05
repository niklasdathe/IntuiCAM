use intuicam_bench::{run_case, CaseOptions};
fn main() {
    let seed: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let tilt = std::env::args().nth(2).is_none();
    let run = run_case(
        seed,
        &CaseOptions {
            tilt,
            ..CaseOptions::default()
        },
    );
    println!(
        "truth outer: {:?}",
        run.part
            .outer
            .iter()
            .map(|p| (p.z, p.r))
            .collect::<Vec<_>>()
    );
    println!(
        "truth inner: {:?}",
        run.part
            .inner
            .iter()
            .map(|p| (p.z, p.r))
            .collect::<Vec<_>>()
    );
    if let Some(a) = &run.analysis {
        println!(
            "found outer: {:?}",
            a.profile
                .outer
                .iter()
                .map(|p| (p.z, p.r))
                .collect::<Vec<_>>()
        );
        println!(
            "found inner: {:?}",
            a.profile
                .inner
                .iter()
                .map(|p| (p.z, p.r))
                .collect::<Vec<_>>()
        );
        println!("stock {:?}", a.stock);
    }
    if let Some(p) = &run.plan {
        println!("verification {:?}", p.verification);
        let wp = &p.workpiece;
        {
            use geo::{Area, BooleanOps, BoundingRect};
            let cuts: Vec<_> = p
                .operations
                .iter()
                .map(|o| (o.outline.clone(), o.path.clone()))
                .collect();
            let (_, rest) = intuicam_cam::simulate::verify(
                &wp.stock(),
                &wp.part(),
                &wp.keep_after_turning(),
                &cuts,
            );
            for poly in rest.difference(&wp.keep_after_turning()).0 {
                if poly.unsigned_area() > 1e-3 {
                    println!(
                        "   leftover {:.3e} at {:?}",
                        poly.unsigned_area(),
                        poly.bounding_rect()
                    );
                }
            }
        }
        let mut prev_rapid = 0.0;
        for (i, o) in p.operations.iter().enumerate() {
            let upto: Vec<_> = p.operations[..=i]
                .iter()
                .map(|o| (o.outline.clone(), o.path.clone()))
                .collect();
            let (vv, _) = intuicam_cam::simulate::verify(
                &wp.stock(),
                &wp.part(),
                &wp.keep_after_turning(),
                &upto,
            );
            if vv.rapid_collision_area - prev_rapid > 1e-7 {
                println!(
                    "   RAPID HIT {:.3e} in {:?}",
                    vv.rapid_collision_area - prev_rapid,
                    o.kind
                );
            }
            prev_rapid = vv.rapid_collision_area;
            let (v, _) = intuicam_cam::simulate::verify(
                &wp.stock(),
                &wp.part(),
                &wp.keep_after_turning(),
                &[(o.outline.clone(), o.path.clone())],
            );
            println!(
                "{:?} {} nose {} gouge {:.3e}",
                o.kind, o.tool_id, o.nose_radius, v.gouge_area
            );
            if v.gouge_area > 1e-5 {
                use geo::{Area, BooleanOps, BoundingRect};
                let (feeds, _) = intuicam_cam::simulate::swept(&o.outline, &o.path);
                for poly in feeds.intersection(&wp.part()).0 {
                    if poly.unsigned_area() > 1e-6 {
                        println!(
                            "   gouge {:.3e} at {:?}",
                            poly.unsigned_area(),
                            poly.bounding_rect()
                        );
                    }
                }
            }
            if std::env::var("MOVES").is_ok() {
                for m in &o.path.moves {
                    println!("   {:?} {:.5} {:.5}", m.kind, m.to.z, m.to.r);
                }
            }
        }
    }
    for c in &run.report.checks {
        if c.status == intuicam_bench::Status::Fail {
            println!("FAIL {} {:?} {}", c.name, c.value, c.detail);
        }
    }
}
