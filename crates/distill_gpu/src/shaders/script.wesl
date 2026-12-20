// How to write a script, and what it can use: the grid, the input field anywhere, and
// smoothing it.
//
// A script is a WESL module with a function
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32
//
// that returns the new field at `p`, negative inside, given the input field `d` there.
// `p` is a voxel's centre in model units, the mesh's own. The host runs it at the corners
// of every cell of 8³ voxels, then at every voxel of the cells the surface comes near;
// elsewhere the field is its cell's corners interpolated, a few voxels off at worst, and
// where its surface reaches a cell its corners showed far, that cell is given a brick too.
// Its input holds exact values as far from its surface as the step declares it reads:
// see `reach` and `depth` below. It reads one field and writes another, so the result
// never depends on the order points run in.
//
// A whole script: its parameters are `override` declarations with defaults, each set per
// step, and it imports from the library what it uses.
//
//     import distill::sdf::{plane, op_difference};
//
//     // Where the base is cut flat, on y, in model units.
//     override height: f32 = 0.0;
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32 {
//         return op_difference(d, plane(p, vec3<f32>(0.0, 1.0, 0.0), height));
//     }
//
// Give each step one job, and name it for that job: a step can then be previewed, switched
// off, moved and tuned on its own, and its errors point at it. Each step reads the field
// the step before it left, so a pipeline of small steps gives what one script doing it all
// would. A piggy bank is three steps, in this order: "flat base" cuts the base, "hollow"
// hollows with `shell`, and "coin slot" cuts a slot with `box` and `op_difference`. Order
// matters: the base is cut before hollowing so the cut face gets a wall, a closed floor;
// hollowed first, the base is left open.
//
// A step that moves its input's surface outward, as an offset does, says how far, in model
// units, with an override named `reach`, worked out from its other parameters with + - * /,
// abs, min, max and clamp:
//
//     override amount: f32 = 0.05;
//     override reach: f32 = amount;
//
// A step that makes surface inside its input's, as hollowing or shrinking does, says how
// far in with an override named `depth`, worked out the same way:
//
//     override thickness: f32 = 0.1;
//     override depth: f32 = thickness;
//
// Most steps need one of the two. One that can move the surface either way, as an offset
// by a signed amount or a displacement does, declares both; a negative one counts as none:
//
//     override reach: f32 = amount;
//     override depth: f32 = -amount;
//
// Its input then holds exact values that far in and out of its surface, where the step
// reads it, and the steps before and the voxelized mesh hold what that needs. A step
// that says less reads values between there and the surface interpolated, off by up to a
// few voxels. A step that never reads `d`, such as one that makes a shape of its own,
// asks nothing of its input. Cutting reaches nowhere and needs neither.
//
// The grid is fitted to where the result goes, which a rough look at cells' corners finds
// before the mesh is voxelized, so a step that turns or moves the model, or adds a shape
// beyond it, needs no reach for room; a declared reach is the least room the grid leaves.
// Detail finer than a cell that the look misses gets room after a run, at the cost of
// running again on a grid with larger voxels. A result that runs on for ever, such as a
// ground plane, gets none and is cut off at the grid's edge: bound it with a box.
//
// Choose sizes from the model's bounds and the grid's voxel size: a detail finer than a
// voxel is lost. `d` is a true distance only while every step before kept it one.
// Displacing the surface, by noise or waves, makes the field steeper, and functions that
// rely on true distances, such as `shell`, then come out uneven: put them first.
//
// A value that is not a number, such as from `sqrt` of a negative value or `normalize` of
// a zero vector, is replaced by `d`, and a value of any size is kept within the grid's
// diagonal, so infinity becomes a large distance with its sign.

import package::common_types::sdf_to_texel;
import package::sparse::{
    BRICK, Band, Counter, SIDE, atlas_origin, cell_at, cells_of, corner_index_of,
    corner_voxel_of, field_at, field_held_at,
};
import package::sparse_field::grid;

// The step's output, a sparse field as `sparse.wesl` describes: its corners, then which
// cells get bricks, by `step.wesl`, then the bricks.
@group(1) @binding(0)
var<storage, read_write> output_coarse: array<f32>;

@group(1) @binding(1)
var<storage, read_write> output_table: array<u32>;

@group(1) @binding(2)
var<storage, read_write> output_brick_cells: array<u32>;

// How many cells asked for a brick, which can pass the pool's capacity, and what the step
// found.
@group(1) @binding(3)
var<storage, read_write> output_counter: Counter;

@group(1) @binding(4)
var output_pool: texture_storage_3d<r16float, write>;

// How far from its surface the output holds its values in bricks, in voxels: as far as the
// step after it reads.
@group(3) @binding(1)
var<uniform> band: Band;

// How far from its surface the input holds its values in bricks, in voxels.
@group(3) @binding(2)
var<uniform> input_band: Band;

// What the script has read of its input at the point it runs at, by `read_input`: how
// many values it read outside the input's bricks, the first `NOTED_READS` of them as read,
// how many it read the first time it ran there, and the furthest inside and outside the
// input's surface of those its result depends on (see `mark_read`), in model units.
var<private> read_count: u32;
var<private> read_values: array<f32, NOTED_READS>;
var<private> read_first: u32;
var<private> read_inside: f32;
var<private> read_outside: f32;
// How values read are nudged (see `nudge_one` and `nudge_all`): not at all, all of them,
// or only the one `read_target` counts; up or down.
var<private> read_nudge: u32;
var<private> read_target: u32;
var<private> read_up: bool;
// Whether every value read counts as outside the input's bricks, as in a rough look,
// whose input has none.
var<private> read_all: bool;

// Values read at a point that are each nudged on their own to see whether the result
// depends on them; past these, only all of them together are.
const NOTED_READS: u32 = 16u;

const NUDGE_NONE: u32 = 0u;
const NUDGE_ONE: u32 = 1u;
const NUDGE_ALL: u32 = 2u;

// Cells within which of its surface a rough look's corner counts what it read: those
// about the surface, a corner from it, and no further.
const LOOK_WINDOW_CELLS: f32 = 2.0;

/// The width of one voxel, in model units.
fn voxel_size() -> f32 {
    return grid.voxel_size;
}

/// The centre of voxel `id`, in model units. Same as `SdfGrid::voxel_center`.
fn voxel_center(id: vec3<u32>) -> vec3<f32> {
    return grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
}

/// The input field at `p`, in model units, interpolated between voxel centres. Outside the
/// grid it holds the value of the nearest edge.
fn sample_sdf(p: vec3<f32>) -> f32 {
    let last = vec3<i32>(grid.resolution) - 1;
    let g = (p - grid.min) / grid.voxel_size - 0.5;
    let base = floor(g);
    let f = clamp(g - base, vec3<f32>(0.0), vec3<f32>(1.0));
    let i0 = vec3<u32>(clamp(vec3<i32>(base), vec3<i32>(0), last));
    let i1 = vec3<u32>(clamp(vec3<i32>(base) + 1, vec3<i32>(0), last));

    var held = true;
    var each = false;
    let c000 = field_held_at(vec3<u32>(i0.x, i0.y, i0.z), &each);
    held = held && each;
    let c100 = field_held_at(vec3<u32>(i1.x, i0.y, i0.z), &each);
    held = held && each;
    let c010 = field_held_at(vec3<u32>(i0.x, i1.y, i0.z), &each);
    held = held && each;
    let c110 = field_held_at(vec3<u32>(i1.x, i1.y, i0.z), &each);
    held = held && each;
    let c001 = field_held_at(vec3<u32>(i0.x, i0.y, i1.z), &each);
    held = held && each;
    let c101 = field_held_at(vec3<u32>(i1.x, i0.y, i1.z), &each);
    held = held && each;
    let c011 = field_held_at(vec3<u32>(i0.x, i1.y, i1.z), &each);
    held = held && each;
    let c111 = field_held_at(vec3<u32>(i1.x, i1.y, i1.z), &each);
    held = held && each;

    let x00 = mix(c000, c100, f.x);
    let x10 = mix(c010, c110, f.x);
    let x01 = mix(c001, c101, f.x);
    let x11 = mix(c011, c111, f.x);
    return read_input(mix(mix(x00, x10, f.y), mix(x01, x11, f.y), f.z) * grid.voxel_size, held);
}

/// The input field averaged over `p` and six points `radius` model units away along the
/// axes: smooths sharp edges and details finer than about `radius`. Over a couple of
/// voxels: `return blur(p, 2.0 * voxel_size());`
fn blur(p: vec3<f32>, radius: f32) -> f32 {
    var sum = sample_sdf(p);
    sum += sample_sdf(p + vec3<f32>(radius, 0.0, 0.0));
    sum += sample_sdf(p - vec3<f32>(radius, 0.0, 0.0));
    sum += sample_sdf(p + vec3<f32>(0.0, radius, 0.0));
    sum += sample_sdf(p - vec3<f32>(0.0, radius, 0.0));
    sum += sample_sdf(p + vec3<f32>(0.0, 0.0, radius));
    sum += sample_sdf(p - vec3<f32>(0.0, 0.0, radius));
    return sum / 7.0;
}

// The input field at voxel `id`'s centre, in model units.
fn input(id: vec3<u32>) -> f32 {
    return field_at(id) * grid.voxel_size;
}

// The input field at voxel `id`'s centre, in model units, read as the script reads it, for
// `d`: see `read`.
fn input_read(id: vec3<u32>) -> f32 {
    var held = false;
    let value = field_held_at(id, &held) * grid.voxel_size;
    return read_input(value, held);
}

// `value`, read from the input, `held` in a brick or else its cell's corners interpolated.
// One that is not held is counted, noted the first time the script runs at a point, and
// nudged as `nudge_one` or `nudge_all` says; in a run nothing is asked, and it is passed
// through.
fn read_input(value: f32, held: bool) -> f32 {
    if (held && !read_all) {
        return value;
    }
    let index = read_count;
    read_count += 1u;
    let error = select(-1.0, 1.0, read_up) * interpolation_error();
    switch read_nudge {
        case NUDGE_ONE: {
            return value + select(0.0, error, index == read_target);
        }
        case NUDGE_ALL: {
            return value + error;
        }
        default: {
            if (index < NOTED_READS) {
                read_values[index] = value;
            }
            return value;
        }
    }
}

// How far a value interpolated from its cell's corners can lie from the field's own, for a
// field that changes no faster than a distance, in model units: the distance to its
// nearest corner, at most half a cell's diagonal.
fn interpolation_error() -> f32 {
    return 0.5 * sqrt(3.0) * f32(BRICK) * grid.voxel_size;
}

// Starts noting what the script reads at a point; with `all`, every value read counts as
// outside the input's bricks.
fn begin_reads(all: bool) {
    read_count = 0u;
    read_first = 0u;
    read_inside = 0.0;
    read_outside = 0.0;
    read_nudge = NUDGE_NONE;
    read_all = all;
}

// How many values outside the input's bricks the script read the first time it ran at
// the point, kept from here on; each is then nudged on its own (see `nudge_one`).
fn reads_noted() -> u32 {
    read_first = read_count;
    return min(read_first, NOTED_READS);
}

// Nudges the `index`th value read outside the input's bricks, and no other, by as much as
// interpolating it can be off, up or down, from the next time the script runs.
fn nudge_one(index: u32, up: bool) {
    read_nudge = NUDGE_ONE;
    read_target = index;
    read_up = up;
    read_count = 0u;
}

// Nudges every value read outside the input's bricks together, up or down: for a result
// that moves only when several move, as one comparing their sum does.
fn nudge_all(up: bool) {
    read_nudge = NUDGE_ALL;
    read_up = up;
    read_count = 0u;
}

// Whether `nudged`, the script's result with values it read nudged, differs from `value`,
// its result as read, by more than a quarter of a voxel.
fn moved(value: f32, nudged: f32) -> bool {
    return abs(nudged - value) > 0.25 * grid.voxel_size || is_number(nudged) != is_number(value);
}

// Counts the `index`th value read outside the input's bricks among those the result
// depends on.
fn mark_read(index: u32) {
    let value = read_values[index];
    read_inside = max(read_inside, -value);
    read_outside = max(read_outside, value);
}

// Counts every value read outside the input's bricks that was noted among those the
// result depends on.
fn mark_all_reads() {
    for (var index = 0u; index < min(read_first, NOTED_READS); index++) {
        mark_read(index);
    }
}

// Whether `value`, the script's result at a voxel of a brick, read values outside the
// input's bricks there and lies within the output's band, where it must be exact: then
// whether those values matter is checked by nudging them.
fn reads_to_check(value: f32) -> bool {
    let voxels = value / grid.voxel_size;
    return read_count > 0u && voxels >= -band.inside && voxels <= band.outside;
}

// Notes how far from the input's surface the values the result depends on lay, of those
// read outside the input's bricks at a voxel within the output's band: the input must hold
// values in bricks that far out, which the run reads back and runs again for.
fn note_run_reads() {
    atomicMax(&output_counter.read_inside, bitcast<u32>(max(read_inside, 0.0)));
    atomicMax(&output_counter.read_outside, bitcast<u32>(max(read_outside, 0.0)));
}

// Notes what a rough look read at a corner, where its result is `value`: if the corner
// lies within `LOOK_WINDOW_CELLS` of the result's surface, how far inside and outside the
// input's surface the values its result depends on lay, less how far the result is from
// its own surface. The step reads its input that much further from the input's surface
// than its band is from its own. Exact for a step that moves the surface by what it reads,
// as an offset or a shell does, from the corners on the side where both grow together, and
// more for a step that makes the field steeper or shallower; the run's check finds any it
// misses.
fn note_look_reads(value: f32) {
    let window = LOOK_WINDOW_CELLS * f32(BRICK) * grid.voxel_size;
    if (!is_number(value) || abs(value) > window) {
        return;
    }
    let inside = max(read_inside - abs(value), 0.0);
    let outside = max(read_outside - abs(value), 0.0);
    atomicMax(&output_counter.read_inside, bitcast<u32>(inside));
    atomicMax(&output_counter.read_outside, bitcast<u32>(outside));
}

// Whether `value` is a number: not NaN. Read from its bits, as a compiler may assume that
// `value != value` is never true.
fn is_number(value: f32) -> bool {
    let bits = bitcast<u32>(value);
    return (bits & 0x7f800000u) != 0x7f800000u || (bits & 0x007fffffu) == 0u;
}

// `value`, the script's result where the input was `d`, made fit to draw and mesh: NaN
// gives way to `d`, and any value is kept within the grid's diagonal, past which no
// distance in the grid can be, so it only ever shortens one and keeps its sign.
fn kept(value: f32, d: f32) -> f32 {
    let diagonal = length(vec3<f32>(grid.resolution)) * grid.voxel_size;
    return clamp(select(d, value, is_number(value)), -diagonal, diagonal);
}

// Whether `corner` is a corner of the grid's cells; the host runs whole workgroups past
// the last.
fn is_corner(corner: vec3<u32>) -> bool {
    return all(corner <= cells_of(grid.resolution));
}

// The voxel at `corner`.
fn corner_voxel(corner: vec3<u32>) -> vec3<u32> {
    return corner_voxel_of(corner, grid.resolution);
}

// Writes `value`, the script's result at `corner` where the input was `d`, in voxels,
// rounded to a half float as a brick's values are: see `sdf_to_texel`.
fn write_corner(corner: vec3<u32>, value: f32, d: f32) {
    let index = corner_index_of(corner, cells_of(grid.resolution));
    output_coarse[index] = sdf_to_texel(kept(value, d), grid);
}

// The bricks the pool holds.
fn pool_capacity() -> u32 {
    let atlas = textureDimensions(output_pool) / SIDE;
    return atlas.x * atlas.y * atlas.z;
}

// The brick the `group`th workgroup of a dispatch over the latest round of bricks given
// runs in: see `arguments` in `step.wesl`.
fn brick_slot(group: vec3<u32>) -> u32 {
    return output_counter.first + group.x + group.y * 65535u;
}

// Whether brick `slot` was given out and fits in the pool; the host runs workgroups past
// the last.
fn is_brick(slot: u32) -> bool {
    return slot < min(atomicLoad(&output_counter.count), pool_capacity());
}

// The voxel `texel` holds in brick `slot`: past the grid's far faces, the last voxel's,
// as sampling holds it.
fn brick_voxel(slot: u32, texel: vec3<u32>) -> vec3<u32> {
    let cell = cell_at(output_brick_cells[slot], cells_of(grid.resolution));
    return min(cell * BRICK + texel, grid.resolution - 1u);
}

// Writes `value`, the script's result at `texel` of brick `slot` where the input was `d`.
fn write_brick(slot: u32, texel: vec3<u32>, value: f32, d: f32) {
    let origin = atlas_origin(slot, textureDimensions(output_pool).xy / SIDE);
    let stored = sdf_to_texel(kept(value, d), grid);
    textureStore(output_pool, origin + texel, vec4<f32>(stored, 0.0, 0.0, 0.0));
}
