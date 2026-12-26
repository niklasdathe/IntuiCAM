//! Draws the 3D views on the graphics card with SolidCraft's own viewport
//! (`third_party/solidcraft`), the one its CAD program shows a B-rep with: exact normals, model
//! edges and silhouettes as lines, and depth compared for every pixel, so a part never shows
//! through one in front of it (issue #532).
//!
//! Each part is sent to the card once. A part that moves changes one motion, a part that
//! changes its colour one placement.
//!
//! A front end calls [`install`] once. Without it, or without wgpu, the views sort their
//! triangles and draw them with egui's painter as before.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use egui::epaint::ViewportInPixels;
use egui::{Color32, Id, PaintCallbackInfo, Rect};
use egui_wgpu::wgpu;
use egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use intuicam_geom::{DMat3, DMat4, DVec3};
use solidcraft_viewport_gpu::view::{
    self, GpuScene, GpuTarget, InstanceLook, InstancedMesh, MotionRows, Motions, PaletteIndex,
    Renderer, SharedEdges, SharedTris, UNMOVED, UNMOVED_SLOT,
};

use crate::view3d::{PartMesh, Placed};

/// Samples per pixel; WebGPU guarantees 4.
const SAMPLES: u32 = 4;
/// Colour of a part's edges.
const EDGE: [u8; 4] = [24, 27, 32, 255];
/// A view that was not drawn for so many pictures of others is forgotten.
const KEEP: u64 = 600;

/// Asks for what the 3D views draw fastest and most exactly with, where the card has it: every
/// part in one call, and a floating point depth buffer. Give it the front end's wgpu settings
/// before the window is made (`eframe::NativeOptions::wgpu_options`, or the web's).
pub fn ask_for(options: &mut egui_wgpu::WgpuConfiguration) {
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let own = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut wanted = own(adapter);
            wanted.required_features |= solidcraft_viewport_gpu::depth_features(adapter);
            wanted
        });
    }
}

/// Lets the 3D views of `ctx` draw on the graphics card of `state`. Call it once where the
/// window is made (`eframe::CreationContext::wgpu_render_state`); the window draws without
/// multisampling and depth, as eframe does unless told otherwise.
pub fn install(ctx: &egui::Context, state: &RenderState) {
    let depth = solidcraft_viewport_gpu::depth_format(&state.device, true);
    let multisampled = [state.target_format, depth].iter().all(|f| {
        let features = state.adapter.get_texture_format_features(*f);
        features.flags.sample_count_supported(SAMPLES)
    });
    let window = GpuTarget {
        format: state.target_format,
        depth: None,
        samples: 1,
        tess: false,
        oit: false,
        edges: false,
    };
    let scene = GpuTarget {
        depth: Some(depth),
        samples: samples(
            multisampled,
            state.adapter.get_info().backend,
            cfg!(target_arch = "wasm32"),
        ),
        ..window
    };
    // GPU errors are logged there; no display plans are evaluated on the card
    solidcraft_viewport_egui::install(state, scene, window, false, true, |_| {});
    let mut renderer = state.renderer.write();
    renderer.callback_resources.insert(Views::default());
    drop(renderer);
    ctx.data_mut(|d| d.insert_temp(installed_id(), true));
}

/// Samples per pixel of the pictures. The viewport reads their depth as a texture, and WebGL 2
/// has no multisampled textures: a browser without WebGPU, which any page without HTTPS is,
/// stopped at the first picture.
fn samples(supported: bool, backend: wgpu::Backend, browser: bool) -> u32 {
    let webgl = browser && backend == wgpu::Backend::Gl;
    if supported && !webgl {
        SAMPLES
    } else {
        1
    }
}

fn installed_id() -> Id {
    Id::unique("intuicam-view on the graphics card")
}

/// Whether [`install`] was called for `ctx`.
pub(crate) fn installed(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(installed_id())).unwrap_or(false)
}

/// Where the viewer stands: directions of the screen in scene coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Camera {
    pub right: DVec3,
    pub up: DVec3,
    pub toward: DVec3,
    /// The scene's own up, where the sky is.
    pub sky: DVec3,
    /// Scene point in the middle of the view.
    pub centre: DVec3,
    /// Screen points per mm.
    pub scale: f64,
}

