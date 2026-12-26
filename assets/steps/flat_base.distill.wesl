// Cuts the bottom off flat, for the model to stand or print on.
//
// Add it before Hollow to close the base with a wall; after it, the base is left open.

import distill::sdf::{op_difference, plane};

// Where the base is on y, in model units: everything below it goes.
// Starts at: bottom + 2% of height
override height: f32 = -0.9;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), height));
}
