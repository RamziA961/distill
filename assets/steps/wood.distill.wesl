// Gives the model the grain of wood: lines along its sides, and rings on its ends.
//
// Use it for planks, handles and trunks. Add it after cuts. Before Hollow or Lattice, add True
// distances between them for an even wall; after them, it is on the inside too.

import distill::pattern::wood;

// Which way the grain runs.
@choices(X, Y, Z)
override along: u32 = 1u;
// How far apart the rings are, in model units. Ten voxels or more keep them sharp.
@starts_at(0.06 * size)
@min(0.01 * size)
override size: f32 = 0.12;
// How far it stands out, in model units: pressed in, if negative, which thins the wall of a
// hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;
// The middle of the rings, in model units. Away from the model, its grain is that of a plank.
@starts_at(centre_x)
override x: f32 = 0.0;
@starts_at(centre_y)
override y: f32 = 0.0;
@starts_at(centre_z)
override z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    // `wood` has its rings about y.
    var q = (p - vec3<f32>(x, y, z)) / size;
    if along == 0u {
        q = q.yxz;
    } else if along == 2u {
        q = q.xzy;
    }
    return d - depth * wood(q);
}
