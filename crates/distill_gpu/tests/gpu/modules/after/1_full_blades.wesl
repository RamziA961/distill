import distill::sdf::op_smooth_union;
import object::blades::row;

// Where the blades begin along the passage: 0 is the inlet at the top, and 1 the outlet.
@min(0.0) @max(0.9) @nudge(0.05)
override start: f32 = 0.03;
// How far the corner between a blade and the hub is rounded.
@min(0.0) @nudge(0.1)
override fillet: f32 = 3.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_smooth_union(d, row(p, 0.0, start), fillet);
}
