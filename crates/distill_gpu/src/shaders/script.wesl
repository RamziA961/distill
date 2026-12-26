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
// Its input holds exact values as far from its surface as the step reads where that
// matters: see below. It reads one field and writes another, so the result never depends
// on the order points run in.
//
// A whole script: its parameters are `override` declarations with defaults, each set per
// step, and it imports from the library what it uses. `@choices(Union, Subtraction)` before a
// `u32` one names what its values 0, 1 and on do, and it takes no others. `@min(0.0)`,
// `@max(1.0)` and `@nudge(0.05)` before a number say how far it is set in the panel and by
// `set_value`, and what a drag changes it by; the script itself may hold any value.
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
// A step says nothing of how far it reads or moves the surface: both are measured. Before
// the steps run, a rough look runs them at the corners of cells over the largest box the
// grid may take, and sees how far from its input's surface each reads where its result
// depends on what it read, and where the result goes. Each field then holds exact values
// as far from its surface as the step after it reads, the voxelized mesh too, and the
// grid leaves room for the result. A value that matters only by a hair, such as `d` where
// a far shape is the surface of `min(d, shape)`, does not count. As a step runs, each
// value it reads outside its input's exact values, where its result must be exact, is
// checked: if nudging it by as much as interpolating it can be off moves the result, the
// input holds it next time, and the steps run again. A result that runs on for ever, such
// as a ground plane, is cut off at the grid's edge: bound it with a box.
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
    field_held_between,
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

@if(whole_floats) @group(1) @binding(4)
var output_pool: texture_storage_3d<r32float, write>;
@else @group(1) @binding(4)
var output_pool: texture_storage_3d<r16float, write>;

// How far from its surface the output holds its values in bricks, in voxels: as far as the
// step after it reads.
@group(3) @binding(1)
var<uniform> band: Band;

// How far from its surface the input holds its values in bricks, in voxels.
@group(3) @binding(2)
var<uniform> input_band: Band;

// How far each value read outside the input's bricks is nudged, up and down, to see
// whether the result depends on it, in model units: as far as interpolating it from its
// cell's corners can be off on the grid the step runs on, or 0 for an input exact
// everywhere.
@group(3) @binding(3)
var<uniform> read_nudge: f32;

// What the script has read of its input at the point it runs at, through `note_read`:
// how many values it read outside the input's bricks, the first `NOTED_READS` of them as
// read, and the furthest inside and outside the input's surface of those its result
// depends on, in model units (see `depends_on_read`).
var<private> unheld_reads: u32;
var<private> noted_reads: array<f32, NOTED_READS>;
var<private> furthest_inside: f32;
var<private> furthest_outside: f32;
// How far values read are nudged, 0 while they are noted rather than nudged, and which of
// them: its index among those read outside the input's bricks, or `ALL_READS`.
var<private> nudge_amount: f32;
var<private> nudged_read: u32;
// Whether values read from the input's bricks count too, as in a rough look, whose input
// has none.
var<private> count_held_reads: bool;

// Values read at a point that are each nudged on their own to see whether the result
// depends on them; past these, only all of them together are.
const NOTED_READS: u32 = 16u;

// Stands for every value read, in `nudge`.
const ALL_READS: u32 = 0xffffffffu;

// Cells within which of its surface a rough look's corner counts what it read: those
// about the surface, a corner from it, and no further.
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

/// The input field at `p`, in model units, interpolated between voxel centres. Outside the grid
/// it holds the value of the nearest edge.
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

// Pairs of points `blur` averages. Fewer leave facets along the edges.
const BLUR_PAIRS: u32 = 16u;

/// The input field averaged over a ball of `radius` model units around `p`: smooths sharp
/// edges and details finer than about `radius`, and leaves flat faces where they are.
///
/// ```
/// // Smooth over a couple of voxels.
/// return blur(p, 2.0 * voxel_size());
/// ```
fn blur(p: vec3<f32>, radius: f32) -> f32 {
    var sum = 0.0;
    var reads = BlurReads(0.0, 0.0, 0u);
    for (var i = 0u; i < BLUR_PAIRS; i++) {
        // Spread evenly over half a ball, by turns of the golden angle.
        let height = 1.0 - (f32(i) + 0.5) / f32(BLUR_PAIRS);
        let angle = 2.39996323 * f32(i);
        let across = sqrt(1.0 - height * height);
        let direction = vec3<f32>(across * cos(angle), height, across * sin(angle));
        // Out of step with the direction, for each height to have near points and far ones.
        let out = radius * pow(fract(0.618034 * f32(i) + 0.5), 1.0 / 3.0);
        // Either side alike, so a flat face stays where it is.
        sum += blur_sample(p + out * direction, &reads);
        sum += blur_sample(p - out * direction, &reads);
    }
    let count = f32(2u * BLUR_PAIRS);
    return sum / count + nudge_of_blur(reads, f32(reads.count) / count);
}

// The values `blur` read that `note_read` would count: the least, the greatest, and how many.
struct BlurReads {
    least: f32,
    greatest: f32,
    count: u32,
}

// The input field at `p`, as `sample_sdf` reads it, but counted in `reads`.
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

