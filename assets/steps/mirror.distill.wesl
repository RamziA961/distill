// Makes the model symmetric, by keeping one side of a plane and putting its reflection on the
// other.
//
// Use it when one side is better than the other, or to finish only half of something. Reverse
// the direction to keep the other side. The half that is kept should continue a little past the
// plane, or a seam is left there. If Hollow comes after this step, add True distances in
// between.

import distill::script::sample_sdf;
import distill::space::{mirror, unit};

// A point on the plane.
@unit(model)
@starts_at(centre_x)
override x: f32 = 0.0;
@unit(model)
@starts_at(centre_y)
override y: f32 = 0.0;
@unit(model)
@starts_at(centre_z)
override z: f32 = 0.0;
// The direction of the side that is kept, which is +x unless changed.
@nudge(0.05)
override direction_x: f32 = 1.0;
@nudge(0.05)
override direction_y: f32 = 0.0;
@nudge(0.05)
override direction_z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let normal = unit(vec3<f32>(direction_x, direction_y, direction_z));
    return sample_sdf(mirror(p, normal, dot(vec3<f32>(x, y, z), normal)));
}
