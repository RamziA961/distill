// Roughens the model with uneven bumps, like rock, clay or bark.
//
// Use it to make a smooth shape look natural. Add it after cuts. If Hollow or Lattice comes
// after it, add True distances in between for an even wall. If it comes after them, the bumps
// are on the inside too.

import distill::noise::fbm;

// The distance between the largest bumps, in model units.
@starts_at(0.15 * size)
@min(0.01 * size)
override size: f32 = 0.3;
// How far the pattern stands out, in model units. A negative value presses it in, which thins
// the wall of a hollow model from both sides.
@starts_at(0.02 * size)
override depth: f32 = 0.04;
// How fine the detail gets. At 1, there are only the largest bumps. Each step up adds bumps of
// half the size.
@min(1) @max(8)
override detail: u32 = 4u;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let height = 0.5 + 0.5 * fbm(p / size, detail);
    return d - depth * height;
}