/// One 3D view for one frame.
struct Frame {
    id: Id,
    rect: Rect,
    camera: Camera,
    parts: Vec<(PartMesh, DMat4)>,
}

/// The paint callback of one view.
pub(crate) fn shape(
    ui: &egui::Ui,
    id: Id,
    rect: Rect,
    camera: Camera,
    parts: &[Placed<'_>],
) -> egui::Shape {
    // no facet may stand off its surface by more than a quarter of a pixel
    let pixels = camera.scale * f64::from(ui.ctx().pixels_per_point());
    let half = f64::from(rect.size().length()) * 0.5 / camera.scale;
    let in_view = |p: &Placed<'_>| {
        let (centre, radius) = p.part.sphere();
        let d = p.transform.transform_point3(centre) - camera.centre;
        let off = d.reject_from_normalized(camera.toward).length();
        (off < half + radius).then_some(off)
    };
    let shown = crate::finer::shown(ui.ctx(), 0.25 / pixels, parts, in_view);
    let frame = Frame {
        id,
        rect,
        camera,
        parts: shown,
    };
    egui_wgpu::Callback::new_paint_callback(rect, frame).into()
}

/// The turn and stretch of a placement, bit for bit; zeros for one that keeps the part's shape.
type Stretch = [u64; 9];

/// One part as the viewport takes it.
struct Prepared {
    /// Held, so that no other part gets the same address.
    identity: Arc<()>,
    /// Its triangles by colour: the colour where it is not the part's own.
    pieces: Vec<(Option<Color32>, u64, Arc<SharedTris>)>,
    edges: Option<Arc<SharedEdges>>,
}

/// One view: what its renderer holds of it, and its last picture.
struct View {
    slot: u64,
    used: u64,
    /// The parts and colours that the scene on the card was made of.
    scene: Vec<((usize, Stretch), Color32)>,
    frame: view::Frame,
}

/// The views of a window, beside the viewport's [`Renderer`].
#[derive(Default)]
struct Views {
    views: HashMap<Id, View>,
    parts: HashMap<(usize, Stretch), Prepared>,
    /// Counts slots, scenes and meshes; each number is given once.
    next: u64,
    pictures: u64,
}

fn address(p: &PartMesh) -> usize {
    Arc::as_ptr(p.identity()) as usize
}

/// Splits a placement into what is baked into the part's triangles and the rigid motion that
/// the viewport moves them by. A stretch (a bellows) is no rigid motion.
fn stretch_and_motion(m: &DMat4) -> (Stretch, MotionRows) {
    let linear = DMat3::from_mat4(*m);
    let rigid = (linear.transpose() * linear).abs_diff_eq(DMat3::IDENTITY, 1e-9)
        && linear.determinant() > 0.0;
    let (baked, turned) = if rigid {
        ([0; 9], linear)
    } else {
        (linear.to_cols_array().map(f64::to_bits), DMat3::IDENTITY)
    };
    let rows = [0, 1, 2].map(|r| {
        let row = turned.row(r);
        [row.x, row.y, row.z, m.w_axis[r]].map(|v| v as f32)
    });
    (baked, rows)
}

