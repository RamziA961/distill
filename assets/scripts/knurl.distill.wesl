// Knurls the sides of a model that goes round the y axis, like the grip of a tool.

import distill::pattern::{around, facing, knurl};
import distill::script::surface_normal;

// How far the points stand out, in model units.
override depth: f32 = 0.03;
// The number of points on the way round the model.
override count: f32 = 40.0;
// How far the sides are from the y axis, in model units. At this distance, the points are as
// tall as they are wide.
override radius: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    // Leave the ends plain, as the pattern would turn into streaks towards the axis there.
    let on_sides = 1.0 - facing(surface_normal(p)).y;
    return d - depth * on_sides * knurl(around(p, count, radius));
}
