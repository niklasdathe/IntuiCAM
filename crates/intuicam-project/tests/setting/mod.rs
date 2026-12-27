//! A bar that tools with *hidden* offset errors cut, and a scanner that looks at it: written
//! from the geometry of the tools alone, without anything of `intuicam_project::tool_setting`
//! but its tool kinds.

use intuicam_geom::Zr;
use intuicam_project::scan::MeasuredProfile;
use intuicam_project::tool_setting::SettingKind;

/// Grid of the bar along z (mm).
const GRID: f64 = 0.005;

/// A bar, z 0 on its front face: its outside and, once drilled, its hole. Where the hole
/// reaches the outside nothing is left (radius 0).
pub struct Bar {
    outside: Vec<f64>,
    hole: Vec<f64>,
}

/// A stretch of tool path, the real tip's position in the work frame.
#[derive(Debug, Clone, Copy)]
pub struct Stroke {
    pub kind: SettingKind,
    pub from: Zr,
    pub to: Zr,
    pub rapid: bool,
}

/// What the tip profile leaves at a distance `d` (mm, towards the tailstock) from the tip.
enum Leaves {
    /// Nothing outside this radius.
    Inner(f64),
    /// Nothing inside this radius.
    Outer(f64),
}

impl Bar {
    pub fn new(diameter: f64, length: f64) -> Self {
        let n = (length / GRID).round() as usize;
        Self {
            outside: vec![diameter / 2.0; n],
            hole: vec![0.0; n],
        }
    }

    fn z(i: usize) -> f64 {
        -(i as f64 + 0.5) * GRID
    }

    pub fn radius(&self, z: f64) -> f64 {
        self.outside[(-z / GRID) as usize]
    }

    /// Radius of the hole at `z`.
    pub fn hole(&self, z: f64) -> f64 {
        self.hole[(-z / GRID) as usize]
    }

    /// Cuts along a stroke; the largest radial depth taken off anywhere at once.
    pub fn cut(&mut self, s: &Stroke) -> f64 {
        let len = (s.to.z - s.from.z).hypot(s.to.r - s.from.r);
        let n = (len / GRID).ceil().max(1.0) as usize;
        let mut deepest: f64 = 0.0;
        for k in 0..=n {
            let u = k as f64 / n as f64;
            let p = Zr::new(
                s.from.z + (s.to.z - s.from.z) * u,
                s.from.r + (s.to.r - s.from.r) * u,
            );
            deepest = deepest.max(self.cut_at(s.kind, p));
        }
        deepest
    }

    fn cut_at(&mut self, kind: SettingKind, p: Zr) -> f64 {
        let (lo, hi) = match kind {
            SettingKind::Outside { .. } | SettingKind::Bar { .. } => (0.0, 6.0),
            SettingKind::Thread | SettingKind::ThreadBar => (-1.0, 1.0),
            SettingKind::Blade { width, .. } => (0.0, width),
            SettingKind::Drill { .. } | SettingKind::Centre { .. } => (0.0, 60.0),
        };
        if p.z + lo > 0.0 {
            return 0.0;
        }
        // the other side of a bar has to fit in the hole: smallest bores of the Intui set
        let wide = match kind {
            SettingKind::Bar { .. } => Some(10.0),
            SettingKind::ThreadBar => Some(8.0),
            _ => None,
        };
        let first = ((-(p.z + hi)) / GRID).max(0.0) as usize;
        let last = (((-(p.z + lo)) / GRID) as usize + 1).min(self.outside.len());
        let mut deepest: f64 = 0.0;
        let cells = self.outside.iter_mut().zip(&mut self.hole).enumerate();
        for (i, (outside, hole)) in cells.take(last).skip(first) {
            let d = Self::z(i) - p.z;
            if d < lo || d > hi || *outside <= 0.0 {
                continue;
            }
            if let (Some(w), true) = (wide, d > 0.0) {
                assert!(
                    w - p.r <= *hole + 1e-9,
                    "{kind:?} at {p:?} does not fit in {hole}"
                );
            }
            let leaves = match kind {
                // the edge behind the corner rises at 180 - 93 - 55 = 32 degrees
                SettingKind::Outside { nose_radius } => {
                    Leaves::Inner(p.r + nose(d, nose_radius, 32.0))
                }
                // and at 180 - 95 - 80 = 5 degrees in the bar
                SettingKind::Bar { nose_radius } => Leaves::Outer(p.r - nose(d, nose_radius, 5.0)),
                // a flat of 0.05 mm at the tip
                SettingKind::Thread => Leaves::Inner(p.r + tooth(d)),
                SettingKind::ThreadBar => Leaves::Outer(p.r - tooth(d)),
                SettingKind::Blade {
                    width,
                    corner_radius: c,
                } => Leaves::Inner(p.r + nose(d.min(width - d).min(c), c, 0.0)),
                SettingKind::Drill {
                    diameter,
                    point_deg,
                } => {
                    let cone = d * (point_deg / 2.0).to_radians().tan();
                    Leaves::Outer(cone.min(diameter / 2.0))
                }
                SettingKind::Centre {
                    pilot,
                    diameter,
                    depth,
                } => {
                    let point = (d * 59f64.to_radians().tan()).min(pilot / 2.0);
                    let cone = diameter / 2.0 - (depth - d) * 30f64.to_radians().tan();
                    Leaves::Outer(point.max(cone))
                }
            };
            match leaves {
                Leaves::Inner(r) if r < *outside => {
                    deepest = deepest.max(*outside - r);
                    *outside = r;
                }
                Leaves::Outer(r) if r > *hole => {
                    if !kind.axial() {
                        deepest = deepest.max(r.min(*outside) - *hole);
                    }
                    *hole = r;
                }
                _ => {}
            }
            if *hole >= *outside {
                *outside = 0.0;
            }
        }
        deepest
    }

