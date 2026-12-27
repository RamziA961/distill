// Adds a cone to the model (union), cuts it away (subtraction), or keeps only what is
// inside it (intersection).
//
// Use it for a spike, a funnel or a countersunk hole.

import distill::sdf::{combine, cone};
import distill::space::upright;

// How the shape is combined with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How wide the rounding of the seam is, in model units. At 0, the seam is sharp.
@min(0.0)
override blend: f32 = 0.0;
// The radius of the cone's bottom, in model units.
@starts_at(0.2 * size)
@min(0.0)
override bottom: f32 = 0.3;
// The radius of the cone's top, in model units. At 0, the cone is pointed.
@min(0.0)
override top: f32 = 0.0;
// The cone's height, in model units.
@starts_at(0.4 * size)
@min(0.0)
override height: f32 = 0.6;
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
    let shape = cone(q, 0.5 * height, bottom, top);
    return combine(d, shape, operation, blend);
}
