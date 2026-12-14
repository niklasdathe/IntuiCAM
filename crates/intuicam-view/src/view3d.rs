//! A 3D view of the part on the lathe: flat-shaded triangles drawn with egui's painter
//! (depth-sorted, back faces culled), so it runs unchanged on every eframe backend and
//! in the browser. Drag to orbit, scroll to zoom, click to pick a face or an edge
//! ([`Hit`]); faces can be tinted ([`MeshView::set_tints`]) to show what is selected.

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3};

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

impl Orbit {
    /// The machine seen from the front, a little from above and from the tailstock side.
    pub const MACHINE: Orbit = Orbit {
        yaw: -0.35,
        pitch: 0.35,
        zoom: 1.0,
    };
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
    /// Colour of each triangle where it is not `color`, and what it was made for.
    tints: Vec<Option<Color32>>,
    tint_key: u64,
    cached: Option<(Orbit, Rect, u64, Arc<Mesh>)>,
}

/// A point of the part under the pointer, in the mesh's coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// Where the ray meets the surface.
    pub point: DVec3,
    /// Outward unit normal of the triangle met.
    pub normal: DVec3,
}

/// What the view reports after drawing.
#[derive(Debug, Clone, Copy, Default)]
pub struct ViewResponse {
    /// The surface under the pointer.
    pub hover: Option<Hit>,
    /// The surface clicked this frame (a click, not the end of a drag).
    pub clicked: Option<Hit>,
    /// A click on empty background this frame.
    pub clicked_empty: bool,
    /// Screen points per mm at the current zoom.
    pub scale: f64,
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
            tints: Vec::new(),
            tint_key: 0,
            cached: None,
        }
    }

    /// Tints the triangles `tint` gives a colour for (from each triangle's centroid and
    /// outward normal); recomputed only when `key` changes.
    pub fn set_tints(&mut self, key: u64, tint: impl Fn(DVec3, DVec3) -> Option<Color32>) {
        if key == self.tint_key && self.tints.len() == self.tris.len() {
            return;
        }
        self.tints = self
            .tris
            .iter()
            .zip(&self.normals)
            .map(|([a, b, c], n)| tint((*a + *b + *c) / 3.0, *n))
            .collect();
        self.tint_key = key;
    }

    /// The front-most triangle under screen point `pos` (front faces only, as drawn).
    fn pick(&self, pos: Pos2, project: impl Fn(DVec3) -> Pos2, toward: DVec3) -> Option<Hit> {
        let mut best: Option<(f64, Hit)> = None;
        for (t, n) in self.tris.iter().zip(&self.normals) {
            if n.dot(toward) <= 0.0 {
                continue;
            }
            let [a, b, c] = t.map(&project);
            let Some((l0, l1, l2)) = barycentric(pos, a, b, c) else {
                continue;
            };
            let point = t[0] * l0 + t[1] * l1 + t[2] * l2;
            let depth = point.dot(toward);
            if best.as_ref().is_none_or(|(d, _)| depth > *d) {
                best = Some((depth, Hit { point, normal: *n }));
            }
        }
        best.map(|(_, h)| h)
    }
}