impl Prepared {
    fn new(part: &PartMesh, stretch: &Stretch, next: &mut u64) -> Self {
        let shape = if stretch == &[0; 9] {
            DMat3::IDENTITY
        } else {
            DMat3::from_cols_array(&stretch.map(f64::from_bits))
        };
        // normals turn with the inverse transpose, which also holds for a stretch
        let normals = shape.inverse().transpose();
        let mut pieces: Vec<(Option<Color32>, Triangles)> = Vec::new();
        for (i, (t, _, tint)) in part.triangles().enumerate() {
            let at = pieces.iter().position(|(c, _)| *c == tint);
            let at = at.unwrap_or_else(|| {
                pieces.push((tint, Triangles::new()));
                pieces.len() - 1
            });
            let points = t.map(|p| shape * p);
            let n = part.corner_normals(i);
            pieces[at].1.add(points, n.map(|n| normals * n));
        }
        let mut records = Vec::with_capacity(part.edges().len() * view::EDGE_SEG_SIZE);
        for piece in part.edges() {
            for (p, last) in piece.iter().zip([0_u32, u32::MAX]) {
                (shape * *p).to_array().iter().for_each(|v| {
                    records.extend_from_slice(&(*v as f32).to_le_bytes());
                });
                records.extend_from_slice(&last.to_le_bytes());
            }
        }
        Self {
            identity: part.identity().clone(),
            pieces: pieces
                .into_iter()
                .map(|(c, t)| (c, count(next), Arc::new(t.tris)))
                .collect(),
            edges: (!records.is_empty()).then(|| {
                Arc::new(SharedEdges {
                    levels: vec![(records, 0.0)],
                })
            }),
        }
    }
}

fn count(next: &mut u64) -> u64 {
    *next += 1;
    *next
}

/// Collects triangles whose corners share vertices.
struct Triangles {
    tris: SharedTris,
    seen: HashMap<[u32; 6], u32>,
}

impl Triangles {
    fn new() -> Self {
        let tris = SharedTris {
            bounds: [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]],
            ..SharedTris::default()
        };
        Self {
            tris,
            seen: HashMap::new(),
        }
    }

    fn add(&mut self, points: [DVec3; 3], normals: [DVec3; 3]) {
        for (p, n) in points.into_iter().zip(normals) {
            let p = p.to_array().map(|v| v as f32 + 0.0);
            let n = n.normalize_or_zero().to_array().map(|v| v as f32 + 0.0);
            let key = [p[0], p[1], p[2], n[0], n[1], n[2]].map(f32::to_bits);
            let next = self.seen.len() as u32;
            let index = *self.seen.entry(key).or_insert_with(|| {
                for v in p.iter().chain(&n) {
                    self.tris.vertices.extend_from_slice(&v.to_le_bytes());
                }
                next
            });
            self.tris.indices.push(index);
            for (k, v) in p.into_iter().enumerate() {
                self.tris.bounds[0][k] = self.tris.bounds[0][k].min(v);
                self.tris.bounds[1][k] = self.tris.bounds[1][k].max(v);
            }
        }
    }
}

/// The motion slot of the `i`-th part of a scene.
fn slot(i: usize) -> u32 {
    u32::try_from(i + 1).unwrap_or(UNMOVED_SLOT)
}

impl Views {
    /// The scene of `parts`, each with a motion slot of its own.
    fn scene(&self, parts: &[((usize, Stretch), Color32)]) -> GpuScene {
        let mut scene = GpuScene::default();
        let mut meshes: HashMap<u64, usize> = HashMap::new();
        for (i, (key, color)) in parts.iter().enumerate() {
            let Some(part) = self.parts.get(key) else {
                continue;
            };
            // the entry names the motion too: a card without `ask_for` draws the edges by it
            let edge = Arc::make_mut(&mut scene.palette).intern_moved(EDGE, slot(i));
            for (k, (tint, id, tris)) in part.pieces.iter().enumerate() {
                let [r, g, b, _] = tint.unwrap_or(*color).to_array();
                let color = scene.color([r, g, b, 255]);
                let at = *meshes.entry(*id).or_insert_with(|| {
                    scene.instanced.push(InstancedMesh {
                        key: *id,
                        tris: tris.clone(),
                        instances: Vec::new(),
                        look: InstanceLook::Opaque,
                        levels: Vec::new(),
                        closed: true,
                        // the edges go with the first colour
                        edges: part.edges.clone().filter(|_| k == 0),
                    });
                    scene.instanced.len() - 1
                });
                scene.instanced[at].place_moved(UNMOVED, color, edge, PaletteIndex(0), slot(i));
            }
        }
        scene
    }
}

