// Leaves a web of round strands along the surface, open between them and with nothing behind.
//
// Use it for a lamp, a vase or a light, airy version of any shape. Parts with no room for a hole,
// such as an ear or a sharp edge, stay closed. Add it after steps that cut or join shapes. After a
// step that distorts the model, add True distances first, or the strands come out uneven.

import distill::lattice::web;
import distill::script::{sample_sdf, surface_normal, surface_normal_over};
import distill::sdf::op_union;

// How far it is from one hole to the next, about, in model units.
@starts_at(0.1 * size)
@min(0.01 * size)
override cell: f32 = 0.2;
// How thick the strands are, in model units. Four voxels or more hold together, and from about
// half of `cell` they leave few holes.
@starts_at(0.018 * size)
@min(0.0)
override thickness: f32 = 0.036;
// How round the holes are: 0 leaves them with corners, and 1 is nearly round.
@min(0.0) @max(1.0) @nudge(0.05)
override rounding: f32 = 0.5;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let strands = web(p, d, surface_normal(p), cell, thickness, rounding);
    let closed = length(vec2<f32>(d + 0.5 * thickness, to_closed(p, d))) - 0.5 * thickness;
    return op_union(strands, closed);
}

// How far it is, about, along the surface to where there is no room for a hole: where straight in
// from the surface is soon near another side of the model, across a narrow part or by an edge.
fn to_closed(p: vec3<f32>, d: f32) -> f32 {
    // A mesh's flat faces each point their own way, so this goes the way they do on the whole.
    let normal = surface_normal_over(p, 0.15 * cell);
    let room = -sample_sdf(p - (d + 0.6 * cell) * normal);
    // More than is left on a square edge, where the way in is halfway between its two sides.
    let past = max(room - 0.44 * cell, 0.0);
    // It cannot see further than that, so towards there it is taken as far off: a later step that
    // moves the surface would close the holes otherwise.
    let most = past / (0.16 * cell);
    return past * (1.0 + 1.2 * most * most * most);
}
