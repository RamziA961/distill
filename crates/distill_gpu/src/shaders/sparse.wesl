// How a field is stored on the GPU, and the functions that read it.
//
// A field gives the distance from every voxel of a grid to the nearest surface. Storing them all
// would take too much memory: a grid of 512 voxels a side has 134 million. But the exact values
// only matter near the surface. The grid is therefore cut into cells of 8 voxels a side, and the
// field is stored in three parts:
//
// - The **coarse grid** has the value at every corner of the cells. Far from the surface, the
//   values in between are worked out from those corners.
// - The **pool** has the bricks. A brick holds the value of every voxel of one cell, and only
//   cells near the surface have one. It also holds the first layer of voxels of the next cells,
//   which makes it 9 values a side. The GPU can then blend between neighbouring voxels without
//   looking in another brick.
// - The **table** has one entry for each cell: the place of its brick in the pool, or `EMPTY`.
//
// To read the field at a point, look up the point's cell in the table. If the cell has a brick,
// read the value from it. If not, blend the values at the cell's eight corners. `field_at` and
// `field_sample` do this. `value_in` is a faster and less exact way, for drawing. The values are in voxels, so multiply by the size of a voxel to get
// model units.
//
// `field_at` and `field_sample` read the field that `sparse_field.wesl` binds, and a shader that
// imports them gets those bindings too. Most other functions take the grid's resolution as a
// parameter instead. `distill_core::SparseField` stores a field in the same way on the CPU.

import package::sparse_field::{field_coarse, field_pool, field_sampler, field_table, grid};

// Must match distill_core::BRICK.
const BRICK: u32 = 8u;
// The number of values a brick holds along each side: the cell's own, and the first layer of the
// next cell.
const SIDE: u32 = 9u;
// Marks a cell with no brick.
const EMPTY: u32 = 0xffffffffu;

// How close to the surface a voxel must be, in voxels, to be held in a brick, unless the field's
// band is wider. Must match BAND_VOXELS in distill_core's sparse module.
const BAND_VOXELS: f32 = 3.0;

// How far from the surface a field holds its values in bricks, in voxels, both inside and
// outside. A step may read its input further in or out than a normal does, and the input then
// holds that much more. Mirrors distill_gpu's `Band`.
struct Band {
    inside: f32,
    outside: f32,
}

// Whether the field may come within `band` somewhere within `margin` voxels of a point where it
// is `value`, in voxels. This assumes that the field changes by at most 1 for each voxel.
fn may_reach(value: f32, band: Band, margin: f32) -> bool {
    return select(-value <= band.inside + margin, value <= band.outside + margin, value >= 0.0);
}

// The number of boxes along each axis that `corners_prove_far` splits a window into.
const SPLIT: u32 = 3u;

// Whether the corners of a cell prove that the field stays outside `band` at every voxel from
// `low` to `high`. `values` are the field at the corners, which are at the voxels `at`. This
// assumes that the field changes by at most 1 for each voxel.
//
// The window is split into SPLIT³ boxes, and for each box a single corner must prove that the
// whole box is far enough away. The farthest point of a box is much closer to some corner than
// the farthest point of the whole window is to any one corner, so this proves more than one
// corner could for the whole window.
fn corners_prove_far(
    values: array<f32, 8>,
    at: array<vec3<i32>, 8>,
    low: vec3<i32>,
    high: vec3<i32>,
    band: Band,
) -> bool {
    let size = vec3<f32>(high - low) / f32(SPLIT);
    for (var box = 0u; box < SPLIT * SPLIT * SPLIT; box++) {
        let i = vec3<u32>(box % SPLIT, (box / SPLIT) % SPLIT, box / (SPLIT * SPLIT));
        let box_low = vec3<f32>(low) + size * vec3<f32>(i);
        let box_high = box_low + size;
        var proved = false;
        for (var corner = 0u; corner < 8u; corner++) {
            let point = vec3<f32>(at[corner]);
            let farthest = length(max(abs(box_low - point), abs(box_high - point)));
            proved = proved || !may_reach(values[corner], band, farthest);
        }
        if (!proved) {
            return false;
        }
    }
    return true;
}

// What a step found while it wrote a field. The flags are stored in the field's counter: see
// distill_gpu's `FieldFlags`.
const OVERFLOWED: u32 = 1u;
const LEAKED: u32 = 4u;
const NOT_WHOLE: u32 = 8u;

