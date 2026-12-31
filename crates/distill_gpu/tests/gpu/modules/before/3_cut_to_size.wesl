import distill::sdf::op_intersection;

// The radius of the finished wheel. The hub and the blades are made up to 53.
@min(30.0) @max(52.0) @nudge(0.5)
override radius: f32 = 50.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_intersection(d, length(p.xz) - radius);
}
