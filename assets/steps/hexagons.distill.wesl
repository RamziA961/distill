// Covers the model with six-sided tiles that have grooves between them, like a honeycomb.
//
// Use it for armour, a turtle's shell or a modern pattern. Add it after cuts, but before a flat
// base if it is tapered. If Hollow or Lattice comes after it, add True distances in between for
// an even wall. If it comes after them, the pattern is on the inside too.

import distill::pattern::{around, around_egg, facing, hexagons};
import distill::script::surface_normal;

// How the pattern is laid on. AllSides suits any model. Wrapped goes round an upright line,
// which suits a handle or a vase. Tapered is wrapped too, but gets smaller towards the top and
// the bottom, which suits an egg.
@choices(AllSides, Wrapped, Tapered)
override laid: u32 = 0u;
// The width of a tile. It needs ten voxels or more to be sharp.
@unit(model)
@starts_at(0.08 * size)
@min(0.01 * size)
override size: f32 = 0.16;
// How far the pattern stands out. A negative value presses it in, which thins the wall of a
// hollow model from both sides.
@unit(model)
@starts_at(0.012 * size)
override depth: f32 = 0.024;
// The width of the grooves, as a fraction of a tile.
@min(0.0) @max(1.0) @nudge(0.05)
override gap: f32 = 0.25;
// For Wrapped and Tapered: the line that the pattern goes round, and how far the surface is from
// that line.
@unit(model)
@starts_at(centre_x)
override centre_x: f32 = 0.0;
@unit(model)
@starts_at(centre_z)
override centre_z: f32 = 0.0;
@unit(model)
@starts_at(0.5 * width)
@min(0.01 * width)
override radius: f32 = 1.0;
// For Tapered: the height of the model's middle, and how far the model reaches up and down from
// there.
@unit(model)
@starts_at(centre_y)
override centre_y: f32 = 0.0;
@unit(model)
@starts_at(0.5 * height)
@min(0.01 * height)
override half_height: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let sides = facing(surface_normal(p));
    if laid == 1u {
        // Leave the ends plain, as the pattern would turn into streaks towards the line there.
        let q = around(p - vec3<f32>(centre_x, 0.0, centre_z), 6.2832 * radius / size, radius);
        return d - depth * (1.0 - sides.y) * hexagons(q, gap);
    }
    if laid == 2u {
        let from_centre = p - vec3<f32>(centre_x, centre_y, centre_z);
        let q = around_egg(from_centre, 6.2832 * radius / size, radius, half_height);
        // Make the pattern shallower as it gets narrower, so that it fades out before it becomes
        // too fine for the grid.
        let narrower = min(length(from_centre.xz) / radius, 1.0);
        return d - depth * narrower * hexagons(q, gap);
    }
    let q = p / size;
    let across_x = sides.x * hexagons(q.zy, gap);
    let across_y = sides.y * hexagons(q.xz, gap);
    let across_z = sides.z * hexagons(q.xy, gap);
    return d - depth * (across_x + across_y + across_z);
}
