// Raises even waves across the model, in bands from one end to the other.
//
// Use it for ribs to grip, the rings of a beehive or a ribbed vase. Add it after cuts. Before
// Hollow or Lattice, add True distances between them for an even wall; after them, it is on the
// inside too.


// Which way the bands follow one another: Y stacks them.
@choices(X, Y, Z)
override along: u32 = 1u;
// How far apart they are, in model units. Ten voxels or more keep them sharp.
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far it stands out, in model units: pressed in, if negative, which thins the wall of a
// hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let height = 0.5 - 0.5 * cos(6.2832 * p[along] / size);
    return d - depth * height;
}
