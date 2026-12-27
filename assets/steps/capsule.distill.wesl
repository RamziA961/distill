// Adds a rod with round ends to the model (union), cuts it away (subtraction), or keeps
// only what is inside it (intersection).
//
// Use it for a rod, a limb or a rounded slot.

import distill::sdf::{capsule, combine};
import distill::space::upright;

// How the shape is combined with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How wide the rounding of the seam is, in model units. At 0, the seam is sharp.
@min(0.0)
override blend: f32 = 0.0;
// The rod's radius, in model units.
@starts_at(0.1 * size)
@min(0.0)
override radius: f32 = 0.15;
// The rod's length including its ends, in model units. This must be at least twice its radius.
@starts_at(0.5 * size)
@min(0.0)
override height: f32 = 0.8;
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

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let direction = vec3<f32>(direction_x, direction_y, direction_z);
    let q = upright(p, vec3<f32>(x, y, z), direction, 0.0);
    let end = vec3<f32>(0.0, max(0.5 * height - radius, 0.0), 0.0);
    let shape = capsule(q, -end, end, radius);
    return combine(d, shape, operation, blend);
}
