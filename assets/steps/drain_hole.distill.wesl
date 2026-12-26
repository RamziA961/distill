// Drills a round hole, to let resin out of a hollow print.
//
// Add it after Hollow. It starts under the middle of the model and goes up to its centre;
// move it to where the model is lowest when printed.

import distill::sdf::{cylinder, op_difference};
import distill::space::onto;

// Where the hole starts, on the model's surface or outside it, in model units.
// Starts at: centre x
override x: f32 = 0.0;
// Starts at: bottom
override y: f32 = -1.0;
// Starts at: centre z
override z: f32 = 0.0;
// Which way the hole goes in from there: up, +y, unless changed.
override direction_x: f32 = 0.0;
override direction_y: f32 = 1.0;
override direction_z: f32 = 0.0;
// How wide the hole is from its middle, in model units.
// Starts at: 3% of size
override radius: f32 = 0.1;
// How far in the hole goes, in model units: through the wall, and not out of the other side.
// Starts at: 50% of height
override depth: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let direction = vec3<f32>(direction_x, direction_y, direction_z);
    let q = onto(p, vec3<f32>(x, y, z), direction, 0.0);
    // It starts a little outside, so as not to leave a skin over a surface it starts on.
    let along = q.z - 0.5 * (depth - radius);
    let hole = cylinder(vec3<f32>(q.x, along, q.y), radius, 0.5 * (depth + radius));
    return op_difference(d, hole);
}
