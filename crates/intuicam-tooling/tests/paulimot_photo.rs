//! The Paulimot 2133 tools' holders against their plan view on the seller's photo.
//!
//! Reference: the seller's photo of set 2133, measured by
//! `tests/reference/tooling/paulimot_photo.py` into `paulimot_holders_photo.json` (see
//! `tests/reference/SOURCE.md`): each tool's silhouette, insert included, as rows
//! `[s, c_lo, c_hi]` along the shank about the nose centre. The photo's own accuracy is
//! about ±0.5 mm (a pixel is 0.15 mm, the edges are soft, the shanks' side faces show a
//! little); its scale is checked on the DCMT insert, whose width ISO 1832 gives in
//! closed form (see [`UNDER`]).
//!
//! The library's measured plans come from the same photo, simplified: this test holds
//! the transcribed numbers and the polygons built from them (cut back behind the
//! cutting edges, split into convex parts) to the sparse rows measured independently
//! of that simplification.

use intuicam_geom::lathe::polygon_area;
use intuicam_geom::Zr;
use intuicam_tooling::{Tool, ToolKind, ToolLibrary};

/// z extent of the polygon's section at radius `r`.
fn slice(p: &[Zr], r: f64) -> Option<(f64, f64)> {
    let mut zs = Vec::new();
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        if (a.r - r) * (b.r - r) <= 0.0 && (a.r - b.r).abs() > 1e-12 {
            zs.push(a.z + (r - a.r) / (b.r - a.r) * (b.z - a.z));
        }
    }
    let lo = zs.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = zs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (lo <= hi).then_some((lo, hi))
}

/// The model must cover the photo's silhouette less this (mm): the measuring error.
/// Calibrated on an object of known size, the SDNCN's DCMT 070204 insert: ISO 1832 gives
/// its width `r` above the nose centre in closed form, 2·(r·tan 27.5° + rε / cos 27.5°),
/// and the photo shows it 0.43–0.86 mm wider at r = 1–4 mm (up to 0.45 mm per side, the
/// gold insert's halo against the grey case), with the nose centre found to ±0.2 mm.
const UNDER: f64 = 0.75;
/// The model may stand out of the silhouette by no more than this (mm): it is an
/// envelope, a little larger than the holder, but not a loose one.
const OVER: f64 = 1.5;

fn photo() -> serde_json::Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/reference/tooling/paulimot_holders_photo.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn rows(m: &serde_json::Value) -> Vec<[f64; 3]> {
    m["profile"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let v: Vec<f64> = row
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            [v[0], v[1], v[2]]
        })
        .collect()
}

/// The insert's outline in the plan frame (`z = c`, `r = s`) of an external tool: the
/// whole ISO 1832 shape of a turning insert, placed by the holder's ISO 5608 style.
fn insert_outline(tool: &Tool) -> Vec<Zr> {
    tool.insert_outline().unwrap()
}

