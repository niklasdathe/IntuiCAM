// The 3D views' shaders (gpu.rs). Colours are sRGB values, as egui stores them.

struct Part {
    clip: mat4x4<f32>,
    // columns of the matrix that turns normals into the scene
    // (their fourth values: size of a pixel in clip x and y, and an edge's step to the viewer)
    normal: mat3x4<f32>,
    // direction to the light, and the share of light everywhere
    light: vec4<f32>,
    // the part's colour, and the share of light that depends on the direction
    color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> part: Part;

struct Solid {
    @builtin(position) at: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) normal: vec3<f32>,
}

@vertex
fn vs_solid(
    @location(0) p: vec3<f32>,
    @location(1) n: vec4<f32>,
    @location(2) tint: vec4<f32>,
) -> Solid {
    let base = select(part.color.rgb, tint.rgb, tint.a > 0.0);
    return Solid(part.clip * vec4<f32>(p, 1.0), base, (part.normal * n.xyz).xyz);
}

@fragment
fn fs_solid(in: Solid) -> @location(0) vec4<f32> {
    let towards = dot(in.normal, part.light.xyz) / max(length(in.normal), 1e-20);
    return vec4<f32>(in.color * (part.light.w + part.color.w * max(towards, 0.0)), 1.0);
}

// A straight piece of an edge from a to b: a strip as wide as a line, drawn a little nearer to
// the viewer than the faces that meet there.
@vertex
fn vs_edge(
    @builtin(vertex_index) i: u32,
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
) -> @builtin(position) vec4<f32> {
    let pixel = vec2<f32>(part.normal[0].w, part.normal[1].w);
    let from_a = part.clip * vec4<f32>(a, 1.0);
    let from_b = part.clip * vec4<f32>(b, 1.0);
    let way = (from_b.xy - from_a.xy) / pixel;
    let along = way / max(length(way), 1e-6);
    let side = vec2<f32>(-along.y, along.x) * select(-0.5, 0.5, (i & 1u) == 1u);
    let at = select(from_a, from_b, i >= 2u);
    return vec4<f32>(at.xy + side * pixel, at.z - part.normal[2].w, 1.0);
}

@fragment
fn fs_edge() -> @location(0) vec4<f32> {
    return vec4<f32>(part.color.rgb * 0.3, 1.0);
}

@group(0) @binding(0) var picture: texture_2d<f32>;

struct Page {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle over the whole view.
@vertex
fn vs_page(@builtin(vertex_index) i: u32) -> Page {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return Page(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

fn pixel(uv: vec2<f32>) -> vec4<f32> {
    let size = textureDimensions(picture);
    let at = min(vec2<u32>(uv * vec2<f32>(size)), size - vec2<u32>(1u));
    return textureLoad(picture, at, 0);
}

@fragment
fn fs_page(in: Page) -> @location(0) vec4<f32> {
    return pixel(in.uv);
}

// For a page whose format converts to sRGB itself (IEC 61966-2-1).
@fragment
fn fs_page_linear(in: Page) -> @location(0) vec4<f32> {
    let c = pixel(in.uv);
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c.rgb <= vec3<f32>(0.04045)), c.a);
}
