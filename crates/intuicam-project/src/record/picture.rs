//! The picture of the part for file lists: a half section as drawings have it (ISO 128-3), cut
//! open above the axis and seen from outside below it, the front face on the right.

use intuicam_analysis::TurnProfile;
use intuicam_geom::lathe::Zr;

const WIDTH: u32 = 256;
const HEIGHT: u32 = 192;
/// Free on every side, in pixels.
const MARGIN: f64 = 12.0;
/// Samples a pixel has in each direction.
const FINE: u32 = 4;

const CUT: [f64; 3] = [214.0, 158.0, 92.0];
const SKIN: [f64; 3] = [176.0, 186.0, 198.0];

/// The largest radius of `line` at `z`, or 0.
fn radius(line: &[Zr], z: f64) -> f64 {
    let at = |w: &[Zr]| {
        let (a, b) = (w[0], w[1]);
        let inside = z >= a.z.min(b.z) && z <= a.z.max(b.z);
        inside.then(|| {
            let run = b.z - a.z;
            if run.abs() < 1e-9 {
                a.r.max(b.r)
            } else {
                a.r + (b.r - a.r) * (z - a.z) / run
            }
        })
    };
    line.windows(2).filter_map(at).fold(0.0, f64::max)
}

/// The colour of a place, `y` up from the axis.
fn colour(profile: &TurnProfile, z: f64, y: f64) -> Option<[f64; 3]> {
    let outer = radius(&profile.outer, z);
    let r = y.abs();
    if r >= outer {
        return None;
    }
    if y > 0.0 {
        let bore = radius(&profile.inner, z).max(radius(&profile.back_inner, z));
        if r >= bore {
            return Some(CUT);
        }
        // the wall of the bore behind the cut, darker where it turns away
        let light = 0.45 + 0.25 * (1.0 - r / bore);
        return Some(SKIN.map(|c| c * light));
    }
    // a cylinder lit from the front
    let light = 0.35 + 0.65 * (1.0 - (r / outer).powi(2)).sqrt();
    Some(SKIN.map(|c| c * light))
}

/// The picture as a PNG.
pub fn preview(profile: &TurnProfile) -> Vec<u8> {
    let (w, h) = (f64::from(WIDTH), f64::from(HEIGHT));
    let scale = ((w - 2.0 * MARGIN) / profile.length.max(1e-6))
        .min((h - 2.0 * MARGIN) / (2.0 * profile.max_radius).max(1e-6));
    let mut rgba = Vec::new();
    for row in 0..HEIGHT {
        for column in 0..WIDTH {
            let (mut sum, mut hits) = ([0.0; 3], 0u32);
            for i in 0..FINE * FINE {
                let sample = |whole: u32, part: u32| {
                    f64::from(whole) + (f64::from(part) + 0.5) / f64::from(FINE)
                };
                let (x, y) = (sample(column, i % FINE), sample(row, i / FINE));
                let z = (x - w / 2.0) / scale - profile.length / 2.0;
                if let Some(c) = colour(profile, z, (h / 2.0 - y) / scale) {
                    hits += 1;
                    for (s, c) in sum.iter_mut().zip(c) {
                        *s += c;
                    }
                }
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255
            let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
            rgba.extend(sum.map(|s| byte(s / f64::from(hits.max(1)))));
            rgba.push(byte(255.0 * f64::from(hits) / f64::from(FINE * FINE)));
        }
    }
    intui_package::png(WIDTH, HEIGHT, &rgba).expect("as many pixels as it says")
}
