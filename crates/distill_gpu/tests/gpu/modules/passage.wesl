// The passage for the air. It bends from downwards to outwards along a quarter of an ellipse, as
// seen from the side.

// How far its middle is from the axis, and how high.
@nudge(0.5)
override middle_r: f32 = 55.0;
@nudge(0.5)
override middle_y: f32 = 22.0;
// How far the hub is from that middle: inwards at the top, and down at the outside.
@min(5.0) @nudge(0.5)
override hub_r: f32 = 43.0;
@min(5.0) @nudge(0.5)
override hub_y: f32 = 36.0;

// Where `p` is as seen from the middle. Past the middle, the passage goes on straight.
fn from_middle(p: vec3<f32>) -> vec2<f32> {
    return max(vec2<f32>(middle_r, middle_y) - vec2<f32>(length(p.xz), p.y), vec2<f32>(0.001));
}

fn hub_radii() -> vec2<f32> {
    return vec2<f32>(hub_r, hub_y);
}

// The distance to an ellipse around the middle, negative inside, where the air is.
fn ellipse(q: vec2<f32>, radii: vec2<f32>) -> f32 {
    let k = length(q / radii);
    return k * (k - 1.0) / length(q / (radii * radii));
}

// The distance to the hub's side, negative in the hub.
fn hub_side(p: vec3<f32>) -> f32 {
    return -ellipse(from_middle(p), hub_radii());
}
