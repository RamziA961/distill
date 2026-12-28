// How to write a script, and what it can use: the grid, the input field at any point, and a way
// to smooth it.
//
// A script is a WESL module that contains this function:
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32
//
// It returns the new field at `p`, which is negative inside the solid. `p` is the centre of a
// voxel in model units, which are the units of the mesh. `d` is the input field at `p`. A script
// reads one field and writes another, so the result never depends on the order in which points
// are computed.
//
// Here is a whole script. It imports what it uses from the library:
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
// A script's parameters are `override` declarations with default values, which can be set for
// each step. These attributes can go before a parameter:
//
// - `@choices(Union, Subtraction)` before a `u32` names what its values 0, 1 and so on do. It
//   then accepts no other values.
// - `@min(0.0)`, `@max(1.0)` and `@nudge(0.05)` before a number guide the panel and `set_value`.
//   They give the smallest and the largest value that can be set there, and how much a drag
//   changes it by. The script itself may hold any value.
//
// Lengths in a script are in model units. Put `@unit(mm)` before a parameter that is a length in
// millimetres, and the script gets it in model units. It then stays the same when the size of the
// model is changed, while everything else grows or shrinks with the model:
//
//     import distill::sdf::shell;
//
//     // The thickness of the wall.
//     @unit(mm) @min(0.0)
//     override thickness: f32 = 2.0;
//
//     fn sdf(p: vec3<f32>, d: f32) -> f32 {
//         return shell(d, thickness);
//     }
//
// The unit can also be `cm`, `m`, `in` or `model`, for model units. The panel shows it beside the
// value, where the user can choose another. For a length that is not a parameter, use `mm`, `cm`,
// `metres` or `inches`, as in `shell(d, mm(2.0))`.
//
// Give each step a single job, and name it after that job. The step can then be previewed,
// switched off, moved and tuned separately, and its errors point at it. Each step reads the
// field that the step before it left, so a pipeline of small steps gives the same result as one
// script that does everything.
//
// The order of the steps matters. A piggy bank, for example, takes three steps in this order:
// "flat base" cuts the base, "hollow" hollows the model with `shell`, and "coin slot" cuts a
// slot with `box` and `op_difference`. Because the base is cut before hollowing, the cut face
// gets a wall, which closes the floor. If the model were hollowed first, the base would be left
// open.
//
// Choose sizes that suit the model's bounds and the grid's voxel size, as a detail finer than a
// voxel is lost. `d` is only a true distance if every step before kept it one. Moving the
// surface, with noise or waves for example, makes the field steeper. Functions that rely on true
// distances, such as `shell`, then give uneven results, so put them first.
//
// If a script returns something that is not a number, such as `sqrt` of a negative value or
// `normalize` of a zero vector, `d` is used instead. Very large values are limited to the grid's
// diagonal, so infinity becomes a large distance with the same sign.
//
// The rest of this comment explains how a script is run. A script does not have to say how far
// it reads or how far it moves the surface, because both are measured.
//
// The script runs at the corners of every cell of 8³ voxels, and then at every voxel of the
// cells that the surface comes near. Elsewhere, the field is interpolated from the corners of
// its cell, which is wrong by a few voxels at most. If the surface turns out to reach a cell
// that seemed far from it, that cell is computed in full too.
//
// Before the steps run, a rough look runs them only at the corners of cells, over the largest
// box that the grid may take. It finds how far the result reaches, and the grid leaves room for
// that. It also finds how far from its input's surface each step reads, counting only values
// that affect the result. A value that barely matters does not count, such as `d` where the
// surface of `min(d, shape)` is that of a distant shape. Each field, including the voxelized
// mesh, then holds exact values as far from its surface as the next step reads.
//
// This is checked again as each step runs. Where the result must be exact, any value that the
// step read outside its input's exact values is changed by as much as it could be wrong. If that
// changes the result, the input is given exact values there, and the steps run again.
//
// A result that never ends, such as a ground plane, is cut off at the grid's edge. Bound it with
// a box.

import package::common_types::sdf_to_texel;
import package::sparse::{
    BRICK, Band, Counter, SIDE, atlas_origin, cell_at, cells_of, corner_index_of,
    corner_voxel_of, field_at, field_held_at,
    field_held_between,
};
import package::sparse_field::grid;

