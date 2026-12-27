// Covers the model with pebbles that have creases between them, all different, like coarse
// leather.
//
// Use it for a bag, a grip or an animal's skin. With a negative depth, it looks like hammered
// metal. Add it after cuts. If Hollow or Lattice comes after it, add True distances in between
// for an even wall. If it comes after them, the pattern is on the inside too.

import distill::pattern::cells;

// The width of a pebble, in model units. It needs ten voxels or more to be sharp.
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far the pattern stands out, in model units. A negative value presses it in, which thins
// the wall of a hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - depth * cells(p / size);
}