    /// What a scanner with samples every `dz` writes, its z being `beam` off the work's, with
    /// IntuiSCAN's rule for the transition flag (`docs/runtime/README.md`: a step of more than
    /// 20 µm to the neighbour flags both) and `noise` (mm) alternating on the radius.
    pub fn scan(&self, dz: f64, beam: f64, noise: f64) -> MeasuredProfile {
        let per = (dz / GRID).round() as usize;
        let mut rows: Vec<(f64, f64, u32)> = Vec::new();
        for (k, c) in self.outside.chunks(per).enumerate() {
            let seen: Vec<f64> = c.iter().copied().filter(|r| *r > 0.0).collect();
            if seen.is_empty() {
                continue;
            }
            let wave = noise * [1.0, -0.6, 0.2, -0.9, 0.4][k % 5];
            let mean = seen.iter().sum::<f64>() / seen.len() as f64 + wave;
            rows.push((-(k as f64 + 0.5) * dz, mean, 0));
        }
        for k in 1..rows.len() {
            if (rows[k].1 - rows[k - 1].1).abs() > 0.020 {
                rows[k].2 |= 1;
                rows[k - 1].2 |= 1;
            }
        }
        let samples: Vec<serde_json::Value> = rows
            .iter()
            .map(|(z, r, f)| {
                serde_json::json!({"z": z + beam, "r_mean": r, "r_min": r, "r_max": r,
                    "runout": 0.0, "n": 40, "u95_um": 4000.0 * noise, "flags": f})
            })
            .collect();
        let text = serde_json::json!({"format": "intuiscan-profile-v1", "units": "mm",
            "axes": "ISO 841: z along spindle, r = radius", "calibration": "test", "source": "sim",
            "dz": dz, "u95_excludes": ["guideway", "datum-drift", "surface"], "samples": samples,
            "faces": [], "axial": {"slice_mm": dz, "u_per_mm_um": 0.0, "excludes": []},
            "warnings": []});
        MeasuredProfile::from_json(&text.to_string()).unwrap()
    }
}

/// Height over the tip of a 60 degree tooth with a flat of 0.05 mm.
fn tooth(d: f64) -> f64 {
    (d.abs() - 0.025).max(0.0) / 30f64.to_radians().tan()
}

/// Height over the imaginary tip of a rounded corner at distance `d` behind it, with an edge
/// rising at `deg` after the arc.
fn nose(d: f64, r: f64, deg: f64) -> f64 {
    let a = deg.to_radians();
    let tangent = r + r * a.sin();
    if d <= tangent {
        r - (r * r - (d - r) * (d - r)).max(0.0).sqrt()
    } else {
        r - r * a.cos() + (d - tangent) * a.tan()
    }
}
