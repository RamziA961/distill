// Drills a round hole, to let resin or powder out of a hollow print.
//
// Add it after Hollow. The hole starts under the middle of the model and goes up to its centre.
// Move it to the place that is lowest when the model is printed. If the model stands on a flat
// base, the printer's bed closes off a hole there, so add a second one low in a side.

import distill::sdf::{cylinder, op_difference};
import distill::space::onto;

// Where the hole starts. This must be on the model's surface or outside it.
@unit(model)
@starts_at(centre_x)
override x: f32 = 0.0;
@unit(model)
@starts_at(bottom)
override y: f32 = -1.0;
@unit(model)
@starts_at(centre_z)
override z: f32 = 0.0;
// The direction in which the hole goes in, which is up, +y, unless changed.
@nudge(0.05)
override direction_x: f32 = 0.0;
@nudge(0.05)
override direction_y: f32 = 1.0;
@nudge(0.05)
override direction_z: f32 = 0.0;
// The hole's radius.
@unit(real)
@starts_at(0.03 * size)
@min(0.0)
override radius: f32 = 0.1;
// How deep the hole goes. It should go through the wall, but not out of the other side.
@unit(model)
@starts_at(0.5 * height)
@min(0.0)
override depth: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let direction = vec3<f32>(direction_x, direction_y, direction_z);
    let q = onto(p, vec3<f32>(x, y, z), direction, 0.0);
    // The hole starts slightly outside, so that no thin skin is left over a surface that it
    // starts on.
    let along = q.z - 0.5 * (depth - radius);
    let hole = cylinder(vec3<f32>(q.x, along, q.y), radius, 0.5 * (depth + radius));
    return op_difference(d, hole);
}
