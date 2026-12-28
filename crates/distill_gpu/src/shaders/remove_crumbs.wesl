// Finds the separate pieces of a solid, and removes the small ones. The step
// `distill_gpu::RemoveCrumbs` runs this.
//
// ## Finding the pieces
//
// Two voxels belong together if they are both inside the solid and share a face. Voxels that
// touch only at an edge or a corner do not.
//
// 1. Within each brick, connected voxels are grouped into **parts**. All bricks do this at the
//    same time, without looking at each other. A cell that is entirely inside the solid has no
//    brick, and is one part.
// 2. Parts that touch are joined into **pieces**, across bricks and cells. Every part has a
//    number, and holds a link to a part with a lower number or to itself. To join two parts,
//    follow the links of each to the end, and link the end with the higher number to the other.
//    All parts that are connected then lead to the same end, which stands for the piece. This is
//    known as union-find.
// 3. The voxels of each piece are added up. Pieces that are too small are **loose**, and the
//    others are **kept**.
//
// Many joins happen at once. This is safe because a link only ever changes to a lower number, so
// links cannot form a loop. If two joins change the same link, the one that comes second notices,
// and joins what the first one put there as well. Long, thin shapes are quick too: a coil does
// not have to be followed from one end to the other.
//
// ## Removing them without a trace
//
// It is not enough to mark the voxels of a loose piece as outside. The values around it would
// still say how far away it is. A later step that grows the model by 2 mm looks for the places
// where the field says 2 mm, and would bring the piece back.
//
// Near a loose piece, this therefore writes the distance to the kept surface. It measures that in
// the three stages that `true_distances.wesl` explains, with two differences:
//
// - It finds and spreads two sets of points, one for the kept surface and one for the loose
//   pieces. Comparing them shows where a loose piece is close enough to matter.
// - Its slides ignore loose pieces. The input still contains them, so a slide can wander off the
//   model and onto a loose piece. A place only counts if the surface is still there when the
//   loose voxels are taken to be outside. If it is not, the slide goes halfway back and tries
//   again from there.
//
// Everywhere else, the input's values are copied exactly as they were. If nothing is loose, the
// passes that spread points are skipped.
//
// ## The passes, in order
//
// 1. `label` and `cells` find the parts.
// 2. `link` and `link_cells` join parts that touch.
// 3. `gather`, `largest` and `judge` add up each piece's voxels and decide which are loose.
// 4. `find_apart` finds points on the surfaces of the loose and of the kept pieces. The passes
//    of `true_distances.wesl` spread them, so that each corner knows a nearby point of both.
// 5. `tell_corners` copies what is known about the loose pieces into a texture.
// 6. `corners` and `write_bricks` write the output.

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

// A brick has 64 rows of 8 voxels along x. A run is a stretch of neighbouring voxels in a row
// that are inside the solid. A row has at most 4, as there is a gap between two.
const ROWS: u32 = 64u;
const RUNS: u32 = 4u;

// What `labels` holds for each brick, in words:
// - 64 words, one for each row: the number of the part each run is in, 8 bits a run. A brick's
//   parts are numbered from 0.
// - 16 words: whether each voxel is inside, 1 bit a voxel.
// - 1 word: the index in `parents` of the brick's part number 1. See `part_of`.
const LABEL_WORDS: u32 = 81u;
const INSIDE_WORDS: u32 = 64u;
const PARTS_FROM: u32 = 80u;

// How many parts there is room for, on average, in each brick. Every brick has one of its own.
// The rest are shared, so a brick can have many more if others have few.
const PARTS: u32 = 16u;

// Texels that say which voxels of a brick are loose, 1 bit a voxel.
const LOOSE_WORDS: u32 = 16u;

// The output is measured again wherever a loose piece is closer than the kept surface, or up to
// this many voxels further away. The margin is needed because both distances are estimates, from
// points that the cell's corners know.
const DOUBT: f32 = 8.0;

// `slide_on_kept` stops after this many moves, or after a move shorter than this many voxels.
const KEPT_MOVES: u32 = 8u;
const LEAST_MOVE: f32 = 0.05;

@group(1) @binding(0)
var<storage, read> brick_cells: array<u32>;

@group(1) @binding(1)
var<storage, read> counter: Counted;

// The parts in each brick. See `LABEL_WORDS`.
@group(1) @binding(2)
var<storage, read_write> labels: array<u32>;

