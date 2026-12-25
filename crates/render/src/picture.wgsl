struct View {
    center: vec2<i32>,
    scale: vec2<f32>,
    size: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
// Only its opacity counts.
@group(1) @binding(0) var<uniform> color: vec4<f32>;
@group(2) @binding(0) var pixels: texture_2d<f32>;
@group(2) @binding(1) var smoothly: sampler;

struct Corner {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) opacity: f32,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @location(0) center: vec2<i32>,
    @location(1) across: vec2<f32>,
    @location(2) down: vec2<f32>,
    @location(3) opacity: f32,
) -> Corner {
    let at = vec2(f32(index & 1u), f32(index >> 1u));
    let way = at * 2.0 - 1.0;
    let p = (vec2<f32>(center - view.center) + across * way.x + down * way.y) * view.scale;
    var out: Corner;
    out.clip = vec4(p.x * 2.0 / view.size.x, -p.y * 2.0 / view.size.y, 0.0, 1.0);
    out.at = at;
    out.opacity = opacity;
    return out;
}

@fragment
fn fragment(in: Corner) -> @location(0) vec4<f32> {
    // The pixels are already multiplied with their opacity.
    return textureSample(pixels, smoothly, in.at) * in.opacity * color.a;
}