/// Smallest and largest distance towards the viewer of any part, from its bounding sphere.
fn depth_range(camera: &Camera, parts: &[(PartMesh, DMat4)]) -> (f64, f64) {
    let (lo, hi) = parts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (p, m)| {
            let (c, r) = p.sphere();
            let grow = [m.x_axis, m.y_axis, m.z_axis]
                .iter()
                .map(|a| a.truncate().length_squared())
                .sum::<f64>()
                .sqrt();
            let (d, r) = (m.transform_point3(c).dot(camera.toward), r * grow + 0.1);
            (lo.min(d - r), hi.max(d + r))
        });
    if lo < hi {
        (lo, hi)
    } else {
        (-1.0, 1.0)
    }
}

/// Scene to clip space, by columns: x and y from −1 to 1 over the view, z from 0 (nearest) to 1.
fn to_clip(camera: &Camera, size: [u32; 2], pixels_per_point: f32, depth: (f64, f64)) -> DMat4 {
    // half the view in points, from whole pixels so that the picture is not stretched
    let half = size.map(|s| f64::from(s) * 0.5 / f64::from(pixels_per_point));
    let span = (depth.1 - depth.0).max(1e-6);
    let row = |d: DVec3, k: f64, o: f64| (d * k).extend(o - camera.centre.dot(d) * k);
    DMat4::from_cols(
        row(camera.right, camera.scale / half[0], 0.0),
        row(camera.up, camera.scale / half[1], 0.0),
        row(
            camera.toward,
            -1.0 / span,
            (depth.1 - camera.centre.dot(camera.toward)) / span,
        ),
        DVec3::ZERO.extend(1.0),
    )
    .transpose()
}

/// What the viewport draws where the views ask for nothing special.
fn plain_frame() -> view::Frame {
    let empty = || Arc::new(Mutex::new(None));
    view::Frame {
        product_lights: None,
        product: false,
        upload_error: None,
        key: 0,
        slot: empty(),
        sketch_key: 0,
        sketch_slot: empty(),
        hl_key: 0,
        hl_slot: empty(),
        hover_body: None,
        pv_key: 0,
        pv_slot: empty(),
        pv_hide: false,
        preview_bounds: None,
        view_proj: [[0.0; 4]; 4],
        turned_depth: None,
        back: [0.0; 3],
        size_px: [1.0; 2],
        clip: Default::default(),
        clip_hatch: Default::default(),
        selection_all: false,
        cap: [0.0; 4],
        images: Vec::new(),
        clouds: Vec::new(),
        analysis: [0.0; 8],
        analysis_colors: [0.0; 44],
        access: None,
        outline: true,
        eye: [0.0; 4],
        ao_radius: 0.0,
        ao_samples: view::AO_SAMPLES,
        edge_px: view::EDGE_PX,
        coarse_lod_px: None,
        occlusion: false,
        ssaa: 1.0,
        hover_tint: [0.0; 3],
        selection_tint: [0.0; 3],
        hatch: Default::default(),
        sky: [0.0; 4],
        moving: None,
        motions: Motions::default(),
        ground: None,
    }
}

impl CallbackTrait for Frame {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(mut views) = resources.remove::<Views>() else {
            return Vec::new();
        };
        if let Some(renderer) = resources.get_mut::<Renderer>() {
            views.prepare(self, device, queue, screen, renderer);
        }
        resources.insert(views);
        Vec::new()
    }

    fn paint(
        &self,
        info: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let (Some(views), Some(renderer)) = (resources.get::<Views>(), resources.get::<Renderer>())
        else {
            return;
        };
        if let Some(view) = views.views.get(&self.id) {
            let v = info.viewport_in_pixels();
            let at = [v.left_px, v.top_px, v.width_px, v.height_px].map(|v| v as f32);
            renderer.paint_view(view.slot, &view.frame, pass, at);
        }
    }
}

