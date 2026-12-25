// The passes of a script step that do not run the script: `choose` gives bricks to the
// cells near the output's surface, once the script has run at every corner, and
// `arguments` sizes the dispatch that runs it in those bricks. Then `leaks` finds cells
// without a brick that the bricks' faces show the surface comes near, and rounds of
// `begin_round`, `choose_marked`, `arguments` and the script give them bricks. Last,
// `propagate` sets the flags the output's readers go by. See `script.wesl`.

import package::sparse::{
    BRICK, Band, Counted, EMPTY, LEAKED, Marks, NOT_WHOLE, OVERFLOWED, SIDE, atlas_origin,
    cell_index_of, cells_of, corner_index_of, corner_voxel_of, corners_prove_far, may_reach,
};
import package::sparse_field::{field_coarse, field_pool, field_table, grid};
import package::script::{
    band, input_band, output_brick_cells, output_coarse, output_counter, output_table,
    pool_capacity,
};

// The workgroups of the dispatch running the script in the bricks, which reads them from
// here; written by `arguments`.
@group(2) @binding(0)
var<storage, read_write> dispatch: array<u32, 3>;

// The bricks of the latest round `arguments` sizes the dispatch for: from the first of
// these, counted from the round's first, to before the second.
@group(2) @binding(2)
var<uniform> part: vec4<u32>;

// The input's counter, read by `propagate` for the flags the input's steps found.
@group(2) @binding(1)
var<storage, read> input_counter: Counted;

// The cells of the output its surface leaked into, cleared as the step starts.
@group(3) @binding(0)
var<storage, read_write> marks: Marks;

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

// Whether `cell`, of `n`, gets a brick: if its corners lie on both sides of the surface; or unless its
// corners show the output cannot come within its band of any voxel the brick is chosen by,
// those of the brick and REACH past it (see `corners_prove_far`). The output changes no
// faster than its gradient at a corner, as the corner's three edges show it, and at least
// as fast as a distance. Steepness finer than a cell, which the corners cannot show, is
// checked afterwards: see `leaks`. The corners find surface a step makes or moves, such as
// a shell's inner wall or an offset, and drop the input's bricks where its surface moved
// away, so a step's bricks are not every step's before it. But an input brick that the
// input's own corners would have proved far holds detail too fine for corners to see, such
// as noise, which the step may carry on: it is kept.
fn needs_brick(cell: vec3<u32>, n: vec3<u32>) -> bool {
    let index = cell_index_of(cell, n);
    let origin = vec3<i32>(cell * BRICK);
    let last = vec3<i32>(grid.resolution) - 1;
    let first = clamp(origin - i32(REACH), vec3<i32>(0), last);
    let end = clamp(origin + i32(BRICK + REACH), vec3<i32>(0), last);
    var values: array<f32, 8>;
    var input: array<f32, 8>;
    var at: array<vec3<i32>, 8>;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let corner_index = corner_index_of(cell + step, n);
        values[corner] = output_coarse[corner_index];
        input[corner] = field_coarse[corner_index];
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
    var scaled: array<f32, 8>;
    var inside = 0u;
    for (var corner = 0u; corner < 8u; corner++) {
        scaled[corner] = values[corner] / steepness;
        inside += u32(values[corner] < 0.0);
    }
    let far = corners_prove_far(scaled, at, first, end, band);
    // Judged against the band the input holds, as steep as a distance, so as many such
    // bricks as may be are kept.
    let fine_detail =
        field_table[index] != EMPTY && corners_prove_far(input, at, first, end, input_band);
    return fine_detail || !far || (inside != 0u && inside != 8u);
}

// Gives bricks to the cells that need one. A cell past the pool's capacity gets none, but
// is counted, so the run can be redone with a larger pool.
@compute @workgroup_size(4, 4, 4)
fn choose(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n)) {
        return;
    }
    let index = cell_index_of(cell, n);
    output_table[index] = EMPTY;
    if (needs_brick(cell, n)) {
        give_brick(cell, index);
    }
}

// Counts the cells of the output that need a brick and leaves every one without, in place
// of `choose`: a step run at its corners alone, over a field of corners alone, as a rough
// look at its result needs.
@compute @workgroup_size(4, 4, 4)
fn count_bricks(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n)) {
        return;
    }
    output_table[cell_index_of(cell, n)] = EMPTY;
    if (needs_brick(cell, n)) {
        atomicAdd(&output_counter.count, 1u);
    }
}

// Starts a round of bricks for cells `leaks` marked: the round's bricks come after those
// given so far, and its leaks are counted afresh.
@compute @workgroup_size(1)
fn begin_round() {
    output_counter.first = min(atomicLoad(&output_counter.count), pool_capacity());
    atomicStore(&marks.leaks, 0u);
}

// Gives a brick to each cell without one that `leaks` marked. Not once the pool has run
// out: its cells without a brick leak as a matter of course, and the run is done again
// with room.
@compute @workgroup_size(4, 4, 4)
fn choose_marked(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n) || output_counter.first >= pool_capacity()) {
        return;
    }
    let index = cell_index_of(cell, n);
    if (output_table[index] == EMPTY && atomicLoad(&marks.cells[index]) != 0u) {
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
// that cell and counts a leak: a cell proved far has every voxel of its faces past the
// band, on the side of all its corners.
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
                    near = near || may_reach(value, band, 0.0) || (value < 0.0) != (across < 0.0);
                }
            }
            if (near && atomicMax(&marks.cells[index], 1u) == 0u) {
                atomicAdd(&marks.leaks, 1u);
            }
        }
    }
}

// Sets the output's flags from what its passes found and its input's flags: see
// distill_gpu's `FieldFlags`. A field the latest round still found leaks in may have its
// surface in a cell without a brick; one that ran out of bricks, or read a field that did,
// is not whole.
@compute @workgroup_size(1)
fn propagate() {
    var flags = input_counter.flags & NOT_WHOLE;
    if (atomicLoad(&output_counter.count) > pool_capacity()) {
        flags |= OVERFLOWED | NOT_WHOLE;
    }
    if (atomicLoad(&marks.leaks) != 0u) {
        flags |= LEAKED;
    }
    atomicStore(&output_counter.flags, flags);
}

// The most workgroups a dispatch has along an axis, as WebGPU's default limits allow.
const MAX_WORKGROUPS: u32 = 65535u;

// One workgroup a brick of the part of the latest round, along x and on along y past
// MAX_WORKGROUPS.
@compute @workgroup_size(1)
fn arguments() {
    let end = min(atomicLoad(&output_counter.count), pool_capacity());
    let first = min(output_counter.first + part.x, end);
    let bricks = min(output_counter.first + part.y, end) - first;
    output_counter.part = first;
    dispatch[0] = min(bricks, MAX_WORKGROUPS);
    dispatch[1] = (bricks + MAX_WORKGROUPS - 1u) / MAX_WORKGROUPS;
    dispatch[2] = 1u;
}
