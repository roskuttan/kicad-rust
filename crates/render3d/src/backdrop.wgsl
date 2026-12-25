@vertex
fn everywhere(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(index & 1u) * 4.0 - 1.0, f32(index >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn backdrop(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4(background(at.xy), 1.0);
}
