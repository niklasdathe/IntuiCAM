//! Renders for `intuicam verify`: one picture per finding.
//!
//! * [`section_svg`]: the setup's `(z, r)` half-section (ISO 841 axes, `z` to the right,
//!   `r` up): the part as modelled, the material the run leaves, the chuck face, the tool
//!   path of the seconds before the finding and where it happens.
//! * [`pose_png`]: the machine twin at the finding's pose, for a contact between machine
//!   parts: the two parts in colour, their neighbours grey, the contact point red. A small
//!   orthographic z-buffer rasteriser, no GPU.

use std::fmt::Write as _;

use intuicam_geom::lathe::Zr;
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;
use intuicam_nc::{MachineKinematics, MachineTrace, Moves};
use intuicam_project::verify::{VerifyFinding, VerifyReport};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The half-section around one finding (module docs).
#[must_use]
#[allow(clippy::too_many_lines)] // one drawing
pub fn section_svg(
    r: &VerifyReport,
    f: &VerifyFinding,
    work_zero: Zr,
    chuck_face: f64,
    stock_radius: f64,
) -> String {
    let is_op2 = f.setup == Some(2);
    let nominal: &[Zr] = if is_op2 && !r.setup2_nominal.is_empty() {
        &r.setup2_nominal
    } else {
        &r.nominal
    };
    let material = if is_op2 && r.setup2_material.is_some() {
        r.setup2_material.as_ref()
    } else {
        r.material.as_ref()
    };
    let trace = if is_op2 && r.setup2_trace.is_some() {
        r.setup2_trace.as_ref()
    } else {
        r.trace.as_ref()
    };

    // the window: the part and stock, the finding's spot and the tool there
    let mut lo = Zr::new(f64::INFINITY, 0.0);
    let mut hi = Zr::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut grow = |p: Zr| {
        lo.z = lo.z.min(p.z);
        hi.z = hi.z.max(p.z);
        hi.r = hi.r.max(p.r);
    };
    for p in nominal {
        grow(*p);
    }
    grow(Zr::new(chuck_face - 5.0, stock_radius + 2.0));
    if let Some(at) = f.at {
        grow(at);
    }
    let tool = f
        .machine_xz
        .map(|[x, z]| Zr::new(z - work_zero.z, x - work_zero.r));
    if let Some(t) = tool {
        grow(t);
    }
    let pad = 0.08 * (hi.z - lo.z).max(hi.r - lo.r).max(10.0);
    let (z0, z1, r1) = (lo.z - pad, hi.z + pad, hi.r + pad);
    let r0 = -0.15 * r1;
    let width = 960.0;
    let k = width / (z1 - z0);
    let plot_h = (r1 - r0) * k;
    let head = 74.0;
    let height = plot_h + head + 30.0;
    let px = |p: Zr| (k * (p.z - z0), head + k * (r1 - p.r));
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}" font-family="sans-serif" font-size="13">"#
    );
    s.push_str(r##"<rect width="100%" height="100%" fill="#fff"/>"##);
    // chuck: everything behind its face, up to the stock
    let (cx0, _) = px(Zr::new(z0, 0.0));
    let (cx1, cy1) = px(Zr::new(chuck_face, r1));
    let (_, cy0) = px(Zr::new(chuck_face, 0.0));
    if cx1 > cx0 {
        let _ = write!(
            s,
            r##"<rect x="{cx0:.1}" y="{cy1:.1}" width="{:.1}" height="{:.1}" fill="#e7e1d6"/><text x="{:.1}" y="{:.1}" fill="#8a7a5a">chuck</text>"##,
            cx1 - cx0,
            cy0 - cy1,
            cx0 + 6.0,
            cy1 + 16.0
        );
    }
    // material left by the run
    if let Some(m) = material {
        let mut d = String::new();
        for poly in &m.0 {
            for ring in std::iter::once(poly.exterior()).chain(poly.interiors()) {
                for (i, c) in ring.0.iter().enumerate() {
                    let (x, y) = px(Zr::new(c.x, c.y));
                    let _ = write!(d, "{}{x:.2},{y:.2} ", if i == 0 { "M" } else { "L" });
                }
                d.push('Z');
            }
        }
        let _ = write!(
            s,
            r##"<path d="{d}" fill="#b9c3cf" fill-rule="evenodd" stroke="#6b7785" stroke-width="0.6"/>"##
        );
    }
    // the part as modelled
    if !nominal.is_empty() {
        let mut d = String::new();
        for (i, p) in nominal.iter().enumerate() {
            let (x, y) = px(*p);
            let _ = write!(d, "{}{x:.2},{y:.2} ", if i == 0 { "M" } else { "L" });
        }
        d.push('Z');
        let _ = write!(
            s,
            r##"<path d="{d}" fill="none" stroke="#1f5fbf" stroke-width="1.4"/>"##
        );
    }
    // axis
    let (ax0, ay) = px(Zr::new(z0, 0.0));
    let (ax1, _) = px(Zr::new(z1, 0.0));
    let _ = write!(
        s,
        r##"<line x1="{ax0:.1}" y1="{ay:.1}" x2="{ax1:.1}" y2="{ay:.1}" stroke="#444" stroke-dasharray="12 3 2 3" stroke-width="0.8"/>"##
    );
    // tool path of the 4 s before the finding
    if let (Some(trace), Some(k0)) = (trace, f.sample) {
        tool_path(&mut s, trace, k0, work_zero, &px);
    }
    if let Some(t) = tool {
        let (x, y) = px(t);
        let _ = write!(
            s,
            r##"<path d="M{:.1},{y:.1}H{:.1}M{x:.1},{:.1}V{:.1}" stroke="#000" stroke-width="1.6"/><circle cx="{x:.1}" cy="{y:.1}" r="5" fill="none" stroke="#000" stroke-width="1.2"/>"##,
            x - 9.0,
            x + 9.0,
            y - 9.0,
            y + 9.0
        );
    }
    if let Some(at) = f.at {
        let (x, y) = px(at);
        let _ = write!(
            s,
            r##"<circle cx="{x:.1}" cy="{y:.1}" r="8" fill="none" stroke="#d62728" stroke-width="2.5"/>"##
        );
    }
    if let Some(at) = f.at {
        deviation_inset(&mut s, r, f.setup, at, width);
    }
    if let Some(run) = &f.run {
        if let Some(p) = run.point_b {
            // machine coordinates of the contact on the part hit, as a radius in the section
            let at = Zr::new(p[2] - work_zero.z, p[0].hypot(p[1]) - work_zero.r);
            let (x, y) = px(at);
            if (0.0..=width).contains(&x) {
                let _ = write!(
                    s,
                    r##"<circle cx="{x:.1}" cy="{y:.1}" r="8" fill="none" stroke="#d62728" stroke-width="2.5"/>"##
                );
            }
        }
    }
    // title
    let colour = match f.severity {
        intuicam_cam::Severity::Critical => "#b00020",
        intuicam_cam::Severity::Quality | intuicam_cam::Severity::Incomplete => "#9a6700",
        intuicam_cam::Severity::Info => "#333",
    };
    let setup_tag = f
        .setup
        .map_or_else(String::new, |n| format!("setup {n} · "));
    let _ = write!(
        s,
        r##"<text x="10" y="20" font-weight="bold" fill="{colour}">{setup_tag}{:?} · {} · {}</text>"##,
        f.severity,
        esc(f.stage.label()),
        esc(&f.kind)
    );
    let _ = write!(
        s,
        r##"<text x="10" y="40">{}</text>"##,
        esc(&truncate(&f.message, 140))
    );
    let line = match (f.line, &f.block, f.t_s) {
        (Some(l), Some(b), Some(t)) => format!("line {l}: {b}   (t = {t:.3} s)"),
        (Some(l), _, _) => format!("line {l}"),
        _ => "no program line".into(),
    };
    let _ = write!(
        s,
        r##"<text x="10" y="60" font-family="monospace">{}</text>"##,
        esc(&line)
    );
    let _ = write!(
        s,
        r##"<text x="10" y="{:.0}" fill="#555" font-size="11">blue: part as modelled · grey: material the run leaves · green: feed · red dashed: rapid · cross: tool reference point · red circle: finding · scale 1 mm = {k:.1} px</text>"##,
        height - 10.0
    );
    s.push_str("</svg>\n");
    s
}

