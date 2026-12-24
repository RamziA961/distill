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

// The depths a field holds its values in bricks at, in voxels, negative inside its
// surface: within BAND_VOXELS of the surface, as a normal reads, and those the step after
// it reads. Up to four ranges, each from its x to its y, none where that is less. Same as
// distill_gpu's `Band`.
struct Band {
    ranges: array<vec4<f32>, 4>,
}

// Whether `value`, in voxels, is within `band`.
fn within(value: f32, band: Band) -> bool {
    return !misses(value, value, band);
}

// `band` for a field `steepness` times as steep as a distance whose values are divided by
// that: each range's end nearer the surface too, so that values short of it still are. Its
// further end stays as it is, holding a little more than need be.
fn band_when_steep(band: Band, steepness: f32) -> Band {
    var steep = band;
    for (var i = 0u; i < 4u; i++) {
        let range = band.ranges[i];
        steep.ranges[i].x = select(range.x, range.x / steepness, range.x > 0.0);
        steep.ranges[i].y = select(range.y, range.y / steepness, range.y < 0.0);
    }
    return steep;
}

// Boxes along each axis that `corners_prove_far` splits a window into.
const SPLIT: u32 = 3u;

// Whether a field anywhere from `least` to `most`, in voxels, is outside `band`.
fn misses(least: f32, most: f32, band: Band) -> bool {
    for (var i = 0u; i < 4u; i++) {
        if (least <= band.ranges[i].y && most >= band.ranges[i].x) {
            return false;
        }
    }
    return true;
}

// Whether a cell's corners, `values` at voxels `at`, prove a field that changes no faster
// than 1 a voxel cannot come within `band` of any voxel from `low` to `high`. The window
// is split into SPLIT³ boxes, each bounded by the corners together: the field there is no
// less than any corner's value less how far the box's farthest point is from it, and no
// more than that much over. Much nearer than the window's farthest point from any one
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
        var least = -3.4e38;
        var most = 3.4e38;
        for (var corner = 0u; corner < 8u; corner++) {
            let point = vec3<f32>(at[corner]);
            let farthest = length(max(abs(box_low - point), abs(box_high - point)));
            least = max(least, values[corner] - farthest);
            most = min(most, values[corner] + farthest);
        }
        if (!misses(least, most, band)) {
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
    // How deep a bin of `read_shifts` is, in model units, as float bits.
    read_width: atomic<u32>,
    // How far inside and outside its input's surface the step that wrote the field read
    // where it mattered, in model units, as float bits, which order as unsigned integers
    // for values of zero and more: see `report_run_reads` in `script.wesl`.
    read_inside: atomic<u32>,
    read_outside: atomic<u32>,
    // How near the nearest of those reads lay, as INFINITY's bits less its own, so that the
    // nearest is the greatest and 0 stands for none.
    nearest_inside: atomic<u32>,
    nearest_outside: atomic<u32>,
    // Where a rough look at the step read its input, by how deep its result was: see
    // `report_shift` in `script.wesl`.
    read_shifts: array<atomic<u32>, READ_MAP_WORDS>,
}

// Bins of depth, half inside the surface and half outside, and the words two for each,
// twice over, take. Same as distill_gpu's `BINS` and `READ_MAP_WORDS`.
const READ_BINS: u32 = 32u;
const READ_MAP_WORDS: u32 = 128u;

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