// A field's counter: the number of bricks given out, which can be more than its pool holds, its
// flags, and the first brick of the latest round. Its size must match distill_gpu's
// COUNTER_BYTES.
struct Counter {
    count: atomic<u32>,
    flags: atomic<u32>,
    first: u32,
    // The first brick of the latest round that the current dispatch runs over.
    part: u32,
    // How far inside and outside its input's surface the step that wrote the field read,
    // counting only reads that mattered, in model units. They are stored as the bits of a float,
    // which sort in the same order as unsigned integers as long as they are not negative: see
    // `report_reads` in `script.wesl`.
    read_inside: atomic<u32>,
    read_outside: atomic<u32>,
    pad_2: u32,
    pad_3: u32,
}

// A `Counter` for passes that only read it, because WGSL does not allow atomics in a read-only
// binding.
struct Counted {
    count: u32,
    flags: u32,
    first: u32,
    part: u32,
    read_inside: u32,
    read_outside: u32,
    pad_2: u32,
    pad_3: u32,
}

// The cells that a step's surface leaked into, each marked 1 so that it is given a brick, and
// the number of leaks in the latest round. Cleared at the start of each step. The size before
// the marks must match distill_gpu's MARKS_HEADER_BYTES.
struct Marks {
    leaks: atomic<u32>,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    cells: array<atomic<u32>>,
}

// The number of cells along each axis of a grid of `resolution` voxels.
fn cells_of(resolution: vec3<u32>) -> vec3<u32> {
    return (resolution + BRICK - 1u) / BRICK;
}

// The index of `cell` in a table of `cells`, with x changing fastest.
fn cell_index_of(cell: vec3<u32>, cells: vec3<u32>) -> u32 {
    return cell.x + cell.y * cells.x + cell.z * cells.x * cells.y;
}

// The cell at `index` of a table of `cells`.
fn cell_at(index: u32, cells: vec3<u32>) -> vec3<u32> {
    return vec3<u32>(index % cells.x, (index / cells.x) % cells.y, index / (cells.x * cells.y));
}

// The index of `corner` in a coarse grid of `cells`, which has one more corner than cells along
// each axis.
fn corner_index_of(corner: vec3<u32>, cells: vec3<u32>) -> u32 {
    let n = cells + 1u;
    return corner.x + corner.y * n.x + corner.z * n.x * n.y;
}

// The voxel at a corner of the cells, where `corner` counts cells from the grid's first corner.
// At the grid's far faces, where a cell may be partial, it is the last voxel along that axis.
fn corner_voxel_of(corner: vec3<u32>, resolution: vec3<u32>) -> vec3<u32> {
    return min(corner * BRICK, resolution - 1u);
}

// The first texel of the brick in `slot`, for a pool with `atlas` bricks along x and y.
fn atlas_origin(slot: u32, atlas: vec2<u32>) -> vec3<u32> {
    return vec3<u32>(slot % atlas.x, (slot / atlas.x) % atlas.y, slot / (atlas.x * atlas.y))
        * SIDE;
}

// The value at `local` in `cell`'s brick, in voxels. `found` is set to whether the cell has a
// brick.
fn field_in_brick(cell: vec3<u32>, local: vec3<u32>, found: ptr<function, bool>) -> f32 {
    let slot = field_table[cell_index_of(cell, cells_of(grid.resolution))];
    *found = slot != EMPTY;
    if (!*found) {
        return 0.0;
    }
    let atlas = textureDimensions(field_pool).xy / SIDE;
    return textureLoad(field_pool, atlas_origin(slot, atlas) + local, 0).x;
}

// The value at `local` in the brick in `slot`. `local` is in voxels from the start of the brick,
// and can lie between voxels. The value is exact at a voxel and linearly interpolated between
// them, using only this brick's voxels.
fn brick_value(slot: u32, local: vec3<f32>) -> f32 {
    let size = textureDimensions(field_pool);
    let origin = atlas_origin(slot, size.xy / SIDE);
    if (all(fract(local) == vec3<f32>(0.0))) {
        return textureLoad(field_pool, origin + vec3<u32>(local), 0).x;
    }
    return pool_value(vec3<f32>(origin) + local + 0.5);
}

