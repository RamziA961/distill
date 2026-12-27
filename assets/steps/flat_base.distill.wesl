// Cuts the bottom off flat, so that the model can stand or be printed on it.
//
// Add it before Hollow to give the base a wall. If it comes after Hollow, the base is left open.

import distill::sdf::{op_difference, plane};

// The height of the base on y, in model units. Everything below it is removed.
@starts_at(bottom + 0.02 * height)
override height: f32 = -0.9;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), height));
}
