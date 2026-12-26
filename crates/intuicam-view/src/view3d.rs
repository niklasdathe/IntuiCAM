//! A 3D view of the part on the lathe: flat-shaded triangles, back faces culled, drawn on
//! the graphics card ([`crate::gpu`]). Where a front end has not set that up, egui's painter
//! draws them sorted by depth, which shows hidden triangles in places (issue #532). Drag to orbit, scroll to zoom, click to pick a face or an edge
//! ([`Hit`]); faces can be tinted ([`MeshView::set_tints`]) to show what is selected.

use std::sync::Arc;

use egui::epaint::Mesh;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use intuicam_geom::mesh::TriMesh;
use intuicam_geom::{DMat4, DVec3, SurfaceMesh};

use crate::finer::Finer;
use crate::gpu::Camera;

/// Share of the light that falls everywhere.
pub(crate) const AMBIENT: f64 = 0.35;
/// Share of the light that depends on how a surface faces it.
pub(crate) const DIFFUSE: f64 = 0.65;

/// Camera around the part.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orbit {
    /// Rotation about the vertical screen axis (rad).
    pub yaw: f64,
    /// Tilt (rad).
    pub pitch: f64,
    /// Zoom factor (1 = fit).
    pub zoom: f64,
    /// The point in the middle of the view, about which it turns: from the scene's centre,
    /// in radii of the scene, along its right, its up and towards the viewer at rest.
    pub focus: DVec3,
}

/// How far a 3D mouse's cap is pushed and turned, each from −1 to 1, in the axes of the USB
/// HID Usage Tables §4.2: `x` to the right, `y` towards the user, `z` down, and turns about
/// them by the right-hand rule.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cap {
    /// Push along the axes.
    pub push: DVec3,
    /// Turn about the axes.
    pub turn: DVec3,
}

/// Turning at a full turn of the cap (rad/s). This and the next two are our own choice: no
/// standard gives them, and they were not yet tried with a device.
const CAP_TURN: f64 = 2.5;
/// Shift at a full push of the cap (half views/s).
const CAP_SHIFT: f64 = 1.5;
/// Zoom at a full push of the cap (natural logarithm of the factor, 1/s).
const CAP_ZOOM: f64 = 1.5;

/// Tilt past which the view does not go (rad).
const MAX_PITCH: f64 = 1.5;

impl Orbit {
    /// Moves the scene for `dt` seconds as the hand moves the cap, as if it held the part:
    /// push right and it goes right, pull and it comes closer, twist and it turns. The
    /// spindle stays level, so tilting the cap sideways (`turn.y`) does nothing.
    pub fn follow(&mut self, cap: &Cap, dt: f64) {
        self.yaw -= cap.turn.z * CAP_TURN * dt;
        self.tilt(cap.turn.x * CAP_TURN * dt);
        self.zoom_by((cap.push.y * CAP_ZOOM * dt).exp());
        // the scene goes right, so the middle of the view moves left on it
        let (right, up, _) = axes_from(self, DVec3::X, DVec3::Y);
        let shift = (right * cap.push.x - up * cap.push.z) * (CAP_SHIFT * dt / self.zoom);
        self.focus = (self.focus - shift).clamp_length_max(1.0);
    }

    fn tilt(&mut self, by: f64) {
        self.pitch = (self.pitch + by).clamp(-MAX_PITCH, MAX_PITCH);
    }

    fn zoom_by(&mut self, factor: f64) {
        self.zoom = (self.zoom * factor).clamp(0.2, 20.0);
    }

