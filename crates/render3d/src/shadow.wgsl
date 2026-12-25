struct Place {
    clip: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> light: Place;

@vertex
fn vertex(
    @location(0) at: vec3<f32>,
    @location(3) x: vec4<f32>,
    @location(4) y: vec4<f32>,
    @location(5) z: vec4<f32>,
) -> @builtin(position) vec4<f32> {
    let p = vec4(at, 1.0);
    return light.clip * vec4(dot(x, p), dot(y, p), dot(z, p), 1.0);
}
