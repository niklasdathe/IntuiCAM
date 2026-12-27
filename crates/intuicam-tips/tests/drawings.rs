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

/// The labels of a panel's dimensions.
fn dim_labels(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Dim { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}

// Reference: ISO 2768-1:1989 Table 1, permissible deviations for linear dimensions
// (over 6 up to 30 mm: m ±0.2, c ±0.5; over 30 up to 120 mm: m ±0.3, c ±0.8), read off
// the table, not from the code. The collar band is the diameter's band on the radius
// (± t/2), drawn ×8.
#[test]
fn tolerance_panels_show_the_iso_2768_values() {
    let ill = drawing(TipId::GeneralTolerance);
    let want = [("Ø30 ±0.2", "50 ±0.3", 0.2), ("Ø30 ±0.5", "50 ±0.8", 0.5)];
    for (p, (d, l, td)) in ill.panels.iter().zip(want) {
        assert_eq!(dim_labels(&p.items), [d, l], "{}", p.caption);
        let Item::Region { rings, .. } = &p.items[0] else {
            panic!()
        };
        let collar = &rings[0];
        let h = collar.iter().map(|q| q.r).fold(f64::MIN, f64::max)
            - collar.iter().map(|q| q.r).fold(f64::MAX, f64::min);
        assert!(
            (h - td * intuicam_tips::BAND_EXAGGERATION).abs() < 1e-9,
            "{h}"
        );
    }
}

/// The part's outline in a setup panel.
fn part_outline(items: &[Item]) -> &[Zr] {
    items
        .iter()
        .find_map(|i| match i {
            Item::Region {
                rings,
                role: Role::Part,
                ..
            } => Some(rings[0].as_slice()),
            _ => None,
        })
        .unwrap()
}

/// Distance from `q` to the closed polyline `ring`.
fn dist(ring: &[Zr], q: Zr) -> f64 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| {
            let (dz, dr) = (b.z - a.z, b.r - a.r);
            let t = (((q.z - a.z) * dz + (q.r - a.r) * dr) / (dz * dz + dr * dr).max(1e-18))
                .clamp(0.0, 1.0);
            ((a.z + t * dz - q.z).powi(2) + (a.r + t * dr - q.r).powi(2)).sqrt()
        })
        .fold(f64::MAX, f64::min)
}

// Reference: ISO 841 (front face at Z0, the part towards −Z) and the mirror z → −L − z,
// closed form: turned end for end, every point of the section drawn as it was lies on
// the mirrored section, and the example's section (L = 50) is what the panel shows.
#[test]
fn end_for_end_panels_are_mirror_images() {
    let ill = drawing(TipId::TurnEndForEnd);
    let (a, b) = (
        part_outline(&ill.panels[0].items),
        part_outline(&ill.panels[1].items),
    );
    for &(z, r) in &intuicam_tips::example::SECTION {
        assert!(dist(a, Zr::new(z, r)) < 1e-6, "as drawn: ({z}, {r})");
        assert!(dist(b, Zr::new(-50.0 - z, r)) < 1e-6, "flipped: ({z}, {r})");
    }
}

// Reference: EN 10060:2003 Table 1, which lists 30 and 32 mm round bars and none in
// between: the example's Ø30 collar with its radial allowance needs the 32 mm bar. A
// given size is used as it is.
#[test]
fn bar_panels_show_the_next_en_10060_size_and_the_given_one() {
    let ill = drawing(TipId::BarDiameter);
    assert_eq!(ill.panels[0].caption, "Next standard size: Ø32");
    assert_eq!(
        ill.panels[1].caption,
        format!("Given: Ø{:.0}", intuicam_tips::GIVEN_BAR)
    );
}

