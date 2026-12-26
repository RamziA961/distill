// Makes the model symmetric: keeps one side of a plane, and puts its reflection on the other.
//
// Use it when one side is better than the other, or to finish only half of something. Turn
// the direction round to keep the other side. A half should run on a little past the plane, or
// a seam is left there; before a Hollow, add True distances after it.

import distill::script::sample_sdf;
import distill::space::{mirror, unit};

// A point on the plane, in model units.
@starts_at(centre_x)
override x: f32 = 0.0;
@starts_at(centre_y)
override y: f32 = 0.0;
@starts_at(centre_z)
override z: f32 = 0.0;
// Which way the side kept is: +x unless changed.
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