// Notes all that `blur` read as two values, the least and the greatest, and gives how far
// nudging them moves the average, `share` of which they are. On its own none of so many
// would move it enough to count, and each noted has the script run twice more.
fn nudge_of_blur(reads: BlurReads, share: f32) -> f32 {
    if (reads.count == 0u) {
        return 0.0;
    }
    let least = note_read(reads.least, false) - reads.least;
    let greatest = note_read(reads.greatest, false) - reads.greatest;
    return share * (least + greatest);
}

/// Which way the input's surface nearest `p` faces: a unit vector pointing out of the solid, or
/// zero where the field is flat.
///
/// ```
/// // Raise only what faces up, as snow would lie.
/// let up = max(surface_normal(p).y, 0.0);
/// return d - 0.05 * up;
/// ```
fn surface_normal(p: vec3<f32>) -> vec3<f32> {
    return surface_normal_over(p, grid.voxel_size);
}

/// As `surface_normal`, over `reach` either side of `p` rather than a voxel: details smaller than
/// that, such as a mesh's flat faces, hardly turn it.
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

// The input field at voxel `id`'s centre, in model units.
fn input(id: vec3<u32>) -> f32 {
    return field_at(id) * grid.voxel_size;
}

// The input field at voxel `id`'s centre, in model units, as the script reads it for `d`:
// through `note_read`.
fn input_as_read(id: vec3<u32>) -> f32 {
    var held = true;
    let value = field_held_at(id, &held) * grid.voxel_size;
    return note_read(value, held);
}

// `value`, read from the input, `held` in a brick or else its cell's corners interpolated.
// One not held, or any in a rough look, is counted and noted, or nudged as `nudge` asked.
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

// Starts noting what the script reads at a point; with `count_held`, values read from the
// input's bricks count too.
fn begin_reads(count_held: bool) {
    unheld_reads = 0u;
    furthest_inside = 0.0;
    furthest_outside = 0.0;
    nudge_amount = 0.0;
    count_held_reads = count_held;
}

// How many of the values read outside the input's bricks were noted, each to be nudged on
// its own.
fn noted_read_count() -> u32 {
    return min(unheld_reads, NOTED_READS);
}

// Nudges the `index`th value read outside the input's bricks, and no other, or all of them
// for `ALL_READS`, by `read_nudge`, up or down, from the next time the script runs.
fn nudge(index: u32, up: bool) {
    nudge_amount = select(-read_nudge, read_nudge, up);
    nudged_read = index;
    unheld_reads = 0u;
}

// Whether `nudged`, the script's result with values it read nudged, differs from `value`,
// its result as read, by more than a quarter of a voxel.
fn result_moved(value: f32, nudged: f32) -> bool {
    return abs(nudged - value) > 0.25 * grid.voxel_size || is_number(nudged) != is_number(value);
}

// Counts the `index`th noted value among those the result depends on.
fn depends_on_read(index: u32) {
    let value = noted_reads[index];
    furthest_inside = max(furthest_inside, -value);
    furthest_outside = max(furthest_outside, value);
}

// Counts the first `count` noted values among those the result depends on.
fn depends_on_reads(count: u32) {
    for (var index = 0u; index < count; index++) {
        depends_on_read(index);
    }
}

// Whether a value read outside the input's bricks can be off: not from an input that is the
// same everywhere, as an object with no mesh starts from.
fn reads_can_be_off() -> bool {
    return read_nudge > 0.0;
}

// Whether `value`, the script's result at a voxel of a brick, read values outside the
// input's bricks there and lies within the output's band, where it must be exact: then
// whether those values matter is checked by nudging them.
fn reads_need_checking(value: f32) -> bool {
    let voxels = value / grid.voxel_size;
    return unheld_reads > 0u && voxels >= -band.inside && voxels <= band.outside;
}

// Leaves in the output's counter how far `inside` and `outside` its input's surface the
// step read where it mattered, in model units, if further than any point reported.
fn report_reads(inside: f32, outside: f32) {
    atomicMax(&output_counter.read_inside, bitcast<u32>(max(inside, 0.0)));
    atomicMax(&output_counter.read_outside, bitcast<u32>(max(outside, 0.0)));
}

// Reports how far from the input's surface the values the result depends on lay, of those
// read outside the input's bricks at a voxel within the output's band: the input must hold
// values in bricks that far out, which the run reads back and runs again for.
fn report_run_reads() {
    report_reads(furthest_inside, furthest_outside);
}

// Reports what a rough look read at a corner, where its result is `value`: if the corner
// lies within `LOOK_WINDOW_CELLS` of the result's surface, how far inside and outside the
// input's surface the values its result depends on lay, less how far the result is from
// its own surface. The step reads its input that much further from the input's surface
// than its band is from its own. Exact for a step that moves the surface by what it reads,
// as an offset or a shell does, from the corners on the side where both grow together, and
// more for a step that makes the field steeper or shallower; the run's check finds any it
// misses.
fn report_look_reads(value: f32) {
    let window = LOOK_WINDOW_CELLS * f32(BRICK) * grid.voxel_size;
    if (!is_number(value) || abs(value) > window) {
        return;
    }
    report_reads(furthest_inside - abs(value), furthest_outside - abs(value));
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

// The brick the `group`th workgroup of a dispatch over a part of the latest round of bricks
// given runs in: see `arguments` in `step.wesl`.
fn brick_slot(group: vec3<u32>) -> u32 {
    return output_counter.part + group.x + group.y * 65535u;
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