#[test]
fn finished_bar_panels_keep_the_largest_diameter() {
    // Reference: EN 10278 bright bar is bought at the finished size; the example part's
    // largest radius is 15 (SECTION, the Ø30 collar), so the bar is Ø30. Without it the
    // next EN 10060 size above Ø30 plus allowance is Ø32 (EN 10060 size list).
    let ill = drawing(TipId::FinishedBar);
    assert_eq!(ill.panels[0].caption, "Ø32 bar: the outside is turned");
    assert_eq!(ill.panels[1].caption, "Ø30 bright bar: kept as bought");
}

#[test]
fn material_panels_show_the_group_cutting_data() {
    // No outside reference yet: the roughing values per ISO 513 group in
    // intuicam-tooling's cutting.rs (N 500 m/min ap 3.0, M 160 m/min ap 2.0) are typical
    // carbide starting points without a cited table (issue to find one). Regression test.
    let ill = drawing(TipId::Material);
    assert!(ill.panels[0]
        .caption
        .starts_with("Aluminium: 500 m/min, ap 3.0 mm"));
    assert!(ill.panels[1]
        .caption
        .starts_with("Stainless: 160 m/min, ap 2.0 mm"));
    // Reference: passes = ⌈radial depth / ap⌉ (closed form), so the shallower cut takes
    // more passes over the same bar.
    let feeds = |p: &intuicam_tips::Panel| {
        p.items
            .iter()
            .filter(|i| {
                matches!(
                    i,
                    Item::Line {
                        role: Role::Feed,
                        ..
                    }
                )
            })
            .count()
    };
    assert!(feeds(&ill.panels[1]) > feeds(&ill.panels[0]));
}

#[test]
fn one_setup_leaves_the_shoulder_at_the_trailing_edge_angle() {
    // Reference: ISO 3002-1 tool angles. The default profiling tool is a VBMT (εr 35°,
    // ISO 1832 letter V) in a 93° holder (κr 93°), so its trailing edge stands at
    // κr' = 180° − κr − εr = 52° to the axis and cannot cut a shoulder that faces the
    // chuck: one setup leaves a wedge behind the collar, sloped near 52° (the nose
    // radius rounds its corner). The second setup turns that shoulder from its front.
    let ill = drawing(TipId::SetupStrategy);
    let left = |p: &intuicam_tips::Panel| -> Vec<Vec<Zr>> {
        p.items
            .iter()
            .filter_map(|i| match i {
                Item::Region {
                    rings,
                    role: Role::Leftover,
                    ..
                } => Some(rings.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let one = left(&ill.panels[0]);
    assert_eq!(one.len(), 1, "one wedge: {one:?}");
    let w = &one[0];
    let low = w.iter().min_by(|a, b| a.z.total_cmp(&b.z)).unwrap();
    let high = w.iter().max_by(|a, b| a.r.total_cmp(&b.r)).unwrap();
    let slope = ((high.r - low.r) / (high.z - low.z)).atan().to_degrees();
    assert!(
        (slope - 52.0).abs() < 8.0,
        "{slope}° from {low:?} to {high:?}"
    );
    assert!(left(&ill.panels[1]).is_empty());
}

#[test]
fn tailstock_panels_bend_as_a_cantilever_and_a_propped_one() {
    // Reference: Euler–Bernoulli cantilever, closed form: the tip deflects
    // δ = F/E · Σ ∫ (L − x)² / I dx over the steps, I = π d⁴ / 64. Worked by hand for the
    // shaft (jaw face 148 mm behind the front face: 8 mm of the Ø22 bar, 100 mm of Ø20,
    // 40 mm of Ø16), F 100 N and E 210 000 N/mm² for steel (EN 1993-1-1 §3.2.6):
    // δ = 0.0642 mm. With a centre at the front (a propped cantilever) the front cannot
    // move, so the largest bend is far smaller. The bar stands 149 mm out (1 mm to face
    // off), 149 / 22 = 6.8 diameters.
    let ill = drawing(TipId::Tailstock);
    assert_eq!(ill.panels[0].caption, "6.8 × Ø out: bends 0.064 mm");
    let held = &ill.panels[1].caption;
    assert!(held.starts_with("With the centre: bends 0.00"), "{held}");
}
