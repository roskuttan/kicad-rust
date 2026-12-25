// Colours one finished layer and lays it over the picture.

@group(0) @binding(0) var coverage: texture_2d<f32>;
@group(1) @binding(0) var<uniform> color: vec4<f32>;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let p = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let a = textureLoad(coverage, vec2<i32>(at.xy), 0).r * color.a;
    return vec4(color.rgb * a, a);
}
