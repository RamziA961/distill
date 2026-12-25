// A sparse field on the GPU, as `distill_core::SparseField` holds it on the CPU: the grid
// is cut into cells of BRICK³ voxels; a coarse grid holds the field at every cell's
// corners, and a pool of bricks holds it at every voxel of the cells near the surface,
// each SIDE³ values: its own voxels and the next cell's first layer. A table gives each
// cell its brick's slot in the pool, or EMPTY. Values are in voxels.
//
// The helpers take the grid's resolution; `field_at` and `field_sample` read the field
// `sparse_field.wesl` binds, which a shader binds by importing them.

import package::sparse_field::{field_coarse, field_pool, field_sampler, field_table, grid};

// Same as distill_core::BRICK.
const BRICK: u32 = 8u;
// Values a brick holds along each side: its own and the next cell's first layer.
const SIDE: u32 = 9u;
// A cell with no brick.
const EMPTY: u32 = 0xffffffffu;

// Same as distill_core's sparse BAND_VOXELS: how near the surface, in voxels, a voxel is
// held in a brick, unless a field's band says further.
const BAND_VOXELS: f32 = 3.0;

// How far from the surface, in voxels, a field holds its values in bricks: inside it, and
// outside it. A step's reader may read further in or out than a normal does, and the
// field holds that much more. Same as distill_gpu's `Band`.
struct Band {
    inside: f32,
    outside: f32,
}

// Whether `value`, in voxels, more than `margin` voxels within it, may come within `band`:
// a field that changes no faster than 1 a voxel.
fn may_reach(value: f32, band: Band, margin: f32) -> bool {
    return select(-value <= band.inside + margin, value <= band.outside + margin, value >= 0.0);
}

// Boxes along each axis that `corners_prove_far` splits a window into.
const SPLIT: u32 = 3u;

// Whether a cell's corners, `values` at voxels `at`, prove a field that changes no faster
// than 1 a voxel cannot come within `band` of any voxel from `low` to `high`. The window
// is split into SPLIT³ boxes, and each must be proved by one corner or another, as far from
// it as the box's farthest point: much nearer than the window's farthest from any one
// corner, which a single corner would have to prove the whole window by.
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

// What a step found as it wrote a field, in its counter: see distill_gpu's `FieldFlags`.
const OVERFLOWED: u32 = 1u;
const LEAKED: u32 = 4u;
const NOT_WHOLE: u32 = 8u;

// A field's count of bricks given out, which can pass its pool's capacity; its flags; and
// the first brick of the latest round of bricks given. Same as distill_gpu's COUNTER_BYTES.
struct Counter {
    count: atomic<u32>,
    flags: atomic<u32>,
    first: u32,
    // The first brick of that round the dispatch running now goes over.
    part: u32,
    // How far inside and outside its input's surface the step that wrote the field read
    // where it mattered, in model units, as float bits, which order as unsigned integers
    // for values of zero and more: see `report_reads` in `script.wesl`.
    read_inside: atomic<u32>,
    read_outside: atomic<u32>,
    pad_2: u32,
    pad_3: u32,
}

// A `Counter` as a pass that only reads it binds it, as atomics can only be written.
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

// The cells of a field a step's surface leaked into, marked 1 to be given bricks, and how
// many it leaked into in the latest round. Cleared as each step starts. Same as
// distill_gpu's MARKS_HEADER_BYTES.
struct Marks {
    leaks: atomic<u32>,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    cells: array<atomic<u32>>,
}

// Cells along each axis of a grid of `resolution` voxels.
fn cells_of(resolution: vec3<u32>) -> vec3<u32> {
    return (resolution + BRICK - 1u) / BRICK;
}

// Where `cell` is in a table of `cells`, x fastest.
fn cell_index_of(cell: vec3<u32>, cells: vec3<u32>) -> u32 {
    return cell.x + cell.y * cells.x + cell.z * cells.x * cells.y;
}

// The cell at `index` of a table of `cells`.
fn cell_at(index: u32, cells: vec3<u32>) -> vec3<u32> {
    return vec3<u32>(index % cells.x, (index / cells.x) % cells.y, index / (cells.x * cells.y));
}

// Where `corner` is in a coarse grid of `cells`, which has a corner more along each axis.
fn corner_index_of(corner: vec3<u32>, cells: vec3<u32>) -> u32 {
    let n = cells + 1u;
    return corner.x + corner.y * n.x + corner.z * n.x * n.y;
}

