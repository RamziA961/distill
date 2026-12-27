// Blends a sphere into the shape, and rounds the seam where they meet.
//
// The centre is in model units, which are the units of the mesh, so use the model's bounds to
// place it. Any shape from `distill::sdf` can be added in the same way: subtract the shape's
// centre from the point, then combine the shape's distance with `d`.

import distill::sdf::{sphere, op_smooth_union};

override center_x: f32 = 0.0;
override center_y: f32 = 0.5;
override center_z: f32 = 0.0;
override radius: f32 = 0.3;
// How wide the rounding of the seam is, in model units.
override smoothness: f32 = 0.1;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let ball = sphere(p - vec3<f32>(center_x, center_y, center_z), radius);
    return op_smooth_union(d, ball, smoothness);
}
