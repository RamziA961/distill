// Gives the model the grain of wood, with lines along its sides and rings on its ends.
//
// Use it for planks, handles and trunks. Add it after cuts. If Hollow or Lattice comes after it,
// add True distances in between for an even wall. If it comes after them, the grain is on the
// inside too.

import distill::pattern::wood;

// The direction of the grain.
@choices(X, Y, Z)
override along: u32 = 1u;
// The distance between the rings. They need ten voxels or more to be sharp.
@unit(model)
@starts_at(0.06 * size)
@min(0.01 * size)
override size: f32 = 0.12;
// How far the pattern stands out. A negative value presses it in, which thins the wall of a
// hollow model from both sides.
@unit(model)
@starts_at(0.012 * size)
override depth: f32 = 0.024;
// The middle of the rings. If this is away from the model, the grain looks like that of a plank.
@unit(model)
@starts_at(centre_x)
override x: f32 = 0.0;
@unit(model)
@starts_at(centre_y)
override y: f32 = 0.0;
@unit(model)
@starts_at(centre_z)
override z: f32 = 0.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    // The rings of `wood` go round y.
    var q = (p - vec3<f32>(x, y, z)) / size;
    if along == 0u {
        q = q.yxz;
    } else if along == 2u {
        q = q.xzy;
    }
    return d - depth * wood(q);
}