    /// Drag to turn, scroll to zoom, double-click for `home`.
    fn follow_pointer(&mut self, ui: &Ui, resp: &egui::Response, home: Orbit) {
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw += f64::from(d.x) * 0.008;
            self.tilt(f64::from(d.y) * 0.008);
        }
        if resp.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta.y);
            if s != 0.0 {
                self.zoom_by(1.0 + f64::from(s) * 0.002);
            }
        }
        if resp.double_clicked() {
            *self = home;
        }
    }

    /// [`Orbit::focus`] in a scene that stands `upright`, `radius` mm large.
    fn focus_in(&self, upright: Upright, radius: f64) -> DVec3 {
        let (r, u, f) = (upright.right, upright.up, self.focus);
        (r * f.x + u * f.y + r.cross(u) * f.z) * radius
    }

    /// The machine seen from the front, a little from above and from the tailstock side.
    pub const MACHINE: Orbit = Orbit {
        yaw: -0.35,
        pitch: 0.35,
        zoom: 1.0,
        focus: DVec3::ZERO,
    };
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            yaw: -0.6,
            pitch: 0.45,
            zoom: 1.0,
            focus: DVec3::ZERO,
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
    part: PartMesh,
    centre: DVec3,
    radius: f64,
    /// What the part's tints were made for.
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
        let b = mesh.bounds();
        Self {
            part: PartMesh::new(mesh, color),
            centre: (b.min + b.max) * 0.5,
            radius: ((b.max - b.min).length() * 0.5).max(1.0),
            tint_key: 0,
            cached: None,
        }
    }

    /// Tints the triangles `tint` gives a colour for (from each triangle's centroid and
    /// outward normal); recomputed only when `key` changes.
    pub fn set_tints(&mut self, key: u64, tint: impl Fn(DVec3, DVec3) -> Option<Color32>) {
        let s = &self.part.shape;
        if key == self.tint_key && self.part.tints.len() == s.tris.len() {
            return;
        }
        self.part.tints = s
            .tris
            .iter()
            .zip(&s.normals)
            .map(|([a, b, c], n)| tint((*a + *b + *c) / 3.0, *n))
            .collect();
        self.part.identity = Arc::new(());
        self.tint_key = key;
    }

    /// The point in the middle of the view.
    fn middle(&self, orbit: &Orbit) -> DVec3 {
        self.centre + orbit.focus_in(Upright::PART, self.radius)
    }

    /// The front-most triangle under screen point `pos` (front faces only, as drawn).
    fn pick(&self, pos: Pos2, project: impl Fn(DVec3) -> Pos2, toward: DVec3) -> Option<Hit> {
        let mut best: Option<(f64, Hit)> = None;
        for (t, n, _) in self.part.triangles() {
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
pub(crate) fn axes(o: &Orbit) -> (DVec3, DVec3, DVec3) {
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
    let centre = view.middle(orbit);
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
    orbit.follow_pointer(ui, &resp, Orbit::default());
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        0.0,
        intuicam_theme::current(ui.ctx()).view.background_3d.c(),
    );

    let (right, up, toward) = axes(orbit);
    let (project, _, scale) = projection(view, orbit, rect);

    let key = view.tint_key;
    let on_card = crate::gpu::installed(ui.ctx());
    if on_card {
        let camera = Camera {
            right,
            up,
            toward,
            centre: view.middle(orbit),
            scale,
            sky: DVec3::X,
        };
        let whole = [Placed {
            part: &view.part,
            transform: DMat4::IDENTITY,
        }];
        painter.add(crate::gpu::shape(ui, resp.id, rect, camera, &whole));
    }
    let fresh = on_card
        || matches!(&view.cached, Some((o, r, k, _)) if o == orbit && *r == rect && *k == key);
    if !fresh {
        let whole = [Placed {
            part: &view.part,
            transform: DMat4::IDENTITY,
        }];
        let mesh = scene_mesh(&whole, toward, up, right, &project);
        view.cached = Some((*orbit, rect, key, Arc::new(mesh)));
    }
    if let Some((_, _, _, mesh)) = view.cached.as_ref().filter(|_| !on_card) {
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
    // Shared by clones, renewed with the tints. A retained token prevents address reuse.
    identity: Arc<()>,
    shape: Arc<Triangles>,
    /// Colour of each triangle where it is not `color`; empty without tints.
    tints: Vec<Option<Color32>>,
    finer: Option<Arc<Finer>>,
    /// Base colour (shaded by the light).
    pub color: Color32,
}

/// The triangles of a part, which never change.
#[derive(Debug)]
struct Triangles {
    tris: Vec<[DVec3; 3]>,
    normals: Vec<DVec3>,
    /// The normals at the corners of the surface that the triangles stand for: a B-rep's exact
    /// ones, else smoothed over all but the creases ([`crate::crease`]).
    corners: Vec<[DVec3; 3]>,
    /// Edges to be drawn.
    edges: Vec<[DVec3; 2]>,
    /// Centre and radius of a sphere around them.
    sphere: (DVec3, f64),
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
        let normals: Vec<DVec3> = tris
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).normalize_or_zero())
            .collect();
        let (min, max) = tris
            .iter()
            .flatten()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(*p), hi.max(*p))
            });
        let (corners, edges) = crate::crease::corners_and_edges(&tris, &normals);
        let sphere = if tris.is_empty() {
            (DVec3::ZERO, 0.0)
        } else {
            (min.midpoint(max), min.distance(max) * 0.5)
        };
        Self {
            identity: Arc::new(()),
            shape: Arc::new(Triangles {
                tris,
                normals,
                corners,
                edges,
                sphere,
            }),
            tints: Vec::new(),
            finer: None,
            color,
        }
    }

    /// A B-rep in `color`: lit by its exact normals, so that curved faces look curved, and
    /// drawn with its edges.
    #[must_use]
    pub fn from_surface(mesh: &SurfaceMesh, color: Color32) -> Self {
        let at = |v: &[DVec3], t: &[u32; 3]| t.map(|i| v[i as usize]);
        let tris = mesh.triangles.iter().map(|t| at(&mesh.positions, t));
        let mut part = Self::from_tris(tris.collect(), color);
        if let Some(s) = Arc::get_mut(&mut part.shape) {
            let corners = mesh.triangles.iter().map(|t| at(&mesh.normals, t));
            s.corners = corners.collect();
            s.edges = mesh
                .edges
                .iter()
                .flat_map(|e| e.windows(2).map(|w| [w[0], w[1]]))
                .collect();
        }
        part
    }

    /// Lets the view ask for the part made to a finer chord (mm) when it is seen larger;
    /// it was made to `chord` so far. `mesh_at` runs on a thread of its own, and gives `None`
    /// where it cannot; the part then stays as it is. Not used in the browser.
    #[must_use]
    pub fn refined_by(
        mut self,
        chord: f64,
        mesh_at: impl Fn(f64) -> Option<SurfaceMesh> + Send + Sync + 'static,
    ) -> Self {
        self.finer = Some(Arc::new(Finer::new(chord, Box::new(mesh_at))));
        self
    }

    /// How it is made finer, if it can be.
    pub(crate) fn finer(&self) -> Option<&Arc<Finer>> {
        self.finer.as_ref()
    }

    /// The normals at the corners of each triangle.
    pub(crate) fn corner_normals(&self, triangle: usize) -> [DVec3; 3] {
        self.shape.corners[triangle]
    }

    /// The edges to be drawn, as straight pieces.
    pub(crate) fn edges(&self) -> &[[DVec3; 2]] {
        &self.shape.edges
    }

    /// Each triangle with its normal and its own colour, if it has one.
    pub(crate) fn triangles(&self) -> impl Iterator<Item = (&[DVec3; 3], &DVec3, Option<Color32>)> {
        let s = &self.shape;
        s.tris
            .iter()
            .zip(&s.normals)
            .enumerate()
            .map(|(i, (t, n))| (t, n, self.tints.get(i).copied().flatten()))
    }

    /// The part with every triangle in a colour of its own.
    #[cfg(test)]
    pub(crate) fn tint_all(&mut self, color: Color32) {
        self.tints = vec![Some(color); self.len()];
        self.identity = Arc::new(());
    }

    /// Equal for parts that look alike but for [`PartMesh::color`].
    pub(crate) fn identity(&self) -> &Arc<()> {
        &self.identity
    }

    /// Centre and radius of a sphere around the part.
    pub(crate) fn sphere(&self) -> (DVec3, f64) {
        self.shape.sphere
    }

    /// Number of triangles.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shape.tris.len()
    }

    /// `true` without triangles.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shape.tris.is_empty()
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
    /// A lathe with its bed sloping up at 45° behind the spindle, in a frame whose `+Y`
    /// points out of the bed: `+Z` right, the tool (`+X`) above and behind the part.
    pub const SLANT_BED: Upright = Upright {
        right: DVec3::Z,
        up: DVec3::new(
            std::f64::consts::FRAC_1_SQRT_2,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
        ),
    };
}

