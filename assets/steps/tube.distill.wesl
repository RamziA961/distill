// Adds a tube, open at both ends, to the model (union), cuts it away (subtraction), or
// keeps only what is inside it (intersection).
//
// Use it for a ring, a collar or a round channel.

import distill::sdf::{combine, tube};
import distill::space::upright;

// How the shape is combined with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How wide the rounding of the seam is. At 0, the seam is sharp.
@unit(model)
@min(0.0)
override blend: f32 = 0.0;
// The radius of the tube's outside.
@unit(model)
@starts_at(0.2 * size)
@min(0.0)
override radius: f32 = 0.3;
// The thickness of the tube's wall.
@unit(model)
@starts_at(0.05 * size)
@min(0.0)
override thickness: f32 = 0.08;
// The tube's length.
@unit(model)
@starts_at(0.3 * size)
@min(0.0)
override height: f32 = 0.5;
// Where its middle is.
@unit(model)
@starts_at(centre_x)
override x: f32 = 0.0;
@unit(model)
@starts_at(top)
override y: f32 = 1.0;
@unit(model)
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
    let shape = tube(q, radius, thickness, 0.5 * height);
    return combine(d, shape, operation, blend);
}
