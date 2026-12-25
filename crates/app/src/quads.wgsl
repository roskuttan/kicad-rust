struct Window {
    size: vec2<f32>,
    pad: vec2<f32>,
}

@group(0) @binding(0) var<uniform> window: Window;
@group(0) @binding(1) var letters: texture_2d<f32>;

struct Quad {
    @location(0) box: vec4<f32>,
    @location(1) clip: vec4<f32>,
    // Corner radius, border width, softness, and 1 for a picture from the shared one.
    @location(2) form: vec4<f32>,
    // Direction of the box's x axis, and the picture's place.
    @location(3) turn: vec4<f32>,
    @location(4) fill: vec4<f32>,
    @location(5) border: vec4<f32>,
}

struct Out {
    @builtin(position) position: vec4<f32>,
    // From the middle of the box.
    @location(0) at: vec2<f32>,
    @location(1) @interpolate(flat) half: vec2<f32>,
    @location(2) @interpolate(flat) clip: vec4<f32>,
    @location(3) @interpolate(flat) form: vec4<f32>,
    @location(4) @interpolate(flat) cell: vec2<f32>,
    @location(5) @interpolate(flat) fill: vec4<f32>,
    @location(6) @interpolate(flat) border: vec4<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, q: Quad) -> Out {
    let corner = vec2(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    let half = q.box.zw * 0.5;
    var out: Out;
    let soft = select(1.0 + q.form.z, 0.0, q.form.w > 0.5);
    out.at = corner * (half + soft);
    let x = q.turn.xy;
    let p = q.box.xy + half + x * out.at.x + vec2(-x.y, x.x) * out.at.y;
    out.position = vec4(p.x * 2.0 / window.size.x - 1.0, 1.0 - p.y * 2.0 / window.size.y, 0.0, 1.0);
    out.half = half;
    out.clip = q.clip;
    out.form = q.form;
    out.cell = q.turn.zw;
    out.fill = q.fill;
    out.border = q.border;
    return out;
}

@fragment
fn fragment(in: Out) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    // Read before any return, as not every graphics card allows it after one.
    let texel = vec2<i32>(floor(in.at + in.half + in.cell));
    let letter = textureLoad(letters, texel, 0).r;
    if any(p < in.clip.xy) || any(p > in.clip.zw) {
        discard;
    }
    if in.form.w > 0.5 {
        let a = letter * in.fill.a;
        return vec4(in.fill.rgb * a, a);
    }
    let radius = in.form.x;
    let q = abs(in.at) - (in.half - radius);
    let distance = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
    if in.form.z > 0.0 {
        // A shadow: falls off softly on both sides of the edge.
        let t = clamp(0.5 - distance / (2.0 * in.form.z), 0.0, 1.0);
        let a = in.fill.a * t * t * (3.0 - 2.0 * t);
        return vec4(in.fill.rgb * a, a);
    }
    let outer = clamp(0.5 - distance, 0.0, 1.0);
    let inner = clamp(0.5 - distance - in.form.y, 0.0, 1.0);
    let edge = in.border.a * (outer - inner);
    let body = in.fill.a * inner;
    if in.form.y <= 0.0 {
        let a = in.fill.a * outer;
        return vec4(in.fill.rgb * a, a);
    }
    return vec4(in.border.rgb * edge + in.fill.rgb * body, edge + body);
}
