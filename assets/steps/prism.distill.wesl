// Adds a rod with flat sides to the model (union), cuts it away (subtraction), or keeps
// only what is inside it (intersection).
//
// Use it for a nut, a post or a gem.

import distill::sdf::{combine, prism};
import distill::space::upright;

// What it does with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How far the seam is rounded over, in model units: 0 leaves it sharp.
@min(0.0)
override blend: f32 = 0.0;
// How many sides it has, from 3: 6 for a nut or a bolt's head.
@min(3)
override sides: u32 = 6u;
// How far its corners are from its middle, in model units.
@starts_at(0.2 * size)
@min(0.0)
override radius: f32 = 0.3;
// How long it is, in model units.
@starts_at(0.3 * size)
@min(0.0)
override height: f32 = 0.5;
// Where its middle is, in model units.
@starts_at(centre_x)
override x: f32 = 0.0;
@starts_at(top)
override y: f32 = 1.0;
@starts_at(centre_z)
override z: f32 = 0.0;
// Which way its top points: up, +y, unless changed.
@nudge(0.05)
override direction_x: f32 = 0.0;
@nudge(0.05)
override direction_y: f32 = 1.0;
@nudge(0.05)
override direction_z: f32 = 0.0;
// How far it is turned about that, in radians: 1.57 is a quarter turn.
// It is dragged by 5 degrees.
@nudge(0.087266)
override turn: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let direction = vec3<f32>(direction_x, direction_y, direction_z);
    let q = upright(p, vec3<f32>(x, y, z), direction, turn);
    let shape = prism(q, radius, 0.5 * height, f32(sides));
    return combine(d, shape, operation, blend);
}
