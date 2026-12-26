// Roughens the model with uneven bumps, as rock, clay or bark.
//
// Use it to make a smooth shape look natural. Add it after cuts. Before Hollow or Lattice, add
// True distances between them for an even wall; after them, it is on the inside too.

import distill::noise::fbm;

// How far apart the largest bumps are, in model units.
@starts_at(0.15 * size)
@min(0.01 * size)
override size: f32 = 0.3;
// How far it stands out, in model units: pressed in, if negative, which thins the wall of a
// hollow model from both sides.
@starts_at(0.02 * size)
override depth: f32 = 0.04;
// How fine it gets: 1 has only the largest bumps, and each one more adds some half the size.
@min(1) @max(8)
override detail: u32 = 4u;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let height = 0.5 + 0.5 * fbm(p / size, detail);
    return d - depth * height;
}
