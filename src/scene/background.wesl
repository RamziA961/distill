// Fills the view with a gradient from top to bottom, as far away as anything can be.

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> top: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> bottom: vec4<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    // 0 at the bottom of the view and 1 at its top.
    @location(0) height: f32,
}

@vertex
fn vertex(@location(0) position: vec3<f32>) -> Corner {
    // Depth is reversed: 0 is the farthest.
    return Corner(vec4<f32>(position.xy, 0.0, 1.0), position.y * 0.5 + 0.5);
}

// An even scatter from -0.5 to 0.5 over neighbouring pixels.
fn scatter(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
}

@fragment
fn fragment(in: Corner) -> @location(0) vec4<f32> {
    // Scattered by up to half a step of colour, so the gradient shows no bands.
    let color = mix(bottom.rgb, top.rgb, in.height) + scatter(in.position.xy) / 255.0;
    return vec4<f32>(pow(color, vec3<f32>(2.2)), 1.0);
}
