// Draws the floor's lines, a pixel or so wide at any distance, in three spacings each ten
// times the last. As the camera backs off the closest fade out and the next grow as faint as
// they were, so one spacing gives way to the next without a jump.

import bevy_pbr::render::forward_io::VertexOutput;

// As `Lines` in Rust.
struct Lines {
    origin: vec2<f32>,
    center: vec2<f32>,
    reach: f32,
    spacing: f32,
    faded: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> lines: Lines;

const LINE_COLOR: vec3<f32> = vec3<f32>(0.55, 0.6, 0.7);
// The lines through the model's origin, along X and Z.
const X_AXIS_COLOR: vec3<f32> = vec3<f32>(0.8, 0.12, 0.12);
const Z_AXIS_COLOR: vec3<f32> = vec3<f32>(0.12, 0.3, 0.9);

// How opaque lines are.
const FAINT: f32 = 0.035;
const STRONG: f32 = 0.11;
const AXIS: f32 = 0.35;

// How much of a pixel at `p`, which is `pixel` wide, the lines `spacing` apart cover, for
// those along Z and those along X. They fade away where they are too close to tell apart.
fn covered(p: vec2<f32>, pixel: vec2<f32>, spacing: f32) -> vec2<f32> {
    let width = pixel / spacing;
    let away = abs(fract(p / spacing - 0.5) - 0.5) / width;
    let apart = 1.0 - smoothstep(vec2<f32>(0.1), vec2<f32>(0.4), width);
    return saturate(1.0 - away) * apart;
}

fn strongest(line: vec2<f32>) -> f32 {
    return max(line.x, line.y);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.world_position.xz - lines.origin;
    let pixel = fwidth(p);

    let close = strongest(covered(p, pixel, lines.spacing)) * FAINT * (1.0 - lines.faded);
    let middle = strongest(covered(p, pixel, lines.spacing * 10.0))
        * mix(STRONG, FAINT, lines.faded);
    let wide = strongest(covered(p, pixel, lines.spacing * 100.0)) * STRONG;
    var color = LINE_COLOR;
    var opacity = max(close, max(middle, wide));

    let axes = saturate(1.5 - abs(p) / pixel) * AXIS;
    if (strongest(axes) > opacity) {
        opacity = strongest(axes);
        // Where x is 0 the line runs along Z.
        color = select(X_AXIS_COLOR, Z_AXIS_COLOR, axes.x > axes.y);
    }

    let away = distance(in.world_position.xz, lines.center) / lines.reach;
    let near = 1.0 - smoothstep(0.1, 1.0, away);
    return vec4<f32>(color, opacity * near);
}
