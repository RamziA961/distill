// Covers the model in pebbles with creases between, no two alike, as coarse leather.
//
// Use it for a bag, a grip or an animal's skin, or press it in with a negative depth for beaten
// metal. Add it after cuts. Before Hollow or Lattice, add True distances between them for an
// even wall; after them, it is on the inside too.

import distill::pattern::cells;

// How wide a pebble is, in model units. Ten voxels or more keep it sharp.
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far it stands out, in model units: pressed in, if negative, which thins the wall of a
// hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d - depth * cells(p / size);
}
