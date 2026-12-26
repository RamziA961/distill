// Covers the model in strands woven over and under each other, as a basket or cloth.
//
// Use it for a basket, a cushion or fabric. Add it after cuts. Before Hollow or Lattice, add
// True distances between them for an even wall; after them, it is on the inside too.

import distill::pattern::{around, facing, weave};
import distill::script::surface_normal;

// How it is laid on: from all sides, which suits any model, or wrapped round an upright line,
// which suits what goes round one, as a handle or a vase does.
@choices(AllSides, Wrapped)
override laid: u32 = 0u;
// How wide two strands are, in model units. Ten voxels or more keep it sharp.
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far it stands out, in model units: pressed in, if negative, which thins the wall of a
// hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;
// Wrapped, the line it goes round, and how far the surface is from that, in model units.
@starts_at(centre_x)
override centre_x: f32 = 0.0;
@starts_at(centre_z)
override centre_z: f32 = 0.0;
@starts_at(0.5 * width)
@min(0.01 * width)
override radius: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let sides = facing(surface_normal(p));
    if laid == 1u {
        // Not on the ends, where it would run in to the line.
        let q = around(p - vec3<f32>(centre_x, 0.0, centre_z), 6.2832 * radius / size, radius);
        return d - depth * (1.0 - sides.y) * weave(q);
    }
    let q = p / size;
    let across_x = sides.x * weave(q.zy);
    let across_y = sides.y * weave(q.xz);
    let across_z = sides.z * weave(q.xy);
    return d - depth * (across_x + across_y + across_z);
}
