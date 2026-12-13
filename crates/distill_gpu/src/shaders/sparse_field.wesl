// The sparse field `sparse.wesl` reads, bound for distill_gpu's passes. Only bindings live
// here, so a host that binds the field elsewhere, such as a material's group, provides a
// module of its own at this path with the same names, and the reader works unchanged.

import package::common_types::SdfGrid;

@group(0) @binding(0)
var<uniform> grid: SdfGrid;

// The field at the cells' corners, in voxels.
@group(0) @binding(1)
var<storage, read> field_coarse: array<f32>;

// Each cell's brick, or EMPTY.
@group(0) @binding(2)
var<storage, read> field_table: array<u32>;

// The bricks, side by side.
@group(0) @binding(3)
var field_pool: texture_3d<f32>;

// Samples the pool linearly, within one brick at a time.
@group(0) @binding(4)
var field_sampler: sampler;
