// Raises even waves across the model, in bands from one end to the other.
//
// Use it for ribs to grip, the rings of a beehive or a ribbed vase. Add it after cuts. If Hollow
// or Lattice comes after it, add True distances in between for an even wall. If it comes after
// them, the waves are on the inside too.


// The direction in which the bands follow each other. Y stacks them.
@choices(X, Y, Z)
override along: u32 = 1u;
// The distance from one band to the next, in model units. They need ten voxels or more to be
// sharp.
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far the pattern stands out, in model units. A negative value presses it in, which thins
// the wall of a hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let height = 0.5 - 0.5 * cos(6.2832 * p[along] / size);
    return d - depth * height;
}
