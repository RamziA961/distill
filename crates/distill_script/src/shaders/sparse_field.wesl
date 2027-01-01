// Where a shader finds the field that it reads: the bindings that `sparse.wesl` uses. These are the
// ones for distill_gpu's own passes.
//
// This module has nothing else in it, so that it can be replaced. A program that binds the field
// elsewhere, such as in a material's bind group, can put its own module with the same names at this
// path. `sparse.wesl` then works with it unchanged.

import package::common_types::SdfGrid;

@group(0) @binding(0)
var<uniform> grid: SdfGrid;

// The field at the corners of the cells, in voxels.
@group(0) @binding(1)
var<storage, read> field_coarse: array<f32>;

// The brick of each cell, or EMPTY.
@group(0) @binding(2)
var<storage, read> field_table: array<u32>;

// The bricks, side by side.
@group(0) @binding(3)
var field_pool: texture_3d<f32>;

// Samples the pool with linear interpolation, always within a single brick.
@group(0) @binding(4)
var field_sampler: sampler;
