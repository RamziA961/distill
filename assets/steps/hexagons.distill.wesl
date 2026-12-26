// Covers the model in six-sided tiles with grooves between, as a honeycomb.
//
// Use it as armour, a turtle's shell or a modern pattern. Add it after cuts, but before a flat
// base if it is tapered. Before Hollow or Lattice, add True distances between them for an even
// wall; after them, it is on the inside too.

import distill::pattern::{around, around_egg, facing, hexagons};
import distill::script::surface_normal;

// How it is laid on: from all sides, which suits any model; wrapped round an upright line,
// which suits what goes round one, as a handle or a vase does; or tapered, which is wrapped and
// gets smaller towards the top and the bottom, as suits an egg.
@choices(AllSides, Wrapped, Tapered)
override laid: u32 = 0u;
// How wide a tile is, in model units. Ten voxels or more keep it sharp.
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far it stands out, in model units: pressed in, if negative, which thins the wall of a
// hollow model from both sides.
@starts_at(0.012 * size)
override depth: f32 = 0.024;
// How wide the grooves are, as a part of a tile.
@min(0.0) @max(1.0) @nudge(0.05)
override gap: f32 = 0.25;
// Wrapped or tapered, the line it goes round, and how far the surface is from that, in model units.
@starts_at(centre_x)
override centre_x: f32 = 0.0;
@starts_at(centre_z)
override centre_z: f32 = 0.0;
@starts_at(0.5 * width)
@min(0.01 * width)
override radius: f32 = 1.0;
// Tapered, how high the middle is, and how far up and down from there the model goes, in model
// units.
@starts_at(centre_y)
override centre_y: f32 = 0.0;
@starts_at(0.5 * height)
@min(0.01 * height)
override half_height: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let sides = facing(surface_normal(p));
    if laid == 1u {
        // Not on the ends, where it would run in to the line.
        let q = around(p - vec3<f32>(centre_x, 0.0, centre_z), 6.2832 * radius / size, radius);
        return d - depth * (1.0 - sides.y) * hexagons(q, gap);
    }
    if laid == 2u {
        let from_centre = p - vec3<f32>(centre_x, centre_y, centre_z);
        let q = around_egg(from_centre, 6.2832 * radius / size, radius, half_height);
        // As deep as it is wide, so it runs out before the grid is too coarse for it.
        let narrower = min(length(from_centre.xz) / radius, 1.0);
        return d - depth * narrower * hexagons(q, gap);
    }
    let q = p / size;
    let across_x = sides.x * hexagons(q.zy, gap);
    let across_y = sides.y * hexagons(q.xz, gap);
    let across_z = sides.z * hexagons(q.xy, gap);
    return d - depth * (across_x + across_y + across_z);
}
