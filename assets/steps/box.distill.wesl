// Adds a box to the model (union), cuts it away (subtraction), or keeps only what is
// inside it (intersection).
//
// Use it for a block, a slot or a window. Its edges can be rounded.

import distill::sdf::{combine, round_box};
import distill::space::upright;

// How the shape is combined with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How wide the rounding of the seam is, in model units. At 0, the seam is sharp.
@min(0.0)
override blend: f32 = 0.0;
// The box's length along x, y and z before it is turned, in model units.
@starts_at(0.3 * size)
@min(0.0)
override width: f32 = 0.5;
@starts_at(0.3 * size)
@min(0.0)
override height: f32 = 0.5;
@starts_at(0.3 * size)
@min(0.0)
override depth: f32 = 0.5;
// The radius of its rounded edges, in model units. This can be at most half its shortest side.
@min(0.0)
override rounding: f32 = 0.0;
// Where its middle is, in model units.
@starts_at(centre_x)
override x: f32 = 0.0;
@starts_at(top)
override y: f32 = 1.0;
@starts_at(centre_z)
override z: f32 = 0.0;
// The direction that its top points in, which is up, +y, unless changed.
@nudge(0.05)
override direction_x: f32 = 0.0;
@nudge(0.05)
override direction_y: f32 = 1.0;
@nudge(0.05)
override direction_z: f32 = 0.0;
// How far it is turned around that direction, in radians. 1.57 is a quarter turn.
@nudge(0.087266)
override turn: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let direction = vec3<f32>(direction_x, direction_y, direction_z);
    let q = upright(p, vec3<f32>(x, y, z), direction, turn);
    let half_size = 0.5 * vec3<f32>(width, height, depth);
    let most = min(half_size.x, min(half_size.y, half_size.z));
    let shape = round_box(q, half_size, clamp(rounding, 0.0, most));
    return combine(d, shape, operation, blend);
}
