//! Renders where the post writes arcs: the collar shaft's finishing pass near a corner,
//! with the planned points, and the arcs (G02/G03) and lines the post makes of them.
//!
//! `cargo run -p intuicam-post --example arcs -- out.svg [z0 z1 r0 r1]`

use intuicam_analysis::{analyze, AnalysisOptions};
use intuicam_cam::render::Scene;
use intuicam_cam::{plan, MoveKind, OperationKind, PlanRequest};
use intuicam_geom::arc_fit::{fit_arcs, Piece};
use intuicam_geom::lathe::Zr;
use intuicam_post::PostOptions;
use intuicam_tooling::{builtin_material, MachineProfile, Quality, ToolLibrary};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).map_or("arcs.svg", String::as_str);
    let v: Vec<f64> = args[2..].iter().filter_map(|a| a.parse().ok()).collect();
    let (z0, z1, r0, r1) = if v.len() == 4 {
        (v[0], v[1], v[2], v[3])
    } else {
        (-31.5, -28.5, 13.5, 16.5)
    };
    let machine = MachineProfile::generic_fanuc();
    let a = analyze(
        &intuicam_cam::samples::collar_shaft_mesh(),
        &machine.chuck,
        &AnalysisOptions::default(),
    )
    .unwrap();
    let p = plan(&PlanRequest {
        profile: &a.profile,
        features: &a.features,
        stock: &a.stock,
        material: &builtin_material("c45").unwrap(),
        machine: &machine,
        tools: &ToolLibrary::default_lathe(),
        quality: Quality::default(),
        fits: &[],
        threads: &[],
    })
    .unwrap();
    let op = p
        .operations
        .iter()
        .find(|o| o.kind == OperationKind::FinishTurning)
        .unwrap();
    let tol = PostOptions::default().arc_tolerance;
    let mut s = Scene::new(&format!(
        "Finish turning, nose-centre path: {} planned points; arcs within {} µm (G02/G03), lines (G01)",
        op.path.moves.len(),
        tol * 1000.0
    ))
    .view(z0, z1, r0, r1);
    s.region(&p.workpiece.part(), "#4a6fa5", "#1d3557", 0.85, true);
    // the post's runs: consecutive feed moves at one feed (no threads here)
    let mut from = op.path.start;
    let mut run = vec![from];
    let mut runs = Vec::new();
    for m in &op.path.moves {
        if matches!(m.kind, MoveKind::Feed { .. }) {
            run.push(m.to);
        } else {
            runs.push(std::mem::take(&mut run));
            run.push(m.to);
        }
        from = m.to;
    }
    runs.push(run);
    let _ = from;
    let (mut arcs, mut lines) = (0, 0);
    for run in runs.iter().filter(|r| r.len() > 1) {
        s.line(run, "#888", 1.0, true);
        let mut at = run[0];
        for piece in fit_arcs(run, tol, 0.01) {
            match piece {
                Piece::Line(q) => {
                    s.line(&[at, q], "#1b7f3b", 2.5, false);
                    lines += 1;
                }
                Piece::Arc(a) => {
                    let pts: Vec<Zr> = (0..=40).map(|k| a.point_at(f64::from(k) / 40.0)).collect();
                    s.line(&pts, "#d35400", 3.5, false);
                    s.dot(a.centre, "#d35400", 3.0);
                    s.label(a.centre, &format!("R{:.3}", a.radius()), "#d35400");
                    arcs += 1;
                }
            }
            at = piece.end();
        }
        for q in run {
            s.dot(*q, "#222", 1.6);
        }
    }
    s.legend("#d35400", &format!("arc, G02/G03 ({arcs} in the pass)"));
    s.legend("#1b7f3b", &format!("line, G01 ({lines})"));
    s.legend("#222", "planned point");
    std::fs::write(out, s.to_svg(1100.0)).unwrap();
    println!("wrote {out}");
}