// The voxel at the corner `corner` cells from the grid's first: the corner's own, or the
// last voxel along an axis where a cell at the grid's far faces is partial.
fn corner_voxel_of(corner: vec3<u32>, resolution: vec3<u32>) -> vec3<u32> {
    return min(corner * BRICK, resolution - 1u);
}

// Where brick `slot` starts in a pool `atlas` bricks along x and y.
fn atlas_origin(slot: u32, atlas: vec2<u32>) -> vec3<u32> {
    return vec3<u32>(slot % atlas.x, (slot / atlas.x) % atlas.y, slot / (atlas.x * atlas.y))
        * SIDE;
}

// The value at `local` in `cell`'s brick, in voxels, if it has one, saying whether in
// `found`.
fn field_in_brick(cell: vec3<u32>, local: vec3<u32>, found: ptr<function, bool>) -> f32 {
    let slot = field_table[cell_index_of(cell, cells_of(grid.resolution))];
    *found = slot != EMPTY;
    if (!*found) {
        return 0.0;
    }
    let atlas = textureDimensions(field_pool).xy / SIDE;
    return textureLoad(field_pool, atlas_origin(slot, atlas) + local, 0).x;
}

// The value at `local`, in voxels from the start of the brick in `slot`, between its
// voxels: read exactly at a voxel, and linearly between, from the brick's voxels alone.
fn brick_value(slot: u32, local: vec3<f32>) -> f32 {
    let size = textureDimensions(field_pool);
    let origin = atlas_origin(slot, size.xy / SIDE);
    if (all(fract(local) == vec3<f32>(0.0))) {
        return textureLoad(field_pool, origin + vec3<u32>(local), 0).x;
    }
    let texel = vec3<f32>(origin) + local + 0.5;
    return textureSampleLevel(field_pool, field_sampler, texel / vec3<f32>(size), 0.0).x;
}

// The corners of `cell`, which has no brick, interpolated at `at`, in voxels from the first
// voxel's centre, then held by each face of the cell a neighbour's brick holds: the field
// changes no faster than a distance, so it is within the distance to the face of the
// value there, straight across. At a voxel, mirrors SparseField::far.
fn field_far(at: vec3<f32>, cell: vec3<u32>) -> f32 {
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

// The field at voxel `id`, in voxels: from a brick holding it, the cell's own or, on a
// cell's low faces, a brick of a cell before, which holds it too; otherwise the coarse
// grid. Mirrors SparseField::at.
fn field_at(id: vec3<u32>) -> f32 {
    var held = true;
    return field_held_at(id, &held);
}

// The field at voxel `id`, as `field_at` gives it, clearing `held` if no brick holds it:
// then it is the coarse grid's corners interpolated. Left set over several reads, it says
// whether bricks held them all.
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

// The cell whose brick, or corners, `field_sample` reads at `at`, in voxels from the first
// voxel's centre, within a grid of `resolution`: the cell of the first voxel of the span
// about it, one short of the last so the span fits. Cell k is read from voxel 8k up to
// 8k + 8, the first from the grid's near faces and `last_sample_cell` to its far faces.
fn sample_cell(at: vec3<f32>, resolution: vec3<u32>) -> vec3<u32> {
    let clamped = clamp(at, vec3<f32>(0.0), vec3<f32>(resolution - 1u));
    let low = min(vec3<u32>(floor(clamped)), max(resolution, vec3<u32>(2u)) - 2u);
    return low / BRICK;
}

// The last cell `sample_cell` gives along each axis of a grid of `resolution`: one short
// of the last cell where the grid is 8k + 1 voxels, whose last cell is a single layer the
// cell before reads.
fn last_sample_cell(resolution: vec3<u32>) -> vec3<u32> {
    return (max(resolution, vec3<u32>(2u)) - 2u) / BRICK;
}

// The field at `at`, in voxels from the first voxel's centre, linearly between voxels as
// a dense texture's sampler gives it, in voxels; clamped to the grid. The voxels about it
// lie in one brick, which bricks sharing their far faces makes so, or in a cell with none,
// whose corners give it.
fn field_sample(at: vec3<f32>) -> f32 {
    let resolution = grid.resolution;
    let clamped = clamp(at, vec3<f32>(0.0), vec3<f32>(resolution - 1u));
    let cell = sample_cell(clamped, resolution);
    let slot = field_table[cell_index_of(cell, cells_of(resolution))];
    if (slot == EMPTY) {
        return field_far(clamped, cell);
    }
    return brick_value(slot, clamped - vec3<f32>(cell * BRICK));
}

// The field at `at`, as `field_sample` gives it, but weighed between a brick's voxels here
// rather than by a sampler, whose weights are coarser. Clears `held` if no brick holds the
// voxels about it.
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