/// Barycentric coordinates of `p` in the screen triangle `a b c`, when it lies inside.
fn barycentric(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> Option<(f64, f64, f64)> {
    let (px, py) = (f64::from(p.x), f64::from(p.y));
    let (ax, ay, bx, by, cx, cy) = (
        f64::from(a.x),
        f64::from(a.y),
        f64::from(b.x),
        f64::from(b.y),
        f64::from(c.x),
        f64::from(c.y),
    );
    let det = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
    if det.abs() < 1e-12 {
        return None;
    }
    let l1 = ((px - ax) * (cy - ay) - (cx - ax) * (py - ay)) / det;
    let l2 = ((bx - ax) * (py - ay) - (px - ax) * (by - ay)) / det;
    let l0 = 1.0 - l1 - l2;
    (l0 >= 0.0 && l1 >= 0.0 && l2 >= 0.0).then_some((l0, l1, l2))
}

/// Screen axes for an orbit: right, up and towards the viewer, in model coordinates.
/// The spindle axis (model z) lies along the screen's horizontal at yaw 0, as on a
/// lathe seen from the front: chuck on the left, tailstock on the right.
fn axes(o: &Orbit) -> (DVec3, DVec3, DVec3) {
    // at rest: right = +z (spindle, towards the tailstock), up = +x, towards the viewer
    // = +y (right × up); yaw turns about up, pitch then tilts about right
    axes_from(o, DVec3::Z, DVec3::X)
}

/// [`axes`] with the screen's right and up at rest given (orthonormal).
fn axes_from(o: &Orbit, r0: DVec3, u0: DVec3) -> (DVec3, DVec3, DVec3) {
    let t0 = r0.cross(u0);
    let (sy, cy) = o.yaw.sin_cos();
    let (sp, cp) = o.pitch.sin_cos();
    let right = r0 * cy + t0 * sy;
    let t = t0 * cy - r0 * sy;
    let toward = t * cp + u0 * sp;
    let up = u0 * cp - t * sp;
    (right, up, toward)
}

/// The screen projection of `view` in `rect` for an orbit: the projection, the
/// direction towards the viewer and the scale (screen points per mm).
fn projection(view: &MeshView, orbit: &Orbit, rect: Rect) -> (impl Fn(DVec3) -> Pos2, DVec3, f64) {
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
    (project, toward, scale)
}

/// The surface of `view` under screen point `pos`, drawn in `rect` from `orbit`.
#[must_use]
pub fn pick_at(view: &MeshView, orbit: &Orbit, rect: Rect, pos: Pos2) -> Option<Hit> {
    let (project, toward, _) = projection(view, orbit, rect);
    view.pick(pos, project, toward)
}

/// Draws the view in the available space, and reports what is under the pointer.
pub fn show(
    ui: &mut Ui,
    view: &mut MeshView,
    orbit: &mut Orbit,
    overlays: &[Overlay],
) -> ViewResponse {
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
    painter.rect_filled(
        rect,
        0.0,
        intuicam_theme::current(ui.ctx()).view.background_3d.c(),
    );

    let (right, up, toward) = axes(orbit);
    let (project, _, scale) = projection(view, orbit, rect);

    let key = view.tint_key;
    let fresh = matches!(&view.cached, Some((o, r, k, _)) if o == orbit && *r == rect && *k == key);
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
        for (_, i) in order {
            let base_colour = view.tints.get(i).copied().flatten().unwrap_or(view.color);
            let [r0, g0, b0, _] = base_colour.to_array();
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
        view.cached = Some((*orbit, rect, key, Arc::new(mesh)));
    }
    if let Some((_, _, _, mesh)) = &view.cached {
        painter.add(Shape::Mesh(mesh.clone()));
    }
    for o in overlays {
        let pts: Vec<Pos2> = o.points.iter().map(|p| project(*p)).collect();
        painter.add(Shape::line(pts, Stroke::new(o.width, o.color)));
    }
    let hover = if resp.dragged() {
        None
    } else {
        resp.hover_pos().and_then(|p| pick_at(view, orbit, rect, p))
    };
    let clicked = resp.clicked().then_some(hover).flatten();
    ViewResponse {
        hover,
        clicked,
        clicked_empty: resp.clicked() && clicked.is_none(),
        scale,
    }
}

/// A part of a 3D scene: triangles in the part's own coordinates, their outward normals
/// and a colour. Placed in the scene by a transform each frame ([`Placed`]).
#[derive(Debug, Clone)]
pub struct PartMesh {
    tris: Vec<[DVec3; 3]>,
    normals: Vec<DVec3>,
    /// Base colour (shaded by the light).
    pub color: Color32,
}

impl PartMesh {
    /// The triangles of `mesh` in `color`.
    #[must_use]
    pub fn new(mesh: &TriMesh, color: Color32) -> Self {
        Self::from_tris(mesh.triangle_points().collect(), color)
    }

    /// Triangles wound counter-clockwise seen from outside, in `color`.
    #[must_use]
    pub fn from_tris(tris: Vec<[DVec3; 3]>, color: Color32) -> Self {
        let normals = tris
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).normalize_or_zero())
            .collect();
        Self {
            tris,
            normals,
            color,
        }
    }

    /// Number of triangles.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tris.len()
    }

    /// `true` without triangles.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }
}

/// A part where it stands this frame.
pub struct Placed<'a> {
    /// The part.
    pub part: &'a PartMesh,
    /// Part coordinates → scene coordinates.
    pub transform: DMat4,
}

/// How a scene stands at rest: its directions that point right and up on the screen
/// (orthonormal); the viewer looks from `right × up`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Upright {
    /// Scene direction to the screen's right at rest.
    pub right: DVec3,
    /// Scene direction up the screen at rest.
    pub up: DVec3,
}