// For each part, another part of the same piece with a lower index, or the part itself if it has
// the lowest. Following these links leads to the piece's first part. `judge` then replaces each
// link with 1 if the part is loose, or 0 if it is kept.
//
// Index 0 is not a part. It counts the shared parts taken so far, and after `judge` it is 1 if
// any piece is loose. It is followed by one part for each brick, then the shared parts, then one
// part for each cell.
@group(1) @binding(3)
var<storage, read_write> parents: array<atomic<u32>>;

// How many voxels each part has. `gather` moves these to the first part of each piece, which then
// has the size of the piece. Index 0 ends up with the size of the largest.
@group(1) @binding(4)
var<storage, read_write> sizes: array<atomic<u32>>;

// For each brick, the point of the kept surface nearest each of the 8 corners of its cell, packed
// as in `true_distances.wesl`. `loose_found` is the same for the loose pieces.
@group(1) @binding(5)
var<storage, read_write> kept_found: array<u32>;

@group(1) @binding(11)
var<storage, read_write> loose_found: array<u32>;

// Which voxels of each brick are loose: `LOOSE_WORDS` texels a brick, filling the texture row by
// row. This and `loose_corners` are textures and not buffers because the passes that write the
// output are already close to the limit of 8 storage buffers.
@group(1) @binding(6)
var loose_voxels: texture_storage_2d<r32uint, write>;

struct Pass {
    // Passes over bricks are split into several dispatches. This is the first brick of this one.
    first_brick: u32,
    // A piece is loose if its volume is less than this share of the largest piece's.
    least: f32,
    pad_0: u32,
    pad_1: u32,
}

@group(1) @binding(7)
var<uniform> this_pass: Pass;

// The workgroups of each pass over the corners, for an indirect dispatch. It stays 0 if no piece
// is loose, so those passes are skipped.
@group(1) @binding(8)
var<storage, read_write> rounds: array<atomic<u32>, 3>;

// The point of a loose piece that each corner knows.
@group(1) @binding(9)
var<storage, read> loose_points: array<SurfacePoint>;

// `loose_points` as a texture, with two texels a corner:
// - The point's cell plus 1, so that 0 means the corner knows no point.
// - The point's place in the cell. The top bit is free there, and is used for something else: it
//   is `CELL_IS_LOOSE` if the cell that starts at this corner has no brick and is loose.
@group(1) @binding(10)
var loose_corners: texture_storage_2d<r32uint, write>;

const CELL_IS_LOOSE: u32 = 1u << 31u;

// `loose_corners` and `loose_voxels`, bound for the passes that write the output. The points of
// the kept surface are in `known`, from `true_distances.wesl`.
@group(2) @binding(1)
var known_corners: texture_2d<u32>;

@group(2) @binding(2)
var known_voxels: texture_2d<u32>;

// Where texel `index` is in a texture that is filled row by row.
fn texel_of(index: u32, width: u32) -> vec2<u32> {
    return vec2<u32>(index % width, index / width);
}

// How many bricks there is room for.
fn brick_room() -> u32 {
    return arrayLength(&labels) / LABEL_WORDS;
}

// How many bricks the input has.
fn bricks() -> u32 {
    return min(counter.count, brick_room());
}

// The index of the part that is all of `cell`.
fn cell_part(cell: vec3<u32>) -> u32 {
    return 1u + brick_room() * PARTS + cell_index_of(cell, cells_of(grid.resolution));
}

// Whether `cell` is inside the solid, for a cell with no brick. The surface does not pass through
// such a cell, so one corner is enough to tell.
fn is_inside(cell: vec3<u32>) -> bool {
    return field_coarse[corner_index_of(cell, cells_of(grid.resolution))] < 0.0;
}

// Whether `cell` has no brick and is inside the solid, which makes it one part.
fn is_whole(cell: vec3<u32>) -> bool {
    return field_table[cell_index_of(cell, cells_of(grid.resolution))] == EMPTY && is_inside(cell);
}

// Which voxels of a brick's row are inside, 1 bit a voxel.
fn inside_row(slot: u32, row: u32) -> u32 {
    let word = labels[slot * LABEL_WORDS + INSIDE_WORDS + row / 4u];
    return (word >> (8u * (row % 4u))) & 0xffu;
}

// The first run of set bits in `row`, which must have one.
fn first_run(row: u32) -> u32 {
    return row & ~(row + (row & (~row + 1u)));
}

