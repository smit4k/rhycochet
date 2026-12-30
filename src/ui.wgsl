// The launcher. Positions are in pixels, and colours are sRGB throughout.

@group(0) @binding(0) var<uniform> screen_size: vec2<f32>;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct Vertex {
    @location(0) position: vec2<f32>,
    // For rectangles, the position relative to the middle.
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    // Half the width and height, the corner radius, and the width of the
    // border or 0 to fill it. All are 0 for images.
    @location(3) shape: vec4<f32>,
}

struct Fragment {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) @interpolate(flat) shape: vec4<f32>,
}

@vertex
fn vertex(in: Vertex) -> Fragment {
    var out: Fragment;
    let position = in.position / screen_size * 2.0 - 1.0;
    out.clip_position = vec4(position.x, -position.y, 0.0, 1.0);
    out.uv = in.uv;
    out.colour = in.colour;
    out.shape = in.shape;
    return out;
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4<f32> {
    let pixel = textureSample(image, image_sampler, in.uv) * in.colour;
    if in.shape.x == 0.0 {
        return pixel;
    }
    let radius = in.shape.z;
    let border = in.shape.w;
    let corner = abs(in.uv) - in.shape.xy + radius;
    let distance = length(max(corner, vec2(0.0))) + min(max(corner.x, corner.y), 0.0) - radius;
    var coverage = clamp(0.5 - distance, 0.0, 1.0);
    if border > 0.0 {
        coverage *= clamp(distance + border + 0.5, 0.0, 1.0);
    }
    return vec4(in.colour.rgb, in.colour.a * coverage);
}
