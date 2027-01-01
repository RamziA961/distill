// The bindings of the sparse field that distill's `sparse` module reads, in a material's bind
// group. The materials of the preview and of the section plane bind it here. This module is
// registered as `distill::sparse_field`, in place of distill_script's own version, which has the
// bindings for its passes.

import distill::common_types::SdfGrid;

@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var<uniform> grid: SdfGrid;

// The field at the corners of the cells, in voxels.
@group(constants::MATERIAL_BIND_GROUP) @binding(109)
var<storage, read> field_coarse: array<f32>;

// The brick of each cell, or EMPTY.
@group(constants::MATERIAL_BIND_GROUP) @binding(110)
var<storage, read> field_table: array<u32>;

// The bricks, side by side.
@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var field_pool: texture_3d<f32>;

// Samples the pool with linear interpolation, always within a single brick.
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var field_sampler: sampler;

// The field's counter: the number of bricks given out, its flags, and two words that the preview
// does not read. See distill_gpu's `FieldFlags`.
@group(constants::MATERIAL_BIND_GROUP) @binding(111)
var<storage, read> field_counter: array<u32, 4>;