// The step's output, a sparse field as described in `sparse.wesl`. Its corners are written
// first. `step.wesl` then decides which cells get bricks, and the bricks are written last.
@group(1) @binding(0)
var<storage, read_write> output_coarse: array<f32>;

@group(1) @binding(1)
var<storage, read_write> output_table: array<u32>;

@group(1) @binding(2)
var<storage, read_write> output_brick_cells: array<u32>;

// How many cells asked for a brick, which can be more than the pool holds, and what the step
// found.
@group(1) @binding(3)
var<storage, read_write> output_counter: Counter;

@if(whole_floats) @group(1) @binding(4)
var output_pool: texture_storage_3d<r32float, write>;
@else @group(1) @binding(4)
var output_pool: texture_storage_3d<r16float, write>;

// How far from its surface the output must hold its values in bricks, in voxels. This is as far
// as the next step reads.
@group(3) @binding(1)
var<uniform> band: Band;

// How far from its surface the input holds its values in bricks, in voxels.
@group(3) @binding(2)
var<uniform> input_band: Band;

// How much each value read outside the input's bricks is moved, up and down, to see whether the
// result depends on it, in model units. This is the most that interpolating it from its cell's
// corners can be wrong on the grid that the step runs on. It is 0 for an input that is exact
// everywhere.
@group(3) @binding(3)
var<uniform> read_nudge: f32;

// How many millimetres one model unit is. It is 1 for a model that has no size.
@group(3) @binding(5)
var<uniform> model_unit: f32;

// What the script has read of its input at the current point, recorded by `note_read`. These
// variables hold how many values it read outside the input's bricks, and the first `NOTED_READS`
// of those values. They also hold how far inside and outside the input's surface the furthest
// values lay that the result depends on, in model units (see `depends_on_read`).
var<private> unheld_reads: u32;
var<private> noted_reads: array<f32, NOTED_READS>;
var<private> furthest_inside: f32;
var<private> furthest_outside: f32;
// How much to move the values that are read. This is 0 while they are only being recorded. The
// second variable says which value to move, by its index among those read outside the input's
// bricks, or `ALL_READS`.
var<private> nudge_amount: f32;
var<private> nudged_read: u32;
// Whether to count values read from the input's bricks too. This is for a rough look, whose
// input has no bricks.
var<private> count_held_reads: bool;

// The number of values read at a point that are each moved separately, to see whether the result
// depends on them. Any further values are only moved together with all the others.
const NOTED_READS: u32 = 16u;

// Given to `nudge`, this stands for all the values that were read.
const ALL_READS: u32 = 0xffffffffu;

// How close to the result's surface a corner must be, in cells, for a rough look to count what
// was read there. This covers the corners around the surface and the ones next to those.
const LOOK_WINDOW_CELLS: f32 = 2.0;

/// The width of one voxel, in model units.
///
/// ```
/// // Grow the model by two voxels.
/// return d - 2.0 * voxel_size();
/// ```
fn voxel_size() -> f32 {
    return grid.voxel_size;
}

/// A length of `amount` millimetres, in model units. If the model has no size, a model unit is
/// taken for a millimetre.
///
/// ```
/// // Grow the model by 2 mm, whatever its size is.
/// return d - mm(2.0);
/// ```
fn mm(amount: f32) -> f32 {
    return amount / model_unit;
}

/// A length of `amount` centimetres, in model units: see `mm`.
///
/// ```
/// // Cut the model off half a centimetre above the origin.
/// return op_intersection(d, p.y - cm(0.5));
/// ```
fn cm(amount: f32) -> f32 {
    return mm(10.0 * amount);
}

/// A length of `amount` metres, in model units: see `mm`.
///
/// ```
/// // Grow the model by 2 mm.
/// return d - metres(0.002);
/// ```
fn metres(amount: f32) -> f32 {
    return mm(1000.0 * amount);
}

/// A length of `amount` inches, in model units: see `mm`.
///
/// ```
/// // Grow the model by a sixteenth of an inch.
/// return d - inches(1.0 / 16.0);
/// ```
fn inches(amount: f32) -> f32 {
    return mm(25.4 * amount);
}

