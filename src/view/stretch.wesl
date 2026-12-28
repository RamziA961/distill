// Stretches what the camera has drawn to the size of its view. The camera draws into the top left
// part of the view, which can be smaller than the view. Each pixel of the view then blends the
// four drawn pixels around it. If the two sizes are the same, every pixel stays as it is.

struct Stretch {
    // The top left corner of the view, in pixels of the window.
    corner: vec2<f32>,
    // The size of the view, in pixels.
    size: vec2<f32>,
    // The size of what is drawn, in pixels.
    drawn: vec2<f32>,
}

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(2) var<uniform> stretch: Stretch;

// The drawn pixel at `at`, or the closest one if there is none.
fn drawn_pixel(at: vec2<f32>) -> vec4<f32> {
    let inside = clamp(at, vec2<f32>(0.0), stretch.drawn - 1.0);
    return textureLoad(picture, vec2<u32>(stretch.corner + inside), 0);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    // Where this pixel is among the drawn ones, whose centres are at whole numbers.
    let at = (position.xy - stretch.corner) * stretch.drawn / stretch.size - 0.5;
    let first = floor(at);
    let part = at - first;
    let top = mix(drawn_pixel(first), drawn_pixel(first + vec2<f32>(1.0, 0.0)), part.x);
    let bottom =
        mix(drawn_pixel(first + vec2<f32>(0.0, 1.0)), drawn_pixel(first + 1.0), part.x);
    return mix(top, bottom, part.y);
}
