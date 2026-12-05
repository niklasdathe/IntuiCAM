//! A 3D view of the part on the lathe: flat-shaded triangles drawn with egui's painter
//! (depth-sorted, back faces culled), so it runs unchanged on every eframe backend and
//! in the browser. Drag to orbit, scroll to zoom.

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::DVec3;

/// Camera around the part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// Rotation about the vertical screen axis (rad).
    pub yaw: f64,
    /// Tilt (rad).
    pub pitch: f64,
    /// Zoom factor (1 = fit).
    pub zoom: f64,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: -0.6,
            pitch: 0.45,
            zoom: 1.0,
        }
    }
}

/// A line drawn over the part (stock outline, axis), in the same coordinates.
pub struct Overlay {
    /// Points of the polyline.
    pub points: Vec<DVec3>,
    /// Colour.
    pub color: Color32,
    /// Width in points.
    pub width: f32,
}

/// Triangles prepared for drawing, and the last drawn picture.
pub struct MeshView {
    tris: Vec<[DVec3; 3]>,
    normals: Vec<DVec3>,
    centre: DVec3,
    radius: f64,
    color: Color32,
    cached: Option<(Orbit, Rect, Arc<Mesh>)>,
}

impl MeshView {
    /// Prepares `mesh` (coordinates in mm) for drawing in `color`.
    #[must_use]
    pub fn new(mesh: &TriMesh, color: Color32) -> Self {
        let tris: Vec<[DVec3; 3]> = mesh.triangle_points().collect();
        let normals = tris
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).normalize_or_zero())
            .collect();
        let b = mesh.bounds();
        Self {
            tris,
            normals,
            centre: (b.min + b.max) * 0.5,
            radius: ((b.max - b.min).length() * 0.5).max(1.0),
            color,
            cached: None,
        }
    }
}

/// Screen axes for an orbit: right, up and towards the viewer, in model coordinates.
/// The spindle axis (model z) lies along the screen's horizontal at yaw 0, as on a
/// lathe seen from the front: chuck on the left, tailstock on the right.
fn axes(o: &Orbit) -> (DVec3, DVec3, DVec3) {
    // at rest: right = +z (spindle, towards the tailstock), up = +x, towards the viewer
    // = +y (right × up); yaw turns about up, pitch then tilts about right
    let (r0, u0, t0) = (DVec3::Z, DVec3::X, DVec3::Y);
    let (sy, cy) = o.yaw.sin_cos();
    let (sp, cp) = o.pitch.sin_cos();
    let right = r0 * cy + t0 * sy;
    let t = t0 * cy - r0 * sy;
    let toward = t * cp + u0 * sp;
    let up = u0 * cp - t * sp;
    (right, up, toward)
}

/// Draws the view in the available space; returns `true` while the user interacts.
pub fn show(ui: &mut Ui, view: &mut MeshView, orbit: &mut Orbit, overlays: &[Overlay]) -> bool {
    let size = ui.available_size().max(Vec2::splat(64.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    if resp.dragged() {
        let d = resp.drag_delta();
        orbit.yaw += f64::from(d.x) * 0.008;
        orbit.pitch = (orbit.pitch + f64::from(d.y) * 0.008).clamp(-1.5, 1.5);
    }
    if resp.hovered() {
        let s = ui.input(|i| i.smooth_scroll_delta.y);
        if s != 0.0 {
            orbit.zoom = (orbit.zoom * (1.0 + f64::from(s) * 0.002)).clamp(0.2, 20.0);
        }
    }
    if resp.double_clicked() {
        *orbit = Orbit::default();
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_rgb(236, 239, 243));

    let (right, up, toward) = axes(orbit);
    let scale = f64::from(rect.width().min(rect.height())) * 0.45 / view.radius * orbit.zoom;
    let c = rect.center();
    let centre = view.centre;
    let project = move |p: DVec3| -> Pos2 {
        let d = p - centre;
        Pos2::new(
            c.x + (d.dot(right) * scale) as f32,
            c.y - (d.dot(up) * scale) as f32,
        )
    };

    let fresh = matches!(&view.cached, Some((o, r, _)) if o == orbit && *r == rect);
    if !fresh {
        let light = (toward * 0.6 + up * 0.5 + right * 0.3).normalize();
        let mut order: Vec<(f64, usize)> = view
            .normals
            .iter()
            .enumerate()
            .filter(|(_, n)| n.dot(toward) > 0.0)
            .map(|(i, _)| {
                let [a, b, c] = view.tris[i];
                ((a + b + c).dot(toward), i)
            })
            .collect();
        order.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(order.len() * 3);
        mesh.reserve_triangles(order.len());
        let [r0, g0, b0, _] = view.color.to_array();
        for (_, i) in order {
            let shade = 0.35 + 0.65 * view.normals[i].dot(light).max(0.0);
            let col = Color32::from_rgb(
                (f64::from(r0) * shade) as u8,
                (f64::from(g0) * shade) as u8,
                (f64::from(b0) * shade) as u8,
            );
            let base = mesh.vertices.len() as u32;
            for p in view.tris[i] {
                mesh.colored_vertex(project(p), col);
            }
            mesh.add_triangle(base, base + 1, base + 2);
        }
        view.cached = Some((*orbit, rect, Arc::new(mesh)));
    }
    if let Some((_, _, mesh)) = &view.cached {
        painter.add(Shape::Mesh(mesh.clone()));
    }
    for o in overlays {
        let pts: Vec<Pos2> = o.points.iter().map(|p| project(*p)).collect();
        painter.add(Shape::line(pts, Stroke::new(o.width, o.color)));
    }
    resp.dragged() || resp.hovered()
}

/// A circle of radius `r` about the z axis at `z`, as an overlay polyline.
#[must_use]
pub fn ring(z: f64, r: f64) -> Vec<DVec3> {
    (0..=96)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / 96.0;
            DVec3::new(r * a.cos(), r * a.sin(), z)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference: ISO 841 / DIN 66217 lathe axes seen from the front: +Z along the
    // spindle to the right (towards the tailstock), +X up; the screen basis must stay
    // orthonormal and right-handed (right × up = towards the viewer) at any orbit.
    #[test]
    fn camera_follows_iso_841_and_stays_right_handed() {
        let rest = Orbit {
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
        };
        let (r, u, t) = axes(&rest);
        assert!((r - DVec3::Z).length() < 1e-12 && (u - DVec3::X).length() < 1e-12);
        assert!((t - DVec3::Y).length() < 1e-12);
        for (yaw, pitch) in [(0.3, -0.7), (-2.0, 1.2), (3.0, 0.1)] {
            let (r, u, t) = axes(&Orbit {
                yaw,
                pitch,
                zoom: 1.0,
            });
            for v in [r, u, t] {
                assert!((v.length() - 1.0).abs() < 1e-12);
            }
            assert!(r.dot(u).abs() < 1e-12 && r.dot(t).abs() < 1e-12 && u.dot(t).abs() < 1e-12);
            assert!((r.cross(u) - t).length() < 1e-12);
        }
    }
}
