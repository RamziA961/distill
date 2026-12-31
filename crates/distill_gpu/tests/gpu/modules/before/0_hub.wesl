import distill::sdf::{op_union, op_smooth_intersection};

// The passage for the air bends from downwards to outwards along a quarter of an ellipse, as seen
// from the side. These say how far its middle is from the axis, and how high.
@nudge(0.5)
override middle_r: f32 = 55.0;
@nudge(0.5)
override middle_y: f32 = 22.0;
// How far the hub is from that middle: inwards at the top, and down at the outside.
@min(5.0) @nudge(0.5)
override hub_r: f32 = 43.0;
@min(5.0) @nudge(0.5)
override hub_y: f32 = 36.0;
// The top of the nose and the back of the disc.
@nudge(0.5)
override top: f32 = 27.0;
@nudge(0.5)
override back: f32 = -18.0;
// How far the edge of the nose is rounded.
@min(0.0) @nudge(0.5)
override nose: f32 = 5.0;

// The distance to an ellipse around the middle, negative inside, where the air is. Past the middle
// it goes on straight, up and outwards.
fn passage(r: f32, y: f32, radii: vec2<f32>) -> f32 {
    let q = max(vec2<f32>(middle_r - r, middle_y - y), vec2<f32>(0.001));
    let k = length(q / radii);
    return k * (k - 1.0) / length(q / (radii * radii));
}

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let r = length(p.xz);
    let side = max(-passage(r, p.y, vec2<f32>(hub_r, hub_y)), back - p.y);
    // Wider than the finished wheel, which a later step cuts to its size.
    let hub = max(op_smooth_intersection(side, p.y - top, nose), r - 53.0);
    return op_union(d, hub);
}
