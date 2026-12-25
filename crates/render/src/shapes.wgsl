struct View {
    // Board point in the middle of the picture, in nanometres.
    center: vec2<i32>,
    // Pixels per nanometre. x is negative when seen from the back.
    scale: vec2<f32>,
    // Picture size in pixels.
    size: vec2<f32>,
    // Lines are at least this wide, in pixels.
    thinnest: f32,
    pad: f32,
}

@group(0) @binding(0) var<uniform> view: View;

fn to_pixels(at: vec2<i32>) -> vec2<f32> {
    // Subtracted as integers, so nothing shakes however far in the view is.
    return vec2<f32>(at - view.center) * view.scale;
}

fn to_clip(p: vec2<f32>) -> vec4<f32> {
    return vec4(p.x * 2.0 / view.size.x, -p.y * 2.0 / view.size.y, 0.0, 1.0);
}

struct Bar {
    @builtin(position) clip: vec4<f32>,
    // Position inside the box, along and across.
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) half: vec2<f32>,
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) strength: f32,
}

@vertex
fn bar_vertex(
    @builtin(vertex_index) index: u32,
    @location(0) center: vec2<i32>,
    @location(1) along: vec2<f32>,
    @location(2) across_radius: vec2<f32>,
    @location(3) strength: f32,
) -> Bar {
    let scale = abs(view.scale.y);
    let axis = along * view.scale;
    let length = length(axis);
    var x = vec2(1.0, 0.0);
    if length > 0.0 {
        x = axis / length;
    }
    let y = vec2(-x.y, x.x);
    let more = max(view.thinnest * 0.5 - across_radius.x * scale, 0.0);
    let half = vec2(length, across_radius.x * scale) + more;
    let corner = vec2(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    var out: Bar;
    // One pixel of room for the soft edge.
    out.at = corner * (half + 1.0);
    out.half = half;
    out.strength = strength;
    out.radius = across_radius.y * scale + more;
    out.clip = to_clip(to_pixels(center) + x * out.at.x + y * out.at.y);
    return out;
}

@fragment
fn bar_fragment(in: Bar) -> @location(0) vec4<f32> {
    let q = abs(in.at) - (in.half - in.radius);
    let distance = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - in.radius;
    // Shapes thinner than a pixel get fainter instead of wider.
    let thin = min(in.half.x, in.half.y);
    let full = min(1.0, 2.0 * thin) / min(1.0, thin + 0.5);
    return vec4(clamp(0.5 - distance, 0.0, 1.0) * full * in.strength);
}

struct Corner {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) strength: f32,
}

@vertex
fn triangle_vertex(@location(0) at: vec2<i32>, @location(1) strength: f32) -> Corner {
    return Corner(to_clip(to_pixels(at)), strength);
}

@fragment
fn triangle_fragment(in: Corner) -> @location(0) vec4<f32> {
    return vec4(in.strength);
}
