// Leaves a wall just inside the surface, and fills the rest with rods, a gyroid or a honeycomb.
//
// Use it instead of Hollow for a print that is light but stiff. Add it after steps that cut or
// join shapes, and before drain holes. After a step that distorts the model, add True distances
// first, or the wall comes out uneven.

import distill::lattice::{grid, gyroid, honeycomb, octet, rods};
import distill::sdf::{op_intersection, op_union, shell};

// What to fill the model with. Rods are diagonal, a Grid is straight, and an Octet has triangles
// and is the strongest. In these three, the space between the rods is all connected. A Gyroid is
// a single curved wall with two separate spaces. A Honeycomb is made of tubes, each a separate
// space.
@choices(Rods, Grid, Octet, Gyroid, Honeycomb)
override fill: u32 = 0u;
// The thickness of the outer wall.
@unit(real)
@starts_at(0.02 * size)
@min(0.0)
override wall: f32 = 0.05;
// The distance after which the fill repeats.
@unit(model)
@starts_at(0.15 * size)
@min(0.01 * size)
override cell: f32 = 0.3;
// The thickness of the fill's rods or walls. They need four voxels or more to hold together.
@unit(real)
@starts_at(0.015 * size)
@min(0.0)
override thickness: f32 = 0.03;
// The direction of a honeycomb's tubes. They print best upright, along Y.
@choices(X, Y, Z)
override along: u32 = 1u;
// The point that the fill starts from. Rods cross there, a gyroid's wall passes through it, or it
// is the middle of a honeycomb's tube. Move it to line the fill up with walls or holes.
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
    return op_union(shell(d, wall), op_intersection(d, inside(p - vec3<f32>(x, y, z))));
}

fn inside(p: vec3<f32>) -> f32 {
    switch fill {
        case 1u: { return grid(p, cell, thickness); }
        case 2u: { return octet(p, cell, thickness); }
        case 3u: { return gyroid(p, cell, thickness); }
        case 4u: { return honeycomb(tubes_upright(p), cell, thickness); }
        default: { return rods(p, cell, thickness); }
    }
}

// `p`, turned so that the tubes run along y.
fn tubes_upright(p: vec3<f32>) -> vec3<f32> {
    switch along {
        case 0u: { return p.yxz; }
        case 2u: { return p.xzy; }
        default: { return p; }
    }
}
