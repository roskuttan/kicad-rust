// Parts, and the walls of the board.

struct Solid {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    // Roughness, and how much of a metal it is.
    @location(3) finish: vec2<f32>,
    // How strongly it is lit up as chosen or pointed at.
    @location(4) @interpolate(flat) glow: f32,
}

@vertex
fn vertex(
    @location(0) at: vec3<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) color: vec4<f32>,
    @location(3) x: vec4<f32>,
    @location(4) y: vec4<f32>,
    @location(5) z: vec4<f32>,
    // Opacity and glow.
    @location(6) look: vec2<f32>,
) -> Solid {
    let p = vec4(at, 1.0);
    let world = vec3(dot(x, p), dot(y, p), dot(z, p));
    var out: Solid;
    out.at = world;
    out.clip = frame.clip * vec4(world, 1.0);
    // Stays at right angles to the surface, also if that is stretched.
    let n = normal.xyz;
    out.normal = vec3(
        dot(cross(y.xyz, z.xyz), n),
        dot(cross(z.xyz, x.xyz), n),
        dot(cross(x.xyz, y.xyz), n),
    );
    out.color = vec4(pow(color.rgb, vec3(2.2)), color.a * look.x);
    out.finish = vec2(abs(normal.w), select(0.0, 1.0, normal.w < 0.0));
    out.glow = look.y;
    return out;
}

@fragment
fn fragment(in: Solid) -> @location(0) vec4<f32> {
    let v = normalize(frame.eye - in.at);
    var flat_normal = normalize(cross(dpdx(in.at), dpdy(in.at)));
    flat_normal *= sign(dot(flat_normal, v) + 1e-9);
    var n = normalize(in.normal);
    // Files do not always say right which side is outside.
    n *= sign(dot(n, flat_normal) + 1e-9);
    let s = Surface(in.color.rgb, in.finish.y, in.finish.x);
    var light = shade(in.at, flat_normal, n, s);
    let rim = pow(1.0 - clamp(dot(n, v), 0.0, 1.0), 2.0);
    light = mix(light, frame.accent.rgb, in.glow * (0.32 + 0.6 * rim));
    // Clear things still reflect.
    let bright = max(light.r, max(light.g, light.b)) - max(in.color.r, max(in.color.g, in.color.b));
    let a = clamp(in.color.a + (1.0 - in.color.a) * clamp(bright * 0.6 + rim * 0.35, 0.0, 0.8), 0.0, 1.0);
    return vec4(develop(light) * a, a);
}

// Boxes in place of parts without a model.
@fragment
fn room_fragment(in: Solid) -> @location(0) vec4<f32> {
    let v = normalize(frame.eye - in.at);
    let n = normalize(in.normal);
    let color = mix(in.color.rgb, frame.accent.rgb, in.glow);
    let a = mix(in.color.a, 1.0, 0.5 * pow(1.0 - abs(dot(n, v)), 3.0));
    return vec4(develop(color * (0.55 + 0.45 * abs(n.z))) * a, a);
}
