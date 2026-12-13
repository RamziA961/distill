// The passes of a script step that do not run the script: `choose` gives bricks to the
// cells near the output's surface, once the script has run at every corner, and
// `arguments` sizes the dispatch that runs it in those bricks. See `script.wesl`.

import package::sparse::{
    BRICK, EMPTY, cell_index_of, cells_of, corner_index_of, corner_voxel_of, field_table, grid,
};
import package::script::{
    output_brick_cells, output_coarse, output_count, output_table, pool_capacity,
    step_settings,
};

// The workgroups of the dispatch running the script in the bricks, which reads them from
// here; written by `arguments`.
@group(2) @binding(0)
var<storage, read_write> dispatch: array<u32, 3>;

// Same as distill_core's sparse BAND_VOXELS and REACH.
const BAND_VOXELS: f32 = 3.0;
const REACH: u32 = 1u;

// A cell gets a brick if the input had one there, or within `reach_cells` of it, where the
// step may have moved the surface; or if its corners lie on both sides of the surface; or
// unless a corner shows the surface cannot come within the band of any voxel the brick is
// chosen by, those of the brick and REACH past it, the output changing no faster than its
// assumed steepness. The input's bricks catch detail the corners cannot see, such as noise
// on the surface; the corners catch surface the step makes away from the input's, such as
// a shell's inner wall. A cell past the pool's capacity gets none, but is counted, so the
// run can be redone with a larger pool.
@compute @workgroup_size(4, 4, 4)
fn choose(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n)) {
        return;
    }
    var near = false;
    let r = vec3<u32>(step_settings.reach_cells);
    let low = cell - min(cell, r);
    let high = min(cell + r, n - 1u);
    for (var z = low.z; z <= high.z && !near; z++) {
        for (var y = low.y; y <= high.y && !near; y++) {
            for (var x = low.x; x <= high.x && !near; x++) {
                near = field_table[cell_index_of(vec3<u32>(x, y, z), n)] != EMPTY;
            }
        }
    }
    if (!near) {
        let origin = vec3<i32>(cell * BRICK);
        let last = vec3<i32>(grid.resolution) - 1;
        let first = clamp(origin - i32(REACH), vec3<i32>(0), last);
        let end = clamp(origin + i32(BRICK + REACH), vec3<i32>(0), last);
        var far = false;
        var inside = 0u;
        for (var corner = 0u; corner < 8u; corner++) {
            let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
            let value = output_coarse[corner_index_of(cell + step, n)];
            let at = vec3<i32>(corner_voxel_of(cell + step, grid.resolution));
            let farthest = length(vec3<f32>(max(at - first, end - at)));
            far = far || abs(value) > step_settings.steepness * (BAND_VOXELS + farthest);
            inside += u32(value < 0.0);
        }
        near = !far || (inside != 0u && inside != 8u);
    }
    let index = cell_index_of(cell, n);
    output_table[index] = EMPTY;
    if (near) {
        let slot = atomicAdd(&output_count, 1u);
        if (slot < pool_capacity()) {
            output_table[index] = slot;
            output_brick_cells[slot] = index;
        }
    }
}

// The most workgroups a dispatch has along an axis, as WebGPU's default limits allow.
const MAX_WORKGROUPS: u32 = 65535u;

// One workgroup a brick, along x and on along y past MAX_WORKGROUPS.
@compute @workgroup_size(1)
fn arguments() {
    let bricks = min(atomicLoad(&output_count), pool_capacity());
    dispatch[0] = min(bricks, MAX_WORKGROUPS);
    dispatch[1] = (bricks + MAX_WORKGROUPS - 1u) / MAX_WORKGROUPS;
    dispatch[2] = 1u;
}
