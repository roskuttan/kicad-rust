// The face of the board that is seen, put together from its layers.

// Copper, openings in the mask, silkscreen, paste.
@group(1) @binding(0) var layers: texture_2d<f32>;
// Holes with copper, holes without, copper that is lit up.
@group(1) @binding(1) var holes: texture_2d<f32>;

struct Face {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
}

@vertex
fn vertex(@location(0) at: vec2<f32>) -> Face {
    var out: Face;
    out.at = vec3(at, frame.side * frame.half);
    out.clip = frame.clip * vec4(out.at, 1.0);
    return out;
}

struct Out {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) samples: u32,
}

@fragment
fn fragment(in: Face) -> Out {
    let here = vec2<i32>(in.clip.xy);
    let c = textureLoad(layers, here, 0);
    let h = textureLoad(holes, here, 0);
    let has_mask = frame.mask.a > 0.0;
    var cover = 1.0 - c.g;
    if !has_mask {
        cover = 0.0;
    }
    let open = max(h.g, h.r * (1.0 - cover));

    // Millimetres from this pixel to the next, to the right and down.
    let right = dpdx(in.at).xy;
    let down = dpdy(in.at).xy;
    // How the height changes: copper, then mask, then ink.
    let last = vec2<i32>(frame.size) - 1;
    let r = height(min(here + vec2(1, 0), last), has_mask) - height(max(here - vec2(1, 0), vec2(0)), has_mask);
    let d = height(min(here + vec2(0, 1), last), has_mask) - height(max(here - vec2(0, 1), vec2(0)), has_mask);
    let area = right.x * down.y - right.y * down.x;
    var slope = vec2(0.0);
    if abs(area) > 1e-12 {
        slope = 0.5 * vec2(r * down.y - d * right.y, d * right.x - r * down.x) / area;
    }
    let steep = length(slope);
    slope *= min(1.0, 0.7 / max(steep, 1e-6));
    let up = vec3(0.0, 0.0, frame.side);
    let n = normalize(up - vec3(slope, 0.0));

    // Bare board or bare copper, or what the mask lets through of them.
    let bare = mix(frame.body.rgb, frame.finish.rgb, c.r);
    let tint = frame.mask.rgb / max(max(frame.mask.r, max(frame.mask.g, frame.mask.b)), 1e-4);
    let below = mix(frame.body.rgb * 0.8, frame.copper.rgb * 1.6 + 0.12, c.r) * tint;
    let tent = h.r * cover;
    let coated = (frame.mask.rgb * mix(0.9, 1.5, c.r) * frame.mask.a + below * (1.0 - frame.mask.a))
        * (1.0 - 0.35 * tent);
    var s: Surface;
    s.color = mix(bare, coated, cover);
    s.metal = c.r * (1.0 - cover);
    s.rough = mix(mix(0.75, 0.3, c.r), 0.3, cover);
    let ink = c.b * mix(0.0, 1.0, max(cover, 1.0 - f32(has_mask)));
    s.color = mix(s.color, frame.silk.rgb, ink);
    s.rough = mix(s.rough, 0.7, ink);
    s.color = mix(s.color, frame.paste.rgb, c.a);
    s.metal = mix(s.metal, 0.6, c.a);
    s.rough = mix(s.rough, 0.65, c.a);

    var light = shade(in.at, up, n, s);
    light = mix(light, frame.accent.rgb, h.b * 0.55);
    var out: Out;
    out.color = vec4(develop(light), 1.0);
    // Holes take away as many of the pixel's four samples as they cover.
    let gone = u32(round(open * 4.0));
    out.samples = array<u32, 5>(15u, 13u, 9u, 8u, 0u)[min(gone, 4u)];
    return out;
}

fn height(at: vec2<i32>, has_mask: bool) -> f32 {
    let c = textureLoad(layers, at, 0);
    let h = textureLoad(holes, at, 0);
    let coat = select(0.0, 0.02 * (1.0 - c.g), has_mask);
    return 0.035 * c.r + coat + 0.012 * c.b + 0.08 * c.a - 0.05 * h.r;
}
