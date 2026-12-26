// Takes away the loose pieces of a field's solid: those far smaller than its largest, a piece
// being voxels inside that touch by their faces. See distill_gpu's `RemoveCrumbs`.
//
// `label` finds the parts of the solid within each brick, each alone, and `cells` takes each
// cell with no brick that is inside as one part. `link` and `link_cells` join the parts that
// touch across cells, and `gather` adds up what each piece holds. Joining follows no strand
// from end to end: each part points at an earlier one it touches, by way of others, down to
// the piece's first, so however long a strand is it takes one round. `largest` and `judge`
// then tell which pieces are loose.
//
// The field about a loose piece tells how far that is, so it is not enough to turn the
// piece's inside out: a later offset would bring it back. `find_apart` finds the points of the
// surface nearest each cell's corners, of what is kept and of what is loose apart, which are
// spread as `true_distances.wesl` does. `tell_corners` hands the passes writing the output what
// is loose. Where a loose piece is about as near as one that is kept, `corners` and
// `write_bricks` write how far the kept surface is. Elsewhere the field stays exactly as it was.

import package::script::{
    brick_slot, brick_voxel, corner_voxel, is_brick, is_corner, write_brick, write_corner,
};
import package::sparse::{
    BRICK, Counted, EMPTY, SIDE, atlas_origin, cell_at, cell_index_of, cells_of, corner_index_of,
    field_at,
};
import package::sparse_field::{field_coarse, field_pool, field_table, grid};
import package::true_distances::{
    CORNERS_SIZE, NOWHERE, STARTS, SurfacePoint, TETRAHEDRON, corner_step, known, neighbour, pack,
    place, slide_on, starts_about,
};

// A piece is loose if it holds less than this part of what the largest does.
const LEAST: f32 = 0.01;

// Rows of voxels along x in a brick, and the most runs of voxels inside there can be in one.
const ROWS: u32 = 64u;
const RUNS: u32 = 4u;

// Words of `labels` a brick has: for each row the part of each of its runs, eight bits each,
// counted from the brick's first; then which voxels are inside, a bit each; then where the
// brick's parts past its first are among those of all bricks.
const LABEL_WORDS: u32 = 81u;
const INSIDE_WORDS: u32 = 64u;
const PARTS_FROM: u32 = 80u;

// Parts there is room for, for each brick there is: each has one, and shares the others.
const PARTS: u32 = 16u;

// Texels telling which voxels of a brick are loose, a bit each.
const LOOSE_WORDS: u32 = 16u;

// Voxels by which a loose piece may be further than what is kept where the field is measured
// again: how far off the nearest points a cell's corners know of can be from a voxel's.
const DOUBT: f32 = 8.0;

// The most moves along the kept surface near a loose piece, and the least worth making, in
// voxels.
const KEPT_MOVES: u32 = 8u;
const LEAST_MOVE: f32 = 0.05;

@group(1) @binding(0)
var<storage, read> brick_cells: array<u32>;

@group(1) @binding(1)
var<storage, read> counter: Counted;

// The parts of each brick: see `LABEL_WORDS`.
@group(1) @binding(2)
var<storage, read_write> labels: array<u32>;

// The part each part points at: the first of each brick, then the others of all of them, then
// one for each cell. Once judged, 1 if it is loose and 0 if it is kept. The very first is no
// part: it counts the others given out, then ends up as whether any piece is loose.
@group(1) @binding(3)
var<storage, read_write> parents: array<atomic<u32>>;

// The voxels each part holds, then each piece's at its first part. The very first ends up
// holding the largest piece's.
@group(1) @binding(4)
var<storage, read_write> sizes: array<atomic<u32>>;

// The point nearest each corner of each brick's cell, as `true_distances.wesl` has it: of what
// is kept, and of what is loose.
@group(1) @binding(5)
var<storage, read_write> kept_found: array<u32>;

@group(1) @binding(11)
var<storage, read_write> loose_found: array<u32>;

// Which voxels of each brick are loose, `LOOSE_WORDS` texels a brick, row after row. This and
// `loose_corners` are textures as the passes writing the output bind few buffers more.
@group(1) @binding(6)
var loose_voxels: texture_storage_2d<r32uint, write>;

// The first brick a pass over some of them goes over.
@group(1) @binding(7)
var<uniform> first_brick: u32;

