// Leaves a web of round strands along the surface, with open holes between them and nothing
// behind.
//
// Use it for a lamp, a vase, or a light and airy version of any shape. Parts with no room for a
// hole, such as an ear or a sharp edge, stay closed. Add it after steps that cut or join shapes.
// After a step that distorts the model, add True distances first, or the strands come out
// uneven.

import distill::lattice::web;
import distill::script::{sample_sdf, surface_normal, surface_normal_over};
import distill::sdf::op_union;

// The approximate distance from one hole to the next, in model units.
@starts_at(0.1 * size)
@min(0.01 * size)
override cell: f32 = 0.2;
// The thickness of the strands, in model units. They need four voxels or more to hold together.
// From about half of `cell`, they leave few holes.
@starts_at(0.018 * size)
@min(0.0)
override thickness: f32 = 0.036;
// How round the holes are. At 0 they have corners, and at 1 they are nearly round.
@min(0.0) @max(1.0) @nudge(0.05)
override rounding: f32 = 0.5;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let strands = web(p, d, surface_normal(p), cell, thickness, rounding);
    let closed = length(vec2<f32>(d + 0.5 * thickness, to_closed(p, d))) - 0.5 * thickness;
    return op_union(strands, closed);
}

// About how far it is along the surface to a place with no room for a hole. That is a place
// where another side of the model is close behind the surface.
fn to_closed(p: vec3<f32>, d: f32) -> f32 {
    // The flat faces of a mesh each point in a slightly different direction, so use their
    // average direction.
    let inwards = -surface_normal_over(p, 0.15 * cell);
    let on_surface = p + d * inwards;
    // Look for a narrow part. Only close it where it is clearly narrow. If doubtful places were
    // closed too, there would be loose spots in the middle of holes.
    let narrow = past(on_surface, inwards, 0.6 * cell, 0.3 * cell);
    // Look for an edge, but less deep, because every side ends at an edge, however wide it is.
    // At a square edge, the inward direction lies halfway between the two sides, so the depth
    // found is 0.7 of the distance.
    let edge = past(on_surface, inwards, 0.3 * cell, 0.22 * cell);
    return min(narrow, edge);
}

// How much deeper than `least` the model is at `reach` inwards from its surface at `p`, or 0 if
// it is not deeper.
fn past(p: vec3<f32>, inwards: vec3<f32>, reach: f32, least: f32) -> f32 {
    let deeper = max(-sample_sdf(p + reach * inwards) - least, 0.0);
    // The depth can never be more than `reach`, so treat a depth close to that as far away.
    // Otherwise, a later step that moves the surface would close the holes.
    let most = min(deeper / (reach - least), 1.0);
    return mix(deeper, max(deeper, 0.35 * cell), most * most * most);
}
