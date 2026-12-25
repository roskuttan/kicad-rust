struct Light {
    // From the board to the light's picture of it.
    place: mat4x4<f32>,
    towards: vec3<f32>,
    power: f32,
}

struct Frame {
    clip: mat4x4<f32>,
    eye: vec3<f32>,
    // Size of a pixel of the lights' pictures, in millimetres.
    grain: f32,
    size: vec2<f32>,
    // 1 if the front is seen, -1 for the back.
    side: f32,
    // Half the board's thickness.
    half: f32,
    mask: vec4<f32>,
    silk: vec4<f32>,
    finish: vec4<f32>,
    copper: vec4<f32>,
    paste: vec4<f32>,
    body: vec4<f32>,
    accent: vec4<f32>,
    low: vec4<f32>,
    high: vec4<f32>,
    lights: array<Light, 16>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
