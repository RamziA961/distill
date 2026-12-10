// Blends a sphere into the shape, rounding the seam where they meet.
//
// The centre is in model units, the mesh's own: place it from the model's bounds. The same
// pattern adds any shape from `distill::sdf`: move the point by the shape's centre, then
// combine the shape's distance with `d`.

import distill::sdf::{sphere, op_smooth_union};

override center_x: f32 = 0.0;
override center_y: f32 = 0.5;
override center_z: f32 = 0.0;
override radius: f32 = 0.3;
// How far the seam is rounded over, in model units.
override smoothness: f32 = 0.1;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let ball = sphere(p - vec3<f32>(center_x, center_y, center_z), radius);
    return op_smooth_union(d, ball, smoothness);
}