// The workgroups of a round of spreading points: none unless a piece is loose.
@group(1) @binding(8)
var<storage, read_write> rounds: array<atomic<u32>, 3>;

// The point each corner knows of, of what is loose.
@group(1) @binding(9)
var<storage, read> loose_points: array<SurfacePoint>;

// The same, as two texels a corner, row after row: its cell and one, so 0 is none, and where in the
// cell, with `CELL_IS_LOOSE` if the cell the corner is the first of is loose, with no brick.
@group(1) @binding(10)
var loose_corners: texture_storage_2d<r32uint, write>;

const CELL_IS_LOOSE: u32 = 1u << 31u;

// What `loose_corners` and `loose_voxels` hold, for the passes writing the output. The points of
// what is kept are `known` to them.
@group(2) @binding(1)
var known_corners: texture_2d<u32>;

@group(2) @binding(2)
var known_voxels: texture_2d<u32>;

// Where texel `index` of a texture `width` across is.
fn texel_of(index: u32, width: u32) -> vec2<u32> {
    return vec2<u32>(index % width, index / width);
}

// The bricks there is room for.
fn brick_room() -> u32 {
    return arrayLength(&labels) / LABEL_WORDS;
}

fn bricks() -> u32 {
    return min(counter.count, brick_room());
}

fn cell_part(cell: vec3<u32>) -> u32 {
    return 1u + brick_room() * PARTS + cell_index_of(cell, cells_of(grid.resolution));
}

// Whether `cell`, which has no brick, is inside: all of it is on one side.
fn is_inside(cell: vec3<u32>) -> bool {
    return field_coarse[corner_index_of(cell, cells_of(grid.resolution))] < 0.0;
}

// Whether `cell` has no brick and is inside.
fn is_whole(cell: vec3<u32>) -> bool {
    return field_table[cell_index_of(cell, cells_of(grid.resolution))] == EMPTY && is_inside(cell);
}

// Which voxels of row `row` of a brick are inside, a bit each.
fn inside_row(slot: u32, row: u32) -> u32 {
    let word = labels[slot * LABEL_WORDS + INSIDE_WORDS + row / 4u];
    return (word >> (8u * (row % 4u))) & 0xffu;
}

// The first run of voxels in `row`, which has one.
fn first_run(row: u32) -> u32 {
    return row & ~(row + (row & (~row + 1u)));
}

// The part that is number `name` of brick `slot`.
fn part_of(slot: u32, name: u32) -> u32 {
    let others = labels[slot * LABEL_WORDS + PARTS_FROM];
    return select(others + name - 1u, 1u + slot, name == 0u);
}

// The part of run `run` of row `row` of a brick.
fn run_part(slot: u32, row: u32, run: u32) -> u32 {
    return part_of(slot, (labels[slot * LABEL_WORDS + row] >> (8u * run)) & 0xffu);
}

// The part of voxel `x` of row `row` of a brick, which is inside.
fn part_at(slot: u32, row: u32, x: u32) -> u32 {
    let inside = inside_row(slot, row);
    let starts = inside & ~(inside << 1u);
    return run_part(slot, row, countOneBits(starts & ((2u << x) - 1u)) - 1u);
}

// A brick's runs of voxels, `RUNS` a row: the voxels of each, a bit each, and the run each
// points at, itself or an earlier one it touches, by way of others.
var<private> runs: array<u32, 256>;
var<private> run_parents: array<u32, 256>;

fn first_run_of(run: u32) -> u32 {
    var at = run;
    while (run_parents[at] != at) {
        run_parents[at] = run_parents[run_parents[at]];
        at = run_parents[at];
    }
    return at;
}

// Joins `run` to those of `row` it touches.
fn join_runs(run: u32, row: u32) {
    for (var other = row * RUNS; other < (row + 1u) * RUNS; other++) {
        if ((runs[run] & runs[other]) != 0u) {
            let a = first_run_of(run);
            let b = first_run_of(other);
            run_parents[max(a, b)] = min(a, b);
        }
    }
}

