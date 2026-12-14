// The sparse field distill's `sparse` module reads, bound in a material's group: the
// preview's and the section plane's materials bind it here. Registered at
// `distill::sparse_field`, in place of distill_gpu's own, which binds it for its passes.

import distill::common_types::SdfGrid;

@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var<uniform> grid: SdfGrid;

// The field at the cells' corners, in voxels.
@group(constants::MATERIAL_BIND_GROUP) @binding(109)
var<storage, read> field_coarse: array<f32>;

// Each cell's brick, or EMPTY.
@group(constants::MATERIAL_BIND_GROUP) @binding(110)
var<storage, read> field_table: array<u32>;

// The bricks, side by side.
@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var field_pool: texture_3d<f32>;

// Samples the pool linearly, within one brick at a time.
@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var field_sampler: sampler;

// The field's counter: the bricks given out, its flags, and two words the preview does not
// read. See distill_gpu's `FieldFlags`.
@group(constants::MATERIAL_BIND_GROUP) @binding(111)
var<storage, read> field_counter: array<u32, 4>;