#[derive(Clone)]
struct SceneFrame {
    camera: (Orbit, Upright, DVec3, f64, Rect),
    parts: Vec<(Arc<()>, DMat4, Color32)>,
    mesh: Arc<Mesh>,
}

impl SceneFrame {
    fn matches(&self, camera: (Orbit, Upright, DVec3, f64, Rect), parts: &[Placed<'_>]) -> bool {
        self.camera == camera
            && self.parts.len() == parts.len()
            && self
                .parts
                .iter()
                .zip(parts)
                .all(|((id, transform, color), p)| {
                    Arc::ptr_eq(id, &p.part.identity)
                        && *transform == p.transform
                        && *color == p.part.color
                })
    }
}

/// Draws `parts` (hidden together, back faces culled, flat-shaded) seen from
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
    orbit.follow_pointer(ui, &resp, Orbit::MACHINE);
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        0.0,
        intuicam_theme::current(ui.ctx()).view.background_3d.c(),
    );
    let (right, up, toward) = axes_from(orbit, upright.right, upright.up);
    let radius = radius.max(1.0);
    let scale = f64::from(rect.width().min(rect.height())) * 0.45 / radius * orbit.zoom;
    let centre = centre + orbit.focus_in(upright, radius);
    let c = rect.center();
    let project = |p: DVec3| -> Pos2 {
        let d = p - centre;
        Pos2::new(
            c.x + (d.dot(right) * scale) as f32,
            c.y - (d.dot(up) * scale) as f32,
        )
    };
    let lines = |painter: &egui::Painter| {
        for o in overlays {
            let pts: Vec<Pos2> = o.points.iter().map(|p| project(*p)).collect();
            painter.add(Shape::line(pts, Stroke::new(o.width, o.color)));
        }
    };
    if crate::gpu::installed(ui.ctx()) {
        let camera = Camera {
            right,
            up,
            toward,
            centre,
            scale,
            sky: upright.up,
        };
        painter.add(crate::gpu::shape(ui, resp.id, rect, camera, parts));
        lines(&painter);
        return;
    }
    // Cache one frame per viewport. Keep overlays independent of the solid geometry.
    let key = resp.id.with("solid frame");
    let camera = (*orbit, upright, centre, radius, rect);
    let cached = ui.ctx().data(|d| d.get_temp::<Arc<SceneFrame>>(key));
    let frame = if let Some(frame) = cached.filter(|f| f.matches(camera, parts)) {
        frame
    } else {
        let mesh = scene_mesh(parts, toward, up, right, project);
        let frame = Arc::new(SceneFrame {
            camera,
            parts: parts
                .iter()
                .map(|p| (p.part.identity.clone(), p.transform, p.part.color))
                .collect(),
            mesh: Arc::new(mesh),
        });
        ui.ctx().data_mut(|d| d.insert_temp(key, frame.clone()));
        frame
    };
    painter.add(Shape::Mesh(frame.mesh.clone()));
    lines(&painter);
}