// The index in `parents` of part number `name` of a brick. Number 0 is the brick's own part, and
// the others are next to each other among the shared parts.
fn part_of(slot: u32, name: u32) -> u32 {
    let others = labels[slot * LABEL_WORDS + PARTS_FROM];
    return select(others + name - 1u, 1u + slot, name == 0u);
}

// The index of the part that a run is in.
fn run_part(slot: u32, row: u32, run: u32) -> u32 {
    return part_of(slot, (labels[slot * LABEL_WORDS + row] >> (8u * run)) & 0xffu);
}

// The index of the part that voxel `x` of a row is in. The voxel must be inside.
fn part_at(slot: u32, row: u32, x: u32) -> u32 {
    let inside = inside_row(slot, row);
    let starts = inside & ~(inside << 1u);
    return run_part(slot, row, countOneBits(starts & ((2u << x) - 1u)) - 1u);
}

// The runs of the brick that `label` is at, `RUNS` for each row. `runs` has the voxels of each as
// bits. `run_parents` links runs of the same part, in the way that `parents` links parts.
var<private> runs: array<u32, 256>;
var<private> run_parents: array<u32, 256>;

// The first run of the part that `run` is in.
fn first_run_of(run: u32) -> u32 {
    var at = run;
    while (run_parents[at] != at) {
        run_parents[at] = run_parents[run_parents[at]];
        at = run_parents[at];
    }
    return at;
}

// Links `run` with the runs of `row` that it touches.
fn join_runs(run: u32, row: u32) {
    for (var other = row * RUNS; other < (row + 1u) * RUNS; other++) {
        if ((runs[run] & runs[other]) != 0u) {
            let a = first_run_of(run);
            let b = first_run_of(other);
            run_parents[max(a, b)] = min(a, b);
        }
    }
}

// Finds the parts of each brick, by linking runs that touch in neighbouring rows.
@compute @workgroup_size(64)
fn label(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = this_pass.first_brick + id.x;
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
    // Number the parts. A part's first run comes before its others, so its number is known by the
    // time they need it.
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
        // The shared parts have run out, which takes a model that is mostly dust. Treat all of
        // this brick as one part: some dust may stay, but nothing large is cut apart.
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

// Makes a part of each cell that is entirely inside the solid.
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

// The first part of the piece that `part` is in, going by the links made so far.
fn first_of(part: u32) -> u32 {
    var at = part;
    var next = atomicLoad(&parents[at]);
    while (next != at) {
        // Skip a link, so the next search from here is shorter. Links only ever change to a lower
        // index, so this is safe while other invocations follow and change them.
        let after = atomicLoad(&parents[next]);
        atomicMin(&parents[at], after);
        at = after;
        next = atomicLoad(&parents[at]);
    }
    return at;
}

// Joins the pieces that two parts are in. Safe to run for many parts at once.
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
        // Another invocation linked `later` to `was` first. Join with that piece as well.
        a = was;
        b = earlier;
    }
}

// Joins the parts of each brick to those they touch in the six cells around it.
@compute @workgroup_size(64)
fn link(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = this_pass.first_brick + id.x;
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
        // Skip a neighbour that is outside the solid. Two bricks that are neighbours need joining
        // only once, which the first of them does.
        if (select(side == 0u, !is_inside(next), beside == EMPTY)) {
            continue;
        }
        var last = vec2<u32>(0u);
        // Go over the rows that lie on this face. On a face across x, every row has one voxel.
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
            // Neighbouring voxels that are inside on both sides are in one part on each side, so
            // it is enough to join them once.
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

// Joins cells that are each one part to their neighbours that are too.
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

// The part that an invocation is for, in a pass over all the parts.
fn part_index(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.x + id.y * groups.x * 64u;
}

// Adds the voxels of each part to its piece's first part.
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
        // Link straight to the first part, as `judge` follows only one link.
        atomicStore(&parents[own], first);
    }
}

// Finds the size of the largest piece.
@compute @workgroup_size(64)
fn largest(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let own = part_index(id, groups);
    if (own == 0u) {
        atomicStore(&parents[0], 0u);
    } else if (own < arrayLength(&sizes)) {
        // Check before writing: invocations have to take turns to write, and most need not.
        let held = atomicLoad(&sizes[own]);
        if (held > atomicLoad(&sizes[0])) {
            atomicMax(&sizes[0], held);
        }
    }
}