/// A small chart in the top right: the deviation (µm, material left positive) of the
/// stations within 6 mm of `at`, along `z`.
fn deviation_inset(s: &mut String, r: &VerifyReport, setup: Option<u8>, at: Zr, width: f64) {
    let part_l = r.nominal.iter().map(|p| -p.z).fold(0.0_f64, f64::max);
    let flip = setup == Some(2) && part_l > 0.0;
    let at_op1 = if flip {
        Zr::new(-part_l - at.z, at.r)
    } else {
        at
    };
    // the face nearest the spot, away from its corners (a nose radius rounds them)
    let Some(face) = r
        .stations
        .iter()
        .min_by(|p, q| p.at.distance(at_op1).total_cmp(&q.at.distance(at_op1)))
        .and_then(|q| r.faces.iter().find(|f| f.face_index == q.face_index))
    else {
        return;
    };
    let corner = intuicam_cam::DeviationOptions::default().corner_zone_mm;
    let pts: Vec<(f64, f64)> = r
        .stations
        .iter()
        .filter(|q| {
            q.face_index == face.face_index
                && q.at.distance(face.from).min(q.at.distance(face.to)) >= corner
        })
        .filter_map(|q| {
            let z = if flip { -part_l - q.at.z } else { q.at.z };
            q.deviation_mm.map(|d| (z, 1e3 * d))
        })
        .collect();
    if pts.len() < 2 {
        return;
    }
    let (w, h, x0, y0) = (300.0, 130.0, width - 310.0, 80.0);
    let zmin = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let zmax = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let dmax = pts
        .iter()
        .map(|p| p.1.abs())
        .fold(1.0_f64, f64::max)
        .mul_add(1.15, 0.0);
    let zs = if zmax > zmin { zmax - zmin } else { 1.0 };
    let px = |z: f64, d: f64| {
        (
            x0 + 30.0 + (w - 40.0) * (z - zmin) / zs,
            y0 + h / 2.0 - (h / 2.0 - 12.0) * d / dmax,
        )
    };
    let _ = write!(
        s,
        r##"<rect x="{x0:.0}" y="{y0:.0}" width="{w:.0}" height="{h:.0}" fill="#fff" fill-opacity="0.92" stroke="#999"/>"##
    );
    let (lx0, ly) = px(zmin, 0.0);
    let (lx1, _) = px(zmax, 0.0);
    let _ = write!(
        s,
        r##"<line x1="{lx0:.1}" y1="{ly:.1}" x2="{lx1:.1}" y2="{ly:.1}" stroke="#1f5fbf"/><text x="{:.0}" y="{:.0}" font-size="11" fill="#333">face {}: deviation along z, µm (scale ±{dmax:.1}), + material left</text>"##,
        x0 + 6.0,
        y0 + h - 5.0,
        face.face_index
    );
    for (z, d) in pts {
        let (x, y) = px(z, d);
        let _ = write!(
            s,
            r##"<circle cx="{x:.1}" cy="{y:.1}" r="1.6" fill="#d62728"/>"##
        );
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{t}…")
    }
}

