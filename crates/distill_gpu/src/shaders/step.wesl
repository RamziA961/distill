// The passes of a script step that do not run the script: `choose` gives bricks to the
// cells near the output's surface, once the script has run at every corner, and
// `arguments` sizes the dispatch that runs it in those bricks. Then `leaks` finds cells
// without a brick that the bricks' faces show the surface comes near, and a round of
// `begin_round`, `choose_marked`, `arguments` and the script gives them bricks. Last,
// `propagate` sets the flags the output's readers go by. See `script.wesl`.

import package::sparse::{
    BAND_VOXELS, BRICK, EMPTY, INEXACT, LEAKED, MISSED, NOT_WHOLE, OVERFLOWED, SIDE,
    atlas_origin, cell_index_of, cells_of, corner_index_of, corner_voxel_of, is_wanted,
};
import package::sparse_field::{field_coarse, field_pool, field_table, grid};
import package::script::{
    output_brick_cells, output_coarse, output_counter, output_demand, output_table,
    pool_capacity,
};

// The workgroups of the dispatch running the script in the bricks, which reads them from
// here; written by `arguments`.
@group(2) @binding(0)
var<storage, read_write> dispatch: array<u32, 3>;

// The input's counter, read by `propagate` for the flags the input's steps found.
struct Counted {
    count: u32,
    flags: u32,
    first: u32,
    pad: u32,
}

@group(2) @binding(1)
var<storage, read> input_counter: Counted;

// Same as distill_core's sparse REACH.
const REACH: u32 = 1u;

// Gives `cell` of the output a brick, if the pool has room; counted either way, so the run
// can be done again with a larger pool.
fn give_brick(cell: vec3<u32>, index: u32) {
    let slot = atomicAdd(&output_counter.count, 1u);
    if (slot < pool_capacity()) {
        output_table[index] = slot;
        output_brick_cells[slot] = index;
    }
}

// A cell gets a brick if the input had one there; or if the step after this one read it
// in this run or the one before; or if its corners lie on both sides of the surface; or
// unless a corner shows the surface cannot come within the band of any voxel the brick is
// chosen by, those of the brick and REACH past it. The output changes no faster than its
// gradient at a corner, as the corner's three edges show it, and at least as fast as a
// distance. Steepness finer than a cell, which the corners cannot show, is checked
// afterwards: see `leaks`. The corners find surface a step makes or moves, such as a
// shell's inner wall or an offset; the input's bricks keep detail the corners cannot see,
// such as noise on the surface, where the step leaves it. A cell past the pool's capacity
// gets none, but is counted, so the run can be redone with a larger pool.
@compute @workgroup_size(4, 4, 4)
fn choose(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n)) {
        return;
    }
    let index = cell_index_of(cell, n);
    var near = field_table[index] != EMPTY
        || is_wanted(atomicLoad(&output_demand.marks[index]), output_demand.generation);
    if (!near) {
        let origin = vec3<i32>(cell * BRICK);
        let last = vec3<i32>(grid.resolution) - 1;
        let first = clamp(origin - i32(REACH), vec3<i32>(0), last);
        let end = clamp(origin + i32(BRICK + REACH), vec3<i32>(0), last);
        var values: array<f32, 8>;
        var at: array<vec3<i32>, 8>;
        for (var corner = 0u; corner < 8u; corner++) {
            let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
            values[corner] = output_coarse[corner_index_of(cell + step, n)];
            at[corner] = vec3<i32>(corner_voxel_of(cell + step, grid.resolution));
        }
        // How steep the output is about the cell: the longest gradient its corners show,
        // each from its three edges, and at least as steep as a distance.
        var steepness = 1.0;
        for (var corner = 0u; corner < 8u; corner++) {
            var gradient = vec3<f32>(0.0);
            for (var axis = 0u; axis < 3u; axis++) {
                let other = corner ^ (1u << axis);
                let span = f32(max(abs(at[other][axis] - at[corner][axis]), 1));
                gradient[axis] = abs(values[other] - values[corner]) / span;
            }
            steepness = max(steepness, length(gradient));
        }
        var far = false;
        var inside = 0u;
        for (var corner = 0u; corner < 8u; corner++) {
            let farthest = length(vec3<f32>(max(at[corner] - first, end - at[corner])));
            far = far || abs(values[corner]) > steepness * (BAND_VOXELS + farthest);
            inside += u32(values[corner] < 0.0);
        }
        near = !far || (inside != 0u && inside != 8u);
    }
    output_table[index] = EMPTY;
    if (near) {
        give_brick(cell, index);
    }
}

// Starts a round of bricks for cells `leaks` marked: the round's bricks come after those
// given so far, and its leaks are counted afresh.
@compute @workgroup_size(1)
fn begin_round() {
    output_counter.first = min(atomicLoad(&output_counter.count), pool_capacity());
    atomicStore(&output_demand.leaks, 0u);
}

