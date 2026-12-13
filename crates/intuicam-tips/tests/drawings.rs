//! The tips' drawings agree with what they stand for (rule 1: each names its reference).

use std::sync::OnceLock;

use intuicam_geom::lathe::Zr;
use intuicam_tips::{illustrate, svg, Context, Illustration, Item, Role, TipId};

fn ctx() -> &'static Context {
    static C: OnceLock<Context> = OnceLock::new();
    C.get_or_init(Context::default)
}

fn drawing(id: TipId) -> &'static Illustration {
    static D: OnceLock<Vec<(TipId, Illustration)>> = OnceLock::new();
    let all = D.get_or_init(|| TipId::ALL.map(|id| (id, illustrate(id, ctx()))).to_vec());
    &all.iter().find(|(i, _)| *i == id).unwrap().1
}

// Reference: none outside the crate (a coverage check, kept as a regression test): every
// tip has its texts and a drawing with two panels, and writes as SVG.
#[test]
fn every_tip_has_text_and_two_panels() {
    for id in TipId::ALL {
        let t = id.tip();
        assert!(
            !t.title.is_empty() && t.summary.len() > 40 && t.more.len() > 80,
            "{id:?}"
        );
        let ill = drawing(id);
        assert_eq!(ill.panels.len(), 2, "{id:?}: {:?}", ill.note);
        let s = svg::render(ill, 260.0, 150.0, svg::light);
        assert!(s.starts_with("<svg") && s.ends_with("</svg>"), "{id:?}");
    }
}

// Reference: the sagitta of a circular arc (closed form, s = r − √(r² − (c/2)²)), worked
// by hand for a chord of 0.2 mm on r 0.8 mm: √0.63 = 0.793725393…, s = 0.006274607 mm;
// and its approximation f²/(8·r) = 0.00625 mm (kinematic roughness Rt).
#[test]
fn cusp_height_is_the_sagitta_of_the_nose() {
    let s = intuicam_tips::cusp_height(0.2, 0.8);
    assert!((s - 0.006_274_607).abs() < 1e-9, "{s}");
    assert!((s - 0.2 * 0.2 / (8.0 * 0.8)).abs() < 0.03 * s);
    // the surface touches r 0 at every feed step and reaches s half way between
    let surf = intuicam_tips::cusp_surface(0.2, 0.8, 0.8);
    let top = surf.iter().map(|q| q.r).fold(0.0, f64::max);
    assert!((top - s).abs() < 1e-6, "{top}");
    for k in 0..=4 {
        let z = 0.2 * f64::from(k);
        let q = surf
            .iter()
            .min_by(|a, b| (a.z - z).abs().total_cmp(&(b.z - z).abs()))
            .unwrap();
        assert!(q.r < 1e-9, "valley at {z}: {q:?}");
    }
}

// Reference: kinematic roughness Ra = f²/(32·rε) (Sandvik Coromant turning handbook;
// the planner's rule, roadmap step 5): the feed drawn for each Ra reaches it, and the
// rougher target is drawn with the coarser feed and the higher cusps.
#[test]
fn roughness_panels_show_feeds_that_reach_their_ra() {
    let ill = drawing(TipId::SurfaceRoughness);
    let mut heights = Vec::new();
    for (p, ra) in ill.panels.iter().zip(intuicam_tips::ROUGHNESSES) {
        let f: f64 = p
            .caption
            .split("f ")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let Item::Dim { a, b, .. } = &p.items[1] else {
            panic!("{:?}", p.items[1])
        };
        let rt = b.r - a.r;
        // Rt ≈ f²/(8 rε), so rε from the drawing, and Ra from rε and f
        let rn = f * f / (8.0 * rt);
        let got = f * f / (32.0 * rn) * 1000.0;
        assert!(
            got <= ra * 1.05,
            "Ra {ra} asked, the drawn feed {f} gives {got}"
        );
        heights.push(rt);
    }
    assert!(heights[1] > heights[0], "{heights:?}");
}

/// The highest material (`r`) of the regions of `role` on the line `z`.
fn top_at(items: &[Item], role: Role, z: f64) -> f64 {
    let mut top = f64::NEG_INFINITY;
    for it in items {
        if let Item::Region { rings, role: r, .. } = it {
            if *r != role {
                continue;
            }
            for ring in rings {
                for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    if (a.z - z) * (b.z - z) <= 0.0 && (a.z - b.z).abs() > 1e-12 {
                        let t = (z - a.z) / (b.z - a.z);
                        top = top.max(a.r + t * (b.r - a.r));
                    }
                }
            }
        }
    }
    top
}

// Reference: the setting's definition (`PlanOverrides::finish_allowance`, the radial
// stock roughing leaves for the finishing cut). On the example part's Ø18 spigot
// (r 9), the material the simulation leaves after roughing stands the allowance above
// the part, within the roughing tool's nose scallop (0.05 mm).
#[test]
fn allowance_panels_leave_the_allowance_on_the_spigot() {
    let ill = drawing(TipId::FinishingAllowance);
    for (p, a) in ill.panels.iter().zip(intuicam_tips::ALLOWANCES) {
        let left = top_at(&p.items, Role::Leftover, -12.0) - 9.0;
        assert!((left - a).abs() < 0.05, "allowance {a}: {left} left");
    }
}

/// Feed length along the axis and across it.
fn feed_lengths(items: &[Item]) -> (f64, f64) {
    let (mut axial, mut radial) = (0.0, 0.0);
    for it in items {
        if let Item::Line {
            pts,
            role: Role::Feed,
            ..
        } = it
        {
            for w in pts.windows(2) {
                let (a, b): (Zr, Zr) = (w[0], w[1]);
                axial += (b.z - a.z).abs();
                radial += (b.r - a.r).abs();
            }
        }
    }
    (axial, radial)
}

// Reference: the cycles the two strategies follow (LinuxCNC G-code reference, G71
// "longitudinal" and G72 "facing" roughing; ISO 6983-1 leaves canned cycles to the
// control): longitudinal passes run along Z, transverse passes along X.
#[test]
fn strategy_panels_run_along_and_across_the_axis() {
    let ill = drawing(TipId::RoughingStrategy);
    let (la, lr) = feed_lengths(&ill.panels[0].items);
    let (ta, tr) = feed_lengths(&ill.panels[1].items);
    assert!(la > 2.0 * lr, "longitudinal: axial {la}, radial {lr}");
    assert!(tr > ta, "transverse: axial {ta}, radial {tr}");
}