impl Upright {
    /// The part frame as the part view shows it: `+Z` right, `+X` up.
    pub const PART: Upright = Upright {
        right: DVec3::Z,
        up: DVec3::X,
    };
    /// A lathe as it stands in the shop, in the machine frame of `MachineAssembly`
    /// (`Y = Z × X` points down to the bed): `+Z` right, `−Y` up, seen from `+X`, the
    /// side of the cross slide and the tool.
    pub const MACHINE: Upright = Upright {
        right: DVec3::Z,
        up: DVec3::NEG_Y,
    };
}

/// Draws `parts` (depth-sorted together, back faces culled, flat-shaded) seen from
/// `orbit` about `centre`, `radius` mm filling the view at zoom 1, the scene standing as
/// `upright` says at rest; drag to orbit, scroll to zoom, double-click to reset.
#[allow(clippy::too_many_arguments)]
pub fn show_scene(
    ui: &mut Ui,
    orbit: &mut Orbit,
    upright: Upright,
    centre: DVec3,
    radius: f64,
    parts: &[Placed<'_>],
    overlays: &[Overlay],
) {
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
        *orbit = Orbit::MACHINE;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        0.0,
        intuicam_theme::current(ui.ctx()).view.background_3d.c(),
    );
    let (right, up, toward) = axes_from(orbit, upright.right, upright.up);
    let scale = f64::from(rect.width().min(rect.height())) * 0.45 / radius.max(1.0) * orbit.zoom;
    let c = rect.center();
    let project = |p: DVec3| -> Pos2 {
        let d = p - centre;
        Pos2::new(
            c.x + (d.dot(right) * scale) as f32,
            c.y - (d.dot(up) * scale) as f32,
        )
    };
    let light = (toward * 0.6 + up * 0.5 + right * 0.3).normalize();
    // (depth, part, triangle, world points, world normal)
    let mut order: Vec<(f64, usize, [DVec3; 3], DVec3)> = Vec::new();
    for (k, placed) in parts.iter().enumerate() {
        let m = placed.transform;
        for (t, n) in placed.part.tris.iter().zip(&placed.part.normals) {
            let n = m.transform_vector3(*n);
            if n.dot(toward) <= 0.0 {
                continue;
            }
            let w = t.map(|p| m.transform_point3(p));
            order.push(((w[0] + w[1] + w[2]).dot(toward), k, w, n));
        }
    }
    order.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(order.len() * 3);
    mesh.reserve_triangles(order.len());
    for (_, k, w, n) in order {
        let [r0, g0, b0, _] = parts[k].part.color.to_array();
        let shade = 0.35 + 0.65 * n.normalize_or_zero().dot(light).max(0.0);
        let col = Color32::from_rgb(
            (f64::from(r0) * shade) as u8,
            (f64::from(g0) * shade) as u8,
            (f64::from(b0) * shade) as u8,
        );
        let base = mesh.vertices.len() as u32;
        for p in w {
            mesh.colored_vertex(project(p), col);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    painter.add(Shape::Mesh(Arc::new(mesh)));
    for o in overlays {
        let pts: Vec<Pos2> = o.points.iter().map(|p| project(*p)).collect();
        painter.add(Shape::line(pts, Stroke::new(o.width, o.color)));
    }
}

/// The surface of a region of the `(z, r)` half-plane turned about the `z` axis in
/// `segments` steps (each ring of the region a band of quads; edges on the axis give no
/// surface), wound outwards whatever the rings' orientation.
#[must_use]
pub fn revolve_region(region: &geo::MultiPolygon<f64>, segments: usize) -> Vec<[DVec3; 3]> {
    let n = segments.max(3);
    let mut out = Vec::new();
    let ring_at = |z: f64, r: f64, k: usize| {
        let a = std::f64::consts::TAU * k as f64 / n as f64;
        DVec3::new(r * a.cos(), r * a.sin(), z)
    };
    for poly in &region.0 {
        let rings = std::iter::once(poly.exterior()).chain(poly.interiors());
        for (idx, ring) in rings.enumerate() {
            let pts: Vec<(f64, f64)> = ring.coords().map(|c| (c.x, c.y)).collect();
            if pts.len() < 4 {
                continue;
            }
            // signed area in (z, r): > 0 counter-clockwise
            let area: f64 = pts
                .windows(2)
                .map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1)
                .sum::<f64>()
                * 0.5;
            // the exterior counter-clockwise and holes clockwise put the material on the
            // left of each edge; flip where the ring runs the other way
            let ccw_wanted = idx == 0;
            let flip = (area > 0.0) != ccw_wanted;
            for w in pts.windows(2) {
                let (mut a, mut b) = (w[0], w[1]);
                if flip {
                    std::mem::swap(&mut a, &mut b);
                }
                if a.1.abs() < 1e-9 && b.1.abs() < 1e-9 {
                    continue;
                }
                for k in 0..n {
                    let (pa0, pa1) = (ring_at(a.0, a.1, k), ring_at(a.0, a.1, k + 1));
                    let (pb0, pb1) = (ring_at(b.0, b.1, k), ring_at(b.0, b.1, k + 1));
                    // material on the left of a → b in (z, r): the outward normal is
                    // (dr, -dz) turned about the axis
                    out.push([pa0, pb0, pb1]);
                    out.push([pa0, pb1, pa1]);
                }
            }
        }
    }
    // keep only triangles with an area (the axis collapses some)
    out.retain(|[a, b, c]| (*b - *a).cross(*c - *a).length_squared() > 1e-18);
    out
}

/// A flat polygon of the `(z, r)` half-plane given a thickness `2·half` along `y`: a
/// prism (both faces and the walls), in the plane `y = 0` of the tool's frame.
#[must_use]
pub fn extrude_zr(poly: &[intuicam_geom::lathe::Zr], half: f64) -> Vec<[DVec3; 3]> {
    use geo::TriangulateEarcut;
    if poly.len() < 3 {
        return Vec::new();
    }
    let mut coords: Vec<geo::Coord<f64>> =
        poly.iter().map(|p| geo::Coord { x: p.z, y: p.r }).collect();
    coords.push(coords[0]);
    let gp = geo::Polygon::new(geo::LineString::new(coords), vec![]);
    let area: f64 = poly
        .iter()
        .zip(poly.iter().cycle().skip(1))
        .map(|(a, b)| a.z * b.r - b.z * a.r)
        .sum::<f64>()
        * 0.5;
    let p3 = |z: f64, r: f64, y: f64| DVec3::new(r, y, z);
    let mut out = Vec::new();
    for t in gp.earcut_triangles() {
        let [a, b, c] = [t.v1(), t.v2(), t.v3()];
        // (z, r) → (x = r, z = z) mirrors the plane; the face at +y looks along +y
        let top = [p3(a.x, a.y, half), p3(b.x, b.y, half), p3(c.x, c.y, half)];
        let n = (top[1] - top[0]).cross(top[2] - top[0]);
        if n.y >= 0.0 {
            out.push(top);
            out.push([
                p3(a.x, a.y, -half),
                p3(c.x, c.y, -half),
                p3(b.x, b.y, -half),
            ]);
        } else {
            out.push([top[0], top[2], top[1]]);
            out.push([
                p3(a.x, a.y, -half),
                p3(b.x, b.y, -half),
                p3(c.x, c.y, -half),
            ]);
        }
    }
    let n = poly.len();
    for i in 0..n {
        let (a, b) = if area > 0.0 {
            (poly[i], poly[(i + 1) % n])
        } else {
            (poly[(i + 1) % n], poly[i])
        };
        let (a0, a1) = (p3(a.z, a.r, -half), p3(a.z, a.r, half));
        let (b0, b1) = (p3(b.z, b.r, -half), p3(b.z, b.r, half));
        // the wall faces away from the polygon's inside
        // a → b runs counter-clockwise in (z, r): outward is (dr, −dz) there, which is
        // x = −dz, z = dr here
        let outward = DVec3::new(-(b.z - a.z), 0.0, b.r - a.r);
        let quad = [[a0, b1, b0], [a0, a1, b1]];
        for mut tri in quad {
            let nrm = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
            if nrm.dot(outward) < 0.0 {
                tri.swap(1, 2);
            }
            out.push(tri);
        }
    }
    out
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
    use intuicam_geom::lathe::Zr;
    use intuicam_geom::mesh::revolve;
    use intuicam_geom::Frame;

    // Reference: closed form. A Ø20 × 40 bar seen from the front at rest (ISO 841: +X
    // up, the viewer on +Y): the ray through the centre of the view meets the cylinder
    // at y = R·cos(π/n) or more (between a facet's chord and the circle), its normal
    // +Y within half a facet's angle; a point above the bar is background.
    #[test]
    fn a_click_meets_the_nearest_surface() {
        let n = 128;
        let section = [
            Zr::new(0.0, 10.0),
            Zr::new(-40.0, 10.0),
            Zr::new(-40.0, 0.0),
            Zr::new(0.0, 0.0),
        ];
        let mesh = revolve(&section, n, &Frame::WORLD);
        assert!(mesh.volume() > 0.0);
        let view = MeshView::new(&mesh, Color32::GRAY);
        let rest = Orbit {
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
        };
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0));
        let hit = pick_at(&view, &rest, rect, rect.center()).expect("the bar");
        let half = std::f64::consts::PI / n as f64;
        assert!(hit.point.y >= 10.0 * half.cos() - 1e-9 && hit.point.y <= 10.0 + 1e-9);
        assert!((hit.point.z + 20.0).abs() < 1e-3 && hit.point.x.abs() < 1e-3);
        assert!(hit.normal.dot(DVec3::Y) >= half.cos() - 1e-9);
        assert!(pick_at(&view, &rest, rect, Pos2::new(200.0, 5.0)).is_none());
    }

    fn signed_volume(tris: &[[DVec3; 3]]) -> f64 {
        tris.iter().map(|[a, b, c]| a.dot(b.cross(*c)) / 6.0).sum()
    }

    // Reference: closed form. A rectangle z ∈ [−10, 0], r ∈ [0, 5] turned about z in n
    // steps is a prism over a regular n-gon of circumradius 5: V = (n/2)·sin(2π/n)·r²·L
    // (positive: wound outwards). A tube r ∈ [2, 5] is the difference of two such prisms;
    // either orientation of the rings gives the same.
    #[test]
    fn revolved_region_has_the_polygon_prism_volume() {
        let n = 48;
        let k = n as f64 / 2.0 * (std::f64::consts::TAU / n as f64).sin();
        let rect = |r0: f64, r1: f64, ccw: bool| {
            let mut c = vec![(-10.0, r0), (0.0, r0), (0.0, r1), (-10.0, r1), (-10.0, r0)];
            if !ccw {
                c.reverse();
            }
            geo::Polygon::new(geo::LineString::from(c), vec![])
        };
        for ccw in [true, false] {
            let bar = geo::MultiPolygon(vec![rect(0.0, 5.0, ccw)]);
            let v = signed_volume(&revolve_region(&bar, n));
            assert!((v - k * 25.0 * 10.0).abs() < 1e-9, "{v}");
            let tube = geo::MultiPolygon(vec![rect(2.0, 5.0, ccw)]);
            let v = signed_volume(&revolve_region(&tube, n));
            assert!((v - k * (25.0 - 4.0) * 10.0).abs() < 1e-9, "{v}");
            // the same tube as a bar with a hole
            let outer = rect(0.0, 5.0, ccw).exterior().clone();
            let mut hole: Vec<(f64, f64)> = vec![
                (-8.0, 1.0),
                (-2.0, 1.0),
                (-2.0, 3.0),
                (-8.0, 3.0),
                (-8.0, 1.0),
            ];
            if ccw {
                hole.reverse();
            }
            let holed = geo::MultiPolygon(vec![geo::Polygon::new(
                outer,
                vec![geo::LineString::from(hole)],
            )]);
            let v = signed_volume(&revolve_region(&holed, n));
            assert!((v - k * (250.0 - (9.0 - 1.0) * 6.0)).abs() < 1e-9, "{v}");
        }
    }

    // Reference: closed form. A prism over a polygon of area A, 2h thick, has V = 2h·A
    // (positive: wound outwards), whichever way the polygon runs.
    #[test]
    fn extruded_outline_has_the_prism_volume() {
        let l = [
            Zr::new(0.0, 0.0),
            Zr::new(6.0, 0.0),
            Zr::new(6.0, 2.0),
            Zr::new(2.0, 2.0),
            Zr::new(2.0, 5.0),
            Zr::new(0.0, 5.0),
        ];
        let area = 6.0 * 2.0 + 2.0 * 3.0;
        let v = signed_volume(&extrude_zr(&l, 1.5));
        assert!((v - 3.0 * area).abs() < 1e-9, "{v}");
        let mut r = l.to_vec();
        r.reverse();
        let v = signed_volume(&extrude_zr(&r, 1.5));
        assert!((v - 3.0 * area).abs() < 1e-9, "{v}");
    }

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
