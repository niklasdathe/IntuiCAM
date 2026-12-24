//! Draws the 3D views on the graphics card, which compares depth for every pixel, so a part
//! never shows through one in front of it whatever its triangles look like (issue #532).
//!
//! The picture is drawn into a texture of its own (with its own depth buffer and four samples
//! per pixel) and that texture is put on the page, so the page's own render pass needs no
//! depth buffer. The triangles stay on the card: a moved part sends one matrix.
//!
//! A front end calls [`install`] once. Without it, or without wgpu, the views sort their
//! triangles and draw them with egui's painter as before.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use egui::epaint::ViewportInPixels;
use egui::{Color32, Id, PaintCallbackInfo, Rect};
use egui_wgpu::wgpu::{self, util::DeviceExt as _};
use egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use intuicam_geom::{DMat3, DMat4, DVec3};

use crate::view3d::{PartMesh, Placed, AMBIENT, DIFFUSE};

/// Colour format of the views' own textures: sRGB values as egui stores them, unconverted.
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Format of the depth buffer.
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Samples per pixel; WebGPU guarantees 4 for both formats.
const SAMPLES: u32 = 4;
/// Position (3 × f32), normal (4 × i16) and tint (4 × u8), as words.
const VERTEX_WORDS: usize = 6;
/// Size of the uniforms of one part: two matrices and three vectors, as `f32`.
const UNIFORM_FLOATS: usize = 16 + 12 + 4 + 4;
const UNIFORM_BYTES: u64 = (UNIFORM_FLOATS * 4) as u64;

/// Lets the 3D views of `ctx` draw on the graphics card of `state`. Call it once where the
/// window is made (`eframe::CreationContext::wgpu_render_state`).
pub fn install(ctx: &egui::Context, state: &RenderState) {
    let gpu = Gpu::new(&state.device, state.target_format);
    state.renderer.write().callback_resources.insert(gpu);
    ctx.data_mut(|d| d.insert_temp(installed_id(), true));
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
    /// Scene point in the middle of the view.
    pub centre: DVec3,
    /// Screen points per mm.
    pub scale: f64,
    /// Direction to the light.
    pub light: DVec3,
}

/// One 3D view for one frame.
pub(crate) struct Frame {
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
        d.reject_from_normalized(camera.toward).length() < half + radius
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

/// The triangles of one part on the card.
struct Uploaded {
    identity: Arc<()>,
    buffer: wgpu::Buffer,
    vertices: u32,
    /// The edges' straight pieces, and how many.
    edges: Option<(wgpu::Buffer, u32)>,
}

/// What the picture of a view was last drawn from.
#[derive(PartialEq)]
struct Drawn {
    camera: Camera,
    points_per_pixel: f32,
    parts: Vec<(usize, DMat4, Color32)>,
}

/// The textures of one view.
struct Target {
    size: [u32; 2],
    color: wgpu::TextureView,
    resolved: wgpu::TextureView,
    depth: wgpu::TextureView,
    bind: wgpu::BindGroup,
    drawn: Option<Drawn>,
}

/// What the views keep on the card.
struct Gpu {
    solid: wgpu::RenderPipeline,
    edges: wgpu::RenderPipeline,
    solid_layout: wgpu::BindGroupLayout,
    onto_page: wgpu::RenderPipeline,
    page_layout: wgpu::BindGroupLayout,
    /// Bytes from one part's uniforms to the next.
    stride: u64,
    meshes: HashMap<usize, Uploaded>,
    targets: HashMap<Id, Target>,
}

fn key(p: &PartMesh) -> usize {
    Arc::as_ptr(p.identity()) as usize
}

impl Gpu {
    fn new(device: &wgpu::Device, page_format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("intuicam-view 3D"),
            source: wgpu::ShaderSource::Wgsl(include_str!("view3d.wgsl").into()),
        });
        let solid_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("3D part"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: NonZeroU64::new(UNIFORM_BYTES),
                },
                count: None,
            }],
        });
        let page_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("3D view on the page"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Snorm16x4, 2 => Unorm8x4
        ];
        let triangles = wgpu::VertexBufferLayout {
            array_stride: (VERTEX_WORDS * 4) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        };
        let ends = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let pieces = wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ends,
        };
        let pipeline = |label,
                        layout: &wgpu::BindGroupLayout,
                        buffer: Option<wgpu::VertexBufferLayout<'_>>,
                        [vs, fs]: [&str; 2],
                        format| {
            let solid = buffer.is_some();
            let strip = vs == "vs_edge";
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            let buffers = [buffer];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    buffers: if solid { &buffers } else { &[] },
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: (solid && !strip).then_some(wgpu::Face::Back),
                    topology: if strip {
                        wgpu::PrimitiveTopology::TriangleStrip
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: solid.then(|| wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: wgpu::StencilState::default(),
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: if solid { SAMPLES } else { 1 },
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        // edges are partly covered: premultiplied alpha, as egui's own
                        blend: (!solid).then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let page_fs = if page_format.is_srgb() {
            "fs_page_linear"
        } else {
            "fs_page"
        };
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        Self {
            solid: pipeline(
                "3D parts",
                &solid_layout,
                Some(triangles),
                ["vs_solid", "fs_solid"],
                COLOR,
            ),
            onto_page: pipeline(
                "3D view on the page",
                &page_layout,
                None,
                ["vs_page", page_fs],
                page_format,
            ),
            edges: pipeline(
                "3D edges",
                &solid_layout,
                Some(pieces),
                ["vs_edge", "fs_edge"],
                COLOR,
            ),
            solid_layout,
            page_layout,
            stride: UNIFORM_BYTES.div_ceil(align) * align,
            meshes: HashMap::new(),
            targets: HashMap::new(),
        }
    }

    fn target(&self, device: &wgpu::Device, size: [u32; 2]) -> Target {
        let texture = |label, format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let none = wgpu::TextureUsages::empty();
        let resolved = texture("3D view", COLOR, 1, wgpu::TextureUsages::TEXTURE_BINDING);
        Target {
            size,
            color: texture("3D view, samples", COLOR, SAMPLES, none),
            depth: texture("3D view, depth", DEPTH, SAMPLES, none),
            bind: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("3D view on the page"),
                layout: &self.page_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&resolved),
                }],
            }),
            resolved,
            drawn: None,
        }
    }
}

