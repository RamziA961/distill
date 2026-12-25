// Knurls the sides of a model that goes round the y axis, as a tool's grip is.

import distill::pattern::{around, facing, knurl};
import distill::script::surface_normal;

// How far the points stand out, in model units.
override depth: f32 = 0.03;
// Points around the model.
override count: f32 = 40.0;
// How far the sides are from the y axis, in model units, for points as tall as wide.
override radius: f32 = 1.0;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    // Not on the ends, where the pattern would run in to the axis.
    let on_sides = 1.0 - facing(surface_normal(p)).y;
    return d - depth * on_sides * knurl(around(p, count, radius));
}