// Finds the parts of each brick: runs of voxels that touch, by way of others.
@compute @workgroup_size(64)
fn label(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = first_brick + id.x;
    if (slot >= bricks()) {
        return;
    }
    let cell = cell_at(brick_cells[slot], cells_of(grid.resolution));
    let origin = atlas_origin(slot, textureDimensions(field_pool).xy / SIDE);
    let size = min(vec3<u32>(BRICK), grid.resolution - cell * BRICK);
    let start = slot * LABEL_WORDS;
    var inside: array<u32, 16>;
    for (var row = 0u; row < ROWS; row++) {
        let y = row % 8u;
        let z = row / 8u;
        var bits = 0u;
        if (y < size.y && z < size.z) {
            for (var x = 0u; x < size.x; x++) {
                let value = textureLoad(field_pool, origin + vec3<u32>(x, y, z), 0).x;
                bits |= select(0u, 1u << x, value < 0.0);
            }
        }
        inside[row / 4u] |= bits << (8u * (row % 4u));
        for (var i = 0u; i < RUNS; i++) {
            let run = row * RUNS + i;
            runs[run] = 0u;
            run_parents[run] = run;
            if (bits != 0u) {
                runs[run] = first_run(bits);
                bits &= ~runs[run];
                if (y > 0u) { join_runs(run, row - 1u); }
                if (z > 0u) { join_runs(run, row - 8u); }
            }
        }
    }
    for (var word = 0u; word < 16u; word++) {
        labels[start + INSIDE_WORDS + word] = inside[word];
    }
    // Numbers the parts by their first runs, which come before their others.
    var names: array<u32, 256>;
    var held: array<u32, 256>;
    var count = 0u;
    for (var row = 0u; row < ROWS; row++) {
        var word = 0u;
        for (var i = 0u; i < RUNS; i++) {
            let run = row * RUNS + i;
            if (runs[run] == 0u) { break; }
            let first = first_run_of(run);
            if (first == run) {
                names[run] = count;
                count++;
            }
            let name = names[first];
            held[name] += countOneBits(runs[run]);
            word |= name << (8u * i);
        }
        labels[start + row] = word;
    }
    let room = brick_room() * (PARTS - 1u);
    let others = max(count, 1u) - 1u;
    var given = 0u;
    if (others > 0u) {
        given = atomicAdd(&parents[0], others);
    }
    labels[start + PARTS_FROM] = 1u + brick_room() + given;
    if (given + others > room) {
        // So much dust that all bricks' parts are too many: this one's are taken as one, so
        // nothing larger that passes through it is cut.
        for (var row = 0u; row < ROWS; row++) {
            labels[start + row] = 0u;
        }
        for (var name = 1u; name < count; name++) {
            held[0] += held[name];
        }
        count = 1u;
    }
    for (var name = 0u; name < count; name++) {
        let own = part_of(slot, name);
        atomicStore(&parents[own], own);
        atomicStore(&sizes[own], held[name]);
    }
}

@compute @workgroup_size(4, 4, 4)
fn cells(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n)) {
        return;
    }
    let own = cell_part(cell);
    let size = min(vec3<u32>(BRICK), grid.resolution - cell * BRICK);
    atomicStore(&parents[own], own);
    atomicStore(&sizes[own], select(0u, size.x * size.y * size.z, is_whole(cell)));
}

// The first part of the piece `part` is in, as far as is known.
fn first_of(part: u32) -> u32 {
    var at = part;
    var next = atomicLoad(&parents[at]);
    while (next != at) {
        // Halves the way for the next to ask: only ever to an earlier part.
        let after = atomicLoad(&parents[next]);
        atomicMin(&parents[at], after);
        at = after;
        next = atomicLoad(&parents[at]);
    }
    return at;
}

// Joins the pieces of two parts, whatever others do to them meanwhile.
fn join(one: u32, other: u32) {
    var a = one;
    var b = other;
    loop {
        a = first_of(a);
        b = first_of(b);
        if (a == b) {
            return;
        }
        let later = max(a, b);
        let earlier = min(a, b);
        let was = atomicMin(&parents[later], earlier);
        if (was == later) {
            return;
        }
        // Another pointed it elsewhere first: that must be joined too.
        a = was;
        b = earlier;
    }
}