/// The vertices of `part` as the card reads them.
fn vertices(part: &PartMesh) -> Vec<u32> {
    let mut out = Vec::with_capacity(part.len() * 3 * VERTEX_WORDS);
    let snorm = |v: f64| u32::from((v.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16);
    for (i, (t, _, tint)) in part.triangles().enumerate() {
        // alpha 0: the part's own colour
        let tint = u32::from_le_bytes(tint.map_or([0; 4], |c| c.to_array()));
        for (p, n) in t.iter().zip(part.corner_normals(i)) {
            let normal = [snorm(n.x) | snorm(n.y) << 16, snorm(n.z)];
            out.extend([p.x, p.y, p.z].map(|v| (v as f32).to_bits()));
            out.extend([normal[0], normal[1], tint.to_le()]);
        }
    }
    out
}

/// The straight pieces of the part's edges as the card reads them.
fn edges(device: &wgpu::Device, part: &PartMesh) -> Option<(wgpu::Buffer, u32)> {
    let ends = part.edges();
    let floats: Vec<f32> = ends
        .iter()
        .flatten()
        .flat_map(|p| [p.x as f32, p.y as f32, p.z as f32])
        .collect();
    (!ends.is_empty()).then(|| {
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3D edges"),
            contents: bytemuck::cast_slice(&floats),
            usage: wgpu::BufferUsages::VERTEX,
        });
        (buffer, ends.len() as u32)
    })
}

/// The uniforms of one part: to clip space, directions to the scene, light and colour.
fn uniforms(
    camera: &Camera,
    half: [f64; 2],
    depth: (f64, f64),
    m: DMat4,
    color: Color32,
) -> [f32; UNIFORM_FLOATS] {
    // clip x and y from −1 to 1 over the view, z from 0 (nearest) to 1
    let span = (depth.1 - depth.0).max(1e-6);
    let row = |d: DVec3, k: f64, o: f64| (d * k).extend(o - camera.centre.dot(d) * k);
    let clip = DMat4::from_cols(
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
        * m;
    // normals turn with the inverse transpose, which also holds for a stretched bellows
    let normal = DMat3::from_mat4(m).inverse().transpose();
    let mut u = [0.0_f32; UNIFORM_FLOATS];
    for (o, v) in u[..16].iter_mut().zip(clip.to_cols_array()) {
        *o = v as f32;
    }
    for (c, col) in normal.to_cols_array_2d().iter().enumerate() {
        for (r, v) in col.iter().enumerate() {
            u[16 + 4 * c + r] = *v as f32;
        }
    }
    // an edge is one point wide, and two in front of its faces: enough for one tilted by 75°
    u[19] = (1.0 / half[0]) as f32;
    u[23] = (1.0 / half[1]) as f32;
    u[27] = (2.0 / camera.scale / span) as f32;
    let l = camera.light;
    for (o, v) in u[28..32].iter_mut().zip([l.x, l.y, l.z, AMBIENT]) {
        *o = v as f32;
    }
    let [r, g, b, _] = color.to_array();
    for (o, v) in u[32..].iter_mut().zip([r, g, b]) {
        *o = f32::from(v) / 255.0;
    }
    u[35] = DIFFUSE as f32;
    u
}

/// Smallest and largest distance towards the viewer of any part, from its bounding sphere.
fn depth_range(camera: &Camera, parts: &[(PartMesh, DMat4)]) -> (f64, f64) {
    parts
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
        })
}

