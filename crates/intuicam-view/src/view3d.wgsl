// The 3D views' shaders (gpu.rs). Colours are sRGB values, as egui stores them.

struct Part {
    clip: mat4x4<f32>,
    // columns of the matrix that turns normals into the scene
    normal: mat3x4<f32>,
    // direction to the light, and the share of light everywhere
    light: vec4<f32>,
    // the part's colour, and the share of light that depends on the direction
    color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> part: Part;

struct Solid {
    @builtin(position) at: vec4<f32>,
    @location(0) @interpolate(flat, either) color: vec4<f32>,
}

@vertex
fn vs_solid(
    @location(0) p: vec3<f32>,
    @location(1) n: vec4<f32>,
    @location(2) tint: vec4<f32>,
) -> Solid {
    let turned = (part.normal * n.xyz).xyz;
    let towards = dot(turned, part.light.xyz) / max(length(turned), 1e-20);
    let shade = part.light.w + part.color.w * max(towards, 0.0);
    let base = select(part.color.rgb, tint.rgb, tint.a > 0.0);
    return Solid(part.clip * vec4<f32>(p, 1.0), vec4<f32>(base * shade, 1.0));
}

@fragment
fn fs_solid(in: Solid) -> @location(0) vec4<f32> {
    return in.color;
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
