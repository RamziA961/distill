// Cuts through the model with a flat plane, and keeps one side.
//
// Use it to split a model that is too big to print, or to take off a part. Reverse the direction
// to keep the other side.

import distill::sdf::{op_intersection, plane};
import distill::space::unit;

// A point that the cut goes through.
@unit(model)
@starts_at(centre_x)
override x: f32 = 0.0;
@unit(model)
@starts_at(centre_y)
override y: f32 = 0.0;
@unit(model)
@starts_at(centre_z)
override z: f32 = 0.0;
// The direction of the side that is cut off, which is up, +y, unless changed. Combine the values
// for a slanted cut.
@nudge(0.05)
override direction_x: f32 = 0.0;
@nudge(0.05)
override direction_y: f32 = 1.0;
@nudge(0.05)
override direction_z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let normal = unit(vec3<f32>(direction_x, direction_y, direction_z));
    return op_intersection(d, plane(p - vec3<f32>(x, y, z), normal, 0.0));
}