@compute @workgroup_size(64)
fn link(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = first_brick + id.x;
    if (slot >= bricks()) {
        return;
    }
    let n = cells_of(grid.resolution);
    let cell = cell_at(brick_cells[slot], n);
    for (var index = 0u; index < 6u; index++) {
        let next = neighbour(cell, index, n - 1u);
        if (all(next == cell)) {
            continue;
        }
        let axis = index / 2u;
        let side = index % 2u;
        let beside = field_table[cell_index_of(next, n)];
        // Two bricks are joined by the first of them.
        if (select(side == 0u, !is_inside(next), beside == EMPTY)) {
            continue;
        }
        var last = vec2<u32>(0u);
        // The rows of the face: all of the brick's, a voxel in each, for one across x.
        for (var i = 0u; i < select(8u, ROWS, axis == 0u); i++) {
            var row = i;
            var row_beside = i;
            if (axis == 1u) {
                row = side * 7u + i * 8u;
                row_beside = i * 8u;
            } else if (axis == 2u) {
                row = side * 56u + i;
            }
            var touching = inside_row(slot, row);
            if (axis == 0u) {
                touching &= 1u << (side * 7u);
            }
            if (beside != EMPTY) {
                touching &= inside_row(beside, row_beside) << select(0u, 7u, axis == 0u);
            }
            // Those of a run here that touch a run there are of one part on each side.
            while (touching != 0u) {
                let run = first_run(touching);
                touching &= ~run;
                let x = firstTrailingBit(run);
                let here = part_at(slot, row, x);
                var there = cell_part(next);
                if (beside != EMPTY) {
                    there = part_at(beside, row_beside, select(x, 0u, axis == 0u));
                }
                let pair = vec2<u32>(here, there);
                if (any(pair != last)) {
                    join(here, there);
                    last = pair;
                }
            }
        }
    }
}

@compute @workgroup_size(4, 4, 4)
fn link_cells(@builtin(global_invocation_id) cell: vec3<u32>) {
    let n = cells_of(grid.resolution);
    if (any(cell >= n) || !is_whole(cell)) {
        return;
    }
    for (var axis = 0u; axis < 3u; axis++) {
        var next = cell;
        next[axis] += 1u;
        if (next[axis] < n[axis] && is_whole(next)) {
            join(cell_part(cell), cell_part(next));
        }
    }
}

// The part an invocation of a pass over all of them is for.
fn part_index(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.x + id.y * groups.x * 64u;
}

@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let own = part_index(id, groups);
    if (own >= arrayLength(&parents)) {
        return;
    }
    let held = atomicLoad(&sizes[own]);
    if (held == 0u) {
        return;
    }
    let first = first_of(own);
    if (first != own) {
        atomicAdd(&sizes[first], held);
        atomicStore(&sizes[own], 0u);
        // For `judge`: what others do meanwhile leaves it, as nothing is earlier.
        atomicStore(&parents[own], first);
    }
}

@compute @workgroup_size(64)
fn largest(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let own = part_index(id, groups);
    if (own == 0u) {
        atomicStore(&parents[0], 0u);
    } else if (own < arrayLength(&sizes)) {
        // Few hold more than the most so far, and all would wait for each other to say so.
        let held = atomicLoad(&sizes[own]);
        if (held > atomicLoad(&sizes[0])) {
            atomicMax(&sizes[0], held);
        }
    }
}

@compute @workgroup_size(64)
fn judge(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let own = part_index(id, groups);
    if (own == 0u || own >= arrayLength(&parents)) {
        return;
    }
    // A part of nothing is never asked about.
    let held = atomicLoad(&sizes[atomicLoad(&parents[own])]);
    let is_loose = f32(held) < LEAST * f32(atomicLoad(&sizes[0]));
    atomicStore(&parents[own], u32(is_loose));
    if (is_loose && held > 0u) {
        atomicStore(&parents[0], 1u);
        // As many as cover the corners.
        let each = cells_of(grid.resolution) / CORNERS_SIZE + 1u;
        for (var axis = 0u; axis < 3u; axis++) {
            atomicStore(&rounds[axis], each[axis]);
        }
    }
}

// Whether voxel `id`, inside the solid, is in a loose piece.
fn is_loose_part(id: vec3<u32>) -> bool {
    let cell = id / BRICK;
    let slot = field_table[cell_index_of(cell, cells_of(grid.resolution))];
    if (slot == EMPTY) {
        return atomicLoad(&parents[cell_part(cell)]) != 0u;
    }
    let local = id % BRICK;
    return atomicLoad(&parents[part_at(slot, local.y + local.z * 8u, local.x)]) != 0u;
}

// Which voxels of a brick and of the next cells' first layers are inside, a row along x in each,
// and which of the brick's own are loose, four rows in each.
var<private> inside_rows: array<u32, 81>;
var<private> loose_rows: array<u32, 16>;

