import distill::sdf::op_smooth_difference;

// How thick the hub stays above the pocket.
@min(1.0) @nudge(0.1)
override wall: f32 = 4.0;
// The radius of the boss left around the shaft.
@min(8.0) @nudge(0.5)
override boss: f32 = 13.0;
// Where the pocket ends on the outside.
@nudge(0.5)
override rim: f32 = 42.0;
// How far its corners are rounded.
@min(0.0) @nudge(0.5)
override rounding: f32 = 2.0;

// The passage, the same as in the hub: its middle, and how far the hub is from it.
const MIDDLE: vec2<f32> = vec2<f32>(55.0, 22.0);
const HUB: vec2<f32> = vec2<f32>(43.0, 36.0);

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let r = length(p.xz);
    let q = max(MIDDLE - vec2<f32>(r, p.y), vec2<f32>(0.001));
    let k = length(q / HUB);
    let hub = -k * (k - 1.0) / length(q / (HUB * HUB));
    // The pocket follows the hub from below, at the thickness of the wall.
    let sides = max(boss - r, r - rim);
    return op_smooth_difference(d, max(hub + wall, sides), rounding);
}
