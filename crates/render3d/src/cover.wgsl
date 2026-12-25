// Draws copper, openings, silkscreen and holes flat on one face of the board, as plain coverage.

struct Bar {
    @builtin(position) clip: vec4<f32>,
    // Position inside the box, along and across, in millimetres.
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) half: vec2<f32>,
    @location(2) @interpolate(flat) radius: f32,
}

@vertex
fn bar_vertex(
    @builtin(vertex_index) index: u32,
    @location(0) center: vec2<f32>,
    @location(1) along: vec2<f32>,
    @location(2) across_radius: vec2<f32>,
) -> Bar {
    let length = length(along);
    var x = vec2(1.0, 0.0);
    if length > 0.0 {
        x = along / length;
    }
    let y = vec2(-x.y, x.x);
    let half = vec2(length, across_radius.x);
    let z = frame.side * frame.half;
    // Room for the soft edge: about a pixel and a half, more where the board is seen from the side.
    let w = (frame.clip * vec4(center, z, 1.0)).w;
    let towards = normalize(frame.eye - vec3(center, z));
    let room = 1.5 * max(w, 0.0) * frame.low.w / max(abs(towards.z), 0.05);
    let corner = vec2(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    var out: Bar;
    out.at = corner * (half + room);
    out.half = half;
    out.radius = across_radius.y;
    out.clip = frame.clip * vec4(center + x * out.at.x + y * out.at.y, z, 1.0);
    return out;
}

@fragment
fn bar_fragment(in: Bar) -> @location(0) vec4<f32> {
    let right = dpdx(in.at);
    let down = dpdy(in.at);
    let q = abs(in.at) - (in.half - in.radius);
    let distance = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - in.radius;
    // Which way the edge lies.
    var way = vec2(0.0, 1.0);
    if q.x > 0.0 && q.y > 0.0 {
        way = normalize(q);
    } else if q.x > q.y {
        way = vec2(1.0, 0.0);
    }
    way *= sign(in.at + vec2(1e-9));
    let pixel = max(length(vec2(dot(way, right), dot(way, down))), 1e-9);
    // Shapes thinner than a pixel get fainter instead of wider.
    let narrow = select(vec2(0.0, 1.0), vec2(1.0, 0.0), in.half.x < in.half.y);
    let across = max(length(vec2(dot(narrow, right), dot(narrow, down))), 1e-9);
    let thin = min(in.half.x, in.half.y) / across;
    let full = min(1.0, 2.0 * thin) / min(1.0, thin + 0.5);
    return vec4(clamp(0.5 - distance / pixel, 0.0, 1.0) * full);
}

@vertex
fn area_vertex(@location(0) at: vec2<f32>) -> @builtin(position) vec4<f32> {
    return frame.clip * vec4(at, frame.side * frame.half, 1.0);
}

@fragment
fn area_fragment() -> @location(0) vec4<f32> {
    return vec4(1.0);
}