// Marks the loose voxels of each brick, and finds the points of the surface nearest each
// corner of its cell, of what is kept and of what is loose apart: see `find` in
// `true_distances.wesl`.
@compute @workgroup_size(64)
fn find_apart(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = first_brick + id.x;
    if (slot >= bricks() || atomicLoad(&parents[0]) == 0u) {
        return;
    }
    let start = slot * LABEL_WORDS;
    let width = textureDimensions(loose_voxels).x;
    for (var word = 0u; word < LOOSE_WORDS; word++) {
        let inside = labels[start + INSIDE_WORDS + word];
        var bits = 0u;
        for (var i = 0u; i < 4u; i++) {
            let row = word * 4u + i;
            var left = (inside >> (8u * i)) & 0xffu;
            inside_rows[row % 8u + (row / 8u) * SIDE] = left;
            for (var run = 0u; left != 0u; run++) {
                let voxels = first_run(left);
                left &= ~voxels;
                let is_loose = atomicLoad(&parents[run_part(slot, row, run)]) != 0u;
                bits |= select(0u, voxels << (8u * i), is_loose);
            }
        }
        loose_rows[word] = bits;
        let texel = texel_of(slot * LOOSE_WORDS + word, width);
        textureStore(loose_voxels, texel, vec4<u32>(bits, 0u, 0u, 0u));
    }
    let cell = cell_at(brick_cells[slot], cells_of(grid.resolution));
    let origin = atlas_origin(slot, textureDimensions(field_pool).xy / SIDE);
    let last = min(vec3<u32>(BRICK), grid.resolution - 1u - cell * BRICK);
    // The next cells' first layers, as the field tells: the brick's own rows are known.
    for (var z = 0u; z <= last.z; z++) {
        for (var y = 0u; y <= last.y; y++) {
            let is_own = y < BRICK && z < BRICK;
            var row = select(0u, inside_rows[y + z * SIDE], is_own);
            for (var x = select(0u, BRICK, is_own); x <= last.x; x++) {
                let value = textureLoad(field_pool, origin + vec3<u32>(x, y, z), 0).x;
                row |= select(0u, 1u << x, value < 0.0);
            }
            inside_rows[y + z * SIDE] = row;
        }
    }
    // Of what is kept, then of what is loose.
    var nearest: array<f32, 16>;
    var points: array<u32, 16>;
    for (var i = 0u; i < 16u; i++) {
        nearest[i] = NOWHERE;
        points[i] = EMPTY;
    }
    for (var z = 0u; z <= last.z; z++) {
        for (var y = 0u; y <= last.y; y++) {
            let row = inside_rows[y + z * SIDE];
            for (var axis = 0u; axis < 3u; axis++) {
                // The voxels the next along `axis` is on the other side from.
                var changes = 0u;
                if (axis == 0u) {
                    changes = (row ^ (row >> 1u)) & ((1u << last.x) - 1u);
                } else if (axis == 1u && y < last.y) {
                    changes = row ^ inside_rows[y + 1u + z * SIDE];
                } else if (axis == 2u && z < last.z) {
                    changes = row ^ inside_rows[y + (z + 1u) * SIDE];
                }
                while (changes != 0u) {
                    let voxel = vec3<u32>(firstTrailingBit(changes), y, z);
                    changes &= changes - 1u;
                    var next = voxel;
                    next[axis] += 1u;
                    let value = textureLoad(field_pool, origin + voxel, 0).x;
                    let beyond = textureLoad(field_pool, origin + next, 0).x;
                    let inside = select(next, voxel, value < 0.0);
                    var is_loose = false;
                    if (all(inside < vec3<u32>(BRICK))) {
                        let four = loose_rows[inside.y / 4u + inside.z * 2u];
                        is_loose = ((four >> (8u * (inside.y % 4u) + inside.x)) & 1u) != 0u;
                    } else {
                        is_loose = is_loose_part(cell * BRICK + inside);
                    }
                    let first = select(0u, 8u, is_loose);
                    var point = vec3<f32>(voxel);
                    point[axis] += value / (value - beyond);
                    let packed = pack(point);
                    for (var corner = 0u; corner < 8u; corner++) {
                        let away = distance(point, vec3<f32>(corner_step(corner) * BRICK));
                        if (away < nearest[first + corner]) {
                            nearest[first + corner] = away;
                            points[first + corner] = packed;
                        }
                    }
                }
            }
        }
    }
    for (var corner = 0u; corner < 8u; corner++) {
        kept_found[slot * 8u + corner] = points[corner];
        loose_found[slot * 8u + corner] = points[8u + corner];
    }
}

