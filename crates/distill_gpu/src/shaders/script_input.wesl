// What a script knows of the model before it: the field that it reads, and how long a model unit
// is. This is the version for a step that runs on a grid.
//
// This module is separate so that it can be replaced, as `sparse_field.wesl` can. To make an exact
// mesh, the scripts of a pipeline are joined into one function. Each then gets a version of this
// module that calls the step before it. `script.wesl` works with either one unchanged.

import package::sparse::field_held_between;
import package::sparse_field::grid;

// How many millimetres one model unit is. It is 1 for a model that has no size.
@group(3) @binding(5)
var<uniform> model_unit: f32;

// The input field at `p`, in model units. `held` becomes false if the value was interpolated from
// the corners of its cell, and so may be slightly wrong.
fn read_input(p: vec3<f32>, held: ptr<function, bool>) -> f32 {
    return field_held_between((p - grid.min) / grid.voxel_size - 0.5, held) * grid.voxel_size;
}