#[test]
fn holders_match_the_photo() {
    let photo = photo();
    let lib = ToolLibrary::paulimot_12mm();
    let tools = photo["tools"].as_object().unwrap();
    assert_eq!(tools.len(), 9);
    let mut bad = Vec::new();
    for (id, m) in tools {
        let tool = lib.tools.iter().find(|t| &t.id == id).unwrap();
        let body = tool
            .body()
            .expect("every Paulimot tool has a measured body");
        // the owner's caliper values replace the photo for the holders measured so far
        // (library.rs, apply_paulimot_measurements): the photo no longer judges them
        if body.source.contains("caliper") {
            continue;
        }
        let first = body.plan[0][0];
        let internal = tool.is_internal();
        // external tools: the swept holder with its insert, in the lathe frame (z = c,
        // r = s); boring bars: the plan, of which only the bar's back (c_hi), away from
        // the insert, and the plain bar are judged
        let (holder, insert) = if internal {
            (body.plan_outline(None), Vec::new())
        } else {
            (tool.holder_outline().unwrap(), insert_outline(tool))
        };
        let left = tool.name.contains("left");
        for [s, lo, hi] in rows(m) {
            if s < first {
                continue; // only the insert stands here
            }
            let (a, b) = [slice(&holder, s), slice(&insert, s)]
                .into_iter()
                .flatten()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (c, d)| {
                    (a.min(c), b.max(d))
                });
            // on a step the section holds both widths: judge tightness just off it
            let (ta, tb) = [s - 0.01, s + 0.01]
                .into_iter()
                .filter_map(|q| slice(&holder, q))
                .fold((f64::NEG_INFINITY, f64::INFINITY), |(a, b), (c, d)| {
                    (a.max(c), b.min(d))
                });
            let (ta, tb) = match slice(&insert, s) {
                Some((c, d)) => (ta.min(c), tb.max(d)),
                None => (ta, tb),
            };
            let judge_lo = !internal || s > body.l2;
            let covers = b >= hi - UNDER && (!judge_lo || a <= lo + UNDER);
            let tight = tb <= hi + OVER && (!judge_lo || ta >= lo - OVER);
            if !covers {
                bad.push(format!(
                    "{id} at s {s}: model [{a:.2}, {b:.2}] does not cover photo [{lo}, {hi}]"
                ));
            }
            if !tight {
                bad.push(format!(
                    "{id} at s {s}: model [{a:.2}, {b:.2}] far outside photo [{lo}, {hi}]"
                ));
            }
            // no turning holder stands ahead of its insert's leading edge
            if !internal && matches!(tool.kind, ToolKind::Turning { .. }) {
                let lead = if left { b } else { a };
                // against the cutting edges (the cutting outline), where they reach
                let mut edges = tool.geometry().unwrap().outline();
                if left {
                    edges = edges.iter().rev().map(|p| Zr::new(-p.z, p.r)).collect();
                }
                let ins = slice(&edges, s);
                if let Some((il, ih)) = ins {
                    let ahead = if left { lead - ih } else { il - lead };
                    if ahead > 1e-6 {
                        bad.push(format!(
                            "{id} at s {s}: holder {ahead:.3} ahead of the insert"
                        ));
                    }
                }
            }
        }
        // l1 from the cutting corner, the photo's from the nose bottom: both s = −RE
        let rn = tool.geometry().unwrap().nose_radius;
        let end = body.plan.last().unwrap()[0];
        let len = m["length_from_nose_bottom"].as_f64().unwrap();
        // (a bar's insert stands out across the bar, beyond the nose along it: not judged)
        assert!(
            internal || (end + rn - len).abs() < 0.5,
            "{id}: plan ends at {end}, photo {len}"
        );
        assert!((body.l1 - len).abs() < 2.0, "{id}: l1 {} vs {len}", body.l1);
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// Reference: closed form — the convex parts tile the outline: their areas add up to the
// outline's, and each part turns one way only.
#[test]
fn measured_plans_split_into_convex_parts() {
    for tool in ToolLibrary::paulimot_12mm().tools {
        let body = tool.body().unwrap();
        let edges = tool.geometry().unwrap();
        let turning = matches!(
            tool.kind,
            ToolKind::Turning {
                internal: false,
                ..
            }
        );
        let hand = intuicam_tooling::iso::HolderSpec::parse(match &tool.kind {
            ToolKind::Turning { holder, .. } => holder,
            _ => "SCLCR1212-06",
        })
        .unwrap()
        .hand;
        let g = turning.then_some((&edges, hand));
        let whole = polygon_area(&body.plan_outline(g));
        let parts = body.plan_parts(g);
        let sum: f64 = parts.iter().map(|p| polygon_area(p)).sum();
        assert!(whole > 0.0, "{}: counter-clockwise", tool.id);
        assert!(
            (whole - sum).abs() < 1e-9 * whole,
            "{}: {whole} vs {sum}",
            tool.id
        );
        for p in &parts {
            for i in 0..p.len() {
                let (a, b, c) = (p[i], p[(i + 1) % p.len()], p[(i + 2) % p.len()]);
                let cross = (b.z - a.z) * (c.r - b.r) - (b.r - a.r) * (c.z - b.z);
                assert!(cross > -1e-9, "{}: part not convex at {b:?}", tool.id);
            }
        }
        // the tools sweep exactly these parts, a bar with its length along the axis
        let swept = if tool.is_internal() {
            let across = |p: &Vec<Zr>| p.iter().rev().map(|q| Zr::new(q.r, q.z)).collect();
            parts.iter().map(across).collect()
        } else {
            parts
        };
        assert_eq!(tool.holder_parts(), swept, "{}", tool.id);
    }
}