// Gives a brick to each cell without one that is marked as wanted: by `leaks`, or by the
// step after this one in a run before. Not once the pool has run out: its cells without a
// brick leak as a matter of course, and the run is done again with room.
@compute @workgroup_size(4, 4, 4)
fn choose_marked(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n) || output_counter.first >= pool_capacity()) {
        return;
    }
    let index = cell_index_of(cell, n);
    if (output_table[index] == EMPTY
        && is_wanted(atomicLoad(&output_demand.marks[index]), output_demand.generation)) {
        give_brick(cell, index);
    }
}

// The corners of `cell` of the field `sparse_field.wesl` binds, interpolated at voxel `at`,
// in voxels: what a cell without a brick holds, before its faces hold it.
fn corners_at(cell: vec3<u32>, at: vec3<u32>) -> f32 {
    let n = cells_of(grid.resolution);
    let low = corner_voxel_of(cell, grid.resolution);
    let high = corner_voxel_of(cell + 1u, grid.resolution);
    let span = vec3<f32>(max(high - low, vec3<u32>(1u)));
    let t = clamp((vec3<f32>(at) - vec3<f32>(low)) / span, vec3<f32>(0.0), vec3<f32>(1.0));
    var value = 0.0;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let weight = select(1.0 - t, t, step == vec3<u32>(1u));
        value += weight.x * weight.y * weight.z * field_coarse[corner_index_of(cell + step, n)];
    }
    return value;
}

// Finds where the output's surface reaches a cell without a brick, which `choose` proved
// could not happen: detail finer than a cell, steeper than its corners show. Run with the
// output bound as the field `sparse_field.wesl` reads. Each cell with a brick looks at
// its faces shared with cells without one, values the brick holds. A value within the
// band, or on the other side of the surface from the corners of the cell across, marks
// that cell as wanted and counts a leak: a cell proved far has every voxel of its faces
// past the band, on the side of all its corners.
@compute @workgroup_size(4, 4, 4)
fn leaks(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n)) {
        return;
    }
    let slot = field_table[cell_index_of(cell, n)];
    if (slot == EMPTY) {
        return;
    }
    let origin = atlas_origin(slot, textureDimensions(field_pool).xy / SIDE);
    let last = grid.resolution - 1u;
    for (var axis = 0u; axis < 3u; axis++) {
        for (var side = 0u; side < 2u; side++) {
            var next = cell;
            if (side == 1u) {
                next[axis] += 1u;
                if (next[axis] >= n[axis]) {
                    continue;
                }
            } else {
                if (cell[axis] == 0u) {
                    continue;
                }
                next[axis] -= 1u;
            }
            let index = cell_index_of(next, n);
            if (field_table[index] != EMPTY) {
                continue;
            }
            // The face's layer of the brick, past which the grid may end.
            let layer = side * BRICK;
            if (cell[axis] * BRICK + layer > last[axis]) {
                continue;
            }
            var near = false;
            for (var a = 0u; a < SIDE; a++) {
                for (var b = 0u; b < SIDE; b++) {
                    var texel = vec3<u32>(0u);
                    texel[axis] = layer;
                    texel[(axis + 1u) % 3u] = a;
                    texel[(axis + 2u) % 3u] = b;
                    let value = textureLoad(field_pool, origin + texel, 0).x;
                    let voxel = min(cell * BRICK + texel, last);
                    let across = corners_at(next, voxel);
                    near = near || abs(value) < BAND_VOXELS || (value < 0.0) != (across < 0.0);
                }
            }
            if (near) {
                atomicMax(&output_demand.marks[index], output_demand.generation);
                atomicAdd(&output_demand.leaks, 1u);
            }
        }
    }
}

// Sets the output's flags from what its passes found and its input's flags: see
// distill_gpu's `FieldFlags`.
@compute @workgroup_size(1)
fn propagate() {
    var flags = atomicLoad(&output_counter.flags) & MISSED;
    if (atomicLoad(&output_counter.count) > pool_capacity()) {
        flags |= OVERFLOWED;
    }
    if (atomicLoad(&output_demand.leaks) != 0u) {
        flags |= LEAKED;
    }
    flags |= input_counter.flags & (NOT_WHOLE | INEXACT);
    if ((flags & (OVERFLOWED | LEAKED)) != 0u) {
        flags |= NOT_WHOLE;
    }
    if ((flags & MISSED) != 0u) {
        flags |= INEXACT;
    }
    atomicStore(&output_counter.flags, flags);
}

// The most workgroups a dispatch has along an axis, as WebGPU's default limits allow.
const MAX_WORKGROUPS: u32 = 65535u;

// One workgroup a brick of the latest round, along x and on along y past MAX_WORKGROUPS.
@compute @workgroup_size(1)
fn arguments() {
    let end = min(atomicLoad(&output_counter.count), pool_capacity());
    let bricks = end - min(output_counter.first, end);
    dispatch[0] = min(bricks, MAX_WORKGROUPS);
    dispatch[1] = (bricks + MAX_WORKGROUPS - 1u) / MAX_WORKGROUPS;
    dispatch[2] = 1u;
}