// Decides which parts are loose, by the size of their piece.
@compute @workgroup_size(64)
fn judge(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let own = part_index(id, groups);
    if (own == 0u || own >= arrayLength(&parents)) {
        return;
    }
    // Unused parts come out as loose or kept too, but nothing refers to them.
    let held = atomicLoad(&sizes[atomicLoad(&parents[own])]);
    let is_loose = f32(held) < this_pass.least * f32(atomicLoad(&sizes[0]));
    atomicStore(&parents[own], u32(is_loose));
    if (is_loose && held > 0u) {
        atomicStore(&parents[0], 1u);
        // Enough workgroups to cover every corner, now that the passes over them are needed.
        let each = cells_of(grid.resolution) / CORNERS_SIZE + 1u;
        for (var axis = 0u; axis < 3u; axis++) {
            atomicStore(&rounds[axis], each[axis]);
        }
    }
}

// Whether voxel `id` is loose, before `find_apart` has written it down. The voxel must be inside.
fn is_loose_part(id: vec3<u32>) -> bool {
    let cell = id / BRICK;
    let slot = field_table[cell_index_of(cell, cells_of(grid.resolution))];
    if (slot == EMPTY) {
        return atomicLoad(&parents[cell_part(cell)]) != 0u;
    }
    let local = id % BRICK;
    return atomicLoad(&parents[part_at(slot, local.y + local.z * 8u, local.x)]) != 0u;
}

// These belong to the brick that `find_apart` is working on. `inside_rows` says which voxels are
// inside: 9 by 9 rows of 9 voxels, as it includes the first voxels of the next cells.
// `loose_rows` says which of the brick's own voxels are loose, with four rows in each word.
var<private> inside_rows: array<u32, 81>;
var<private> loose_rows: array<u32, 16>;

// Writes down which voxels of each brick are loose. Then finds the points of the surface nearest
// each corner of its cell, as `find` does in `true_distances.wesl`, but separately for the kept
// and the loose pieces. It compares whole rows of voxels at a time, which is much faster.
@compute @workgroup_size(64)
fn find_apart(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = this_pass.first_brick + id.x;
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
    // Add the first voxels of the next cells, which the brick stores too. The brick's own are
    // already there.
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
    // The first 8 are for the kept surface, one for each corner, and the last 8 for the loose.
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
                // The voxels for which the surface passes between them and the next voxel along
                // `axis`.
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

// Fills `loose_corners` for the passes that write the output.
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

// Which voxels are loose in the row of 8 that voxel `id` is in, 1 bit a voxel.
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

// Whether voxel `id` is loose.
fn is_loose(id: vec3<u32>) -> bool {
    return ((loose_row(id) >> (id.x % 8u)) & 1u) != 0u;
}

// Whether any of the voxels that `passes_kept` would read around `at` is loose.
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

// The point that a corner of `cell` knows, of a loose piece or of the kept surface.
fn known_at(of_loose: bool, cell: vec3<u32>, corner: u32) -> SurfacePoint {
    let index = corner_index_of(cell + corner_step(corner), cells_of(grid.resolution));
    if (of_loose) {
        return SurfacePoint(corner_texel(2u * index) - 1u, corner_texel(2u * index + 1u));
    }
    return known[index];
}

// The distance from `voxel` to the nearest point that the corners of `cell` know, or NOWHERE if
// they know none.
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

// Whether any voxel in the brick of `cell` may need measuring again. Only the middle of the
// brick is tested. Every voxel is within 8 voxels of the middle, so each of the two distances
// can differ by up to 8 from its value there, and the difference between them by up to 16.
fn may_be_near_loose(cell: vec3<u32>) -> bool {
    let middle = vec3<f32>(cell * BRICK) + 0.5 * f32(BRICK);
    let loose = nearest_known(true, cell, middle);
    return loose < NOWHERE && loose <= nearest_known(false, cell, middle) + DOUBT + 16.0;
}

// Whether the kept surface passes close to `at`. `slide_on` tells whether any surface does, from
// the signs of four samples. This takes the same samples as if the loose voxels were outside the
// solid. Call it only where `slide_on` found a surface.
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

// The distance from `voxel` to the kept surface, or `least` if that is less. It slides along the
// surface from `start` as `slide` does in `true_distances.wesl`. The input still contains the loose
// pieces, so a move can end up on one of those. Such a place does not count, and the next move
// starts halfway back to the last place on the kept surface.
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

// The value to write for voxel `id`, in `cell`. `d` is the input's value there. The result is the
// distance to the kept surface near a loose piece, and `d` everywhere else.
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
    // `d` is the distance to the nearest piece of any kind, so the kept surface cannot be nearer.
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