impl Views {
    fn prepare(
        &mut self,
        shown: &Frame,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        renderer: &mut Renderer,
    ) {
        let pixels = ViewportInPixels::from_points(
            &shown.rect,
            screen.pixels_per_point,
            screen.size_in_pixels,
        );
        let size = [
            pixels.width_px.max(1) as u32,
            pixels.height_px.max(1) as u32,
        ];
        let mut motions = Vec::with_capacity(shown.parts.len());
        let mut scene = Vec::with_capacity(shown.parts.len());
        for (i, (p, m)) in shown.parts.iter().enumerate() {
            let (stretch, motion) = stretch_and_motion(m);
            motions.push((slot(i), motion));
            scene.push(((address(p), stretch), p.color));
        }

        self.pictures += 1;
        let now = self.pictures;
        let mut view = self.views.remove(&shown.id).unwrap_or_else(|| View {
            slot: count(&mut self.next),
            used: now,
            scene: Vec::new(),
            frame: plain_frame(),
        });
        view.used = now;
        if view.scene != scene || view.frame.key == 0 {
            for ((key, _), (p, _)) in scene.iter().zip(&shown.parts) {
                let next = &mut self.next;
                self.parts
                    .entry(*key)
                    .or_insert_with(|| Prepared::new(p, &key.1, next));
            }
            // a part no one else holds any more has left the scene, and a stretch that no view
            // shows now will not come back
            let views = &self.views;
            self.parts.retain(|key, p| {
                let in_scene = |s: &[((usize, Stretch), Color32)]| s.iter().any(|(k, _)| k == key);
                in_scene(&scene)
                    || (key.1 == [0; 9] && Arc::strong_count(&p.identity) > 1)
                    || views.values().any(|v| in_scene(&v.scene))
            });
            view.frame.key = count(&mut self.next);
            view.frame.slot = Arc::new(Mutex::new(Some(self.scene(&scene))));
            view.scene = scene;
        }

        let c = &shown.camera;
        let depth = depth_range(c, &shown.parts);
        let clip = to_clip(c, size, screen.pixels_per_point, depth);
        let single = |v: DVec3| v.to_array().map(|v| v as f32);
        let f = &mut view.frame;
        f.view_proj = clip.to_cols_array_2d().map(|c| c.map(|v| v as f32));
        f.back = single(c.toward);
        // 0: seen from infinitely far, without perspective
        let [x, y, z] = single(c.centre + c.toward * (depth.1 - depth.0));
        f.eye = [x, y, z, 0.0];
        // 1: in linear light under a sky, SolidCraft's own setting
        let [x, y, z] = single(c.sky);
        f.sky = [x, y, z, 1.0];
        f.size_px = size.map(|s| s as f32);
        f.motions = Motions::new(motions);
        renderer.prepare_view(view.slot, device, queue, f);
        self.views.insert(shown.id, view);

        let gone: Vec<u64> = self
            .views
            .values()
            .filter(|v| v.used + KEEP < now)
            .map(|v| v.slot)
            .collect();
        if !gone.is_empty() {
            renderer.discard_views(&gone);
            self.views.retain(|_, v| !gone.contains(&v.slot));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::{revolve_region, show_scene, Orbit, Upright};
    use egui_kittest::{wgpu as kittest, Harness};

    // Reference: Khronos WebGL 2.0 specification, section 3.7.6 "Texture objects": it takes over
    // OpenGL ES 3.0, whose textures have one sample; `texStorage2DMultisample` came with OpenGL
    // ES 3.1. WebGPU specification, "Texture formats": 4 samples are always there.
    #[test]
    fn webgl_draws_with_one_sample() {
        use wgpu::Backend;
        assert_eq!(samples(true, Backend::Gl, true), 1);
        assert_eq!(samples(true, Backend::BrowserWebGpu, true), SAMPLES);
        assert_eq!(samples(true, Backend::Gl, false), SAMPLES);
        assert_eq!(samples(true, Backend::Vulkan, false), SAMPLES);
        assert_eq!(samples(false, Backend::Vulkan, false), 1);
    }

    /// Held by each test that draws, from before it makes a card until it has dropped it. The
    /// Vulkan loader of Ubuntu 26.04 crashes when one thread lists the cards while another
    /// uses its own (issue #559); the apps make one card, once.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static CARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
        // a test that failed leaves nothing behind that another reads
        CARD.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The graphics card, or the software one of Mesa. `None` where there is neither, unless
    /// `INTUICAM_NEEDS_GPU` says that there must be one (CI on Linux). `plain`: without what
    /// [`ask_for`] asks for, as in a browser.
    fn card(plain: bool) -> Option<RenderState> {
        let state = std::panic::catch_unwind(|| {
            let mut options = egui_wgpu::WgpuConfiguration {
                wgpu_setup: kittest::default_wgpu_setup(),
                ..egui_wgpu::WgpuConfiguration::default()
            };
            if !plain {
                ask_for(&mut options);
            }
            kittest::create_render_state(
                options.wgpu_setup,
                egui_wgpu::RendererOptions::PREDICTABLE,
            )
        })
        .ok();
        assert!(
            state.is_some() || std::env::var_os("INTUICAM_NEEDS_GPU").is_none(),
            "no graphics card"
        );
        state
    }

    type Surface = ([u8; 3], [i32; 3]);

    /// How far apart the hues of two colours are, whatever light falls on them.
    fn hue_apart(a: [u8; 3], b: [u8; 3]) -> f64 {
        let hue = |c: [u8; 3]| {
            let v = DVec3::from_array(c.map(f64::from));
            (v - DVec3::splat(v.element_sum() / 3.0)).normalize_or_zero()
        };
        hue(a).distance(hue(b))
    }

    fn cuboid(min: DVec3, max: DVec3, color: Color32) -> PartMesh {
        let p = |i: usize| {
            DVec3::new(
                [min.x, max.x][i & 1],
                [min.y, max.y][i >> 1 & 1],
                [min.z, max.z][i >> 2 & 1],
            )
        };
        let quads = [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ];
        let tris = quads
            .iter()
            .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
            .map(|t| t.map(p))
            .collect();
        PartMesh::from_tris(tris, color)
    }

    /// Side of the square view, points and pixels.
    const SIDE: usize = 240;
    const RADIUS: f64 = 100.0;

    /// The scene seen from each of `orbits`.
    fn picture(
        state: &RenderState,
        parts: &[Placed<'_>],
        orbits: &[Orbit],
    ) -> Vec<image::RgbaImage> {
        let now = std::cell::Cell::new(orbits[0]);
        let mut harness = Harness::builder()
            .with_size(egui::Vec2::splat(SIDE as f32))
            .with_pixels_per_point(1.0)
            .renderer(kittest::WgpuTestRenderer::from_render_state(state.clone()))
            .build_ui(|ui| {
                if !installed(ui.ctx()) {
                    install(ui.ctx(), state);
                }
                let whole = Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(SIDE as f32));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(whole));
                child.set_clip_rect(whole);
                let up = Upright::PART;
                let mut orbit = now.get();
                show_scene(&mut child, &mut orbit, up, DVec3::ZERO, RADIUS, parts, &[]);
            });
        orbits
            .iter()
            .map(|o| {
                now.set(*o);
                harness.run();
                harness.render().expect("picture")
            })
            .collect()
    }

    /// The first surface that the ray through a point of the screen meets: its colour and its
    /// normal, rounded.
    fn first_surface(parts: &[Placed<'_>], c: &Camera, x: f64, y: f64) -> Option<Surface> {
        let from = c.centre + c.right * (x / c.scale) + c.up * (y / c.scale);
        let mut best: Option<(f64, Surface)> = None;
        for p in parts {
            for (t, _, tint) in p.part.triangles() {
                let [a, b, d] = t.map(|v| p.transform.transform_point3(v));
                let n = (b - a).cross(d - a);
                let facing = n.dot(c.toward);
                if facing <= 1e-12 {
                    continue;
                }
                let depth = (a - from).dot(n) / facing;
                let at = from + c.toward * depth;
                let inside = [(a, b), (b, d), (d, a)]
                    .iter()
                    .all(|(u, v)| (*v - *u).cross(at - *u).dot(n) >= 0.0);
                if inside && best.is_none_or(|(k, _)| depth > k) {
                    let [r, g, b, _] = tint.unwrap_or(p.part.color).to_array();
                    let normal = (n.normalize() * 100.0).round().as_ivec3().to_array();
                    best = Some((depth, ([r, g, b], normal)));
                }
            }
        }
        best.map(|b| b.1)
    }

    // Reference: closed form. An orthographic view shows, at each pixel, the surface that the
    // ray through it meets first (ray and plane, half-plane tests in f64). Each part has a hue
    // of its own, which tells them apart in any light. The scene is the case of issue #532: a
    // long cover 0.5 mm in front of a long slide, small parts on it, one part tinted, one
    // turned and one stretched like a bellows. Pixels whose neighbours within two pixels lie on
    // another surface are left out: silhouettes are drawn there.
    #[test]
    fn every_pixel_shows_the_nearest_surface() {
        nearest_surfaces(false);
    }

    // Reference: as `every_pixel_shows_the_nearest_surface`.
    #[test]
    fn every_pixel_shows_the_nearest_surface_on_a_plain_card() {
        nearest_surfaces(true);
    }

    fn nearest_surfaces(plain: bool) {
        let _alone = alone();
        let Some(state) = card(plain) else {
            eprintln!("no graphics card: skipped");
            return;
        };
        let v = DVec3::new;
        let slide = cuboid(
            v(-60., -30., -90.),
            v(60., 0., 90.),
            Color32::from_rgb(40, 90, 220),
        );
        let cover = cuboid(
            v(-40., 0.5, -88.),
            v(50., 2., 70.),
            Color32::from_rgb(230, 140, 30),
        );
        let mut screw = cuboid(v(-3., 2., -3.), v(3., 5., 3.), Color32::from_gray(90));
        screw.tint_all(Color32::from_rgb(200, 60, 160));
        let ring = geo::MultiPolygon(vec![geo::Polygon::new(
            geo::LineString::from(vec![(0., 8.), (1., 8.), (1., 20.), (0., 20.), (0., 8.)]),
            vec![],
        )]);
        let bellows =
            PartMesh::from_tris(revolve_region(&ring, 24), Color32::from_rgb(40, 200, 60));
        let at = DMat4::from_translation;
        let parts = [
            Placed {
                part: &slide,
                transform: DMat4::IDENTITY,
            },
            Placed {
                part: &cover,
                transform: DMat4::IDENTITY,
            },
            Placed {
                part: &screw,
                transform: at(v(30., 0., 60.)),
            },
            Placed {
                part: &screw,
                transform: at(v(-20., 0., -50.)) * DMat4::from_rotation_y(0.6),
            },
            Placed {
                part: &bellows,
                transform: at(v(20., 10., -40.)) * DMat4::from_scale(v(1., 1., 70.)),
            },
        ];
        let turned = |yaw, pitch, zoom| Orbit {
            yaw,
            pitch,
            zoom,
            ..Orbit::default()
        };
        let orbits = [
            turned(0.0, 0.0, 1.0),
            turned(-0.7, 0.5, 1.0),
            turned(1.1, -0.4, 2.5),
        ];
        let pictures = picture(&state, &parts, &orbits);
        let background = f64::from(
            intuicam_theme::current(&egui::Context::default())
                .view
                .background_3d
                .c()
                .r(),
        );
        for (orbit, picture) in orbits.into_iter().zip(pictures) {
            let (right, up, toward) = crate::view3d::axes(&orbit);
            let camera = Camera {
                right,
                up,
                toward,
                centre: DVec3::ZERO,
                scale: SIDE as f64 * 0.45 / RADIUS * orbit.zoom,
                sky: DVec3::X,
            };
            let half = SIDE as f64 * 0.5;
            let at = |x: f64, y: f64| first_surface(&parts, &camera, x - half, half - y);
            let (mut solid, mut empty) = (0, 0);
            for (x, y) in (2..SIDE - 2)
                .step_by(3)
                .flat_map(|x| (2..SIDE - 2).step_by(3).map(move |y| (x, y)))
            {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let want = at(px, py);
                let edge = [(-2., -2.), (2., -2.), (-2., 2.), (2., 2.)]
                    .iter()
                    .any(|(dx, dy)| at(px + dx, py + dy) != want);
                if edge {
                    continue;
                }
                let got = picture.get_pixel(x as u32, y as u32).0;
                if let Some((want, _)) = want {
                    solid += 1;
                    let off = hue_apart([got[0], got[1], got[2]], want);
                    assert!(off < 0.2, "{orbit:?} at {x}, {y}: {got:?}, not {want:?}");
                } else {
                    empty += 1;
                    assert_eq!(f64::from(got[0]), background, "{orbit:?} at {x}, {y}");
                }
            }
            assert!(solid > 1500 && empty + solid > 3000, "{solid} {empty}");
        }
    }

    /// A quarter of the picture's side in mm.
    const R: f64 = 50.0;

    /// A bar along the spindle with `n` sides, its normals the cylinder's or its sides'.
    fn bar(n: u32, round: bool) -> PartMesh {
        let around = |i: u32| {
            let (s, c) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).sin_cos();
            DVec3::new(c, s, 0.0)
        };
        let mut bar = intuicam_geom::SurfaceMesh::default();
        for i in 0..n {
            for z in [-BAR_HALF, BAR_HALF] {
                for (j, k) in [(i, i), (i + 1, i)] {
                    bar.positions.push(around(j) * R + DVec3::Z * z);
                    let side = (around(k) + around(k + 1)).normalize();
                    bar.normals.push(if round { around(j) } else { side });
                }
            }
            let a = 4 * i;
            let sides = [[a, a + 1, a + 3], [a, a + 3, a + 2]];
            bar.triangles.extend(sides);
        }
        let color = Color32::from_rgb(200, 120, 60);
        let end = |z| (0..=n).map(|i| around(i) * R + DVec3::Z * z).collect();
        bar.edges = vec![end(-BAR_HALF), end(BAR_HALF)];
        PartMesh::from_surface(&bar, color)
    }

    const BAR_HALF: f64 = 30.0;

    // Reference: closed form. The light on a surface depends on its normal alone, so 32 flat
    // sides with the cylinder's own normals look like the cylinder, here one of 4000 sides,
    // whose normals are off by 0.05° at most. The same 32 sides with their own normals do not.
    // The bar's end is an edge, drawn as a dark line.
    #[test]
    fn a_curved_face_is_lit_as_the_surface_it_stands_for() {
        let _alone = alone();
        if card(false).is_none() {
            eprintln!("no graphics card: skipped");
            return;
        }
        let rest = Orbit {
            yaw: 0.0,
            pitch: 0.0,
            ..Orbit::default()
        };
        let seen = |part: PartMesh| {
            let transform = DMat4::IDENTITY;
            let part = &part;
            // a test renderer takes a fresh card each time
            let state = card(false).expect("there was one before");
            picture(&state, &[Placed { part, transform }], &[rest]).remove(0)
        };
        let (coarse, fine) = (seen(bar(32, true)), seen(bar(4000, true)));
        let flat = seen(bar(32, false));
        let scale = SIDE as f64 * 0.45 / RADIUS;
        let middle = SIDE as u32 / 2;
        let (mut checked, mut worst, mut worst_flat) = (0, 0, 0);
        for y in 0..SIDE as u32 {
            let x = (f64::from(middle) - f64::from(y) - 0.5) / scale;
            if x.abs() > R * 0.95 {
                continue;
            }
            let at = |p: &image::RgbaImage| p.get_pixel(middle, y).0;
            let off = |p| {
                let pairs = at(p).into_iter().zip(at(&fine));
                pairs.map(|(a, b)| a.abs_diff(b)).max().unwrap_or(255)
            };
            worst = worst.max(off(&coarse));
            worst_flat = worst_flat.max(off(&flat));
            checked += 1;
        }
        assert!(checked > 90, "{checked}");
        assert!(worst <= 2 && worst_flat > 2 * worst, "{worst} {worst_flat}");
        // the edge at the bar's end
        let at = (f64::from(middle) + BAR_HALF * scale) as u32;
        let edge = coarse.get_pixel(at, middle).0;
        let face = coarse.get_pixel(at - 4, middle).0;
        assert!(
            f64::from(edge[0]) < 0.75 * f64::from(face[0]),
            "{edge:?} {face:?}"
        );
    }
}