// The value at `texel` in the pool, interpolated by the sampler.
fn pool_value(texel: vec3<f32>) -> f32 {
    let size = vec3<f32>(textureDimensions(field_pool));
    return textureSampleLevel(field_pool, field_sampler, texel / size, 0.0).x;
}

// The field at `at` in `cell`, interpolated from the values at the cell's corners. `at` is in voxels
// from the centre of the first voxel.
fn corners_value(at: vec3<f32>, cell: vec3<u32>) -> f32 {
    let n = cells_of(grid.resolution);
    let low = corner_voxel_of(cell, grid.resolution);
    let high = corner_voxel_of(cell + 1u, grid.resolution);
    let span = vec3<f32>(max(high - low, vec3<u32>(1u)));
    let t = clamp((at - vec3<f32>(low)) / span, vec3<f32>(0.0), vec3<f32>(1.0));
    var value = 0.0;
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let weight = select(1.0 - t, t, step == vec3<u32>(1u));
        value += weight.x * weight.y * weight.z * field_coarse[corner_index_of(cell + step, n)];
    }
    return value;
}

// The field at `at` in `cell`, a cell with no brick. `at` is in voxels from the centre of the first
// voxel.
//
// The value from the cell's corners is limited by any neighbour's brick, which holds exact values on
// the face that it shares with this cell. The field changes no faster than a distance does, so the
// value here differs from the one straight across on that face by at most the distance to the face.
// At a voxel, this mirrors SparseField::far.
fn field_far(at: vec3<f32>, cell: vec3<u32>) -> f32 {
    let n = cells_of(grid.resolution);
    let value = corners_value(at, cell);
    let last = grid.resolution - 1u;
    var least = -3.4e38;
    var most = 3.4e38;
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
            let plane = (cell[axis] + side) * BRICK;
            if (plane > last[axis]) {
                continue;
            }
            let slot = field_table[cell_index_of(next, n)];
            if (slot == EMPTY) {
                continue;
            }
            var face = at;
            face[axis] = f32(plane);
            let held = brick_value(slot, face - vec3<f32>(next * BRICK));
            let across = abs(face[axis] - at[axis]);
            least = max(least, held - across);
            most = min(most, held + across);
        }
    }
    return clamp(value, min(least, most), most);
}

// The field at voxel `id`, in voxels. It comes from a brick if one holds the voxel, and
// otherwise from the coarse grid. The brick may be that of the voxel's own cell or, for a voxel
// on the cell's low faces, that of a cell before it, which holds the voxel too. Mirrors
// SparseField::at.
fn field_at(id: vec3<u32>) -> f32 {
    var held = true;
    return field_held_at(id, &held);
}

// The field at voxel `id`, like `field_at`. If no brick holds the voxel, so that the value is
// interpolated from the coarse grid, this sets `held` to false. It never sets it to true, so
// after several reads `held` says whether bricks held all of them.
fn field_held_at(id: vec3<u32>, held: ptr<function, bool>) -> f32 {
    let cell = id / BRICK;
    let local = id % BRICK;
    let back = (local == vec3<u32>(0u)) & (cell > vec3<u32>(0u));
    for (var corner = 0u; corner < 8u; corner++) {
        let step = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        if (any((step == vec3<u32>(1u)) & !back)) {
            continue;
        }
        var found = false;
        let value = field_in_brick(cell - step, local + step * BRICK, &found);
        if (found) {
            return value;
        }
    }
    *held = false;
    return field_far(vec3<f32>(id), cell);
}

// The cell whose brick or corners `field_sample` reads for the point `at`, which is in voxels
// from the centre of the first voxel, in a grid of `resolution`.
//
// Sampling reads the voxels on both sides of the point, so this is the cell of the first of
// those two. It is at most the last voxel but one, so that both exist. Cell k is therefore used
// from voxel 8k up to 8k + 8. The first cell also covers everything before it, and the cell from
// `last_sample_cell` everything after it.
fn sample_cell(at: vec3<f32>, resolution: vec3<u32>) -> vec3<u32> {
    let clamped = clamp(at, vec3<f32>(0.0), vec3<f32>(resolution - 1u));
    let low = min(vec3<u32>(floor(clamped)), max(resolution, vec3<u32>(2u)) - 2u);
    return low / BRICK;
}

