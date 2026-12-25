// The board's grid, and finished pictures of the board laid over it.

struct Grid {
    color: vec4<f32>,
    // Position of one grid point, in pixels.
    origin: vec2<f32>,
    // Pixels between points.
    step: f32,
    radius: f32,
}

@group(0) @binding(0) var<uniform> grid: Grid;

@vertex
fn everywhere(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let p = vec2(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn dots(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let cell = (at.xy - grid.origin) / grid.step;
    let nearest = (cell - round(cell)) * grid.step;
    let a = clamp(grid.radius + 0.5 - length(nearest), 0.0, 1.0) * grid.color.a;
    return vec4(grid.color.rgb * a, a);
}

struct Picture {
    // Pixel of the picture under pixel p: p * scale + offset.
    offset: vec2<f32>,
    scale: f32,
    opacity: f32,
}

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var bilinear: sampler;
@group(1) @binding(2) var<uniform> place: Picture;

@fragment
fn lay(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(picture));
    let p = at.xy * place.scale + place.offset;
    let color = textureSampleLevel(picture, bilinear, p / size, 0.0);
    if any(p < vec2(0.0)) || any(p > size) {
        return vec4(0.0);
    }
    return color * place.opacity;
}
