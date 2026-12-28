// Fills a field with the same value everywhere. An object with no mesh starts from such a field,
// which `distill_gpu::BlankFields` makes.
//
// Only the corners of the cells need the value. No cell gets a brick, because there is no surface.

import package::sparse::{EMPTY, cell_index_of, cells_of, corner_index_of};

struct Blank {
    resolution: vec3<u32>,
    // The field's value, in voxels.
    value: f32,
}

@group(0) @binding(0)
var<uniform> blank: Blank;

@group(0) @binding(1)
var<storage, read_write> coarse: array<f32>;

@group(0) @binding(2)
var<storage, read_write> table: array<u32>;

@compute @workgroup_size(4, 4, 4)
fn fill(@builtin(global_invocation_id) id: vec3<u32>) {
    let cells = cells_of(blank.resolution);
    if (all(id <= cells)) {
        coarse[corner_index_of(id, cells)] = blank.value;
    }
    if (all(id < cells)) {
        table[cell_index_of(id, cells)] = EMPTY;
    }
}
