// Decides which cells get bricks when a script runs as a step. The script itself runs in
// `script_entry.wesl`, and `script.wesl` explains a step as a whole.
//
// A step does not know in advance where its result will have a surface. It first computes the
// corners of the cells, and guesses from those. The passes run in this order:
//
// 1. Once the script has run at every corner, `choose` gives bricks to the cells near the output's
//    surface.
// 2. `arguments` sets how many times the script has to run to fill those bricks.
// 3. `leaks` looks for places where the guess was wrong: cells without a brick that the surface
//    comes near. It finds them by looking at the faces of the bricks. In rounds, `begin_round` and
//    `choose_marked` give those cells bricks, `arguments` runs again, and the script fills them.
// 4. `propagate` sets the flags that tell readers of the output whether it is complete.

import package::sparse::{
    BRICK, Band, Counted, EMPTY, LEAKED, Marks, NOT_WHOLE, OVERFLOWED, SIDE, atlas_origin,
    cell_index_of, cells_of, corner_index_of, corner_voxel_of, corners_prove_far, may_reach,
};
import package::sparse_field::{field_coarse, field_pool, field_table, grid};
import package::script::{
    band, input_band, output_brick_cells, output_coarse, output_counter, output_table,
    pool_capacity,
};

// The number of workgroups for the dispatch that runs the script in the bricks. `arguments`
// writes it, and the dispatch reads it from here.
@group(2) @binding(0)
var<storage, read_write> dispatch: array<u32, 3>;

// The bricks of the latest round that `arguments` prepares a dispatch for: from the first of
// these numbers up to, but not including, the second. They count from the round's first brick.
@group(2) @binding(2)
var<uniform> part: vec4<u32>;

// The input's counter, from which `propagate` reads the flags of the steps before.
@group(2) @binding(1)
var<storage, read> input_counter: Counted;

// The cells that the output's surface leaked into. Cleared at the start of the step.
@group(3) @binding(0)
var<storage, read_write> marks: Marks;

// Must match REACH in distill_core's sparse module.
const REACH: u32 = 1u;

// Gives `cell` of the output a brick, if the pool has room. The brick is counted either way, so
// that the run can be repeated with a larger pool.
fn give_brick(cell: vec3<u32>, index: u32) {
    let slot = atomicAdd(&output_counter.count, 1u);
    if (slot < pool_capacity()) {
        output_table[index] = slot;
        output_brick_cells[slot] = index;
    }
}

// Whether `cell`, one of `n`, gets a brick. It does in any of these cases:
//
// - Its corners lie on both sides of the surface.
// - Its corners cannot prove that the output stays outside its band. This is about every voxel
//   that decides whether a cell gets a brick: those of the brick itself, and REACH voxels past
//   it (see `corners_prove_far`). The output is assumed to change no faster than its steepest
//   gradient at a corner, judged by the corner's three edges, and at least as fast as a
//   distance. Corners cannot show steepness finer than a cell, so that is checked afterwards:
//   see `leaks`.
// - Its input has a brick there, although the input's own corners prove it to be far from the
//   surface. That brick must hold detail too fine for corners to show, such as noise, and the
//   step may carry that detail on.
//
// This finds surfaces that the step creates or moves, such as the inner wall of a shell, or an
// offset. It also drops the input's bricks where the surface has moved away, so that a step does
// not collect the bricks of every step before it.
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
    // How steep the output is around the cell. This is the longest gradient at any of its
    // corners, each from the corner's three edges, and at least the steepness of a distance.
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
    // This uses the band that the input holds, and assumes the steepness of a distance, so that
    // as many of these bricks as possible are kept.
    let fine_detail =
        field_table[index] != EMPTY && corners_prove_far(input, at, first, end, input_band);
    return fine_detail || !far || (inside != 0u && inside != 8u);
}

// Gives bricks to the cells that need one. Once the pool is full, further cells get none, but
// are still counted, so that the run can be repeated with a larger pool.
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

// Counts the cells of the output that need a brick, but gives them none. This is used instead of
// `choose` for a rough look, in which a step only runs at the corners of the cells.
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

// Starts a round of bricks for the cells that `leaks` marked. The bricks of this round come
// after all those given before, and its leaks are counted from zero.
@compute @workgroup_size(1)
fn begin_round() {
    output_counter.first = min(atomicLoad(&output_counter.count), pool_capacity());
    atomicStore(&marks.leaks, 0u);
}

// Gives a brick to each cell that `leaks` marked and that has none. This does nothing once the
// pool has run out: cells that got no brick for that reason always leak, and the run is repeated
// with more room anyway.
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

// The value at voxel `at`, in voxels, interpolated from the corners of `cell` in the field that
// `sparse_field.wesl` binds. This is what a cell without a brick holds, before it is limited by
// its neighbours' faces.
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

// Finds where the output's surface reaches a cell without a brick. `choose` ruled this out, but
// only for what the corners show, and the output may have detail finer than a cell and steeper
// than that. The output is bound here as the field that `sparse_field.wesl` reads.
//
// Each cell with a brick checks the faces that it shares with cells without one, using the
// brick's own values. In a cell that really is far from the surface, every value on its faces is
// outside the band and has the same sign as all its corners. So if a value is within the band,
// or has a different sign from the corners of the cell across the face, that cell is marked and
// a leak is counted.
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
            // This is the layer of the brick on that face. The grid may end before it.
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

// Sets the output's flags from what its passes found and from its input's flags: see
// distill_gpu's `FieldFlags`. If the latest round still found leaks, the surface may lie in a
// cell without a brick. If the field ran out of bricks, or was made from a field that did, it is
// not whole.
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

// The most workgroups that a dispatch can have along an axis, under WebGPU's default limits.
const MAX_WORKGROUPS: u32 = 65535u;

// There is one workgroup for each brick in this part of the latest round. They are placed along
// x, and continue along y after MAX_WORKGROUPS.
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