/// Direction to the light: over the viewer's right shoulder.
pub(crate) fn light(right: DVec3, up: DVec3, toward: DVec3) -> DVec3 {
    (toward * 0.6 + up * 0.5 + right * 0.3).normalize()
}

fn scene_mesh(
    parts: &[Placed<'_>],
    toward: DVec3,
    up: DVec3,
    right: DVec3,
    project: impl Fn(DVec3) -> Pos2,
) -> Mesh {
    let light = light(right, up, toward);
    // Append vertices in traversal order. Only sort depth and the first vertex index,
    // keeping the original tie order even for coplanar faces.
    let mut order = Vec::new();
    let mut mesh = Mesh::default();
    let estimate = parts.iter().map(|p| p.part.len()).sum::<usize>() / 2;
    mesh.reserve_vertices(estimate * 3);
    order.reserve(estimate);
    for placed in parts {
        let m = placed.transform;
        for (t, n, tint) in placed.part.triangles() {
            let n = m.transform_vector3(*n);
            if n.dot(toward) <= 0.0 {
                continue;
            }
            let w = t.map(|p| m.transform_point3(p));
            let base = mesh.vertices.len() as u32;
            order.push(((w[0] + w[1] + w[2]).dot(toward), base));
            let shade = AMBIENT + DIFFUSE * n.normalize_or_zero().dot(light).max(0.0);
            let [r, g, b, _] = tint.unwrap_or(placed.part.color).to_array();
            let lit = |v| (f64::from(v) * shade) as u8;
            let col = Color32::from_rgb(lit(r), lit(g), lit(b));
            for p in w {
                mesh.colored_vertex(project(p), col);
            }
        }
    }
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    mesh.reserve_triangles(order.len());
    for (_, base) in order {
        mesh.add_triangle(base, base + 1, base + 2);
    }
    mesh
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
            ..Orbit::default()
        };
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0));
        let hit = pick_at(&view, &rest, rect, rect.center()).expect("the bar");
        let half = std::f64::consts::PI / n as f64;
        assert!(hit.point.y >= 10.0 * half.cos() - 1e-9 && hit.point.y <= 10.0 + 1e-9);
        assert!((hit.point.z + 20.0).abs() < 1e-3 && hit.point.x.abs() < 1e-3);
        assert!(hit.normal.dot(DVec3::Y) >= half.cos() - 1e-9);
        assert!(pick_at(&view, &rest, rect, Pos2::new(200.0, 5.0)).is_none());
    }

    // Reference: USB HID Usage Tables 1.1, §4.2 (axis usages): X grows from left to right, Y
    // from far to near, Z from high to low; Rx, Ry, Rz follow the right-hand rule about them.
    // The view must move a point of the scene on the screen as a hand holding it with that
    // push or turn would: closed form, the point shifted or rotated (Rodrigues) in the axes
    // of the screen.
    #[test]
    fn the_scene_moves_as_the_cap_is_moved() {
        // the axes of the device in (right, up, towards the viewer)
        let device = [DVec3::X, DVec3::Z, DVec3::NEG_Y];
        let start = Orbit {
            yaw: 0.4,
            pitch: 0.3,
            ..Orbit::default()
        };
        // a point of the scene as the screen shows it: right and up in half views at zoom 1
        let seen = |o: &Orbit, p: DVec3| {
            let (right, up, _) = axes_from(o, DVec3::X, DVec3::Y);
            let d = (p - o.focus) * o.zoom;
            DVec3::new(d.dot(right), d.dot(up), 0.0)
        };
        let (right, up, toward) = axes_from(&start, DVec3::X, DVec3::Y);
        let dt = 1e-4;
        for on_screen in [
            DVec3::ZERO,
            DVec3::new(0.3, 0.2, 0.5),
            DVec3::new(-0.4, 0.6, -0.1),
        ] {
            let p = right * on_screen.x + up * on_screen.y + toward * on_screen.z;
            for (i, axis) in device.into_iter().enumerate() {
                let mut push = Cap::default();
                push.push[i] = 1.0;
                let mut o = start;
                o.follow(&push, dt);
                let moved = (seen(&o, p) - seen(&start, p)) / dt;
                let expected = if axis.z == 0.0 {
                    axis * CAP_SHIFT
                } else {
                    // closer: larger about the middle, by the same share everywhere
                    DVec3::new(on_screen.x, on_screen.y, 0.0) * CAP_ZOOM
                };
                assert!(
                    moved.distance(expected) < 1e-3,
                    "push {i}: {moved} {expected}"
                );
            }
            // about X (tilt); about Z where the scene stands upright on the screen, as the
            // scene turns about its own upright
            let mut o = start;
            o.follow(
                &Cap {
                    turn: DVec3::X,
                    ..Cap::default()
                },
                dt,
            );
            let mut expected = device[0].cross(on_screen) * CAP_TURN;
            expected.z = 0.0;
            let moved = (seen(&o, p) - seen(&start, p)) / dt;
            assert!(moved.distance(expected) < 1e-3, "tilt: {moved} {expected}");

            let level = Orbit {
                pitch: 0.0,
                ..start
            };
            let (right, up, toward) = axes_from(&level, DVec3::X, DVec3::Y);
            let p = right * on_screen.x + up * on_screen.y + toward * on_screen.z;
            let mut o = level;
            o.follow(
                &Cap {
                    turn: DVec3::Z,
                    ..Cap::default()
                },
                dt,
            );
            let mut expected = device[2].cross(on_screen) * CAP_TURN;
            expected.z = 0.0;
            let moved = (seen(&o, p) - seen(&level, p)) / dt;
            assert!(moved.distance(expected) < 1e-3, "twist: {moved} {expected}");
        }
    }

    // Reference: the definition of a turn about a point: what is in the middle of the view
    // stays there. On the Ø20 × 40 bar, moved to show its front end (z = 0) large.
    #[test]
    fn the_view_turns_about_its_middle() {
        let section = [
            Zr::new(0.0, 10.0),
            Zr::new(-40.0, 10.0),
            Zr::new(-40.0, 0.0),
            Zr::new(0.0, 0.0),
        ];
        let view = MeshView::new(&revolve(&section, 64, &Frame::WORLD), Color32::GRAY);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0));
        // the bar's centre is at z = −20: its front end is that far along the screen's right
        let mut orbit = Orbit {
            zoom: 5.0,
            focus: DVec3::X * 20.0 / view.radius,
            ..Orbit::default()
        };
        for _ in 0..5 {
            let (project, ..) = projection(&view, &orbit, rect);
            assert!(project(DVec3::ZERO).distance(rect.center()) < 1e-3);
            let turn = DVec3::new(0.3, 0.0, 1.0);
            orbit.follow(
                &Cap {
                    turn,
                    ..Cap::default()
                },
                0.1,
            );
        }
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
            ..Orbit::default()
        };
        let (r, u, t) = axes(&rest);
        assert!((r - DVec3::Z).length() < 1e-12 && (u - DVec3::X).length() < 1e-12);
        assert!((t - DVec3::Y).length() < 1e-12);
        for (yaw, pitch) in [(0.3, -0.7), (-2.0, 1.2), (3.0, 0.1)] {
            let (r, u, t) = axes(&Orbit {
                yaw,
                pitch,
                ..Orbit::default()
            });
            for v in [r, u, t] {
                assert!((v.length() - 1.0).abs() < 1e-12);
            }
            assert!(r.dot(u).abs() < 1e-12 && r.dot(t).abs() < 1e-12 && u.dot(t).abs() < 1e-12);
            assert!((r.cross(u) - t).length() < 1e-12);
        }
    }
}