fn tool_path(
    s: &mut String,
    trace: &MachineTrace,
    k0: usize,
    work_zero: Zr,
    px: &dyn Fn(Zr) -> (f64, f64),
) {
    let a = k0.saturating_sub(4000);
    let b = (k0 + 1).min(trace.samples.len());
    let mut runs: Vec<(bool, String)> = Vec::new();
    for q in trace.samples[a..b].iter().step_by(4) {
        let rapid = matches!(q.motion_type, 1 | 4);
        let (x, y) = px(Zr::new(q.z_mm - work_zero.z, q.x_mm - work_zero.r));
        match runs.last_mut() {
            Some((r, d)) if *r == rapid => {
                let _ = write!(d, "L{x:.1},{y:.1} ");
            }
            _ => {
                let mut d = String::new();
                let _ = write!(d, "M{x:.1},{y:.1} ");
                runs.push((rapid, d));
            }
        }
    }
    for (rapid, d) in runs {
        let style = if rapid {
            r##"stroke="#d62728" stroke-dasharray="5 3""##
        } else {
            r##"stroke="#2ca02c""##
        };
        let _ = write!(
            s,
            r#"<path d="{d}" fill="none" {style} stroke-width="1.2"/>"#
        );
    }
}

/// One part of the twin for [`pose_png`].
pub struct PosedBody<'a> {
    /// `group/label`.
    pub name: &'a str,
    /// How it moves.
    pub moves: Moves,
    /// At pose zero, twin frame.
    pub mesh: &'a TriMesh,
    /// Where it was moved to by hand at that moment, from its place at pose zero.
    pub shift: DVec3,
}