/// The centre of voxel `id`, in model units.
///
/// ```
/// // Ripples counted from the bottom of the grid.
/// let height = p.y - voxel_center(vec3<u32>(0u)).y;
/// return d - 0.02 * sin(20.0 * height);
/// ```
fn voxel_center(id: vec3<u32>) -> vec3<f32> {
    return grid.min + (vec3<f32>(id) + 0.5) * grid.voxel_size;
}

/// The input field at `p`, in model units, interpolated between voxel centres. Outside the grid,
/// it is the value at the nearest edge.
///
/// ```
/// // The model and a copy of it moved along x by 0.5.
/// return op_union(d, sample_sdf(p - vec3<f32>(0.5, 0.0, 0.0)));
/// ```
fn sample_sdf(p: vec3<f32>) -> f32 {
    var held = true;
    let value = field_held_between((p - grid.min) / grid.voxel_size - 0.5, &held);
    return note_read(value * grid.voxel_size, held);
}

// The number of pairs of points that `blur` averages. With fewer pairs, edges come out with
// facets.
const BLUR_PAIRS: u32 = 16u;

/// The average of the input field over a ball of `radius` model units around `p`. This smooths
/// sharp edges and details finer than about `radius`, but leaves flat faces where they are.
///
/// ```
/// // Smooth over a couple of voxels.
/// return blur(p, 2.0 * voxel_size());
/// ```
fn blur(p: vec3<f32>, radius: f32) -> f32 {
    var sum = 0.0;
    var reads = BlurReads(0.0, 0.0, 0u);
    for (var i = 0u; i < BLUR_PAIRS; i++) {
        // Spread the points evenly over half a ball, turning by the golden angle each time.
        let height = 1.0 - (f32(i) + 0.5) / f32(BLUR_PAIRS);
        let angle = 2.39996323 * f32(i);
        let across = sqrt(1.0 - height * height);
        let direction = vec3<f32>(across * cos(angle), height, across * sin(angle));
        // Vary the distance independently of the direction, so that there are near and far
        // points at every height.
        let out = radius * pow(fract(0.618034 * f32(i) + 0.5), 1.0 / 3.0);
        // Treat both sides alike, so that a flat face stays where it is.
        sum += blur_sample(p + out * direction, &reads);
        sum += blur_sample(p - out * direction, &reads);
    }
    let count = f32(2u * BLUR_PAIRS);
    return sum / count + nudge_of_blur(reads, f32(reads.count) / count);
}

// The values that `blur` read and that `note_read` would count: the smallest, the largest, and
// how many there were.
struct BlurReads {
    least: f32,
    greatest: f32,
    count: u32,
}

// The input field at `p`, read as `sample_sdf` does, but counted in `reads`.
fn blur_sample(p: vec3<f32>, reads: ptr<function, BlurReads>) -> f32 {
    var held = true;
    let at = (p - grid.min) / grid.voxel_size - 0.5;
    let value = field_held_between(at, &held) * grid.voxel_size;
    if (!held || count_held_reads) {
        let first = (*reads).count == 0u;
        (*reads).least = select(min((*reads).least, value), value, first);
        (*reads).greatest = select(max((*reads).greatest, value), value, first);
        (*reads).count += 1u;
    }
    return value;
}

// Records everything that `blur` read as just two values, the smallest and the largest. Returns
// how much the average changes when these are moved, given that they make up `share` of it.
// Recording every value would not work: a single one of so many would not change the average
// enough to count, and each recorded value makes the script run twice more.
fn nudge_of_blur(reads: BlurReads, share: f32) -> f32 {
    if (reads.count == 0u) {
        return 0.0;
    }
    let least = note_read(reads.least, false) - reads.least;
    let greatest = note_read(reads.greatest, false) - reads.greatest;
    return share * (least + greatest);
}

/// The direction that the input's surface faces at the point nearest to `p`: a unit vector that
/// points out of the solid, or zero where the field is flat.
///
/// ```
/// // Raise only what faces up, as snow would lie.
/// let up = max(surface_normal(p).y, 0.0);
/// return d - 0.05 * up;
/// ```
fn surface_normal(p: vec3<f32>) -> vec3<f32> {
    return surface_normal_over(p, grid.voxel_size);
}

