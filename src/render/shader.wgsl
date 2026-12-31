// Colours are sRGB throughout, and blended as such, as in the game.

@group(0) @binding(0) var<uniform> projection: mat4x4<f32>;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    // For rounded rectangles, their size and corner radius.
    @location(3) rounding: vec3<f32>,
}

struct Fragment {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) @interpolate(flat) rounding: vec3<f32>,
}

@vertex
fn vertex(in: Vertex) -> Fragment {
    var out: Fragment;
    out.clip_position = projection * vec4(in.position, 1.0);
    out.uv = in.uv;
    out.colour = in.colour;
    out.rounding = in.rounding;
    return out;
}

// Trails are thousands of these, so there is only one for each square instead of
// one for each of its corners.
struct Dot {
    @location(0) position: vec3<f32>,
    @location(1) radius: f32,
    @location(2) colour: vec4<f32>,
}

@vertex
fn dot(in: Dot, @builtin(vertex_index) i: u32) -> Fragment {
    // Two triangles, with the same corners as other images have.
    let corner = vec2(f32((0x16u >> i) & 1u), f32((0x34u >> i) & 1u));
    let offset = (corner * 2.0 - 1.0) * in.radius;
    var out: Fragment;
    out.clip_position = projection * vec4(in.position + vec3(offset, 0.0), 1.0);
    out.uv = vec2(corner.x, 1.0 - corner.y);
    out.colour = in.colour;
    out.rounding = vec3(0.0);
    return out;
}

@fragment
fn textured(in: Fragment) -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, in.uv) * in.colour;
}

@fragment
fn plain(in: Fragment) -> @location(0) vec4<f32> {
    let size = in.rounding.xy;
    let radius = in.rounding.z;
    let past_corner = max(abs(in.uv - 0.5) * size - size / 2.0 + radius, vec2(0.0));
    let distance = length(past_corner) - radius;
    let softness = max(fwidth(distance), 1e-6);
    let coverage = 1.0 - smoothstep(0.0, softness, distance);
    return vec4(in.colour.rgb, in.colour.a * coverage);
}

// Covers everything, for copying one whole texture onto another.
@vertex
fn cover(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn copy(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(image, vec2<i32>(position.xy), 0);
}