#[cfg(test)]
mod scene_tests {
    use super::*;

    #[test]
    fn depth_order_is_stable_and_back_faces_are_culled() {
        let tri = |z| {
            [
                DVec3::Z * z,
                DVec3::X + DVec3::Z * z,
                DVec3::Y + DVec3::Z * z,
            ]
        };
        let mut back = tri(4.);
        back.swap(0, 1);
        let part = PartMesh::from_tris(vec![tri(2.), tri(1.), back, tri(1.)], Color32::GRAY);
        let mut placed = [Placed {
            part: &part,
            transform: DMat4::IDENTITY,
        }];
        let mesh = scene_mesh(&placed, DVec3::Z, DVec3::Y, DVec3::X, |_| Pos2::ZERO);
        assert_eq!(mesh.indices, [3, 4, 5, 6, 7, 8, 0, 1, 2]);
        let camera = (
            Orbit::MACHINE,
            Upright::MACHINE,
            DVec3::ZERO,
            10.,
            Rect::ZERO,
        );
        let frame = SceneFrame {
            camera,
            parts: vec![(part.identity.clone(), DMat4::IDENTITY, part.color)],
            mesh: Arc::new(mesh),
        };
        assert!(frame.matches(camera, &placed));
        placed[0].transform = DMat4::from_translation(DVec3::X);
        assert!(!frame.matches(camera, &placed));
        placed[0].transform = DMat4::IDENTITY;
        let other = PartMesh::from_tris(vec![tri(2.)], part.color);
        placed[0].part = &other;
        assert!(!frame.matches(camera, &placed));
    }

    #[test]
    #[ignore = "manual CPU benchmark: cargo test -p intuicam-view --release scene_cost -- --ignored --nocapture"]
    fn scene_cost() {
        let part = PartMesh::from_tris(
            (0..20000)
                .map(|i| {
                    let p = DVec3::Z * ((i * 7919 % 20000) as f64);
                    [p, p + DVec3::X, p + DVec3::Y]
                })
                .collect(),
            Color32::GRAY,
        );
        let mut samples = Vec::new();
        for i in 0..110 {
            let parts = [Placed {
                part: &part,
                transform: DMat4::from_rotation_z(i as f64 * 0.02),
            }];
            let start = std::time::Instant::now();
            let mesh = scene_mesh(&parts, DVec3::Z, DVec3::Y, DVec3::X, |p| {
                Pos2::new(p.x as f32, p.y as f32)
            });
            std::hint::black_box(&mesh);
            if i >= 10 {
                samples.push(start.elapsed());
            }
        }
        samples.sort_unstable();
        eprintln!(
            "20k visible faces, mesh build only: median {:?}, p95 {:?}",
            samples[49], samples[94]
        );
    }
}