/// The same as `surface_normal`, but measured over `reach` on each side of `p` instead of one
/// voxel. Details smaller than that, such as the flat faces of a mesh, hardly affect it.
///
/// ```
/// // Raise what faces up on the whole, whatever its details face.
/// let up = max(surface_normal_over(p, 0.1).y, 0.0);
/// return d - 0.05 * up;
/// ```
fn surface_normal_over(p: vec3<f32>, reach: f32) -> vec3<f32> {
    let x = vec3<f32>(reach, 0.0, 0.0);
    let slope = vec3<f32>(
        sample_sdf(p + x) - sample_sdf(p - x),
        sample_sdf(p + x.yxz) - sample_sdf(p - x.yxz),
        sample_sdf(p + x.yzx) - sample_sdf(p - x.yzx),
    );
    return slope / max(length(slope), 1e-20);
}

// The input field at the centre of voxel `id`, in model units.
fn input(id: vec3<u32>) -> f32 {
    return field_at(id) * grid.voxel_size;
}

// The input field at the centre of voxel `id`, in model units, for the script to read as `d`. It
// goes through `note_read`.
fn input_as_read(id: vec3<u32>) -> f32 {
    var held = true;
    let value = field_held_at(id, &held) * grid.voxel_size;
    return note_read(value, held);
}

// Handles a `value` that was read from the input. `held` says whether a brick held it, or
// whether it was interpolated from its cell's corners. A value that no brick held is counted and
// recorded, or moved if `nudge` asked for that. A rough look does this with every value.
fn note_read(value: f32, held: bool) -> f32 {
    if (held && !count_held_reads) {
        return value;
    }
    let index = unheld_reads;
    unheld_reads += 1u;
    if (nudge_amount != 0.0) {
        let nudged = nudged_read == ALL_READS || nudged_read == index;
        return value + select(0.0, nudge_amount, nudged);
    }
    if (index < NOTED_READS) {
        noted_reads[index] = value;
    }
    return value;
}

// Starts recording what the script reads at a point. With `count_held`, values read from the
// input's bricks count too.
fn begin_reads(count_held: bool) {
    unheld_reads = 0u;
    furthest_inside = 0.0;
    furthest_outside = 0.0;
    nudge_amount = 0.0;
    count_held_reads = count_held;
}

// How many of the values read outside the input's bricks were recorded, so that each can be
// moved separately.
fn noted_read_count() -> u32 {
    return min(unheld_reads, NOTED_READS);
}

// Makes the next run of the script move the value with this `index`, among those read outside
// the input's bricks, by `read_nudge`, up or down. With `ALL_READS`, all of them are moved.
fn nudge(index: u32, up: bool) {
    nudge_amount = select(-read_nudge, read_nudge, up);
    nudged_read = index;
    unheld_reads = 0u;
}

// Whether two results of the script differ by more than a quarter of a voxel. `nudged` is the
// result with some of the values that it read moved, and `value` is the result without.
fn result_moved(value: f32, nudged: f32) -> bool {
    return abs(nudged - value) > 0.25 * grid.voxel_size || is_number(nudged) != is_number(value);
}

// Records that the result depends on the recorded value with this `index`.
fn depends_on_read(index: u32) {
    let value = noted_reads[index];
    furthest_inside = max(furthest_inside, -value);
    furthest_outside = max(furthest_outside, value);
}

// Records that the result depends on the first `count` recorded values.
fn depends_on_reads(count: u32) {
    for (var index = 0u; index < count; index++) {
        depends_on_read(index);
    }
}

// Whether a value read outside the input's bricks can be wrong. It cannot be if the input is the
// same everywhere, as it is for an object with no mesh.
fn reads_can_be_off() -> bool {
    return read_nudge > 0.0;
}

// Whether to check, by moving them, if the values that the script read matter. `value` is the
// script's result at a voxel of a brick. A check is needed if the script read values outside the
// input's bricks there, and the result lies within the output's band, where it must be exact.
fn reads_need_checking(value: f32) -> bool {
    let voxels = value / grid.voxel_size;
    return unheld_reads > 0u && voxels >= -band.inside && voxels <= band.outside;
}

// Updates the output's counter with how far `inside` and `outside` its input's surface the step
// read, in model units, counting only reads that mattered. The largest distance from any point
// is kept.
fn report_reads(inside: f32, outside: f32) {
    atomicMax(&output_counter.read_inside, bitcast<u32>(max(inside, 0.0)));
    atomicMax(&output_counter.read_outside, bitcast<u32>(max(outside, 0.0)));
}

