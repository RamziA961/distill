// Adds a wedge, or ramp, to the model (union), cuts it away (subtraction), or keeps only
// what is inside it (intersection).
//
// Use it for a ramp, a support or a slanted cut.

import distill::sdf::{combine, wedge};
import distill::space::upright;

// How the shape is combined with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How wide the rounding of the seam is. At 0, the seam is sharp.
@unit(model)
@min(0.0)
override blend: f32 = 0.0;
// The wedge's length along x, y and z before it is turned.
@unit(model)
@starts_at(0.3 * size)
@min(0.0)
override width: f32 = 0.5;
@unit(model)
@starts_at(0.2 * size)
@min(0.0)
override height: f32 = 0.3;
@unit(model)
@starts_at(0.4 * size)
@min(0.0)
override depth: f32 = 0.6;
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
// How far it is turned around that direction, in radians. 1.57 is a quarter turn.
@nudge(0.087266)
override turn: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let direction = vec3<f32>(direction_x, direction_y, direction_z);
    let q = upright(p, vec3<f32>(x, y, z), direction, turn);
    let shape = wedge(q, 0.5 * vec3<f32>(width, height, depth));
    return combine(d, shape, operation, blend);
}