impl CallbackTrait for Frame {
    fn prepare(
        &self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(gpu) = resources.get_mut::<Gpu>() else {
            return Vec::new();
        };
        let view = ViewportInPixels::from_points(
            &self.rect,
            screen.pixels_per_point,
            screen.size_in_pixels,
        );
        let size = [view.width_px.max(1) as u32, view.height_px.max(1) as u32];
        let drawn = Drawn {
            camera: self.camera,
            points_per_pixel: screen.pixels_per_point,
            parts: self
                .parts
                .iter()
                .map(|(p, m)| (key(p), *m, p.color))
                .collect(),
        };
        let mut target = match gpu.targets.remove(&self.id) {
            Some(t) if t.size == size => t,
            _ => gpu.target(device, size),
        };
        if target.drawn.as_ref() == Some(&drawn) {
            gpu.targets.insert(self.id, target);
            return Vec::new();
        }
        // a part no one else holds any more has left the scene
        gpu.meshes.retain(|_, m| Arc::strong_count(&m.identity) > 1);
        for (p, _) in &self.parts {
            gpu.meshes.entry(key(p)).or_insert_with(|| Uploaded {
                identity: p.identity().clone(),
                buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("3D part"),
                    contents: bytemuck::cast_slice(&vertices(p)),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                vertices: (p.len() * 3) as u32,
                edges: edges(device, p),
            });
        }
        // half the view in points, from whole pixels so that the picture is not stretched
        let half = size.map(|s| f64::from(s) * 0.5 / f64::from(screen.pixels_per_point));
        let depth = depth_range(&self.camera, &self.parts);
        let mut bytes = vec![0_u8; gpu.stride as usize * self.parts.len().max(1)];
        for ((p, m), at) in self
            .parts
            .iter()
            .zip(bytes.chunks_exact_mut(gpu.stride as usize))
        {
            let u = uniforms(&self.camera, half, depth, *m, p.color);
            at[..UNIFORM_BYTES as usize].copy_from_slice(bytemuck::cast_slice(&u));
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3D parts, where they stand"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3D parts, where they stand"),
            layout: &gpu.solid_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &buffer,
                    offset: 0,
                    size: NonZeroU64::new(UNIFORM_BYTES),
                }),
            }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("3D view"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.color,
                resolve_target: Some(&target.resolved),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Discard,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&gpu.solid);
        for (i, (p, _)) in self.parts.iter().enumerate() {
            let Some(mesh) = gpu.meshes.get(&key(p)) else {
                continue;
            };
            pass.set_bind_group(0, &bind, &[(gpu.stride * i as u64) as u32]);
            pass.set_vertex_buffer(0, mesh.buffer.slice(..));
            pass.draw(0..mesh.vertices, 0..1);
            if let Some((buffer, pieces)) = &mesh.edges {
                pass.set_pipeline(&gpu.edges);
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..4, 0..*pieces);
                pass.set_pipeline(&gpu.solid);
            }
        }
        drop(pass);
        target.drawn = Some(drawn);
        gpu.targets.insert(self.id, target);
        Vec::new()
    }

    fn paint(
        &self,
        _info: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(gpu) = resources.get::<Gpu>() else {
            return;
        };
        if let Some(target) = gpu.targets.get(&self.id) {
            pass.set_pipeline(&gpu.onto_page);
            pass.set_bind_group(0, &target.bind, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view3d::{revolve_region, show_scene, Orbit, Upright};
    use egui_kittest::{wgpu as kittest, Harness};

    /// The graphics card, or the software one of Mesa. `None` where there is neither, unless
    /// `INTUICAM_NEEDS_GPU` says that there must be one (CI on Linux).
    fn card() -> Option<RenderState> {
        let state = std::panic::catch_unwind(|| {
            kittest::create_render_state(
                kittest::default_wgpu_setup(),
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

    /// The colour of the first surface that the ray through a point of the screen meets.
    fn first_surface(parts: &[Placed<'_>], c: &Camera, x: f64, y: f64) -> Option<[f64; 3]> {
        let from = c.centre + c.right * (x / c.scale) + c.up * (y / c.scale);
        let mut best: Option<(f64, [f64; 3])> = None;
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
                    let shade = AMBIENT + DIFFUSE * n.normalize().dot(c.light).max(0.0);
                    let [r, g, b, _] = tint.unwrap_or(p.part.color).to_array();
                    best = Some((depth, [r, g, b].map(|v| f64::from(v) * shade)));
                }
            }
        }
        best.map(|b| b.1)
    }

    // Reference: closed form. An orthographic view shows, at each pixel, the surface that the
    // ray through it meets first (ray and plane, half-plane tests in f64), shaded by Lambert's
    // cosine law. The scene is the case of issue #532: a long cover 0.5 mm in front of a long
    // slide, small parts on it, one part tinted, one turned and one stretched like a bellows.
    // Pixels whose neighbours within a pixel differ lie on an edge and are left out.
    #[test]
    fn every_pixel_shows_the_nearest_surface() {
        let Some(state) = card() else {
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
        let mut screw = cuboid(
            v(-3., 2., -3.),
            v(3., 5., 3.),
            Color32::from_rgb(90, 200, 90),
        );
        screw.tint_all(Color32::from_rgb(200, 60, 160));
        let ring = geo::MultiPolygon(vec![geo::Polygon::new(
            geo::LineString::from(vec![(0., 8.), (1., 8.), (1., 20.), (0., 20.), (0., 8.)]),
            vec![],
        )]);
        let bellows = PartMesh::from_tris(revolve_region(&ring, 24), Color32::from_gray(200));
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
        let turned = |yaw, pitch, zoom| Orbit { yaw, pitch, zoom };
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
                light: crate::view3d::light(right, up, toward),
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
                let edge = [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)]
                    .iter()
                    .any(|(dx, dy)| at(px + dx, py + dy) != want);
                if edge {
                    continue;
                }
                let got = picture.get_pixel(x as u32, y as u32).0;
                if let Some(want) = want {
                    solid += 1;
                    for (g, w) in got.iter().zip(want) {
                        assert!(
                            (f64::from(*g) - w).abs() <= 1.0,
                            "{orbit:?} at {x}, {y}: {got:?}, not {want:?}"
                        );
                    }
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

    // Reference: closed form. A bar of radius R seen from the side: at x across it the
    // surface's normal is (x, √(R² − x²)) / R, lit by Lambert's cosine law. The mesh has 32
    // flat sides, its normals are the cylinder's. A flat side alone would be up to 13 of 255
    // off. The bar's end is an edge, drawn as a dark line; its sides' seam is not in the mesh.
    #[test]
    fn a_curved_face_is_lit_as_the_surface_it_stands_for() {
        let Some(state) = card() else {
            eprintln!("no graphics card: skipped");
            return;
        };
        let n = 32_u32;
        let around = |i: u32| {
            let (s, c) = (std::f64::consts::TAU * f64::from(i) / f64::from(n)).sin_cos();
            DVec3::new(c, s, 0.0)
        };
        let (half, mut bar) = (30.0, intuicam_geom::SurfaceMesh::default());
        for i in 0..n {
            for z in [-half, half] {
                bar.positions.push(around(i) * R + DVec3::Z * z);
                bar.normals.push(around(i));
            }
            let (a, b) = (2 * i, 2 * ((i + 1) % n));
            bar.triangles.extend([[a, b, b + 1], [a, b + 1, a + 1]]);
        }
        let end = |z| (0..=n).map(|i| around(i) * R + DVec3::Z * z).collect();
        bar.edges = vec![end(-half), end(half)];
        let part = PartMesh::from_surface(&bar, Color32::from_rgb(200, 120, 60));
        let parts = [Placed {
            part: &part,
            transform: DMat4::IDENTITY,
        }];
        let rest = Orbit {
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
        };
        let picture = picture(&state, &parts, &[rest]).remove(0);
        let (right, up, toward) = crate::view3d::axes(&rest);
        let light = crate::view3d::light(right, up, toward);
        let scale = SIDE as f64 * 0.45 / RADIUS;
        let middle = SIDE / 2;
        let mut checked = 0;
        for y in 0..SIDE {
            let x = (middle as f64 - y as f64 - 0.5) / scale;
            if x.abs() > R * 0.97 {
                continue;
            }
            let normal = up * (x / R) + toward * (1.0 - (x / R).powi(2)).sqrt();
            let shade = AMBIENT + DIFFUSE * normal.dot(light).max(0.0);
            let got = picture.get_pixel(middle as u32, y as u32).0;
            for (g, w) in got.iter().zip([200.0, 120.0, 60.0]) {
                assert!((f64::from(*g) - w * shade).abs() <= 2.0, "{x}: {got:?}");
            }
            checked += 1;
        }
        assert!(checked > 90, "{checked}");
        // the edge at the bar's end
        let at = middle as f64 + half * scale;
        let edge = picture.get_pixel(at as u32, middle as u32).0;
        let face = picture.get_pixel(at as u32 - 4, middle as u32).0;
        assert!(
            f64::from(edge[0]) < 0.75 * f64::from(face[0]),
            "{edge:?} {face:?}"
        );
    }
}
