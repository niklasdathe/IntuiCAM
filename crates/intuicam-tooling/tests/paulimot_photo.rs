//! The Paulimot 2133 holders' outlines against their plan view on the seller's photo.
//!
//! Reference: the seller's photo of set 2133, measured by
//! `tests/reference/tooling/paulimot_photo.py` into `paulimot_holders_photo.json` (see
//! `tests/reference/SOURCE.md`): each holder's silhouette, insert included, as z extents
//! per radial depth about the nose centre. The photo's own accuracy is about ±0.5 mm
//! (a pixel is 0.15 mm, the edges are soft, the shanks' side faces show a little).

use intuicam_geom::Zr;
use intuicam_tooling::ToolLibrary;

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
/// Radial depth (mm) below which the trailing side is not held to [`OVER`]: the inserts
/// (all of 9.525 mm or less) and their seats.
const RELIEF: f64 = 10.0;

#[test]
fn holders_match_the_photo() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/reference/tooling/paulimot_holders_photo.json"
    );
    let photo: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let lib = ToolLibrary::paulimot_12mm();
    let tools = photo["tools"].as_object().unwrap();
    assert_eq!(tools.len(), 5);
    let mut bad = Vec::new();
    for (id, m) in tools {
        let tool = lib.tools.iter().find(|t| &t.id == id).unwrap();
        let g = tool.geometry().unwrap();
        let holder = tool.holder_outline().unwrap();
        let mut insert = g.outline();
        if tool.name.contains("left") {
            insert = insert.iter().rev().map(|p| Zr::new(-p.z, p.r)).collect();
        }
        for row in m["profile"].as_array().unwrap() {
            let v: Vec<f64> = row
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            let (r, lo, hi) = (v[0], v[1], v[2]);
            let (a, b) = [slice(&holder, r), slice(&insert, r)]
                .into_iter()
                .flatten()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (c, d)| {
                    (a.min(c), b.max(d))
                });
            if !(a <= lo + UNDER && b >= hi - UNDER) {
                bad.push(format!(
                    "{id} at r {r}: model [{a:.2}, {b:.2}] does not cover photo [{lo}, {hi}]"
                ));
            }
            // The real heads are relieved behind the insert's trailing edge (the
            // SCLCR/SCLCL underside rises at about 38° from the insert's end, the
            // SSSCR's 45° flank stands 1.6 mm behind the edge line); the model keeps the
            // head out to the trailing edge line, conservative, which the profile behind
            // the tool already stays below. Judge the trailing side above the inserts
            // and their seats, from RELIEF up.
            let trailing_ok = if tool.name.contains("left") {
                a >= lo - OVER || r < RELIEF
            } else {
                b <= hi + OVER || r < RELIEF
            };
            let leading_ok = if tool.name.contains("left") {
                b <= hi + OVER
            } else {
                a >= lo - OVER
            };
            if !(leading_ok && trailing_ok) {
                bad.push(format!(
                    "{id} at r {r}: model [{a:.2}, {b:.2}] far outside photo [{lo}, {hi}]"
                ));
            }
        }
        // l1 from the cutting corner, the photo's from the nose bottom: both r = −RE
        let top = holder.iter().map(|p| p.r).fold(f64::NEG_INFINITY, f64::max);
        let len = m["length_from_nose_bottom"].as_f64().unwrap();
        assert!(
            (top + g.nose_radius - len).abs() < 2.0,
            "{id}: {top} vs {len}"
        );
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