// Tells the passes writing the output what each corner knows of what is loose, and whether the
// cell it is the first of is.
@compute @workgroup_size(4, 4, 4)
fn tell_corners(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let n = cells_of(grid.resolution);
    let index = corner_index_of(corner, n);
    let point = loose_points[index];
    var is_loose = false;
    if (all(corner < n) && is_whole(corner)) {
        is_loose = atomicLoad(&parents[cell_part(corner)]) != 0u;
    }
    let local = (point.local & ~CELL_IS_LOOSE) | select(0u, CELL_IS_LOOSE, is_loose);
    let width = textureDimensions(loose_corners).x;
    let cell = texel_of(2u * index, width);
    textureStore(loose_corners, cell, vec4<u32>(point.cell + 1u, 0u, 0u, 0u));
    textureStore(loose_corners, texel_of(2u * index + 1u, width), vec4<u32>(local, 0u, 0u, 0u));
}

// Texel `index` of `known_corners`.
fn corner_texel(index: u32) -> u32 {
    return textureLoad(known_corners, texel_of(index, textureDimensions(known_corners).x), 0).x;
}

// Which voxels are in a loose piece of the row along x that `id` is in, in its cell: a bit each.
fn loose_row(id: vec3<u32>) -> u32 {
    let cell = id / BRICK;
    let n = cells_of(grid.resolution);
    let slot = field_table[cell_index_of(cell, n)];
    if (slot == EMPTY) {
        let local = corner_texel(2u * corner_index_of(cell, n) + 1u);
        return select(0u, 0xffu, (local & CELL_IS_LOOSE) != 0u);
    }
    let row = id.y % 8u + (id.z % 8u) * 8u;
    let texel = texel_of(slot * LOOSE_WORDS + row / 4u, textureDimensions(known_voxels).x);
    return (textureLoad(known_voxels, texel, 0).x >> (8u * (row % 4u))) & 0xffu;
}

// Whether voxel `id` is in a loose piece.
fn is_loose(id: vec3<u32>) -> bool {
    return ((loose_row(id) >> (id.x % 8u)) & 1u) != 0u;
}

// Whether any voxel the field is told from within half a voxel of `at` is in a loose piece.
fn is_loose_about(at: vec3<f32>) -> bool {
    let last = grid.resolution - 1u;
    let low = vec3<u32>(clamp(at - 0.5, vec3<f32>(0.0), vec3<f32>(last)));
    let first = min(low, max(last, vec3<u32>(2u)) - 2u);
    let from_x = first.x % 8u;
    for (var i = 0u; i < 9u; i++) {
        let id = min(first + vec3<u32>(0u, i % 3u, i / 3u), last);
        var row = loose_row(id) >> from_x;
        if (from_x > 5u && id.x + 2u <= last.x) {
            row |= loose_row(id + vec3<u32>(2u, 0u, 0u)) << (8u - from_x);
        }
        if ((row & 7u) != 0u) {
            return true;
        }
    }
    return false;
}

// The point `corner` of `cell` knows of, of what is loose or of what is kept.
fn known_at(of_loose: bool, cell: vec3<u32>, corner: u32) -> SurfacePoint {
    let index = corner_index_of(cell + corner_step(corner), cells_of(grid.resolution));
    if (of_loose) {
        return SurfacePoint(corner_texel(2u * index) - 1u, corner_texel(2u * index + 1u));
    }
    return known[index];
}

// How far the nearest of the points `cell`'s corners know of is from `voxel`, or NOWHERE.
fn nearest_known(of_loose: bool, cell: vec3<u32>, voxel: vec3<f32>) -> f32 {
    var nearest = NOWHERE;
    for (var corner = 0u; corner < 8u; corner++) {
        let point = known_at(of_loose, cell, corner);
        if (point.cell != EMPTY) {
            nearest = min(nearest, distance(voxel, place(point)));
        }
    }
    return nearest;
}

