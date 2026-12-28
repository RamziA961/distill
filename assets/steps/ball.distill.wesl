// Adds a ball to the model (union), cuts it away (subtraction), or keeps only what is
// inside it (intersection).
//
// Use it for a knob, an eye or a dent.

import distill::sdf::{combine, sphere};

// How the shape is combined with the model.
@choices(Union, Subtraction, Intersection)
override operation: u32 = 0u;
// How wide the rounding of the seam is. At 0, the seam is sharp.
@unit(model)
@min(0.0)
override blend: f32 = 0.0;
// The ball's radius.
@unit(model)
@starts_at(0.2 * size)
@min(0.0)
override radius: f32 = 0.3;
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

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let q = p - vec3<f32>(x, y, z);
    let shape = sphere(q, radius);
    return combine(d, shape, operation, blend);
}
