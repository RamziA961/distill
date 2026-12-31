import distill::sdf::op_smooth_difference;
import object::passage::hub_side;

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

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let r = length(p.xz);
    // The pocket follows the hub from below, at the thickness of the wall.
    let sides = max(boss - r, r - rim);
    return op_smooth_difference(d, max(hub_side(p) + wall, sides), rounding);
}