// The last cell that `sample_cell` can return along each axis of a grid of `resolution`. If the
// grid has 8k + 1 voxels, its last cell is a single layer, which the cell before it also holds.
// The result is then the cell before.
fn last_sample_cell(resolution: vec3<u32>) -> vec3<u32> {
    return (max(resolution, vec3<u32>(2u)) - 2u) / BRICK;
}

// A cell, and where its values are. A shader that reads several points in the same cell only has to
// find it once.
struct Cell {
    index: vec3<u32>,
    // The place of its brick in the pool, or EMPTY.
    slot: u32,
    // What to add to a point in the cell, in voxels, to get its texel in the pool. Only used if there
    // is a brick.
    to_pool: vec3<f32>,
}

// The cell that `field_sample` reads at `at`.
fn cell_around(at: vec3<f32>) -> Cell {
    let index = sample_cell(at, grid.resolution);
    let slot = field_table[cell_index_of(index, cells_of(grid.resolution))];
    // Finding the place of a brick takes slow divisions, and most cells have none.
    if (slot == EMPTY) {
        return Cell(index, slot, vec3<f32>(0.0));
    }
    let atlas = textureDimensions(field_pool).xy / SIDE;
    let to_pool = vec3<f32>(atlas_origin(slot, atlas)) + 0.5 - vec3<f32>(index * BRICK);
    return Cell(index, slot, to_pool);
}

// The field at `at`, a point in `cell`. This is a faster `field_sample`, for drawing, which reads the
// field many times for every pixel. It is less exact in two ways. The sampler rounds the value a
// little, even at a voxel. And in a cell with no brick, only the values at the cell's corners are
// used, and not the bricks next to it. Some GPUs draw much more slowly if the code for that is in the
// shader, even when it does not run.
fn value_in(cell: Cell, at: vec3<f32>) -> f32 {
    let clamped = clamp(at, vec3<f32>(0.0), vec3<f32>(grid.resolution - 1u));
    if (cell.slot == EMPTY) {
        return corners_value(clamped, cell.index);
    }
    return pool_value(clamped + cell.to_pool);
}

// The field at `at`, in voxels. `at` is in voxels from the centre of the first voxel, and is
// clamped to the grid. The value is linearly interpolated between voxels, as the sampler of a
// dense texture would do. All the voxels around the point lie in a single brick, because bricks
// also hold the first layer of the next cells. If the cell has no brick, its corners are used.
fn field_sample(at: vec3<f32>) -> f32 {
    let clamped = clamp(at, vec3<f32>(0.0), vec3<f32>(grid.resolution - 1u));
    let cell = cell_around(clamped);
    if (cell.slot == EMPTY) {
        return field_far(clamped, cell.index);
    }
    return brick_value(cell.slot, clamped - vec3<f32>(cell.index * BRICK));
}

// The field at the point `p`, both in model units. It is interpolated as `field_held_between` does.
fn field_held_near(p: vec3<f32>, held: ptr<function, bool>) -> f32 {
    return field_held_between((p - grid.min) / grid.voxel_size - 0.5, held) * grid.voxel_size;
}

// The field at `at`, like `field_sample`, but interpolated here instead of by a sampler, whose
// weights are less precise. If no brick holds the voxels around the point, this sets `held` to
// false.
fn field_held_between(at: vec3<f32>, held: ptr<function, bool>) -> f32 {
    let resolution = grid.resolution;
    let clamped = clamp(at, vec3<f32>(0.0), vec3<f32>(resolution - 1u));
    let cell = sample_cell(clamped, resolution);
    let slot = field_table[cell_index_of(cell, cells_of(resolution))];
    if (slot == EMPTY) {
        *held = false;
        return field_far(clamped, cell);
    }
    let low = min(vec3<u32>(clamped), max(resolution, vec3<u32>(2u)) - 2u);
    let f = clamped - vec3<f32>(low);
    let size = textureDimensions(field_pool).xy / SIDE;
    let first = atlas_origin(slot, size) + low - cell * BRICK;
    var x: array<f32, 4>;
    for (var i = 0u; i < 4u; i++) {
        let texel = first + vec3<u32>(0u, i & 1u, i >> 1u);
        let near = textureLoad(field_pool, texel, 0).x;
        x[i] = mix(near, textureLoad(field_pool, texel + vec3<u32>(1u, 0u, 0u), 0).x, f.x);
    }
    return mix(mix(x[0], x[1], f.y), mix(x[2], x[3], f.y), f.z);
}