// Whether a loose piece may be about as near as what is kept is, anywhere in the brick of
// `cell`: judged from its middle, which none of its voxels is 8 voxels from.
fn may_be_near_loose(cell: vec3<u32>) -> bool {
    let middle = vec3<f32>(cell * BRICK) + 0.5 * f32(BRICK);
    let loose = nearest_known(true, cell, middle);
    return loose < NOWHERE && loose <= nearest_known(false, cell, middle) + DOUBT + 16.0;
}

// Whether what is kept is on one side of its surface at one of the four samples about `at` that
// a slide goes by, and on the other at another: the field with the loose voxels turned outside.
// Asked only where the field itself passes there.
fn passes_kept(at: vec3<f32>) -> bool {
    if (!is_loose_about(at)) {
        return true;
    }
    var low = NOWHERE;
    var high = -NOWHERE;
    let most = vec3<f32>(grid.resolution - 1u);
    for (var i = 0u; i < 4u; i++) {
        let sample = clamp(at + TETRAHEDRON[i], vec3<f32>(0.0), most);
        let first = min(vec3<u32>(sample), max(grid.resolution, vec3<u32>(2u)) - 2u);
        let part = sample - vec3<f32>(first);
        var value = 0.0;
        for (var corner = 0u; corner < 8u; corner++) {
            let step = corner_step(corner);
            let id = min(first + step, grid.resolution - 1u);
            let weights = select(1.0 - part, part, step == vec3<u32>(1u));
            var held = field_at(id);
            if (held < 0.0 && is_loose(id)) {
                held = -held;
            }
            value += weights.x * weights.y * weights.z * held;
        }
        low = min(low, value);
        high = max(high, value);
        if (low < 0.0 && high > 0.0) {
            return true;
        }
    }
    return false;
}

// As `slide` does in `true_distances.wesl`, from `start` on the kept surface, but a place where
// a loose piece's surface is all there is to pass does not count. A move ending off the kept
// surface may have been drawn to one, so it goes half as far instead.
fn slide_on_kept(voxel: vec3<f32>, start: vec3<f32>, least: f32) -> f32 {
    var best = least;
    var at = start;
    var last = start;
    for (var i = 0u; i < KEPT_MOVES; i++) {
        let slide = slide_on(voxel, at);
        var next = slide.at;
        if (slide.passes && passes_kept(at)) {
            best = min(best, slide.away);
            last = at;
        } else {
            next = mix(last, at, 0.5);
        }
        if (distance(next, at) < LEAST_MOVE) {
            break;
        }
        at = next;
    }
    return best;
}

// The field at voxel `id`, in `cell`, without the loose pieces, where it is `d` with them.
fn without_loose(id: vec3<u32>, cell: vec3<u32>, d: f32) -> f32 {
    let taken = d < 0.0 && is_loose(id);
    if (d < 0.0 && !taken) {
        return d;
    }
    let voxel = vec3<f32>(id);
    let loose = nearest_known(true, cell, voxel);
    if (!taken && (loose >= NOWHERE || loose > nearest_known(false, cell, voxel) + DOUBT)) {
        return d;
    }
    var starts = starts_about(voxel, cell);
    var least = starts.away[0];
    for (var i = 0u; i < STARTS; i++) {
        if (starts.away[i] < NOWHERE) {
            least = slide_on_kept(voxel, starts.at[i], least);
        }
    }
    // Never nearer than the field had it: that was to the nearest of all the pieces.
    return max(d, least * grid.voxel_size);
}

@compute @workgroup_size(4, 4, 4)
fn corners(@builtin(global_invocation_id) corner: vec3<u32>) {
    if (!is_corner(corner)) {
        return;
    }
    let id = corner_voxel(corner);
    let d = field_at(id) * grid.voxel_size;
    let cell = min(corner, cells_of(grid.resolution) - 1u);
    write_corner(corner, without_loose(id, cell, d), d);
}

@compute @workgroup_size(9, 9, 1)
fn write_bricks(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let slot = brick_slot(group);
    if (!is_brick(slot)) {
        return;
    }
    let may_change = may_be_near_loose(brick_voxel(slot, vec3<u32>(0u)) / BRICK);
    for (var z = 0u; z < SIDE; z++) {
        let texel = vec3<u32>(local.xy, z);
        let id = brick_voxel(slot, texel);
        let cell = min(id / BRICK, cells_of(grid.resolution) - 1u);
        let d = field_at(id) * grid.voxel_size;
        var value = d;
        if (may_change) {
            value = without_loose(id, cell, d);
        }
        write_brick(slot, texel, value, d);
    }
}
