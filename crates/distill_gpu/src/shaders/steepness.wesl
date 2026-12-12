// How steep a field is: the most its value changes between neighbouring voxels along an
// axis, per voxel width. A true distance changes by at most a voxel's width per voxel, so
// it is 1 at most; a field twice as steep is 2. One invocation per voxel of the grid.

import package::common_types::SdfGrid;

@group(0) @binding(0)
var field: texture_3d<f32>;

@group(0) @binding(1)
var<uniform> grid: SdfGrid;

/// The steepness, as the bits of a float that is not negative, which order as the floats
/// do; cleared to zero, for none found yet.
@group(0) @binding(2)
var<storage, read_write> steepest: atomic<u32>;

var<workgroup> group_steepest: atomic<u32>;

// The bits of the largest finite float, past which a value is not a number or infinite.
const FINITE_LIMIT: u32 = 0x7f800000u;

@compute @workgroup_size(4, 4, 4)
fn main(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
) {
    if local == 0u {
        atomicStore(&group_steepest, 0u);
    }
    workgroupBarrier();
    if all(id < grid.resolution) {
        let here = textureLoad(field, vec3<i32>(id), 0).r;
        var change = 0.0;
        for (var axis = 0u; axis < 3u; axis++) {
            var next = id;
            next[axis] += 1u;
            if next[axis] < grid.resolution[axis] {
                let there = textureLoad(field, vec3<i32>(next), 0).r;
                change = max(change, abs(there - here));
            }
        }
        let bits = bitcast<u32>(change / grid.voxel_size);
        if bits < FINITE_LIMIT {
            atomicMax(&group_steepest, bits);
        }
    }
    workgroupBarrier();
    if local == 0u {
        atomicMax(&steepest, atomicLoad(&group_steepest));
    }
}