/// The twin at sample `k` of `trace`, looking at the contact of finding `f` (module docs).
/// A PNG; `None` if the finding has no contact point.
#[must_use]
#[allow(
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn pose_png(
    bodies: &[PosedBody<'_>],
    (up0, front): (DVec3, DVec3),
    kin: &MachineKinematics,
    trace: &MachineTrace,
    f: &VerifyFinding,
) -> Option<Vec<u8>> {
    let run = f.run.as_ref()?;
    let pa = run.point_a?;
    let s = trace.samples.get(run.sample)?;
    let pose = kin.pose(s);
    // the contact in the twin's frame (machine Z minus the jaw face)
    let c = DVec3::new(pa[0], pa[1], pa[2] - kin.jaw_face_z_mm);
    let (w, h) = (1200usize, 800usize);
    // camera: orthographic, from the operator's side (`front`) and above (`up0`), the
    // tailstock to the right
    let (up0, front) = (up0.normalize(), front.normalize());
    let dir = (0.62 * front + 0.55 * up0 + 0.56 * DVec3::Z).normalize(); // towards the viewer
    let right = up0.cross(dir).normalize();
    let up = dir.cross(right);
    let half_w = 170.0;
    let scale = (w as f64 / 2.0) / half_w;
    let project = |p: DVec3| {
        let d = p - c;
        (
            w as f64 / 2.0 + scale * d.dot(right),
            h as f64 / 2.0 - scale * d.dot(up),
            d.dot(dir),
        )
    };
    let mut depth = vec![f64::NEG_INFINITY; w * h];
    let mut rgb = vec![[250u8, 250, 250]; w * h];
    // the two parts that meet, alone: shown through what hides them
    let mut depth_hit = vec![f64::NEG_INFINITY; w * h];
    let mut rgb_hit = vec![[0u8; 3]; w * h];
    let light = (0.3 * front + 0.8 * up0 + 0.5 * DVec3::Z).normalize();
    // The check takes a spindle part as the solid it sweeps, so a contact with one happens
    // at whatever angle the part has when it passes: turn the spindle so that the part hit
    // stands at the contact's angle (at the trace's own angle otherwise).
    let is = |b: &PosedBody<'_>, n: &str| b.name == n || b.name.ends_with(&format!("/{n}"));
    let hit = bodies
        .iter()
        .find(|b| b.moves == Moves::Spindle && (is(b, &run.a) || is(b, &run.b)));
    let angle = hit.map_or(pose.spindle_angle_rad, |b| {
        let n = b.mesh.positions.len().max(1) as f64;
        let (sx, sy) = b
            .mesh
            .positions
            .iter()
            .fold((0.0, 0.0), |(x, y), p| (x + p.x, y + p.y));
        let pb = run.point_b.unwrap_or(pa);
        pb[1].atan2(pb[0]) - (sy / n).atan2(sx / n)
    });
    let (cos_a, sin_a) = (angle.cos(), angle.sin());
    for b in bodies {
        let involved = is(b, &run.a) || is(b, &run.b);
        let base: [f64; 3] = if is(b, &run.a) {
            [232.0, 126.0, 34.0]
        } else if is(b, &run.b) {
            [52.0, 120.0, 200.0]
        } else {
            [175.0, 175.0, 172.0]
        };
        let t = match b.moves {
            Moves::Fixed | Moves::Spindle => DVec3::ZERO,
            Moves::CarriageZ => DVec3::new(0.0, 0.0, pose.z),
            Moves::CrossSlideX => DVec3::new(pose.x, 0.0, pose.z),
        };
        let place = |p: DVec3| {
            let p = if b.moves == Moves::Spindle {
                DVec3::new(cos_a * p.x - sin_a * p.y, sin_a * p.x + cos_a * p.y, p.z)
            } else {
                p
            };
            p + t + b.shift
        };
        for tri in &b.mesh.triangles {
            let v = tri.map(|i| place(b.mesh.positions[i as usize]));
            let n = (v[1] - v[0]).cross(v[2] - v[0]);
            let len = n.length();
            if len == 0.0 {
                continue;
            }
            let n = n / len;
            let shade = 0.35 + 0.65 * n.dot(light).abs();
            let col = base.map(|x| (x * shade).clamp(0.0, 255.0) as u8);
            let p = v.map(project);
            let minx = p
                .iter()
                .map(|q| q.0)
                .fold(f64::INFINITY, f64::min)
                .floor()
                .max(0.0);
            let maxx = p
                .iter()
                .map(|q| q.0)
                .fold(f64::NEG_INFINITY, f64::max)
                .ceil()
                .min(w as f64 - 1.0);
            let miny = p
                .iter()
                .map(|q| q.1)
                .fold(f64::INFINITY, f64::min)
                .floor()
                .max(0.0);
            let maxy = p
                .iter()
                .map(|q| q.1)
                .fold(f64::NEG_INFINITY, f64::max)
                .ceil()
                .min(h as f64 - 1.0);
            if minx > maxx || miny > maxy {
                continue;
            }
            let area =
                (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
            if area.abs() < 1e-12 {
                continue;
            }
            for y in (miny as usize)..=(maxy as usize) {
                for x in (minx as usize)..=(maxx as usize) {
                    let (qx, qy) = (x as f64 + 0.5, y as f64 + 0.5);
                    let w0 = ((p[1].0 - qx) * (p[2].1 - qy) - (p[2].0 - qx) * (p[1].1 - qy)) / area;
                    let w1 = ((p[2].0 - qx) * (p[0].1 - qy) - (p[0].0 - qx) * (p[2].1 - qy)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = w0 * p[0].2 + w1 * p[1].2 + w2 * p[2].2;
                    let i = y * w + x;
                    if z > depth[i] {
                        depth[i] = z;
                        rgb[i] = col;
                    }
                    if involved && z > depth_hit[i] {
                        depth_hit[i] = z;
                        rgb_hit[i] = col;
                    }
                }
            }
        }
    }
    for i in 0..w * h {
        if depth_hit[i] > f64::NEG_INFINITY && depth_hit[i] < depth[i] - 1e-6 {
            let (a, b) = (rgb_hit[i], rgb[i]);
            rgb[i] = [0, 1, 2].map(|k| ((u16::from(a[k]) * 3 + u16::from(b[k]) * 2) / 5) as u8);
        }
    }
    // the contact: a red ring on top
    let (cx, cy, _) = project(c);
    for y in 0..h {
        for x in 0..w {
            let d = (x as f64 + 0.5 - cx).hypot(y as f64 + 0.5 - cy);
            if (9.0..=13.0).contains(&d) {
                rgb[y * w + x] = [214, 39, 40];
            }
        }
    }
    Some(png(w, h, &rgb))
}

/// An 8-bit RGB PNG (ISO/IEC 15948:2004): signature, IHDR, one zlib IDAT, IEND.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn png(w: usize, h: usize, rgb: &[[u8; 3]]) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::with_capacity(h * (1 + 3 * w));
    for row in rgb.chunks(w) {
        raw.push(0); // filter: none
        for p in row {
            raw.extend_from_slice(p);
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&raw).expect("in memory");
    let idat = z.finish().expect("in memory");
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = Vec::with_capacity(4 + data.len());
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &idat);
    chunk(b"IEND", &[]);
    out
}

/// CRC-32 of ISO/IEC 15948:2004 Annex D (polynomial 0xEDB88320, reflected).
fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

#[cfg(test)]
mod tests {
    // Reference: ISO/IEC 15948:2004 Annex D, the check value of CRC-32 over the nine ASCII
    // bytes "123456789" is 0xCBF43926.
    #[test]
    fn crc_matches_the_png_check_value() {
        assert_eq!(super::crc32(b"123456789"), 0xcbf4_3926);
    }

    // Reference: the IEND chunk of every PNG is the fixed 12 bytes 00 00 00 00 49 45 4E 44
    // AE 42 60 82 (ISO/IEC 15948:2004 §11.2.5).
    #[test]
    fn png_ends_with_the_fixed_iend_chunk() {
        let p = super::png(2, 1, &[[0, 0, 0], [255, 255, 255]]);
        assert_eq!(
            &p[p.len() - 12..],
            &[0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82]
        );
        assert_eq!(&p[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    }

    // Reference: ISO 841 / DIN 66217 two-setup datum transfer and Setup 2 section SVG
    // rendering: when `f.setup == Some(2)`, `section_svg` renders the Setup 2 contour,
    // material, and trace with a `setup 2` title prefix.
    #[test]
    fn section_svg_renders_setup_2_fields_and_title() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bytes = std::fs::read(root.join("assets/models/collar_shaft.step")).unwrap();
        let m = intuicam_io::read_model("collar_shaft.step", &bytes).unwrap();
        let mut job = intuicam_project::Job::new(intuicam_project::Settings {
            tools: intuicam_tooling::ToolLibrary::default_lathe(),
            ..intuicam_project::Settings::default()
        });
        job.set_part_with_faces("collar_shaft", m.merged(), m.faces.clone());
        let plan = job.plan().unwrap();
        let mat = plan.remaining_material();

        let mut report: super::VerifyReport = serde_json::from_str(
            r#"{
                "verdict": "refused",
                "setups": 2,
                "stages": [],
                "findings": [
                    {
                        "setup": 2,
                        "stage": "part",
                        "severity": "Critical",
                        "kind": "face",
                        "message": "face short",
                        "line": 3,
                        "block": null,
                        "t_s": null,
                        "sample": null,
                        "machine_xz": null,
                        "at": null,
                        "run": null
                    }
                ],
                "faces": [],
                "faces_not_verified": [],
                "sizes": null,
                "samples": 5,
                "run_time_s": 0.1
            }"#,
        )
        .unwrap();

        let mut f2 = report.findings[0].clone();
        f2.at = Some(intuicam_geom::lathe::Zr::new(0.0, 12.0));
        report.setup2_nominal = vec![
            intuicam_geom::lathe::Zr::new(0.0, 0.0),
            intuicam_geom::lathe::Zr::new(0.0, 12.0),
            intuicam_geom::lathe::Zr::new(-25.0, 12.0),
            intuicam_geom::lathe::Zr::new(-25.0, 0.0),
        ];
        report.setup2_material = Some(mat);
        report.setup2_trace = Some(
            intuicam_nc::MachineTrace::parse(
                "sample,t_s,x_mm,z_mm,spindle_revs,spindle_rpm,vel_mm_s,tool,line,motion_type,in_position\n\
                 0,0.0,15.0,2.0,0,1000,0,1,1,1,1\n\
                 1,0.1,12.0,-5.0,1,1000,0,1,2,2,1\n\
                 2,0.2,12.0,-15.0,2,1000,0,1,3,2,1\n\
                 3,0.3,12.0,-22.0,3,1000,0,1,4,2,1\n\
                 4,0.4,15.0,-22.0,4,1000,0,1,5,1,1\n",
            )
            .unwrap(),
        );

        let mut f1 = f2.clone();
        f1.setup = Some(1);
        let z0 = intuicam_geom::lathe::Zr::new(0.0, 0.0);
        let svg2 = super::section_svg(&report, &f2, z0, -80.0, 16.0);
        let svg1 = super::section_svg(&report, &f1, z0, -80.0, 16.0);
        assert!(
            svg2.contains("setup 2 · "),
            "expected 'setup 2 · ' in SVG title"
        );
        assert!(
            svg1.contains("setup 1 · "),
            "expected 'setup 1 · ' in SVG title"
        );
        assert!(!svg1.contains("setup 2"), "unexpected 'setup 2' in Op1 SVG");
        assert_ne!(svg1, svg2);
        assert!(
            svg2.matches("<path").count() > svg1.matches("<path").count(),
            "expected Setup 2 geometry paths in SVG"
        );
    }
}