// Reports how far from the input's surface the values were that the result depends on. This
// covers those read outside the input's bricks, at a voxel within the output's band. The input
// must hold values in bricks that far out, so the run is repeated once this has been read back.
fn report_run_reads() {
    report_reads(furthest_inside, furthest_outside);
}

// Reports what a rough look read at a corner where its result is `value`. This only happens if
// the corner lies within `LOOK_WINDOW_CELLS` of the result's surface.
//
// It reports how far inside and outside the input's surface the values were that the result
// depends on, minus how far the result is from its own surface. This is how much further than
// its own band the step needs its input's band to reach.
//
// This is exact for a step that moves the surface by a fixed amount, as an offset or a shell
// does. It then comes from the corners on the side where both distances grow together. For a
// step that makes the field steeper or shallower, the reported distance is larger. If it misses
// anything, the check during the run finds it.
fn report_look_reads(value: f32) {
    let window = LOOK_WINDOW_CELLS * f32(BRICK) * grid.voxel_size;
    if (!is_number(value) || abs(value) > window) {
        return;
    }
    report_reads(furthest_inside - abs(value), furthest_outside - abs(value));
}

// Whether `value` is a number, and not NaN. This looks at the bits, because a compiler may
// assume that `value != value` is never true.
fn is_number(value: f32) -> bool {
    let bits = bitcast<u32>(value);
    return (bits & 0x7f800000u) != 0x7f800000u || (bits & 0x007fffffu) == 0u;
}

// Makes `value`, the script's result for an input of `d`, safe to draw and to mesh. NaN is
// replaced by `d`. Any other value is limited to the grid's diagonal, which no distance within
// the grid can exceed. This can only shorten a distance, and never changes its sign.
fn kept(value: f32, d: f32) -> f32 {
    let diagonal = length(vec3<f32>(grid.resolution)) * grid.voxel_size;
    return clamp(select(d, value, is_number(value)), -diagonal, diagonal);
}

// Whether `corner` is a corner of the grid's cells. Whole workgroups are dispatched, so some
// invocations lie past the last corner.
fn is_corner(corner: vec3<u32>) -> bool {
    return all(corner <= cells_of(grid.resolution));
}

// The voxel at `corner`.
fn corner_voxel(corner: vec3<u32>) -> vec3<u32> {
    return corner_voxel_of(corner, grid.resolution);
}

// Writes `value`, the script's result at `corner` for an input of `d`, in voxels. It is rounded
// to a half float, as the values in bricks are: see `sdf_to_texel`.
fn write_corner(corner: vec3<u32>, value: f32, d: f32) {
    let index = corner_index_of(corner, cells_of(grid.resolution));
    output_coarse[index] = sdf_to_texel(kept(value, d), grid);
}

// The number of bricks that the pool holds.
fn pool_capacity() -> u32 {
    let atlas = textureDimensions(output_pool) / SIDE;
    return atlas.x * atlas.y * atlas.z;
}

// The brick for workgroup number `group` of a dispatch over a part of the latest round of
// bricks: see `arguments` in `step.wesl`.
fn brick_slot(group: vec3<u32>) -> u32 {
    return output_counter.part + group.x + group.y * 65535u;
}

// Whether brick `slot` was given out and fits in the pool. Some workgroups may be dispatched
// past the last brick.
fn is_brick(slot: u32) -> bool {
    return slot < min(atomicLoad(&output_counter.count), pool_capacity());
}

// The voxel that `texel` of brick `slot` holds. Past the grid's far faces, this is the last
// voxel, as in sampling.
fn brick_voxel(slot: u32, texel: vec3<u32>) -> vec3<u32> {
    let cell = cell_at(output_brick_cells[slot], cells_of(grid.resolution));
    return min(cell * BRICK + texel, grid.resolution - 1u);
}

// Writes `value`, the script's result at `texel` of brick `slot` for an input of `d`.
fn write_brick(slot: u32, texel: vec3<u32>, value: f32, d: f32) {
    let origin = atlas_origin(slot, textureDimensions(output_pool).xy / SIDE);
    let stored = sdf_to_texel(kept(value, d), grid);
    textureStore(output_pool, origin + texel, vec4<f32>(stored, 0.0, 0.0, 0.0));
}
